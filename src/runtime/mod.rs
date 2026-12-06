//! Container runtime abstraction.
//!
//! The rest of the server talks to a [`ContainerRuntime`], never to Docker
//! directly. Docker is the only implementation today; the trait exists so a
//! Swarm or Kubernetes backend can be added without touching the API layer, and
//! so the API can be exercised in tests without a live daemon.

pub mod docker;
pub mod filter;

use std::collections::BTreeMap;

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::Serialize;

pub use filter::{FilterError, LogFilter};

/// A container as presented to the user interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContainerDto {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub created: i64,
    pub labels: BTreeMap<String, String>,
}

/// Which stream a log line was written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogStream {
    Stdout,
    Stderr,
    Console,
}

/// A single, fully assembled log line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// The Docker-provided RFC 3339 timestamp, when the daemon supplied one.
    pub ts: Option<String>,
    pub stream: LogStream,
    pub msg: String,
}

/// One resource-usage sample for a container.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContainerStat {
    pub id: String,
    pub cpu_percent: f64,
    pub mem_usage: u64,
    pub mem_limit: u64,
    pub mem_percent: f64,
    pub pids: u64,
}

/// A container lifecycle event, reduced to the fields the catalog cares about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEvent {
    pub action: String,
}

impl RuntimeEvent {
    /// Whether this event changes the set or state of containers and therefore
    /// warrants a refresh of the catalog.
    pub fn is_lifecycle(&self) -> bool {
        matches!(
            self.action.as_str(),
            "create"
                | "start"
                | "stop"
                | "die"
                | "destroy"
                | "restart"
                | "pause"
                | "unpause"
                | "kill"
                | "rename"
                | "update"
        )
    }
}

/// Options controlling how logs are fetched.
#[derive(Debug, Clone)]
pub struct LogOptions {
    /// Number of lines to read from the end of the log before following.
    pub tail: u32,
    /// Only return lines newer than this Unix timestamp. Zero means all lines.
    pub since: i64,
    pub stdout: bool,
    pub stderr: bool,
    /// Whether to keep the stream open and deliver new lines as they arrive.
    pub follow: bool,
}

/// Errors raised by a container runtime.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("container not found")]
    NotFound,
    #[error("{0}")]
    Backend(String),
}

impl RuntimeError {
    /// The message safe to show a client. Backend failures are logged in full
    /// and reduced to a generic phrase so host paths and daemon details never
    /// reach the browser.
    pub fn public_message(&self) -> &'static str {
        match self {
            RuntimeError::NotFound => "container not found",
            RuntimeError::Backend(_) => "container runtime request failed",
        }
    }
}

/// The set of operations the server needs from a container platform.
#[async_trait]
pub trait ContainerRuntime: Send + Sync + 'static {
    /// A short, human-readable name for the runtime, shown in the interface.
    fn runtime_name(&self) -> &'static str;

    /// Confirm the runtime is reachable. Used at startup to fail fast.
    async fn ping(&self) -> Result<(), RuntimeError>;

    /// List every container, running or not.
    async fn list_containers(&self) -> Result<Vec<ContainerDto>, RuntimeError>;

    /// Stream log lines for one container.
    async fn log_stream(
        &self,
        id: String,
        options: LogOptions,
    ) -> Result<BoxStream<'static, Result<LogLine, RuntimeError>>, RuntimeError>;

    /// Stream resource statistics for one container.
    fn stat_stream(&self, id: String) -> BoxStream<'static, Result<ContainerStat, RuntimeError>>;

    /// Stream container lifecycle events. The stream ends when the connection
    /// drops, and the caller is responsible for reconnecting.
    fn event_stream(&self) -> BoxStream<'static, RuntimeEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(action: &str) -> RuntimeEvent {
        RuntimeEvent {
            action: action.to_string(),
        }
    }

    #[test]
    fn lifecycle_events_are_recognised() {
        for action in [
            "create", "start", "stop", "die", "destroy", "restart", "pause", "unpause", "kill",
            "rename", "update",
        ] {
            assert!(event(action).is_lifecycle(), "action {action:?}");
        }
    }

    #[test]
    fn non_lifecycle_events_are_ignored() {
        for action in [
            "exec_start",
            "exec_die",
            "health_status",
            "attach",
            "detach",
            "",
        ] {
            assert!(!event(action).is_lifecycle(), "action {action:?}");
        }
    }

    #[test]
    fn runtime_errors_expose_only_a_generic_message() {
        assert_eq!(
            RuntimeError::NotFound.public_message(),
            "container not found"
        );
        assert_eq!(
            RuntimeError::Backend("/var/run/docker.sock: permission denied".into())
                .public_message(),
            "container runtime request failed"
        );
    }
}
