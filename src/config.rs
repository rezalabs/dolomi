use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Context;
use axum::http::HeaderName;
use clap::{Parser, ValueEnum};

/// Minimum length, in bytes, of a configured session-signing secret. HMAC keys
/// shorter than the hash output do not provide the full 256-bit security
/// margin, so a short operator-supplied secret is rejected at startup.
pub const MIN_SESSION_SECRET_BYTES: usize = 32;

/// Minimum length, in bytes, of the shared secret the forward proxy sends in
/// `proxy` mode. Until this secret matches, an identity header alone does not
/// authenticate a request.
pub const MIN_PROXY_SECRET_BYTES: usize = 16;

/// Minimum length, in characters, of the shared authentication password. A very
/// short shared password is the entire boundary in `simple` mode, so it is
/// rejected at startup rather than silently accepted.
const MIN_PASSWORD_CHARS: usize = 12;

/// Minimum number of distinct characters required in the session secret. A long
/// secret drawn from a tiny alphabet has far less entropy than its length
/// suggests.
const MIN_SESSION_SECRET_DISTINCT_CHARS: usize = 8;

/// How the server decides who may read logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AuthProvider {
    /// No authentication. Intended for a trusted network or a local machine.
    None,
    /// A single shared password, entered on a login screen.
    Simple,
    /// Trust an identity header injected by a forward proxy such as Authelia,
    /// Authentik, or oauth2-proxy.
    Proxy,
}

/// Command line and environment configuration.
#[derive(Clone, Parser)]
#[command(
    name = "dolomi",
    version,
    about = "Lightweight web-based log viewer for containers"
)]
pub struct Config {
    /// Address the HTTP server binds to.
    #[arg(long, env = "DOLOMI_HOST", default_value = "0.0.0.0")]
    pub host: String,

    /// Port the HTTP server listens on.
    #[arg(long, env = "DOLOMI_PORT", default_value_t = 8080)]
    pub port: u16,

    /// Docker endpoint. Accepts unix://, npipe://, tcp://, or http://.
    /// A remote daemon needs an SSH tunnel or a TLS-terminating proxy, because
    /// this build has no TLS or SSH transport. Defaults to the local socket.
    #[arg(long, env = "DOLOMI_DOCKER_HOST")]
    pub docker_host: Option<String>,

    /// Seconds to wait for a Docker API response before failing.
    #[arg(long, env = "DOLOMI_DOCKER_TIMEOUT", default_value_t = 30)]
    pub docker_timeout: u64,

    /// Log verbosity: trace, debug, info, warn, or error.
    #[arg(long, env = "DOLOMI_LOG_LEVEL", default_value = "info")]
    pub log_level: String,

    /// Serve the user interface from a directory instead of the embedded build.
    /// Intended for frontend development.
    #[arg(long, env = "DOLOMI_STATIC_DIR")]
    pub static_dir: Option<PathBuf>,

    /// Authentication mode.
    #[arg(long, env = "DOLOMI_AUTH_PROVIDER", value_enum, default_value = "none")]
    pub auth_provider: AuthProvider,

    /// Explicitly allow serving without authentication on a non-loopback
    /// address. Without this, `none` authentication is rejected unless the bind
    /// address is loopback.
    #[arg(long, env = "DOLOMI_ALLOW_UNAUTHENTICATED")]
    pub allow_unauthenticated: bool,

    /// Password used when the authentication mode is `simple`.
    #[arg(long, env = "DOLOMI_AUTH_PASSWORD")]
    pub auth_password: Option<String>,

    /// Read the simple-authentication password from a file instead of the command line.
    #[arg(long, env = "DOLOMI_AUTH_PASSWORD_FILE")]
    pub auth_password_file: Option<PathBuf>,

    /// Secret used to sign session cookies. A random secret is generated at
    /// startup when this is omitted, which invalidates sessions on restart.
    #[arg(long, env = "DOLOMI_SESSION_SECRET", hide_env_values = true)]
    pub session_secret: Option<String>,

    /// Hours a login stays valid.
    #[arg(long, env = "DOLOMI_AUTH_TTL_HOURS", default_value_t = 24)]
    pub auth_ttl_hours: u64,

    /// Request header carrying the authenticated user for proxy authentication.
    #[arg(long, env = "DOLOMI_AUTH_PROXY_HEADER", default_value = "Remote-User")]
    pub auth_proxy_header: String,

    /// URL the interface links to for logging out under proxy authentication.
    #[arg(long, env = "DOLOMI_AUTH_PROXY_LOGOUT_URL")]
    pub auth_proxy_logout_url: Option<String>,

    /// Secret the forward proxy must send in the `x-dolomi-proxy-secret` header
    /// when proxy authentication is active. Required in that mode.
    #[arg(long, env = "DOLOMI_AUTH_PROXY_SECRET", hide_env_values = true)]
    pub auth_proxy_secret: Option<String>,

    /// Read the proxy shared secret from a file instead of the command line, so
    /// it stays out of the process list and out of container inspection output.
    #[arg(long, env = "DOLOMI_AUTH_PROXY_SECRET_FILE")]
    pub auth_proxy_secret_file: Option<PathBuf>,

    /// Read the session-signing secret from a file instead of the command line,
    /// so it stays out of the process list and out of container inspection
    /// output.
    #[arg(long, env = "DOLOMI_SESSION_SECRET_FILE")]
    pub session_secret_file: Option<PathBuf>,

    /// Host names the server answers for, comma separated. When empty, the bind
    /// host and the loopback names are accepted, which stops a DNS-rebinding
    /// page from reaching the application under its own host name.
    #[arg(long, env = "DOLOMI_ALLOWED_HOSTS", value_delimiter = ',')]
    pub allowed_hosts: Vec<String>,

    /// Probe the health endpoint of a running server on this host and port, then
    /// exit with status 0 when it answers and 1 when it does not. Used by the
    /// container health check.
    #[arg(long)]
    pub healthcheck: bool,
}

/// Render the configuration with every secret replaced by a marker.
///
/// `Debug` is what a diagnostic or an accidental trace prints, so a derived
/// implementation would put the shared password, the session-signing secret,
/// and the proxy secret into the log. New fields belong in this list, which is
/// why the implementation is explicit rather than derived.
impl std::fmt::Debug for Config {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Config")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("docker_host", &self.docker_host)
            .field("docker_timeout", &self.docker_timeout)
            .field("log_level", &self.log_level)
            .field("static_dir", &self.static_dir)
            .field("auth_provider", &self.auth_provider)
            .field("allow_unauthenticated", &self.allow_unauthenticated)
            .field(
                "auth_password",
                &Redacted::new(self.auth_password.as_deref()),
            )
            .field("auth_password_file", &self.auth_password_file)
            .field(
                "session_secret",
                &Redacted::new(self.session_secret.as_deref()),
            )
            .field("session_secret_file", &self.session_secret_file)
            .field("auth_ttl_hours", &self.auth_ttl_hours)
            .field("auth_proxy_header", &self.auth_proxy_header)
            .field("auth_proxy_logout_url", &self.auth_proxy_logout_url)
            .field(
                "auth_proxy_secret",
                &Redacted::new(self.auth_proxy_secret.as_deref()),
            )
            .field("auth_proxy_secret_file", &self.auth_proxy_secret_file)
            .field("allowed_hosts", &self.allowed_hosts)
            .field("healthcheck", &self.healthcheck)
            .finish()
    }
}

/// A configured secret, rendered as its presence and never as its value.
struct Redacted(bool);

impl Redacted {
    fn new(secret: Option<&str>) -> Self {
        Self(secret.is_some_and(|secret| !secret.trim().is_empty()))
    }
}

impl std::fmt::Debug for Redacted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(if self.0 {
            "Some(\"<redacted>\")"
        } else {
            "None"
        })
    }
}

impl Config {
    /// Validate the configuration and fail with a clear message when it is
    /// internally inconsistent.
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.port == 0 {
            anyhow::bail!("--port must be greater than zero");
        }
        if self.docker_timeout == 0 {
            anyhow::bail!("--docker-timeout must be greater than zero");
        }
        if self.auth_provider == AuthProvider::Simple {
            self.resolve_password()?;
        }
        if self.auth_provider == AuthProvider::Proxy {
            self.validate_proxy_header()?;
            self.validate_proxy_secret()?;
        }
        if self.auth_provider == AuthProvider::None
            && !self.allow_unauthenticated
            && !is_loopback_host(&self.host)
        {
            anyhow::bail!(
                "refusing to serve without authentication on {}: set --auth-provider, bind --host 127.0.0.1, or pass --allow-unauthenticated to accept the risk",
                self.host.trim()
            );
        }
        self.validate_session_secret()?;
        self.validate_proxy_logout_url()?;
        tracing_subscriber_level(&self.log_level)?;
        Ok(())
    }

    /// Reject a configured session secret that is too short to provide the
    /// intended HMAC-SHA256 security margin. An absent or blank secret is
    /// replaced with a random 32-byte secret at startup and is accepted here.
    pub fn validate_session_secret(&self) -> anyhow::Result<()> {
        if let Some(secret) = self.resolve_session_secret()? {
            if secret.len() < MIN_SESSION_SECRET_BYTES {
                anyhow::bail!(
                    "--session-secret must be at least {MIN_SESSION_SECRET_BYTES} bytes; generate one with `openssl rand -hex 32`"
                );
            }
            if secret.chars().collect::<HashSet<_>>().len() < MIN_SESSION_SECRET_DISTINCT_CHARS {
                anyhow::bail!(
                    "--session-secret must contain at least {MIN_SESSION_SECRET_DISTINCT_CHARS} distinct characters"
                );
            }
        }
        Ok(())
    }

    /// Reject a proxy header name that cannot be a valid HTTP header, and an
    /// empty one when proxy authentication is selected.
    pub fn validate_proxy_header(&self) -> anyhow::Result<()> {
        let header = self.auth_proxy_header.trim();
        if header.is_empty() {
            anyhow::bail!("--auth-proxy-header must not be empty when --auth-provider is proxy");
        }
        if HeaderName::from_bytes(header.as_bytes()).is_err() {
            anyhow::bail!("--auth-proxy-header must be a valid HTTP header name");
        }
        Ok(())
    }

    /// Require a proxy secret of usable length when proxy authentication is
    /// active. An identity header on its own is not proof that the request came
    /// through the trusted proxy.
    pub fn validate_proxy_secret(&self) -> anyhow::Result<()> {
        let Some(secret) = self.resolve_proxy_secret()? else {
            anyhow::bail!("--auth-proxy-secret is required when --auth-provider is proxy");
        };
        if secret.len() < MIN_PROXY_SECRET_BYTES {
            anyhow::bail!("--auth-proxy-secret must be at least {MIN_PROXY_SECRET_BYTES} bytes");
        }
        Ok(())
    }

    /// Resolve the session-signing secret from the flag or the file. A blank
    /// flag value is treated as absent, so the startup-generated secret is used.
    pub fn resolve_session_secret(&self) -> anyhow::Result<Option<String>> {
        if let Some(secret) = self
            .session_secret
            .as_deref()
            .map(str::trim)
            .filter(|secret| !secret.is_empty())
        {
            return Ok(Some(secret.to_string()));
        }
        self.session_secret_file
            .as_deref()
            .map(|path| read_secret_file(path, "--session-secret-file"))
            .transpose()
    }

    /// Resolve the proxy shared secret from the flag or the file. A blank flag
    /// value is treated as absent, which leaves proxy authentication unusable
    /// and is rejected by [`Config::validate_proxy_secret`].
    pub fn resolve_proxy_secret(&self) -> anyhow::Result<Option<String>> {
        if let Some(secret) = self
            .auth_proxy_secret
            .as_deref()
            .map(str::trim)
            .filter(|secret| !secret.is_empty())
        {
            return Ok(Some(secret.to_string()));
        }
        self.auth_proxy_secret_file
            .as_deref()
            .map(|path| read_secret_file(path, "--auth-proxy-secret-file"))
            .transpose()
    }

    /// Restrict the proxy logout link to an absolute HTTP(S) URL or a
    /// root-relative path. This prevents a misconfiguration from turning the
    /// link into a script URL or a protocol-relative open redirect.
    pub fn validate_proxy_logout_url(&self) -> anyhow::Result<()> {
        let Some(url) = self.auth_proxy_logout_url.as_deref() else {
            return Ok(());
        };
        let url = url.trim();
        if url.is_empty() {
            anyhow::bail!("--auth-proxy-logout-url must not be empty when it is set");
        }
        if url.chars().any(char::is_control) {
            anyhow::bail!("--auth-proxy-logout-url must not contain control characters");
        }
        // Reject backslashes: browsers normalize them to forward slashes, which
        // can turn a path such as `/\evil.example` into a protocol-relative
        // open redirect.
        if url.contains('\\') {
            anyhow::bail!("--auth-proxy-logout-url must not contain backslashes");
        }
        let lower = url.to_ascii_lowercase();
        let allowed = lower.starts_with("https://")
            || lower.starts_with("http://")
            || (url.starts_with('/') && !url.starts_with("//"));
        if !allowed {
            anyhow::bail!("--auth-proxy-logout-url must be an http(s) URL or a root-relative path");
        }
        Ok(())
    }

    /// Resolve the simple-authentication password from the flag or the file.
    pub fn resolve_password(&self) -> anyhow::Result<String> {
        if let Some(password) = self
            .auth_password
            .as_deref()
            .filter(|password| !password.is_empty())
        {
            validate_password(password)?;
            return Ok(password.to_string());
        }
        if let Some(path) = &self.auth_password_file {
            let contents = std::fs::read_to_string(path)
                .with_context(|| format!("could not read password file {}", path.display()))?;
            let trimmed = contents.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                anyhow::bail!("password file {} is empty", path.display());
            }
            validate_password(trimmed)?;
            return Ok(trimmed.to_string());
        }
        anyhow::bail!(
            "--auth-password or --auth-password-file is required when --auth-provider is simple"
        )
    }
}

/// Whether a lowercased bind address listens on every interface.
pub fn is_wildcard_host(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "[::]")
}

/// Whether a bind address is confined to the loopback interface.
fn is_loopback_host(host: &str) -> bool {
    let host = host.trim();
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .map(|address| address.is_loopback())
        .unwrap_or(false)
}

/// Read a secret from a file, trimming the surrounding whitespace a text editor
/// or `echo` leaves behind. A flag value would instead be exposed in the process
/// list, the shell history, and container inspection output.
fn read_secret_file(path: &Path, flag: &str) -> anyhow::Result<String> {
    let contents = std::fs::read_to_string(path)
        .with_context(|| format!("could not read the {flag} file {}", path.display()))?;
    let secret = contents.trim();
    if secret.is_empty() {
        anyhow::bail!("the {flag} file {} is empty", path.display());
    }
    Ok(secret.to_string())
}

/// Reject a shared authentication password that is shorter than the minimum.
fn validate_password(password: &str) -> anyhow::Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        anyhow::bail!(
            "the authentication password must be at least {MIN_PASSWORD_CHARS} characters"
        );
    }
    Ok(())
}

/// Confirm the requested log level can be parsed before tracing is initialised.
pub fn tracing_subscriber_level(level: &str) -> anyhow::Result<()> {
    match level.to_ascii_lowercase().as_str() {
        "trace" | "debug" | "info" | "warn" | "error" => Ok(()),
        other => anyhow::bail!(
            "invalid --log-level {other:?}: expected trace, debug, info, warn, or error"
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A file in the system temp directory that is removed when dropped.
    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn with_contents(contents: &str) -> Self {
            let file = Self::unique_path("content");
            std::fs::write(&file.path, contents).expect("write temp file");
            file
        }

        fn missing() -> Self {
            let file = Self::unique_path("missing");
            let _ = std::fs::remove_file(&file.path);
            file
        }

        fn unique_path(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "dolomi-config-{label}-{}-{sequence}.txt",
                std::process::id()
            ));
            Self { path }
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn base_config() -> Config {
        Config {
            host: "127.0.0.1".into(),
            port: 8080,
            docker_host: None,
            docker_timeout: 30,
            log_level: "info".into(),
            static_dir: None,
            auth_provider: AuthProvider::None,
            allow_unauthenticated: false,
            auth_password: None,
            auth_password_file: None,
            session_secret: None,
            auth_ttl_hours: 1,
            auth_proxy_header: "Remote-User".into(),
            auth_proxy_logout_url: None,
            auth_proxy_secret: None,
            auth_proxy_secret_file: None,
            session_secret_file: None,
            allowed_hosts: Vec::new(),
            healthcheck: false,
        }
    }

    #[test]
    fn the_healthcheck_flag_is_off_unless_requested() {
        let default = Config::try_parse_from(["dolomi"]).expect("defaults parse");
        assert!(!default.healthcheck);
        let probe = Config::try_parse_from(["dolomi", "--healthcheck", "--port", "9000"])
            .expect("flag parses");
        assert!(probe.healthcheck);
        assert_eq!(probe.port, 9000);
    }

    #[test]
    fn wildcard_hosts_are_recognised() {
        for host in ["0.0.0.0", "::", "[::]"] {
            assert!(is_wildcard_host(host), "host {host:?}");
        }
        for host in ["127.0.0.1", "::1", "localhost", "10.0.0.5", ""] {
            assert!(!is_wildcard_host(host), "host {host:?}");
        }
    }

    #[test]
    fn a_default_configuration_is_valid() {
        assert!(base_config().validate().is_ok());
    }

    #[test]
    fn an_unauthenticated_wildcard_bind_is_rejected_with_a_clear_message() {
        let mut config = base_config();
        config.host = "0.0.0.0".into();
        let error = config
            .validate()
            .expect_err("wildcard bind must be rejected");
        assert!(
            error
                .to_string()
                .starts_with("refusing to serve without authentication"),
            "{error}"
        );
    }

    #[test]
    fn the_unauthenticated_opt_in_allows_a_wildcard_bind() {
        let mut config = base_config();
        config.host = "0.0.0.0".into();
        config.allow_unauthenticated = true;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn authentication_allows_a_wildcard_bind_without_the_opt_in() {
        let mut config = base_config();
        config.host = "0.0.0.0".into();
        config.auth_provider = AuthProvider::Simple;
        config.auth_password = Some("secret-value-1".into());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn loopback_binds_need_no_opt_in() {
        for host in ["127.0.0.1", "localhost", "::1", "[::1]"] {
            let mut config = base_config();
            config.host = host.into();
            assert!(config.validate().is_ok(), "host {host:?}");
        }
    }

    #[test]
    fn loopback_host_detection_is_conservative() {
        for host in [
            "127.0.0.1",
            "127.0.0.2",
            "localhost",
            "LOCALHOST",
            "::1",
            "[::1]",
        ] {
            assert!(is_loopback_host(host), "host {host:?}");
        }
        for host in ["0.0.0.0", "::", "example.com", "10.0.0.5", ""] {
            assert!(!is_loopback_host(host), "host {host:?}");
        }
    }

    #[test]
    fn a_zero_port_is_rejected_with_a_clear_message() {
        let mut config = base_config();
        config.port = 0;
        let error = config.validate().expect_err("zero port must be rejected");
        assert_eq!(error.to_string(), "--port must be greater than zero");
    }

    #[test]
    fn a_zero_docker_timeout_is_rejected_with_a_clear_message() {
        let mut config = base_config();
        config.docker_timeout = 0;
        let error = config
            .validate()
            .expect_err("zero docker timeout must be rejected");
        assert_eq!(
            error.to_string(),
            "--docker-timeout must be greater than zero"
        );
    }

    #[test]
    fn simple_auth_without_a_password_is_rejected_with_a_clear_message() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Simple;
        let error = config
            .validate()
            .expect_err("missing password must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-password or --auth-password-file is required when --auth-provider is simple"
        );
    }

    #[test]
    fn simple_auth_accepts_an_explicit_password() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Simple;
        config.auth_password = Some("secret-value-1".into());
        assert_eq!(
            config.resolve_password().expect("password"),
            "secret-value-1"
        );
        assert!(config.validate().is_ok());
    }

    #[test]
    fn a_short_password_is_rejected_with_a_clear_message() {
        let mut config = base_config();
        config.auth_password = Some("short".into());
        let error = config
            .resolve_password()
            .expect_err("short password must be rejected");
        assert_eq!(
            error.to_string(),
            format!("the authentication password must be at least {MIN_PASSWORD_CHARS} characters")
        );
    }

    #[test]
    fn a_short_password_from_a_file_is_rejected() {
        let file = TempFile::with_contents("short\n");
        let mut config = base_config();
        config.auth_password_file = Some(file.path.clone());
        assert!(config.resolve_password().is_err());
    }

    #[test]
    fn simple_auth_reads_the_password_from_a_file() {
        let file = TempFile::with_contents("file-secret-value\n");
        let mut config = base_config();
        config.auth_provider = AuthProvider::Simple;
        config.auth_password_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_password().expect("password"),
            "file-secret-value"
        );
        assert!(config.validate().is_ok());
    }

    #[test]
    fn a_password_file_strips_trailing_carriage_returns_and_newlines() {
        let file = TempFile::with_contents("windows-secret-value\r\n\r\n");
        let mut config = base_config();
        config.auth_password_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_password().expect("password"),
            "windows-secret-value"
        );
    }

    #[test]
    fn an_empty_explicit_password_falls_back_to_the_file() {
        let file = TempFile::with_contents("from-file-value");
        let mut config = base_config();
        config.auth_password = Some(String::new());
        config.auth_password_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_password().expect("password"),
            "from-file-value"
        );
    }

    #[test]
    fn an_explicit_password_takes_precedence_over_the_file() {
        let file = TempFile::with_contents("from-file-value");
        let mut config = base_config();
        config.auth_password = Some("from-flag-value".into());
        config.auth_password_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_password().expect("password"),
            "from-flag-value"
        );
    }

    #[test]
    fn an_empty_password_file_is_rejected_with_a_clear_message() {
        let file = TempFile::with_contents("\r\n");
        let mut config = base_config();
        config.auth_password_file = Some(file.path.clone());
        let error = config
            .resolve_password()
            .expect_err("empty password file must be rejected");
        assert_eq!(
            error.to_string(),
            format!("password file {} is empty", file.path.display())
        );
    }

    #[test]
    fn a_missing_password_file_is_reported_with_its_path() {
        let file = TempFile::missing();
        let mut config = base_config();
        config.auth_password_file = Some(file.path.clone());
        let error = config
            .resolve_password()
            .expect_err("missing password file must be rejected");
        let message = error.to_string();
        assert!(
            message.contains("could not read password file"),
            "{message}"
        );
        assert!(
            message.contains(&file.path.display().to_string()),
            "{message}"
        );
    }

    #[test]
    fn proxy_auth_rejects_a_blank_header_name_with_a_clear_message() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_header = "  ".into();
        let error = config
            .validate()
            .expect_err("blank header must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-header must not be empty when --auth-provider is proxy"
        );
    }

    #[test]
    fn proxy_auth_accepts_a_non_empty_header_name() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_header = "X-Forwarded-User".into();
        config.auth_proxy_secret = Some("proxy-secret-value".into());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn proxy_auth_rejects_a_missing_secret_with_a_clear_message() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        let error = config
            .validate_proxy_secret()
            .expect_err("missing secret must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-secret is required when --auth-provider is proxy"
        );
    }

    #[test]
    fn proxy_auth_rejects_a_short_secret() {
        let mut config = base_config();
        config.auth_proxy_secret = Some("short".into());
        let error = config
            .validate_proxy_secret()
            .expect_err("short secret must be rejected");
        assert_eq!(
            error.to_string(),
            format!("--auth-proxy-secret must be at least {MIN_PROXY_SECRET_BYTES} bytes")
        );
    }

    #[test]
    fn proxy_auth_with_a_valid_secret_is_accepted() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_secret = Some("proxy-secret-value".into());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn proxy_auth_rejects_an_invalid_header_name() {
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_header = "Bad Header".into();
        let error = config
            .validate()
            .expect_err("invalid header must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-header must be a valid HTTP header name"
        );
    }

    #[test]
    fn a_short_session_secret_is_rejected_with_guidance() {
        let mut config = base_config();
        config.session_secret = Some("too-short".into());
        let error = config
            .validate_session_secret()
            .expect_err("short secret must be rejected");
        assert_eq!(
            error.to_string(),
            "--session-secret must be at least 32 bytes; generate one with `openssl rand -hex 32`"
        );
    }

    #[test]
    fn a_32_byte_session_secret_is_accepted() {
        let mut config = base_config();
        config.session_secret = Some("0123456789abcdef0123456789abcdef".into());
        assert!(config.validate_session_secret().is_ok());
    }

    #[test]
    fn a_low_distinct_session_secret_is_rejected() {
        let mut config = base_config();
        config.session_secret = Some("a".repeat(32));
        let error = config
            .validate_session_secret()
            .expect_err("low-entropy secret must be rejected");
        assert_eq!(
            error.to_string(),
            format!(
                "--session-secret must contain at least {MIN_SESSION_SECRET_DISTINCT_CHARS} distinct characters"
            )
        );
    }

    #[test]
    fn a_blank_session_secret_falls_back_to_a_generated_secret() {
        let mut config = base_config();
        config.session_secret = Some("   ".into());
        assert!(config.validate_session_secret().is_ok());
    }

    #[test]
    fn a_session_secret_is_read_from_a_file() {
        let file = TempFile::with_contents("0123456789abcdef0123456789abcdef\r\n");
        let mut config = base_config();
        config.session_secret_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_session_secret().expect("secret").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert!(config.validate_session_secret().is_ok());
    }

    #[test]
    fn an_explicit_session_secret_wins_over_the_file() {
        let file = TempFile::with_contents("fedcba9876543210fedcba9876543210");
        let mut config = base_config();
        config.session_secret = Some("0123456789abcdef0123456789abcdef".into());
        config.session_secret_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_session_secret().expect("secret").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn a_missing_session_secret_file_names_the_flag_and_the_path() {
        let file = TempFile::missing();
        let mut config = base_config();
        config.session_secret_file = Some(file.path.clone());
        let error = config
            .validate_session_secret()
            .expect_err("missing file must be rejected");
        let message = error.to_string();
        assert!(message.contains("--session-secret-file"), "{message}");
        assert!(
            message.contains(&file.path.display().to_string()),
            "{message}"
        );
    }

    #[test]
    fn an_empty_session_secret_file_is_rejected() {
        let file = TempFile::with_contents("\r\n");
        let mut config = base_config();
        config.session_secret_file = Some(file.path.clone());
        let error = config
            .validate_session_secret()
            .expect_err("empty file must be rejected");
        assert!(error.to_string().contains("is empty"), "{error}");
    }

    #[test]
    fn a_short_session_secret_in_a_file_is_rejected() {
        let file = TempFile::with_contents("too-short-secret");
        let mut config = base_config();
        config.session_secret_file = Some(file.path.clone());
        let error = config
            .validate_session_secret()
            .expect_err("short secret must be rejected");
        assert!(error.to_string().contains("at least 32 bytes"), "{error}");
    }

    #[test]
    fn a_proxy_secret_is_read_from_a_file() {
        let file = TempFile::with_contents("proxy-secret-from-file\n");
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_secret_file = Some(file.path.clone());
        assert_eq!(
            config.resolve_proxy_secret().expect("secret").as_deref(),
            Some("proxy-secret-from-file")
        );
        assert!(config.validate_proxy_secret().is_ok());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn a_missing_proxy_secret_file_is_reported() {
        let file = TempFile::missing();
        let mut config = base_config();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_secret_file = Some(file.path.clone());
        let error = config
            .validate_proxy_secret()
            .expect_err("missing file must be rejected");
        assert!(
            error.to_string().contains("--auth-proxy-secret-file"),
            "{error}"
        );
    }

    #[test]
    fn debug_output_redacts_every_credential() {
        let mut config = base_config();
        config.auth_password = Some("shared-password-value".into());
        config.session_secret = Some("0123456789abcdef0123456789abcdef".into());
        config.auth_proxy_secret = Some("proxy-secret-value".into());
        let rendered = format!("{config:?}");
        for secret in [
            "shared-password-value",
            "0123456789abcdef0123456789abcdef",
            "proxy-secret-value",
        ] {
            assert!(!rendered.contains(secret), "{rendered}");
        }
        assert!(rendered.contains("<redacted>"), "{rendered}");
        assert!(rendered.contains("127.0.0.1"), "{rendered}");
        assert!(rendered.contains("auth_provider: None"), "{rendered}");
    }

    #[test]
    fn an_http_or_root_relative_logout_url_is_accepted() {
        for url in [
            "https://auth.example/logout",
            "http://auth.example/logout",
            "/logout",
        ] {
            let mut config = base_config();
            config.auth_proxy_logout_url = Some(url.into());
            assert!(config.validate_proxy_logout_url().is_ok(), "url {url:?}");
        }
    }

    #[test]
    fn a_script_logout_url_is_rejected() {
        let mut config = base_config();
        config.auth_proxy_logout_url = Some("javascript:alert(1)".into());
        let error = config
            .validate_proxy_logout_url()
            .expect_err("script url must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-logout-url must be an http(s) URL or a root-relative path"
        );
    }

    #[test]
    fn a_protocol_relative_logout_url_is_rejected() {
        for url in [
            "//evil.example/logout",
            "/\\evil.example/logout",
            "\\/evil.example",
        ] {
            let mut config = base_config();
            config.auth_proxy_logout_url = Some(url.into());
            assert!(config.validate_proxy_logout_url().is_err(), "url {url:?}");
        }
    }

    #[test]
    fn a_blank_logout_url_is_rejected_when_set() {
        let mut config = base_config();
        config.auth_proxy_logout_url = Some("  ".into());
        let error = config
            .validate_proxy_logout_url()
            .expect_err("blank url must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-logout-url must not be empty when it is set"
        );
    }

    #[test]
    fn a_logout_url_with_control_characters_is_rejected() {
        let mut config = base_config();
        config.auth_proxy_logout_url = Some("https://auth.example/logout\r\nX-Evil: 1".into());
        let error = config
            .validate_proxy_logout_url()
            .expect_err("control characters must be rejected");
        assert_eq!(
            error.to_string(),
            "--auth-proxy-logout-url must not contain control characters"
        );
    }

    #[test]
    fn every_known_log_level_is_accepted_case_insensitively() {
        for level in [
            "trace", "debug", "info", "warn", "error", "INFO", "Warn", "ERROR",
        ] {
            assert!(tracing_subscriber_level(level).is_ok(), "level {level:?}");
        }
    }

    #[test]
    fn an_unknown_log_level_is_rejected_with_a_clear_message() {
        let error = tracing_subscriber_level("loud").expect_err("unknown level must be rejected");
        assert_eq!(
            error.to_string(),
            "invalid --log-level \"loud\": expected trace, debug, info, warn, or error"
        );
    }
}
