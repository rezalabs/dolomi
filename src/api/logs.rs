use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::runtime::{LogFilter, LogOptions};
use crate::state::AppState;

const DEFAULT_TAIL: u32 = 200;
const DOWNLOAD_TAIL: u32 = 10_000;
const MAX_TAIL: u32 = 100_000;

#[derive(Debug, Deserialize)]
pub struct LogQuery {
    pub tail: Option<u32>,
    pub since: Option<i64>,
    pub stdout: Option<bool>,
    pub stderr: Option<bool>,
    pub search: Option<String>,
    pub regex: Option<bool>,
    #[serde(rename = "case")]
    pub case_sensitive: Option<bool>,
}

impl LogQuery {
    fn filter(&self) -> Result<LogFilter, AppError> {
        LogFilter::parse(
            self.search.as_deref(),
            self.regex.unwrap_or(false),
            self.case_sensitive.unwrap_or(false),
        )
        .map_err(AppError::from)
    }

    fn options(&self, follow: bool, default_tail: u32) -> LogOptions {
        LogOptions {
            tail: self.tail.unwrap_or(default_tail).min(MAX_TAIL),
            since: self.since.unwrap_or(0).max(0),
            stdout: self.stdout.unwrap_or(true),
            stderr: self.stderr.unwrap_or(true),
            follow,
        }
    }
}

/// Result of validating a search without opening a log stream.
#[derive(Serialize)]
pub struct FilterValidation {
    pub ok: bool,
}

/// Validate a log search against the engine's own regular-expression syntax.
/// The browser verifies its pattern with JavaScript's engine, which accepts
/// constructs (look-around, backreferences) that this server rejects, so the
/// client checks here before treating a failed stream as a transport problem.
pub async fn validate(Query(query): Query<LogQuery>) -> Result<Json<FilterValidation>, AppError> {
    query.filter()?;
    Ok(Json(FilterValidation { ok: true }))
}

/// Stream a container's logs as server-sent events, filtered server-side so
/// the browser never buffers lines it will not show.
pub async fn stream(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, AppError> {
    let filter = query.filter()?;
    let id = validate_container_id(id)?;
    let options = query.options(true, DEFAULT_TAIL);
    let source = state.runtime.log_stream(id, options).await?;

    let stream = async_stream::stream! {
        let mut source = source;
        while let Some(item) = source.next().await {
            match item {
                Ok(line) => {
                    if !filter.matches(&line.msg) {
                        continue;
                    }
                    match Event::default().event("log").json_data(&line) {
                        Ok(event) => yield Ok::<Event, Infallible>(event),
                        Err(error) => yield Ok(Event::default().event("problem").data(error.to_string())),
                    }
                }
                Err(error) => {
                    tracing::debug!(error = %error, "log stream ended");
                    yield Ok(Event::default().event("problem").data(error.public_message()));
                    break;
                }
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// Download a container's logs as a text file, applying the same filter.
pub async fn download(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Response, AppError> {
    let filter = query.filter()?;
    let id = validate_container_id(id)?;
    let options = query.options(false, DOWNLOAD_TAIL);
    let name = state.catalog.name_for(&id).unwrap_or_else(|| id.clone());
    let filename = format!("{}-logs.txt", sanitize_filename(&name));
    let source = state.runtime.log_stream(id, options).await?;

    let body = async_stream::stream! {
        let mut source = source;
        while let Some(item) = source.next().await {
            match item {
                Ok(line) => {
                    if !filter.matches(&line.msg) {
                        continue;
                    }
                    let mut text = String::new();
                    if let Some(timestamp) = &line.ts {
                        text.push_str(timestamp);
                        text.push(' ');
                    }
                    text.push_str(&line.msg);
                    text.push('\n');
                    yield Ok::<Bytes, Infallible>(Bytes::from(text));
                }
                Err(error) => {
                    tracing::debug!(error = %error, "log download stream ended");
                    yield Ok::<Bytes, Infallible>(Bytes::from(format!(
                        "# stream error: {}\n",
                        error.public_message()
                    )));
                    break;
                }
            }
        }
    };

    let mut response = Response::new(Body::from_stream(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    let disposition = format!("attachment; filename=\"{filename}\"");
    let value =
        HeaderValue::from_str(&disposition).map_err(|error| AppError::Internal(error.into()))?;
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, value);
    Ok(response)
}

/// Reject a container identifier that is not a plain Docker id or name. The
/// value is interpolated into the Docker API path, so anything that could
/// change the path (slashes, backslashes, a bare `.` or `..`) is refused
/// before the runtime sees it.
fn validate_container_id(id: String) -> Result<String, AppError> {
    let valid = !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        });
    if valid {
        Ok(id)
    } else {
        Err(AppError::BadRequest("invalid container id".to_string()))
    }
}

fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            out.push(character);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "container".to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_sanitised() {
        assert_eq!(sanitize_filename("my-app.1"), "my-app.1");
        assert_eq!(sanitize_filename("a/b c"), "a_b_c");
        assert_eq!(sanitize_filename(""), "container");
    }

    #[test]
    fn non_ascii_and_symbol_characters_become_underscores() {
        assert_eq!(sanitize_filename("caf\u{e9}!"), "caf__");
        assert_eq!(sanitize_filename("a:\\b"), "a__b");
        assert_eq!(sanitize_filename("..."), "...");
    }

    #[test]
    fn a_plain_container_id_or_name_is_accepted() {
        assert_eq!(
            validate_container_id("abc123".into()).expect("id"),
            "abc123"
        );
        assert_eq!(
            validate_container_id("shop-api_1.2".into()).expect("name"),
            "shop-api_1.2"
        );
    }

    #[test]
    fn a_path_traversal_container_id_is_rejected() {
        for id in ["", ".", "..", "../version", "a/b", "a\\b", "a%2Fb", "x y"] {
            let error = validate_container_id(id.to_string()).expect_err("id must be rejected");
            assert!(matches!(error, AppError::BadRequest(_)), "id {id:?}");
        }
    }

    #[test]
    fn an_overlong_container_id_is_rejected() {
        assert!(validate_container_id("a".repeat(129)).is_err());
    }

    fn query(tail: Option<u32>, since: Option<i64>) -> LogQuery {
        LogQuery {
            tail,
            since,
            stdout: None,
            stderr: None,
            search: None,
            regex: None,
            case_sensitive: None,
        }
    }

    #[test]
    fn options_use_their_defaults() {
        let options = query(None, None).options(true, DEFAULT_TAIL);
        assert_eq!(options.tail, DEFAULT_TAIL);
        assert_eq!(options.since, 0);
        assert!(options.stdout);
        assert!(options.stderr);
        assert!(options.follow);
    }

    #[test]
    fn options_clamp_the_tail_to_the_maximum() {
        assert_eq!(
            query(Some(MAX_TAIL), None)
                .options(false, DEFAULT_TAIL)
                .tail,
            MAX_TAIL
        );
        assert_eq!(
            query(Some(MAX_TAIL + 1), None)
                .options(false, DEFAULT_TAIL)
                .tail,
            MAX_TAIL
        );
        assert_eq!(
            query(Some(u32::MAX), None)
                .options(false, DEFAULT_TAIL)
                .tail,
            MAX_TAIL
        );
    }

    #[test]
    fn options_preserve_a_tail_below_the_maximum() {
        assert_eq!(query(Some(0), None).options(false, DEFAULT_TAIL).tail, 0);
        assert_eq!(query(Some(1), None).options(false, DEFAULT_TAIL).tail, 1);
        assert_eq!(
            query(Some(MAX_TAIL - 1), None)
                .options(false, DEFAULT_TAIL)
                .tail,
            MAX_TAIL - 1
        );
    }

    #[test]
    fn options_clamp_a_negative_since_to_zero() {
        assert_eq!(query(None, Some(-1)).options(false, DEFAULT_TAIL).since, 0);
        assert_eq!(
            query(None, Some(i64::MIN))
                .options(false, DEFAULT_TAIL)
                .since,
            0
        );
    }

    #[test]
    fn options_preserve_a_positive_since() {
        assert_eq!(
            query(None, Some(1_700_000_000))
                .options(false, DEFAULT_TAIL)
                .since,
            1_700_000_000
        );
    }

    #[test]
    fn options_honour_stream_selection_and_follow() {
        let mut source = query(None, None);
        source.stdout = Some(false);
        source.stderr = Some(false);
        let options = source.options(false, DEFAULT_TAIL);
        assert!(!options.stdout);
        assert!(!options.stderr);
        assert!(!options.follow);
    }

    #[test]
    fn downloads_default_to_the_download_tail() {
        let options = query(None, None).options(false, DOWNLOAD_TAIL);
        assert_eq!(options.tail, DOWNLOAD_TAIL);
        assert!(!options.follow);
    }

    #[test]
    fn the_default_filter_is_a_case_insensitive_substring() {
        let mut source = query(None, None);
        source.search = Some("error".into());
        assert!(
            source
                .filter()
                .expect("filter")
                .matches("an ERROR occurred")
        );
    }

    #[test]
    fn the_query_can_request_a_case_sensitive_filter() {
        let mut source = query(None, None);
        source.search = Some("error".into());
        source.case_sensitive = Some(true);
        let filter = source.filter().expect("filter");
        assert!(filter.matches("error here"));
        assert!(!filter.matches("ERROR here"));
    }

    #[test]
    fn the_query_can_request_a_regex_filter() {
        let mut source = query(None, None);
        source.search = Some(r"user=\d+".into());
        source.regex = Some(true);
        let filter = source.filter().expect("filter");
        assert!(filter.matches("user=42"));
        assert!(!filter.matches("user=abc"));
    }

    #[test]
    fn an_invalid_regex_filter_is_reported() {
        let mut source = query(None, None);
        source.search = Some("(".into());
        source.regex = Some(true);
        let error = source.filter().expect_err("invalid regex");
        assert!(matches!(error, AppError::Filter(_)));
        assert!(error.to_string().starts_with("invalid search: "));
    }
}
