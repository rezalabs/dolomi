//! Self-probe behind the container `HEALTHCHECK`.
//!
//! The runtime image holds only the binary, so there is no shell or HTTP client
//! to probe the server from outside. `dolomi --healthcheck` requests the
//! server's own `/api/health` endpoint and reports the result through its exit
//! status.

use std::time::Duration;

use anyhow::Context;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::config::{Config, is_wildcard_host};

/// How long the whole probe may take before the server counts as unhealthy.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound on the bytes read back. The status line is all that is needed.
const MAX_RESPONSE_BYTES: u64 = 4096;

/// The `Host` header value sent with the probe. Loopback names are always on the
/// server's host allowlist, so the probe works whatever `--allowed-hosts` holds.
const PROBE_HOST_HEADER: &str = "localhost";

/// Probe the server configured by `config` and fail unless `/api/health`
/// answers `200 OK`.
pub async fn run(config: &Config) -> anyhow::Result<()> {
    let host = probe_host(&config.host);
    tokio::time::timeout(PROBE_TIMEOUT, probe(&host, config.port))
        .await
        .context("the health check timed out")?
}

/// The address to connect to for a configured bind address. A wildcard bind
/// accepts connections on loopback, so the probe uses loopback instead.
fn probe_host(bind: &str) -> String {
    let bind = bind.trim();
    if is_wildcard_host(&bind.to_ascii_lowercase()) {
        let loopback = if bind == "0.0.0.0" {
            "127.0.0.1"
        } else {
            "::1"
        };
        return loopback.to_string();
    }
    bind.trim_start_matches('[')
        .trim_end_matches(']')
        .to_string()
}

async fn probe(host: &str, port: u16) -> anyhow::Result<()> {
    let mut stream = TcpStream::connect((host, port))
        .await
        .with_context(|| format!("could not connect to {host}:{port}"))?;
    let request = format!(
        "GET /api/health HTTP/1.1\r\nHost: {PROBE_HOST_HEADER}\r\nUser-Agent: dolomi-healthcheck\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .context("could not send the health request")?;

    let mut response = Vec::new();
    stream
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut response)
        .await
        .context("could not read the health response")?;

    match status_code(&response) {
        Some(200) => Ok(()),
        Some(code) => anyhow::bail!("the health endpoint answered with status {code}"),
        None => anyhow::bail!("the health endpoint sent no valid HTTP response"),
    }
}

/// The status code on the first line of an HTTP/1.x response.
fn status_code(response: &[u8]) -> Option<u16> {
    let line_end = response
        .iter()
        .position(|byte| *byte == b'\r' || *byte == b'\n')
        .unwrap_or(response.len());
    let line = std::str::from_utf8(&response[..line_end]).ok()?;
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/1.") {
        return None;
    }
    parts.next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;

    /// Serve one connection with a canned response, then stop.
    async fn serve_once(response: &'static str) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind a loopback port");
        let port = listener.local_addr().expect("local address").port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 1024];
            let read = stream.read(&mut request).await.expect("read the request");
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            assert!(
                request.starts_with("GET /api/health HTTP/1.1\r\n"),
                "{request}"
            );
            assert!(request.contains("\r\nHost: localhost\r\n"), "{request}");
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write the response");
        });
        port
    }

    #[test]
    fn a_status_line_yields_its_code() {
        assert_eq!(status_code(b"HTTP/1.1 200 OK\r\nx: y\r\n\r\n"), Some(200));
        assert_eq!(status_code(b"HTTP/1.0 502 Bad Gateway\r\n"), Some(502));
        assert_eq!(status_code(b"HTTP/1.1 204"), Some(204));
    }

    #[test]
    fn anything_else_yields_no_code() {
        assert_eq!(status_code(b""), None);
        assert_eq!(status_code(b"\r\n"), None);
        assert_eq!(status_code(b"SSH-2.0-OpenSSH"), None);
        assert_eq!(status_code(b"HTTP/1.1"), None);
        assert_eq!(status_code(b"HTTP/1.1 ok"), None);
        assert_eq!(status_code(&[0xff, 0xfe, b'\r', b'\n']), None);
    }

    #[test]
    fn a_wildcard_bind_is_probed_on_loopback() {
        assert_eq!(probe_host("0.0.0.0"), "127.0.0.1");
        assert_eq!(probe_host(" 0.0.0.0 "), "127.0.0.1");
        assert_eq!(probe_host("::"), "::1");
        assert_eq!(probe_host("[::]"), "::1");
    }

    #[test]
    fn a_specific_bind_is_probed_as_configured() {
        assert_eq!(probe_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(probe_host("10.1.2.3"), "10.1.2.3");
        assert_eq!(probe_host("localhost"), "localhost");
        assert_eq!(probe_host("[::1]"), "::1");
        assert_eq!(probe_host("::1"), "::1");
    }

    #[tokio::test]
    async fn a_healthy_server_passes() {
        let port = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await;
        probe("127.0.0.1", port).await.expect("healthy");
    }

    #[tokio::test]
    async fn an_unhealthy_server_fails_with_its_status() {
        let port = serve_once("HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n").await;
        let error = probe("127.0.0.1", port).await.expect_err("unhealthy");
        assert_eq!(
            error.to_string(),
            "the health endpoint answered with status 502"
        );
    }

    #[tokio::test]
    async fn a_misdirected_request_fails() {
        let port =
            serve_once("HTTP/1.1 421 Misdirected Request\r\ncontent-length: 0\r\n\r\n").await;
        assert!(probe("127.0.0.1", port).await.is_err());
    }

    #[tokio::test]
    async fn a_server_that_sends_no_http_fails() {
        let port = serve_once("not http\r\n").await;
        let error = probe("127.0.0.1", port).await.expect_err("not http");
        assert_eq!(
            error.to_string(),
            "the health endpoint sent no valid HTTP response"
        );
    }

    #[tokio::test]
    async fn a_closed_port_fails_to_connect() {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind a loopback port");
        let port = listener.local_addr().expect("local address").port();
        drop(listener);
        let error = probe("127.0.0.1", port).await.expect_err("closed port");
        assert!(
            error.to_string().starts_with("could not connect to"),
            "{error}"
        );
    }
}
