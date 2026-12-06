use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use async_trait::async_trait;
use bollard::Docker;
use bollard::container::LogOutput;
use bollard::models::{ContainerStatsResponse, ContainerSummary};
use bollard::query_parameters::{
    EventsOptionsBuilder, ListContainersOptionsBuilder, LogsOptionsBuilder, StatsOptionsBuilder,
};
use futures_util::StreamExt;
use futures_util::stream::BoxStream;

use super::{
    ContainerDto, ContainerRuntime, ContainerStat, LogLine, LogOptions, LogStream, RuntimeError,
    RuntimeEvent,
};

/// A container runtime backed by the Docker (or Podman) Engine API.
pub struct DockerRuntime {
    docker: Docker,
}

impl DockerRuntime {
    /// Connect to the local daemon, or to an explicit endpoint when one is given.
    pub fn connect(host: Option<&str>, timeout_secs: u64) -> Result<Self, RuntimeError> {
        let connected = match host.map(str::trim).filter(|host| !host.is_empty()) {
            Some(host) => Docker::connect_with_host(host),
            None => Docker::connect_with_local_defaults(),
        };
        let mut docker = connected.map_err(RuntimeError::from)?;
        docker.set_timeout(Duration::from_secs(timeout_secs.max(1)));
        Ok(Self { docker })
    }
}

impl From<bollard::errors::Error> for RuntimeError {
    fn from(error: bollard::errors::Error) -> Self {
        if let bollard::errors::Error::DockerResponseServerError {
            status_code,
            message,
        } = &error
        {
            if *status_code == 404 {
                return RuntimeError::NotFound;
            }
            return RuntimeError::Backend(message.clone());
        }
        RuntimeError::Backend(error.to_string())
    }
}

#[async_trait]
impl ContainerRuntime for DockerRuntime {
    fn runtime_name(&self) -> &'static str {
        "docker"
    }

    async fn ping(&self) -> Result<(), RuntimeError> {
        self.docker.ping().await?;
        Ok(())
    }

    async fn list_containers(&self) -> Result<Vec<ContainerDto>, RuntimeError> {
        let options = ListContainersOptionsBuilder::new().all(true).build();
        let containers = self.docker.list_containers(Some(options)).await?;
        Ok(containers.into_iter().map(container_to_dto).collect())
    }

    async fn log_stream(
        &self,
        id: String,
        options: LogOptions,
    ) -> Result<BoxStream<'static, Result<LogLine, RuntimeError>>, RuntimeError> {
        let mut builder = LogsOptionsBuilder::new()
            .follow(options.follow)
            .stdout(options.stdout)
            .stderr(options.stderr)
            .timestamps(true)
            .tail(&options.tail.to_string());
        if options.since > 0 {
            builder = builder.since(options.since.min(i64::from(i32::MAX)) as i32);
        }
        let query = builder.build();

        let docker = self.docker.clone();
        let stream = async_stream::stream! {
            let mut assembler = LineAssembler::default();
            let mut source = docker.logs(&id, Some(query));
            while let Some(item) = source.next().await {
                match item {
                    Ok(output) => {
                        let (stream_kind, bytes) = match output {
                            LogOutput::StdOut { message } => (LogStream::Stdout, message),
                            LogOutput::StdErr { message } => (LogStream::Stderr, message),
                            LogOutput::Console { message } => (LogStream::Console, message),
                            LogOutput::StdIn { .. } => continue,
                        };
                        let mut lines = Vec::new();
                        assembler.push(stream_kind, &bytes, &mut lines);
                        for line in lines {
                            yield Ok(line);
                        }
                    }
                    Err(error) => {
                        yield Err(RuntimeError::from(error));
                        return;
                    }
                }
            }
            for line in assembler.flush() {
                yield Ok(line);
            }
        };
        Ok(Box::pin(stream))
    }

    fn stat_stream(&self, id: String) -> BoxStream<'static, Result<ContainerStat, RuntimeError>> {
        let docker = self.docker.clone();
        let options = StatsOptionsBuilder::new()
            .stream(true)
            .one_shot(false)
            .build();
        Box::pin(async_stream::stream! {
            let mut source = docker.stats(&id, Some(options));
            while let Some(item) = source.next().await {
                match item {
                    Ok(sample) => yield Ok(container_stat(&id, &sample)),
                    Err(error) => {
                        yield Err(RuntimeError::from(error));
                        return;
                    }
                }
            }
        })
    }

    fn event_stream(&self) -> BoxStream<'static, RuntimeEvent> {
        let docker = self.docker.clone();
        Box::pin(async_stream::stream! {
            let mut filters = HashMap::new();
            filters.insert("type".to_string(), vec!["container".to_string()]);
            let options = EventsOptionsBuilder::new().filters(&filters).build();
            let mut source = docker.events(Some(options));
            while let Some(item) = source.next().await {
                match item {
                    Ok(message) => {
                        yield RuntimeEvent {
                            action: message.action.unwrap_or_default(),
                        };
                    }
                    Err(error) => {
                        tracing::warn!(error = %error, "docker event stream ended");
                        return;
                    }
                }
            }
        })
    }
}

/// Largest logical log line retained in memory. A longer line is emitted
/// truncated, and the remainder of that line is discarded until the next
/// newline, so a container that writes without newlines cannot grow the buffer
/// without bound.
const MAX_LINE_BYTES: usize = 64 * 1024;

/// Reassembles the byte stream from the Docker logs endpoint into complete
/// lines, attaching the timestamp and originating stream to each one.
///
/// Docker prefixes a timestamp to the start of every log entry. A single entry
/// can contain embedded newlines, and an entry can also be split across frames,
/// so bytes are buffered per stream until a newline arrives. A line without its
/// own timestamp inherits the most recent one on the same stream, which is what
/// Docker emits for the continuation lines of a multi-line entry.
#[derive(Default)]
struct LineAssembler {
    stdout: StreamBuffer,
    stderr: StreamBuffer,
}

/// Bytes from one container stream, buffered until a newline completes a line.
///
/// A line longer than [`MAX_LINE_BYTES`] is emitted truncated and the rest of
/// that line is discarded until the next newline. Without this bound a container
/// that writes a line and never a newline would grow the buffer without limit.
#[derive(Default)]
struct StreamBuffer {
    bytes: Vec<u8>,
    discarding: bool,
    /// The most recent timestamp Docker stamped on an entry from this stream. A
    /// line that carries no timestamp of its own continues the entry that
    /// supplied this one. Each stream tracks its own, because a frame from the
    /// other stream can arrive between the frames of a split multi-line entry.
    last_timestamp: Option<String>,
}

impl StreamBuffer {
    fn push(&mut self, bytes: &[u8], out: &mut Vec<String>) {
        self.bytes.extend_from_slice(bytes);
        let mut consumed = 0usize;
        loop {
            if self.discarding {
                match self.bytes[consumed..]
                    .iter()
                    .position(|byte| *byte == b'\n')
                {
                    Some(offset) => {
                        consumed += offset + 1;
                        self.discarding = false;
                    }
                    None => {
                        consumed = self.bytes.len();
                        break;
                    }
                }
                continue;
            }

            let remaining = self.bytes.len() - consumed;
            let search_len = remaining.min(MAX_LINE_BYTES);
            let newline = self.bytes[consumed..consumed + search_len]
                .iter()
                .position(|byte| *byte == b'\n');
            match newline {
                Some(offset) => {
                    let newline_at = consumed + offset;
                    let trimmed = if newline_at > consumed && self.bytes[newline_at - 1] == b'\r' {
                        newline_at - 1
                    } else {
                        newline_at
                    };
                    out.push(String::from_utf8_lossy(&self.bytes[consumed..trimmed]).into_owned());
                    consumed = newline_at + 1;
                }
                None if remaining > MAX_LINE_BYTES => {
                    let end = consumed + MAX_LINE_BYTES;
                    out.push(String::from_utf8_lossy(&self.bytes[consumed..end]).into_owned());
                    consumed = end;
                    self.discarding = true;
                }
                None => break,
            }
        }
        if consumed > 0 {
            self.bytes.drain(..consumed);
        }
    }

    /// Take the trailing bytes at end of stream, if any.
    fn take_remaining(&mut self) -> Option<String> {
        if self.bytes.is_empty() {
            return None;
        }
        let bytes = std::mem::take(&mut self.bytes);
        Some(decode_trailing(bytes))
    }

    /// Turn one complete line into a [`LogLine`], attaching the timestamp Docker
    /// prefixed to it or, for a continuation line, the one from the entry this
    /// stream last started.
    fn emit(&mut self, stream: LogStream, line: &str, out: &mut Vec<LogLine>) {
        let (timestamp, message) = match split_timestamp(line) {
            Some((timestamp, rest)) => {
                self.last_timestamp = Some(timestamp.to_string());
                (self.last_timestamp.clone(), rest)
            }
            None => (self.last_timestamp.clone(), line),
        };
        out.push(LogLine {
            ts: timestamp,
            stream,
            msg: message.to_string(),
        });
    }
}

impl LineAssembler {
    fn push(&mut self, stream: LogStream, bytes: &[u8], out: &mut Vec<LogLine>) {
        let mut complete: Vec<String> = Vec::new();
        let buffer = match stream {
            LogStream::Stderr => &mut self.stderr,
            LogStream::Stdout | LogStream::Console => &mut self.stdout,
        };
        buffer.push(bytes, &mut complete);
        for line in complete {
            buffer.emit(stream, &line, out);
        }
    }

    fn flush(&mut self) -> Vec<LogLine> {
        let mut out = Vec::new();
        if let Some(line) = self.stdout.take_remaining() {
            self.stdout.emit(LogStream::Stdout, &line, &mut out);
        }
        if let Some(line) = self.stderr.take_remaining() {
            self.stderr.emit(LogStream::Stderr, &line, &mut out);
        }
        out
    }
}

fn decode_trailing(mut bytes: Vec<u8>) -> String {
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Split an RFC 3339 timestamp prefix off a log line, if one is present.
fn split_timestamp(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let space = line.find(' ')?;
    // A Docker timestamp is at least 20 bytes ("YYYY-MM-DDTHH:MM:SSZ"), so a
    // space before that boundary belongs to the message and splitting there
    // would drop the start of the message.
    if space < 20 {
        return None;
    }
    let (timestamp, rest) = line.split_at(space);
    Some((timestamp, rest.strip_prefix(' ').unwrap_or(rest)))
}

fn container_to_dto(summary: ContainerSummary) -> ContainerDto {
    let id = summary.id.unwrap_or_default();
    let short_id: String = id.chars().take(12).collect();
    let name = summary
        .names
        .and_then(|names| names.into_iter().next())
        .map(|name| name.trim_start_matches('/').to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| short_id.clone());
    ContainerDto {
        id,
        short_id,
        name,
        image: summary.image.unwrap_or_default(),
        state: summary
            .state
            .map(|state| state.to_string())
            .unwrap_or_default(),
        status: summary.status.unwrap_or_default(),
        created: summary.created.unwrap_or(0),
        labels: display_labels(summary.labels),
    }
}

/// The labels the interface uses, plus the ones that identify a Compose
/// service. The full label set carries host paths, image digests, and OCI
/// metadata that would bloat every streamed update, so only these reach the
/// browser.
const DISPLAY_LABELS: [&str; 3] = [
    "com.docker.compose.project",
    "com.docker.compose.service",
    "com.docker.compose.container-number",
];

fn display_labels(labels: Option<HashMap<String, String>>) -> BTreeMap<String, String> {
    labels
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, _)| DISPLAY_LABELS.contains(&key.as_str()))
        .collect()
}

fn container_stat(id: &str, sample: &ContainerStatsResponse) -> ContainerStat {
    let cpu = sample.cpu_stats.as_ref();
    let previous = sample.precpu_stats.as_ref();

    let total = cpu
        .and_then(|stats| stats.cpu_usage.as_ref())
        .and_then(|usage| usage.total_usage)
        .unwrap_or(0);
    let previous_total = previous
        .and_then(|stats| stats.cpu_usage.as_ref())
        .and_then(|usage| usage.total_usage)
        .unwrap_or(0);
    let system = cpu.and_then(|stats| stats.system_cpu_usage).unwrap_or(0);
    let previous_system = previous
        .and_then(|stats| stats.system_cpu_usage)
        .unwrap_or(0);

    let cpu_delta = total.saturating_sub(previous_total) as f64;
    let system_delta = system.saturating_sub(previous_system) as f64;
    let cores = cpu.and_then(|stats| stats.online_cpus).unwrap_or(1).max(1) as f64;
    let cpu_percent = if system_delta > 0.0 {
        (cpu_delta / system_delta) * cores * 100.0
    } else {
        0.0
    };

    let memory = sample.memory_stats.as_ref();
    let memory_usage = memory.and_then(|stats| stats.usage).unwrap_or(0);
    let memory_limit = memory.and_then(|stats| stats.limit).unwrap_or(0);
    let cache = memory
        .and_then(|stats| stats.stats.as_ref())
        .map(|stats| {
            stats
                .get("inactive_file")
                .or_else(|| stats.get("cache"))
                .copied()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    let used = memory_usage.saturating_sub(cache);
    let mem_percent = if memory_limit > 0 {
        used as f64 / memory_limit as f64 * 100.0
    } else {
        0.0
    };

    ContainerStat {
        id: id.to_string(),
        cpu_percent,
        mem_usage: used,
        mem_limit: memory_limit,
        mem_percent,
        pids: sample
            .pids_stats
            .as_ref()
            .and_then(|stats| stats.current)
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::{
        ContainerCpuStats, ContainerCpuUsage, ContainerMemoryStats, ContainerPidsStats,
        ContainerSummaryStateEnum,
    };

    #[test]
    fn only_display_labels_are_kept() {
        let mut labels = HashMap::new();
        labels.insert("com.docker.compose.project".to_string(), "shop".to_string());
        labels.insert("com.docker.compose.service".to_string(), "api".to_string());
        labels.insert(
            "com.docker.compose.config-hash".to_string(),
            "deadbeef".to_string(),
        );
        labels.insert(
            "desktop.docker.io/binds/0/Source".to_string(),
            "D:\\secret".to_string(),
        );
        let kept = display_labels(Some(labels));
        assert_eq!(kept.len(), 2);
        assert_eq!(
            kept.get("com.docker.compose.project").map(String::as_str),
            Some("shop")
        );
        assert!(!kept.contains_key("com.docker.compose.config-hash"));
        assert!(display_labels(None).is_empty());
    }

    #[test]
    fn splits_a_timestamp_prefix() {
        let (timestamp, message) =
            split_timestamp("2024-05-01T10:00:00.123456789Z hello world").expect("timestamp");
        assert_eq!(timestamp, "2024-05-01T10:00:00.123456789Z");
        assert_eq!(message, "hello world");
    }

    #[test]
    fn leaves_untimestamped_lines_alone() {
        assert!(split_timestamp("plain log line").is_none());
        assert!(split_timestamp("").is_none());
    }

    #[test]
    fn continuation_lines_inherit_the_last_timestamp() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(
            LogStream::Stdout,
            b"2024-05-01T10:00:00Z first\nsecond\n",
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].ts.as_deref(), Some("2024-05-01T10:00:00Z"));
        assert_eq!(out[0].msg, "first");
        assert_eq!(out[1].ts.as_deref(), Some("2024-05-01T10:00:00Z"));
        assert_eq!(out[1].msg, "second");
    }

    #[test]
    fn partial_lines_are_buffered_until_a_newline_arrives() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(LogStream::Stdout, b"2024-05-01T10:00:00Z hel", &mut out);
        assert!(out.is_empty());
        assembler.push(LogStream::Stdout, b"lo\n", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].msg, "hello");
        assert_eq!(out[0].stream, LogStream::Stdout);
    }

    #[test]
    fn multibyte_characters_split_across_frames_are_preserved() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        let text = "2024-05-01T10:00:00Z caf\u{e9} \u{1f600}\n".as_bytes();
        let midpoint = text.len() - 4;
        assembler.push(LogStream::Stdout, &text[..midpoint], &mut out);
        assembler.push(LogStream::Stdout, &text[midpoint..], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].msg, "caf\u{e9} \u{1f600}");
    }

    #[test]
    fn stdout_and_stderr_buffer_independently() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(LogStream::Stdout, b"2024-05-01T10:00:00Z out", &mut out);
        assembler.push(LogStream::Stderr, b"2024-05-01T10:00:01Z err\n", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].stream, LogStream::Stderr);
        let flushed = assembler.flush();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].msg, "out");
    }

    #[test]
    fn a_continuation_line_inherits_its_own_streams_timestamp() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        // A multi-line stdout entry whose second line is split across frames.
        assembler.push(
            LogStream::Stdout,
            b"2024-05-01T10:00:00Z first\nsecond",
            &mut out,
        );
        // A stderr frame arrives before the stdout entry finishes.
        assembler.push(LogStream::Stderr, b"2024-05-01T10:00:01Z other\n", &mut out);
        assembler.push(LogStream::Stdout, b"\n", &mut out);

        assert_eq!(out.len(), 3);
        assert_eq!(out[0].ts.as_deref(), Some("2024-05-01T10:00:00Z"));
        assert_eq!(out[1].ts.as_deref(), Some("2024-05-01T10:00:01Z"));
        assert_eq!(out[2].stream, LogStream::Stdout);
        assert_eq!(out[2].msg, "second");
        assert_eq!(
            out[2].ts.as_deref(),
            Some("2024-05-01T10:00:00Z"),
            "a continuation line must not inherit the other stream's timestamp"
        );
    }

    #[test]
    fn every_display_label_is_kept() {
        let mut labels = HashMap::new();
        for key in DISPLAY_LABELS {
            labels.insert(key.to_string(), "value".to_string());
        }
        labels.insert(
            "com.docker.compose.config-hash".to_string(),
            "ignored".to_string(),
        );
        let kept = display_labels(Some(labels));
        assert_eq!(kept.len(), DISPLAY_LABELS.len());
        for key in DISPLAY_LABELS {
            assert_eq!(
                kept.get(key).map(String::as_str),
                Some("value"),
                "label {key}"
            );
        }
    }

    #[test]
    fn an_empty_label_map_stays_empty() {
        assert!(display_labels(Some(HashMap::new())).is_empty());
    }

    #[test]
    fn a_timestamp_shorter_than_the_minimum_is_not_split() {
        assert!(split_timestamp("2024-05-01T10:00:00").is_none());
    }

    #[test]
    fn a_line_with_misplaced_separators_is_not_split() {
        assert!(split_timestamp("2024/05/01T10:00:00Z hello").is_none());
        assert!(split_timestamp("2024-05/01T10:00:00Z hello").is_none());
        assert!(split_timestamp("2024-05-01 10:00:00Z hello").is_none());
    }

    #[test]
    fn a_timestamp_without_a_following_space_is_not_split() {
        assert!(split_timestamp("2024-05-01T10:00:00Zhello").is_none());
    }

    #[test]
    fn a_space_before_the_timestamp_boundary_is_not_split() {
        // Passes the separator checks (dashes at 4 and 7, `T` at 10) but the
        // space precedes the 20-byte timestamp, so splitting would drop the
        // start of the message.
        assert!(split_timestamp("2024-0 -0 T10:00:00Z message").is_none());
    }

    #[test]
    fn a_timestamp_with_an_empty_message_is_split() {
        let (timestamp, message) = split_timestamp("2024-05-01T10:00:00Z ").expect("timestamp");
        assert_eq!(timestamp, "2024-05-01T10:00:00Z");
        assert_eq!(message, "");
    }

    #[test]
    fn decode_trailing_drops_a_single_carriage_return() {
        assert_eq!(decode_trailing(b"line\r".to_vec()), "line");
        assert_eq!(decode_trailing(b"line".to_vec()), "line");
        assert_eq!(decode_trailing(Vec::new()), "");
    }

    #[test]
    fn flushing_empty_buffers_yields_nothing() {
        let mut assembler = LineAssembler::default();
        assert!(assembler.flush().is_empty());
    }

    #[test]
    fn carriage_returns_are_stripped_from_complete_lines() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(
            LogStream::Stdout,
            b"2024-05-01T10:00:00Z hello\r\n",
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].msg, "hello");
    }

    #[test]
    fn a_line_at_the_cap_is_preserved() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        let mut bytes = vec![b'a'; MAX_LINE_BYTES];
        bytes.push(b'\n');
        assembler.push(LogStream::Stdout, &bytes, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].msg.len(), MAX_LINE_BYTES);
    }

    #[test]
    fn an_overlong_line_is_truncated_and_its_remainder_discarded() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        let mut bytes = vec![b'x'; MAX_LINE_BYTES + 5_000];
        bytes.push(b'\n');
        bytes.extend_from_slice(b"2024-05-01T10:00:00Z next\n");
        assembler.push(LogStream::Stdout, &bytes, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].msg.len(), MAX_LINE_BYTES);
        assert_eq!(out[1].msg, "next");
        assert_eq!(out[1].ts.as_deref(), Some("2024-05-01T10:00:00Z"));
    }

    #[test]
    fn the_partial_line_buffer_never_exceeds_the_cap() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(LogStream::Stdout, &vec![b'x'; MAX_LINE_BYTES * 4], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].msg.len(), MAX_LINE_BYTES);
        assert!(assembler.stdout.bytes.len() <= MAX_LINE_BYTES);
    }

    #[test]
    fn console_output_shares_the_stdout_buffer() {
        let mut assembler = LineAssembler::default();
        let mut out = Vec::new();
        assembler.push(LogStream::Console, b"2024-05-01T10:00:00Z hi\n", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].stream, LogStream::Console);
        assert_eq!(out[0].msg, "hi");
    }

    fn sample_summary() -> ContainerSummary {
        ContainerSummary {
            id: Some("0123456789abcdef0123456789abcdef".to_string()),
            names: Some(vec!["/shop-api-1".to_string()]),
            image: Some("shop/api:latest".to_string()),
            created: Some(1_700_000_000),
            state: Some(ContainerSummaryStateEnum::RUNNING),
            status: Some("Up 2 hours".to_string()),
            labels: Some(HashMap::from([(
                "com.docker.compose.project".to_string(),
                "shop".to_string(),
            )])),
            ..Default::default()
        }
    }

    #[test]
    fn a_container_is_mapped_to_its_display_fields() {
        let dto = container_to_dto(sample_summary());
        assert_eq!(dto.id, "0123456789abcdef0123456789abcdef");
        assert_eq!(dto.short_id, "0123456789ab");
        assert_eq!(dto.name, "shop-api-1");
        assert_eq!(dto.image, "shop/api:latest");
        assert_eq!(dto.state, "running");
        assert_eq!(dto.status, "Up 2 hours");
        assert_eq!(dto.created, 1_700_000_000);
        assert_eq!(
            dto.labels
                .get("com.docker.compose.project")
                .map(String::as_str),
            Some("shop")
        );
    }

    #[test]
    fn a_container_without_a_name_falls_back_to_its_short_id() {
        let mut summary = sample_summary();
        summary.names = None;
        assert_eq!(container_to_dto(summary).name, "0123456789ab");

        let mut summary = sample_summary();
        summary.names = Some(vec!["/".to_string()]);
        assert_eq!(container_to_dto(summary).name, "0123456789ab");
    }

    #[test]
    fn a_container_without_optional_metadata_falls_back_to_defaults() {
        let dto = container_to_dto(ContainerSummary::default());
        assert_eq!(dto.id, "");
        assert_eq!(dto.short_id, "");
        assert_eq!(dto.name, "");
        assert_eq!(dto.image, "");
        assert_eq!(dto.state, "");
        assert_eq!(dto.status, "");
        assert_eq!(dto.created, 0);
        assert!(dto.labels.is_empty());
    }

    fn cpu_stats(total_usage: u64, system_cpu_usage: u64, online_cpus: u32) -> ContainerCpuStats {
        ContainerCpuStats {
            cpu_usage: Some(ContainerCpuUsage {
                total_usage: Some(total_usage),
                ..Default::default()
            }),
            system_cpu_usage: Some(system_cpu_usage),
            online_cpus: Some(online_cpus),
            ..Default::default()
        }
    }

    #[test]
    fn a_stats_sample_is_converted_to_cpu_and_memory_percentages() {
        let sample = ContainerStatsResponse {
            cpu_stats: Some(cpu_stats(200, 1_000, 2)),
            precpu_stats: Some(cpu_stats(100, 500, 2)),
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(1_000),
                limit: Some(2_000),
                stats: Some(HashMap::from([("inactive_file".to_string(), 200)])),
                ..Default::default()
            }),
            pids_stats: Some(ContainerPidsStats {
                current: Some(7),
                ..Default::default()
            }),
            ..Default::default()
        };
        let stat = container_stat("abc", &sample);
        assert_eq!(stat.id, "abc");
        assert!(
            (stat.cpu_percent - 40.0).abs() < 1e-9,
            "{}",
            stat.cpu_percent
        );
        assert_eq!(stat.mem_usage, 800);
        assert_eq!(stat.mem_limit, 2_000);
        assert!(
            (stat.mem_percent - 40.0).abs() < 1e-9,
            "{}",
            stat.mem_percent
        );
        assert_eq!(stat.pids, 7);
    }

    #[test]
    fn the_memory_cache_falls_back_to_the_cache_key() {
        let sample = ContainerStatsResponse {
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(1_000),
                limit: Some(4_000),
                stats: Some(HashMap::from([("cache".to_string(), 250)])),
                ..Default::default()
            }),
            ..Default::default()
        };
        let stat = container_stat("abc", &sample);
        assert_eq!(stat.mem_usage, 750);
        assert!(
            (stat.mem_percent - 18.75).abs() < 1e-9,
            "{}",
            stat.mem_percent
        );
    }

    #[test]
    fn zero_deltas_and_a_zero_limit_produce_zero_percentages() {
        let sample = ContainerStatsResponse {
            cpu_stats: Some(cpu_stats(100, 1_000, 8)),
            precpu_stats: Some(cpu_stats(100, 1_000, 8)),
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(1_000),
                limit: Some(0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let stat = container_stat("abc", &sample);
        assert_eq!(stat.cpu_percent, 0.0);
        assert_eq!(stat.mem_usage, 1_000);
        assert_eq!(stat.mem_percent, 0.0);
        assert_eq!(stat.pids, 0);
    }

    #[test]
    fn a_sample_with_no_stats_is_all_zeroes() {
        let stat = container_stat("abc", &ContainerStatsResponse::default());
        assert_eq!(stat.id, "abc");
        assert_eq!(stat.cpu_percent, 0.0);
        assert_eq!(stat.mem_usage, 0);
        assert_eq!(stat.mem_limit, 0);
        assert_eq!(stat.mem_percent, 0.0);
        assert_eq!(stat.pids, 0);
    }

    #[test]
    fn a_decreasing_cpu_counter_does_not_underflow() {
        let sample = ContainerStatsResponse {
            cpu_stats: Some(cpu_stats(50, 1_000, 1)),
            precpu_stats: Some(cpu_stats(100, 500, 1)),
            ..Default::default()
        };
        assert_eq!(container_stat("abc", &sample).cpu_percent, 0.0);
    }

    #[test]
    fn a_cache_larger_than_usage_does_not_underflow() {
        let sample = ContainerStatsResponse {
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(100),
                limit: Some(1_000),
                stats: Some(HashMap::from([("inactive_file".to_string(), 500)])),
                ..Default::default()
            }),
            ..Default::default()
        };
        let stat = container_stat("abc", &sample);
        assert_eq!(stat.mem_usage, 0);
        assert_eq!(stat.mem_percent, 0.0);
    }

    #[test]
    fn a_missing_core_count_defaults_to_one() {
        let sample = ContainerStatsResponse {
            cpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(200),
                    ..Default::default()
                }),
                system_cpu_usage: Some(1_000),
                online_cpus: None,
                ..Default::default()
            }),
            precpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(100),
                    ..Default::default()
                }),
                system_cpu_usage: Some(500),
                ..Default::default()
            }),
            ..Default::default()
        };
        // (100 / 500) * 1 core * 100 = 20
        assert!((container_stat("abc", &sample).cpu_percent - 20.0).abs() < 1e-9);
    }

    #[test]
    fn a_zero_core_count_is_treated_as_one() {
        let sample = ContainerStatsResponse {
            cpu_stats: Some(cpu_stats(200, 1_000, 0)),
            precpu_stats: Some(cpu_stats(100, 500, 0)),
            ..Default::default()
        };
        // (100 / 500) * 1 core * 100 = 20
        assert!((container_stat("abc", &sample).cpu_percent - 20.0).abs() < 1e-9);
    }
}
