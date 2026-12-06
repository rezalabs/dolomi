use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Extension, Request, State};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;
use serde_json::json;

use crate::auth::{
    AuthService, AuthStatus, SESSION_COOKIE, csrf_matches, ensure_csrf_cookie, request_is_secure,
};
use crate::error::AppError;
use crate::state::AppState;

/// Longest password accepted before it reaches Argon2. The JSON body is
/// additionally bounded by the router's body limit.
const MAX_PASSWORD_BYTES: usize = 1024;

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

/// Report how the current visitor is authenticated so the interface can decide
/// between the application and a login screen. Also issues the double-submit
/// CSRF cookie the login and logout requests must echo.
pub async fn status(
    State(state): State<AppState>,
    jar: CookieJar,
    headers: HeaderMap,
) -> (CookieJar, Json<AuthStatus>) {
    let jar = ensure_csrf_cookie(jar, request_is_secure(&headers));
    let status = state.auth.status(&jar, &headers);
    (jar, Json(status))
}

pub async fn login(
    State(state): State<AppState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    jar: CookieJar,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Result<(CookieJar, Json<serde_json::Value>), AppError> {
    if !state.auth.supports_login() {
        return Err(AppError::BadRequest(
            "password login is not enabled".to_string(),
        ));
    }
    if body.password.len() > MAX_PASSWORD_BYTES {
        return Err(AppError::BadRequest("password is too long".to_string()));
    }

    // Bound the expensive verification. A permit is held across the hash so a
    // burst cannot launch unbounded Argon2 work; when both slots are busy the
    // request is rejected without hashing.
    let permit = state
        .auth
        .try_acquire_login_slot()
        .ok_or(AppError::TooManyRequests(1))?;

    let key = login_key(connect_info);
    let reserved = state.auth.reserve_login(&key);
    if !reserved.is_zero() {
        return Err(AppError::TooManyRequests(reserved.as_secs().max(1)));
    }

    // Argon2 is deliberately expensive and CPU-bound, so it runs on the
    // blocking pool instead of stalling an async worker thread.
    let auth = state.auth.clone();
    let password = body.password.clone();
    let verified = tokio::task::spawn_blocking(move || auth.verify_password(&password))
        .await
        .map_err(|error| AppError::Internal(anyhow::anyhow!("login task failed: {error}")))?;
    drop(permit);
    if !verified {
        let global = state.auth.record_global_failure();
        if !global.is_zero() {
            return Err(AppError::TooManyRequests(global.as_secs().max(1)));
        }
        return Err(AppError::Unauthorized);
    }

    state.auth.record_login_success(&key);
    let token = state.auth.issue_token();
    let cookie = state
        .auth
        .session_cookie(token, request_is_secure(&headers));
    Ok((jar.add(cookie), Json(json!({ "ok": true }))))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> (CookieJar, Json<serde_json::Value>) {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        state.auth.revoke_token(cookie.value());
    }
    (
        jar.remove(AuthService::clearing_cookie()),
        Json(json!({ "ok": true })),
    )
}

/// Reject state-changing requests that do not repeat the double-submit CSRF
/// cookie in the request header. Applied to every mutating route.
pub async fn require_csrf(
    jar: CookieJar,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    if is_state_changing(request.method()) && !csrf_matches(&jar, request.headers()) {
        return Err(AppError::Forbidden);
    }
    Ok(next.run(request).await)
}

/// Reject requests that do not carry proof of identity for the active mode.
pub async fn require_auth(
    State(state): State<AppState>,
    jar: CookieJar,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    if state.auth.is_authenticated(&jar, request.headers()) {
        Ok(next.run(request).await)
    } else {
        Err(AppError::Unauthorized)
    }
}

fn is_state_changing(method: &Method) -> bool {
    *method == Method::POST
        || *method == Method::PUT
        || *method == Method::PATCH
        || *method == Method::DELETE
}

/// Identify the throttle bucket. The direct peer address is used rather than a
/// forwarding header, because a client can forge those headers unless a
/// trusted proxy is configured at the network layer. `Extension` is used so
/// the extractor is optional and the API still runs in tests without a
/// connected peer.
fn login_key(connect_info: Option<Extension<ConnectInfo<SocketAddr>>>) -> String {
    connect_info
        .map(|Extension(ConnectInfo(address))| address.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}
