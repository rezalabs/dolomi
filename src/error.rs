use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::runtime::{FilterError, RuntimeError};

/// Errors that can be returned from a request handler. Each variant maps to a
/// single HTTP status and a short, safe message body.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("too many requests")]
    TooManyRequests(u64),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message, retry_after) = match self {
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message, None),
            AppError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "authentication required".to_string(),
                None,
            ),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "request rejected".to_string(), None),
            AppError::TooManyRequests(seconds) => (
                StatusCode::TOO_MANY_REQUESTS,
                "too many attempts".to_string(),
                Some(seconds.max(1)),
            ),
            AppError::Filter(error) => (StatusCode::BAD_REQUEST, error.to_string(), None),
            AppError::Runtime(RuntimeError::NotFound) => (
                StatusCode::NOT_FOUND,
                "container not found".to_string(),
                None,
            ),
            AppError::Runtime(RuntimeError::Backend(error)) => {
                tracing::warn!(error = %error, "container runtime request failed");
                (
                    StatusCode::BAD_GATEWAY,
                    "container runtime request failed".to_string(),
                    None,
                )
            }
            AppError::Internal(error) => {
                tracing::error!(error = ?error, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal server error".to_string(),
                    None,
                )
            }
        };
        let mut response = (status, Json(json!({ "error": message }))).into_response();
        if let Some(seconds) = retry_after
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn status_and_body(error: AppError) -> (StatusCode, serde_json::Value) {
        let response = error.into_response();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response body");
        let body = serde_json::from_slice(&bytes).expect("json error body");
        (status, body)
    }

    #[tokio::test]
    async fn a_bad_request_maps_to_400_with_its_message() {
        let (status, body) = status_and_body(AppError::BadRequest("nope".into())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, json!({ "error": "nope" }));
    }

    #[tokio::test]
    async fn an_unauthorized_error_maps_to_401_with_a_generic_message() {
        let (status, body) = status_and_body(AppError::Unauthorized).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body, json!({ "error": "authentication required" }));
    }

    #[tokio::test]
    async fn a_filter_error_maps_to_400() {
        let (status, body) =
            status_and_body(AppError::Filter(FilterError("bad regex".into()))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, json!({ "error": "invalid search: bad regex" }));
    }

    #[tokio::test]
    async fn a_missing_container_maps_to_404() {
        let (status, body) = status_and_body(AppError::Runtime(RuntimeError::NotFound)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, json!({ "error": "container not found" }));
    }

    #[tokio::test]
    async fn a_runtime_backend_error_maps_to_502_without_leaking_detail() {
        let (status, body) = status_and_body(AppError::Runtime(RuntimeError::Backend(
            "daemon down at /var/run/docker.sock".into(),
        )))
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body, json!({ "error": "container runtime request failed" }));
    }

    #[tokio::test]
    async fn a_forbidden_error_maps_to_403_with_a_generic_message() {
        let (status, body) = status_and_body(AppError::Forbidden).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, json!({ "error": "request rejected" }));
    }

    #[tokio::test]
    async fn a_rate_limit_error_maps_to_429_with_retry_after() {
        let response = AppError::TooManyRequests(30).into_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
            Some("30")
        );
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response body");
        let body: serde_json::Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(body, json!({ "error": "too many attempts" }));
    }

    #[tokio::test]
    async fn an_internal_error_maps_to_500_without_leaking_detail() {
        let (status, body) =
            status_and_body(AppError::Internal(anyhow::anyhow!("secret detail"))).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body, json!({ "error": "internal server error" }));
    }
}
