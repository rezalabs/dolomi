mod auth;
mod containers;
mod logs;
mod stats;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware;
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use serde::Serialize;
use tower_http::trace::TraceLayer;

use crate::assets;
use crate::config::{Config, is_wildcard_host};
use crate::error::AppError;
use crate::state::AppState;

/// Content security policy for the single-page interface. Scripts are loaded
/// only from the same origin and no inline script is allowed. Inline `style`
/// attributes are allowed because the log grid and the resource meters set
/// row heights and bar widths from data; no stylesheet source is inline.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; object-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'none'; frame-src 'none'";

/// Browser features the interface never uses are denied outright.
const PERMISSIONS_POLICY: &str = "accelerometer=(), camera=(), clipboard-read=(), clipboard-write=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()";

/// Long-lived HSTS policy. Served on every response; a browser only honors it
/// when the response actually arrived over HTTPS.
const STRICT_TRANSPORT_SECURITY: &str = "max-age=31536000; includeSubDomains; preload";

/// Largest body accepted by a state-changing endpoint.
const MAX_AUTH_BODY_BYTES: usize = 8 * 1024;

/// Names of response headers that leak server implementation details.
const SERVER_HINT_HEADERS: [&str; 2] = ["server", "x-powered-by"];

/// Host values the server answers for.
///
/// A request whose Host header is not in this list is rejected, which stops a
/// DNS-rebinding page (whose Host is the attacker's domain) from reaching the
/// application, and stops a forged Host from reaching it behind a proxy.
struct HostAllowlist {
    entries: Vec<String>,
}

impl HostAllowlist {
    fn from_config(config: &Config) -> Self {
        let mut entries: Vec<String> = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "[::1]".to_string(),
            "::1".to_string(),
        ];
        let bind = config.host.trim().to_ascii_lowercase();
        if !bind.is_empty() && !is_wildcard_host(&bind) {
            entries.push(bind);
        }
        entries.extend(
            config
                .allowed_hosts
                .iter()
                .map(|host| host.trim().to_ascii_lowercase())
                .filter(|host| !host.is_empty()),
        );
        entries.sort();
        entries.dedup();
        Self { entries }
    }

    fn allows(&self, host: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();
        if host.is_empty() {
            return false;
        }
        let without_port = host_without_port(&host);
        self.entries
            .iter()
            .any(|entry| entry.as_str() == host.as_str() || entry.as_str() == without_port)
    }

    fn allows_request(&self, request: &Request) -> bool {
        request_host(request).is_some_and(|host| self.allows(host))
    }
}

/// The host a request claims, from the Host header or the request URI.
fn request_host(request: &Request) -> Option<&str> {
    request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| request.uri().host())
}

/// Strip a `:port` suffix, keeping an IPv6 literal in brackets.
fn host_without_port(host: &str) -> &str {
    if host.starts_with('[') {
        return match host.find(']') {
            Some(end) => &host[..=end],
            None => host,
        };
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    }
}

/// Reject a request whose Host is not one the server answers for.
async fn check_host(
    State(hosts): State<Arc<HostAllowlist>>,
    request: Request,
    next: Next,
) -> Response {
    if hosts.allows_request(&request) {
        next.run(request).await
    } else {
        (
            StatusCode::MISDIRECTED_REQUEST,
            Json(serde_json::json!({ "error": "unexpected host" })),
        )
            .into_response()
    }
}

/// Build the complete HTTP surface: public endpoints, authenticated endpoints,
/// and the embedded user interface.
pub fn router(state: AppState) -> Router {
    let public = Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/status", get(auth::status));

    // Mutating routes require a double-submit CSRF token and accept only a
    // small body.
    let state_changing = Router::new()
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .route_layer(middleware::from_fn(auth::require_csrf))
        .layer(DefaultBodyLimit::max(MAX_AUTH_BODY_BYTES));

    let protected = Router::new()
        .route("/api/info", get(info))
        .route("/api/containers", get(containers::list))
        .route("/api/containers/stream", get(containers::stream))
        .route("/api/containers/{id}/logs/stream", get(logs::stream))
        .route("/api/containers/{id}/logs/download", get(logs::download))
        .route("/api/logs/validate", get(logs::validate))
        .route("/api/stats/stream", get(stats::stream))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ));

    Router::new()
        .merge(public)
        .merge(state_changing)
        .merge(protected)
        .fallback(assets::serve)
        .layer(middleware::from_fn_with_state(
            Arc::new(HostAllowlist::from_config(&state.config)),
            check_host,
        ))
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &Request| {
                // Log only the path, never the query string: a log search can
                // contain a token the operator is looking for.
                tracing::info_span!(
                    "http",
                    method = %request.method(),
                    path = request.uri().path(),
                )
            }),
        )
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Attach the defensive response headers to every response, and mark responses
/// that carry private data as non-cacheable. Hashed build assets keep the
/// immutable cache policy the asset handler sets.
async fn security_headers(request: Request, next: Next) -> Response {
    let cacheable_asset = {
        let path = request.uri().path();
        path.starts_with("/assets/") || path == "/favicon.svg"
    };

    let mut response = next.run(request).await;
    let headers = response.headers_mut();

    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(STRICT_TRANSPORT_SECURITY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(PERMISSIONS_POLICY),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow"),
    );
    for name in SERVER_HINT_HEADERS {
        headers.remove(HeaderName::from_static(name));
    }

    if !cacheable_asset {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

async fn health(State(state): State<AppState>) -> Result<Json<serde_json::Value>, AppError> {
    state.runtime.ping().await?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

#[derive(Serialize)]
struct Info {
    version: &'static str,
    runtime: &'static str,
}

async fn info(State(state): State<AppState>) -> Json<Info> {
    Json(Info {
        version: env!("CARGO_PKG_VERSION"),
        runtime: state.runtime.runtime_name(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use axum::body::Body;
    use axum::http::{HeaderName, Request, StatusCode, header};
    use axum::response::Response;
    use futures_util::StreamExt;
    use tower::ServiceExt;

    use super::*;
    use crate::auth::PROXY_SECRET_HEADER;
    use crate::config::AuthProvider;
    use crate::runtime::{ContainerDto, ContainerStat, LogLine, LogStream, RuntimeError};
    use crate::test_support::{FakeRuntime, config_for, state, state_with_config};

    /// Double-submit token used by the test client.
    const CSRF_TOKEN: &str = "test-csrf-token";

    fn container(id: &str, name: &str) -> ContainerDto {
        ContainerDto {
            id: id.to_string(),
            short_id: id.chars().take(12).collect(),
            name: name.to_string(),
            image: "img".to_string(),
            state: "running".to_string(),
            status: "Up".to_string(),
            created: 0,
            labels: BTreeMap::new(),
        }
    }

    fn get(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header(header::HOST, "localhost")
            .body(Body::empty())
            .expect("request")
    }

    fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", CSRF_TOKEN)
            .header(header::COOKIE, format!("dolomi_csrf={CSRF_TOKEN}"))
            .header(header::HOST, "localhost")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    fn get_with_cookie(uri: &str, cookie: String) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header(header::HOST, "localhost")
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .expect("request")
    }

    async fn send(state: AppState, request: Request<Body>) -> (StatusCode, serde_json::Value) {
        let response = router(state)
            .oneshot(request)
            .await
            .expect("router response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, body)
    }

    async fn send_response(state: AppState, request: Request<Body>) -> Response {
        router(state)
            .oneshot(request)
            .await
            .expect("router response")
    }

    fn header_value(response: &Response, name: HeaderName) -> Option<String> {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    }

    /// Read the first server-sent event frame and split out its event name and
    /// data line. The response stream is left open; it is dropped on return.
    async fn first_sse_event(response: Response<Body>) -> (String, String) {
        let mut stream = response.into_body().into_data_stream();
        let frame = stream.next().await.expect("a frame").expect("frame bytes");
        let text = String::from_utf8(frame.to_vec()).expect("utf8 frame");
        let mut event = String::new();
        let mut data = String::new();
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("event: ") {
                event = value.to_string();
            } else if let Some(value) = line.strip_prefix("data: ") {
                data = value.to_string();
            }
        }
        (event, data)
    }

    #[tokio::test]
    async fn health_reports_ok_when_the_runtime_pings() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/health")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, serde_json::json!({ "status": "ok" }));
    }

    #[tokio::test]
    async fn health_reports_bad_gateway_without_leaking_runtime_detail() {
        let runtime = FakeRuntime::new();
        runtime.set_ping_error(RuntimeError::Backend("daemon down".into()));
        let app = state(runtime, AuthProvider::None);
        let (status, body) = send(app, get("/api/health")).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(
            body,
            serde_json::json!({ "error": "container runtime request failed" })
        );
    }

    #[tokio::test]
    async fn info_is_protected_when_authentication_is_enabled() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let (status, _) = send(app, get("/api/info")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn every_response_carries_the_security_headers() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let response = send_response(app, get("/api/health")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            header_value(&response, header::STRICT_TRANSPORT_SECURITY).as_deref(),
            Some("max-age=31536000; includeSubDomains; preload")
        );
        assert_eq!(
            header_value(&response, header::X_CONTENT_TYPE_OPTIONS).as_deref(),
            Some("nosniff")
        );
        assert_eq!(
            header_value(&response, header::X_FRAME_OPTIONS).as_deref(),
            Some("DENY")
        );
        assert_eq!(
            header_value(&response, header::REFERRER_POLICY).as_deref(),
            Some("strict-origin-when-cross-origin")
        );
        assert_eq!(
            header_value(
                &response,
                HeaderName::from_static("cross-origin-opener-policy")
            )
            .as_deref(),
            Some("same-origin")
        );
        assert_eq!(
            header_value(
                &response,
                HeaderName::from_static("cross-origin-resource-policy")
            )
            .as_deref(),
            Some("same-origin")
        );
        assert_eq!(
            header_value(&response, HeaderName::from_static("permissions-policy")).as_deref(),
            Some(PERMISSIONS_POLICY)
        );
        assert!(header_value(&response, header::SERVER).is_none());
        assert!(header_value(&response, HeaderName::from_static("x-powered-by")).is_none());
        assert_eq!(
            header_value(&response, header::CACHE_CONTROL).as_deref(),
            Some("no-store")
        );
    }

    #[tokio::test]
    async fn the_content_security_policy_allows_no_inline_script() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let response = send_response(app, get("/api/health")).await;
        let policy = header_value(&response, header::CONTENT_SECURITY_POLICY).expect("policy");
        assert!(policy.contains("script-src 'self'"), "{policy}");
        assert!(policy.contains("object-src 'none'"), "{policy}");
        assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
        assert!(
            !policy.contains("script-src 'self' 'unsafe-inline'"),
            "{policy}"
        );
        assert!(!policy.contains("'unsafe-eval'"), "{policy}");
    }

    #[tokio::test]
    async fn the_application_shell_and_api_responses_are_not_cached() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let shell = send_response(app.clone(), get("/")).await;
        assert_eq!(
            header_value(&shell, header::CACHE_CONTROL).as_deref(),
            Some("no-store")
        );
        let api = send_response(app, get("/api/health")).await;
        assert_eq!(
            header_value(&api, header::CACHE_CONTROL).as_deref(),
            Some("no-store")
        );
    }

    #[tokio::test]
    async fn info_reports_the_version_and_runtime_name() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/info")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(body["runtime"], "fake");
    }

    #[tokio::test]
    async fn auth_status_is_open_for_everyone() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/auth/status")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["provider"], "none");
        assert_eq!(body["authenticated"], true);
    }

    #[tokio::test]
    async fn auth_status_reports_the_proxy_user() {
        let app = state(FakeRuntime::new(), AuthProvider::Proxy);
        let request = Request::builder()
            .uri("/api/auth/status")
            .header("Remote-User", "ada")
            .header(PROXY_SECRET_HEADER, "proxy-secret-value")
            .header(header::HOST, "localhost")
            .body(Body::empty())
            .expect("request");
        let (status, body) = send(app, request).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["authenticated"], true);
        assert_eq!(body["user"], "ada");
        assert_eq!(body["provider"], "proxy");
    }

    #[tokio::test]
    async fn auth_status_issues_a_readable_csrf_cookie() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let response = send_response(app, get("/api/auth/status")).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookies: Vec<&str> = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        let csrf = cookies
            .iter()
            .find(|cookie| cookie.starts_with("dolomi_csrf="))
            .expect("csrf cookie");
        assert!(!csrf.contains("HttpOnly"), "{csrf}");
        assert!(csrf.contains("SameSite=Lax"), "{csrf}");
    }

    #[tokio::test]
    async fn a_state_changing_request_without_a_csrf_token_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let request = Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::HOST, "localhost")
            .body(Body::from(
                serde_json::json!({ "password": "hunter2" }).to_string(),
            ))
            .expect("request");
        let (status, body) = send(app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, serde_json::json!({ "error": "request rejected" }));
    }

    #[tokio::test]
    async fn a_mismatched_csrf_token_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let request = Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", "attacker-token")
            .header(header::COOKIE, "dolomi_csrf=victim-token")
            .header(header::HOST, "localhost")
            .body(Body::from(
                serde_json::json!({ "password": "hunter2" }).to_string(),
            ))
            .expect("request");
        let (status, _) = send(app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_protected_route_rejects_anonymous_requests() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let (status, body) = send(app, get("/api/containers")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            body,
            serde_json::json!({ "error": "authentication required" })
        );
    }

    #[tokio::test]
    async fn a_protected_route_rejects_a_proxy_request_without_the_identity_header() {
        let app = state(FakeRuntime::new(), AuthProvider::Proxy);
        let (status, _) = send(app, get("/api/containers")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_protected_route_is_reachable_when_authentication_is_disabled() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, _) = send(app, get("/api/containers")).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn the_container_list_returns_the_catalog() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        app.catalog
            .set(vec![container("0123456789abcdef", "alpha")]);
        let (status, body) = send(app, get("/api/containers")).await;
        assert_eq!(status, StatusCode::OK);
        let containers = body["containers"].as_array().expect("containers array");
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0]["name"], "alpha");
        assert_eq!(containers[0]["short_id"], "0123456789ab");
    }

    #[tokio::test]
    async fn login_rejects_a_wrong_password() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let request = post_json(
            "/api/auth/login",
            serde_json::json!({ "password": "wrong" }),
        );
        let (status, body) = send(app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            body,
            serde_json::json!({ "error": "authentication required" })
        );
    }

    #[tokio::test]
    async fn login_is_disabled_without_password_authentication() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let request = post_json("/api/auth/login", serde_json::json!({ "password": "x" }));
        let (status, body) = send(app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            serde_json::json!({ "error": "password login is not enabled" })
        );
    }

    #[tokio::test]
    async fn login_sets_a_session_cookie_on_success() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let request = post_json(
            "/api/auth/login",
            serde_json::json!({ "password": "hunter2-hunter2" }),
        );
        let response = router(app).oneshot(request).await.expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        let cookies: Vec<&str> = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        assert!(
            cookies
                .iter()
                .any(|cookie| cookie.starts_with("dolomi_session=")),
            "cookies: {cookies:?}"
        );
    }

    #[tokio::test]
    async fn repeated_login_failures_are_rate_limited() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        for attempt in 1..=4 {
            let (status, _) = send(
                app.clone(),
                post_json(
                    "/api/auth/login",
                    serde_json::json!({ "password": "wrong" }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "attempt {attempt}");
        }
        let (status, body) = send(
            app.clone(),
            post_json(
                "/api/auth/login",
                serde_json::json!({ "password": "wrong" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(body, serde_json::json!({ "error": "too many attempts" }));
        let response = send_response(
            app,
            post_json(
                "/api/auth/login",
                serde_json::json!({ "password": "wrong" }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(header_value(&response, header::RETRY_AFTER).is_some());
    }

    #[tokio::test]
    async fn an_overlong_password_is_rejected_without_hashing() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let (status, body) = send(
            app,
            post_json(
                "/api/auth/login",
                serde_json::json!({ "password": "a".repeat(4096) }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, serde_json::json!({ "error": "password is too long" }));
    }

    #[tokio::test]
    async fn a_malformed_log_search_is_rejected_before_streaming() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(
            app,
            get("/api/containers/abc/logs/stream?regex=true&search=%28"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body["error"]
                .as_str()
                .expect("error string")
                .starts_with("invalid search: ")
        );
    }

    #[tokio::test]
    async fn a_supported_log_search_passes_validation() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(
            app,
            get("/api/logs/validate?search=user%3D%5Cd%2B&regex=true"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, serde_json::json!({ "ok": true }));
    }

    #[tokio::test]
    async fn an_unsupported_log_search_is_rejected_with_one_reason_line() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(
            app,
            get("/api/logs/validate?search=%28%3F%3C%3Da%29b&regex=true"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let message = body["error"].as_str().expect("error string");
        assert!(message.starts_with("invalid search: "), "{message}");
        assert!(!message.contains('\n'), "{message}");
        assert!(message.contains("look-around"), "{message}");
    }

    #[tokio::test]
    async fn log_search_validation_requires_authentication() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let (status, _) = send(app, get("/api/logs/validate?search=error")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_missing_container_log_stream_maps_to_404() {
        let runtime = FakeRuntime::new();
        runtime.set_log_error(RuntimeError::NotFound);
        let app = state(runtime, AuthProvider::None);
        let (status, body) = send(app, get("/api/containers/missing/logs/stream")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, serde_json::json!({ "error": "container not found" }));
    }

    #[tokio::test]
    async fn a_missing_container_download_maps_to_404() {
        let runtime = FakeRuntime::new();
        runtime.set_log_error(RuntimeError::NotFound);
        let app = state(runtime, AuthProvider::None);
        let (status, _) = send(app, get("/api/containers/missing/logs/download")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_log_stream_with_a_path_traversal_id_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/containers/..%2Fversion/logs/stream")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, serde_json::json!({ "error": "invalid container id" }));
    }

    #[tokio::test]
    async fn a_log_download_with_a_path_traversal_id_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/containers/..%2Fversion/logs/download")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, serde_json::json!({ "error": "invalid container id" }));
    }

    #[tokio::test]
    async fn a_backend_log_stream_error_is_reported_generically() {
        let runtime = FakeRuntime::new();
        runtime.set_log_error(RuntimeError::Backend(
            "/var/run/docker.sock: permission denied".into(),
        ));
        let app = state(runtime, AuthProvider::None);
        let (status, body) = send(app, get("/api/containers/abc/logs/stream")).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(
            body,
            serde_json::json!({ "error": "container runtime request failed" })
        );
        assert!(!body.to_string().contains("/var/run/docker.sock"));
    }

    #[tokio::test]
    async fn a_download_streams_filtered_lines_with_attachment_headers() {
        let runtime = FakeRuntime::new();
        runtime.set_log_lines(vec![
            LogLine {
                ts: Some("2024-05-01T10:00:00Z".into()),
                stream: LogStream::Stdout,
                msg: "keep this".into(),
            },
            LogLine {
                ts: None,
                stream: LogStream::Stdout,
                msg: "skip this".into(),
            },
        ]);
        let app = state(runtime, AuthProvider::None);
        app.catalog
            .set(vec![container("0123456789abcdef", "shop api")]);
        let request = get("/api/containers/0123456789abcdef/logs/download?search=keep");
        let response = router(app).oneshot(request).await.expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/plain; charset=utf-8")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .and_then(|value| value.to_str().ok()),
            Some("attachment; filename=\"shop_api-logs.txt\"")
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(
            String::from_utf8(bytes.to_vec()).expect("utf8 body"),
            "2024-05-01T10:00:00Z keep this\n"
        );
    }

    #[tokio::test]
    async fn an_unknown_api_route_returns_a_json_404() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let (status, body) = send(app, get("/api/does-not-exist")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, serde_json::json!({ "error": "not found" }));
    }

    #[tokio::test]
    async fn the_container_stream_sends_a_snapshot_first() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        app.catalog
            .set(vec![container("0123456789abcdef", "alpha")]);
        let response = router(app)
            .oneshot(get("/api/containers/stream"))
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/event-stream")
        );
        let (event, data) = first_sse_event(response).await;
        assert_eq!(event, "containers");
        let payload: serde_json::Value = serde_json::from_str(&data).expect("json data");
        assert_eq!(payload["containers"][0]["name"], "alpha");
    }

    #[tokio::test]
    async fn the_stats_stream_sends_a_snapshot_first() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        app.stats.update(ContainerStat {
            id: "abc".into(),
            cpu_percent: 5.0,
            mem_usage: 10,
            mem_limit: 20,
            mem_percent: 50.0,
            pids: 3,
        });
        let response = router(app)
            .oneshot(get("/api/stats/stream"))
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        let (event, data) = first_sse_event(response).await;
        assert_eq!(event, "stats");
        let payload: serde_json::Value = serde_json::from_str(&data).expect("json data");
        assert_eq!(payload["stats"][0]["id"], "abc");
        assert_eq!(payload["stats"][0]["pids"], 3);
    }

    #[tokio::test]
    async fn the_log_stream_emits_only_filtered_lines() {
        let runtime = FakeRuntime::new();
        runtime.set_log_lines(vec![
            LogLine {
                ts: Some("2024-05-01T10:00:00Z".into()),
                stream: LogStream::Stdout,
                msg: "keep this".into(),
            },
            LogLine {
                ts: None,
                stream: LogStream::Stderr,
                msg: "skip this".into(),
            },
        ]);
        let app = state(runtime, AuthProvider::None);
        let response = router(app)
            .oneshot(get("/api/containers/abc/logs/stream?search=keep"))
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("stream body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf8 stream");
        assert_eq!(text.matches("event: log").count(), 1, "{text}");
        assert!(text.contains("keep this"), "{text}");
        assert!(!text.contains("skip this"), "{text}");
    }

    #[tokio::test]
    async fn a_request_with_a_foreign_host_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::None);
        let request = Request::builder()
            .uri("/api/containers")
            .header(header::HOST, "attacker.example")
            .body(Body::empty())
            .expect("request");
        let response = send_response(app, request).await;
        assert_eq!(response.status(), StatusCode::MISDIRECTED_REQUEST);
    }

    #[tokio::test]
    async fn the_loopback_and_configured_hosts_are_accepted() {
        let mut config = config_for(AuthProvider::None);
        config.allowed_hosts = vec!["dolomi.example.com".into()];
        let app = state_with_config(config, FakeRuntime::new());
        for host in ["localhost:8080", "127.0.0.1:8080", "dolomi.example.com"] {
            let request = Request::builder()
                .uri("/api/containers")
                .header(header::HOST, host)
                .body(Body::empty())
                .expect("request");
            let response = send_response(app.clone(), request).await;
            assert_eq!(response.status(), StatusCode::OK, "host {host}");
        }
        let request = Request::builder()
            .uri("/api/containers")
            .header(header::HOST, "other.example")
            .body(Body::empty())
            .expect("request");
        let response = send_response(app, request).await;
        assert_eq!(response.status(), StatusCode::MISDIRECTED_REQUEST);
    }

    #[tokio::test]
    async fn a_logged_out_session_is_rejected() {
        let app = state(FakeRuntime::new(), AuthProvider::Simple);
        let response = router(app.clone())
            .oneshot(post_json(
                "/api/auth/login",
                serde_json::json!({ "password": "hunter2-hunter2" }),
            ))
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::OK);
        let session = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find_map(|cookie| cookie.strip_prefix("dolomi_session="))
            .and_then(|rest| rest.split(';').next())
            .expect("session token")
            .to_string();

        let authenticated = send_response(
            app.clone(),
            get_with_cookie("/api/containers", format!("dolomi_session={session}")),
        )
        .await;
        assert_eq!(authenticated.status(), StatusCode::OK);

        let logout = Request::builder()
            .method("POST")
            .uri("/api/auth/logout")
            .header(header::HOST, "localhost")
            .header(
                header::COOKIE,
                format!("dolomi_session={session}; dolomi_csrf={CSRF_TOKEN}"),
            )
            .header("x-csrf-token", CSRF_TOKEN)
            .body(Body::empty())
            .expect("request");
        assert_eq!(
            send_response(app.clone(), logout).await.status(),
            StatusCode::OK
        );

        let replay = send_response(
            app,
            get_with_cookie("/api/containers", format!("dolomi_session={session}")),
        )
        .await;
        assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);
    }
}
