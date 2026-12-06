//! Test-only fakes shared by unit and handler tests.
//!
//! The [`ContainerRuntime`] trait exists precisely so the API layer can be
//! exercised without a live daemon. This module provides the scripted
//! implementation those tests use.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::stream::{self, BoxStream};

use crate::auth::AuthService;
use crate::config::{AuthProvider, Config};
use crate::runtime::{
    ContainerDto, ContainerRuntime, ContainerStat, LogLine, LogOptions, RuntimeError, RuntimeEvent,
};
use crate::state::{AppState, ContainerCatalog, StatsHub};

/// A container runtime whose responses are set by the test.
#[derive(Clone)]
pub struct FakeRuntime {
    containers: Arc<Mutex<Vec<ContainerDto>>>,
    ping_error: Arc<Mutex<Option<RuntimeError>>>,
    list_error: Arc<Mutex<Option<RuntimeError>>>,
    log_error: Arc<Mutex<Option<RuntimeError>>>,
    log_lines: Arc<Mutex<Vec<LogLine>>>,
    stat_subscriptions: Arc<AtomicUsize>,
}

impl Default for FakeRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeRuntime {
    /// A runtime with no containers and no scripted failures.
    pub fn new() -> Self {
        Self {
            containers: Arc::new(Mutex::new(Vec::new())),
            ping_error: Arc::new(Mutex::new(None)),
            list_error: Arc::new(Mutex::new(None)),
            log_error: Arc::new(Mutex::new(None)),
            log_lines: Arc::new(Mutex::new(Vec::new())),
            stat_subscriptions: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// A runtime that reports the given containers from `list_containers`.
    pub fn with_containers(containers: Vec<ContainerDto>) -> Self {
        let runtime = Self::new();
        *runtime.containers.lock().expect("containers lock") = containers;
        runtime
    }

    /// Make `ping` fail with the given error.
    pub fn set_ping_error(&self, error: RuntimeError) {
        *self.ping_error.lock().expect("ping lock") = Some(error);
    }

    /// Make `list_containers` fail with the given error.
    pub fn set_list_error(&self, error: RuntimeError) {
        *self.list_error.lock().expect("list lock") = Some(error);
    }

    /// Make `log_stream` fail with the given error.
    pub fn set_log_error(&self, error: RuntimeError) {
        *self.log_error.lock().expect("log lock") = Some(error);
    }

    /// Set the lines returned by a successful `log_stream`.
    pub fn set_log_lines(&self, lines: Vec<LogLine>) {
        *self.log_lines.lock().expect("log lock") = lines;
    }

    /// How many times `stat_stream` has been called, so a test can tell whether
    /// a stream that ended was subscribed again.
    pub fn stat_subscription_count(&self) -> usize {
        self.stat_subscriptions.load(Ordering::Relaxed)
    }
}

fn clone_error(error: &Option<RuntimeError>) -> Result<(), RuntimeError> {
    match error {
        Some(RuntimeError::NotFound) => Err(RuntimeError::NotFound),
        Some(RuntimeError::Backend(message)) => Err(RuntimeError::Backend(message.clone())),
        None => Ok(()),
    }
}

#[async_trait]
impl ContainerRuntime for FakeRuntime {
    fn runtime_name(&self) -> &'static str {
        "fake"
    }

    async fn ping(&self) -> Result<(), RuntimeError> {
        clone_error(&self.ping_error.lock().expect("ping lock"))
    }

    async fn list_containers(&self) -> Result<Vec<ContainerDto>, RuntimeError> {
        clone_error(&self.list_error.lock().expect("list lock"))?;
        Ok(self.containers.lock().expect("containers lock").clone())
    }

    async fn log_stream(
        &self,
        _id: String,
        _options: LogOptions,
    ) -> Result<BoxStream<'static, Result<LogLine, RuntimeError>>, RuntimeError> {
        clone_error(&self.log_error.lock().expect("log lock"))?;
        let lines = self.log_lines.lock().expect("log lock").clone();
        Ok(Box::pin(stream::iter(lines.into_iter().map(Ok))))
    }

    fn stat_stream(&self, _id: String) -> BoxStream<'static, Result<ContainerStat, RuntimeError>> {
        self.stat_subscriptions.fetch_add(1, Ordering::Relaxed);
        Box::pin(stream::empty())
    }

    fn event_stream(&self) -> BoxStream<'static, RuntimeEvent> {
        Box::pin(stream::empty())
    }
}

/// A valid configuration for the given authentication mode.
pub fn config_for(provider: AuthProvider) -> Config {
    Config {
        host: "127.0.0.1".into(),
        port: 8080,
        docker_host: None,
        docker_timeout: 30,
        log_level: "info".into(),
        static_dir: None,
        auth_provider: provider,
        allow_unauthenticated: false,
        auth_password: matches!(provider, AuthProvider::Simple)
            .then(|| "hunter2-hunter2".to_string()),
        auth_password_file: None,
        session_secret: Some("0123456789abcdef0123456789abcdef".into()),
        auth_ttl_hours: 1,
        auth_proxy_header: "Remote-User".into(),
        auth_proxy_logout_url: None,
        auth_proxy_secret: matches!(provider, AuthProvider::Proxy)
            .then(|| "proxy-secret-value".to_string()),
        auth_proxy_secret_file: None,
        session_secret_file: None,
        allowed_hosts: Vec::new(),
        healthcheck: false,
    }
}

/// An [`AppState`] backed by the given runtime and authentication mode.
pub fn state(runtime: FakeRuntime, provider: AuthProvider) -> AppState {
    state_with_config(config_for(provider), runtime)
}

/// An [`AppState`] built from an explicit configuration.
pub fn state_with_config(config: Config, runtime: FakeRuntime) -> AppState {
    let config = Arc::new(config);
    let auth = Arc::new(AuthService::new(&config).expect("test auth service"));
    AppState {
        config,
        runtime: Arc::new(runtime),
        auth,
        catalog: Arc::new(ContainerCatalog::new(Vec::new())),
        stats: Arc::new(StatsHub::new()),
    }
}
