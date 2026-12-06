use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::state::AppState;

/// The user interface, compiled into the binary at build time.
#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

/// Serve a static asset, falling back to `index.html` for client-side routes.
pub async fn serve(State(state): State<AppState>, uri: Uri) -> Response {
    let requested = uri.path().trim_start_matches('/');
    let is_root = requested.is_empty();
    let path = if is_root { "index.html" } else { requested };

    if path == "api" || path.starts_with("api/") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": "not found" })),
        )
            .into_response();
    }

    if let Some(bytes) = load(&state, path) {
        return asset_response(path, bytes);
    }

    // A missing file with an extension is a genuinely missing asset; anything
    // else, including the application root, should receive the shell.
    if !is_root && path.contains('.') {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    match load(&state, "index.html") {
        Some(bytes) => asset_response("index.html", bytes),
        None => not_built_response(),
    }
}

fn load(state: &AppState, path: &str) -> Option<Vec<u8>> {
    if let Some(dir) = &state.config.static_dir {
        // Development: read from disk, but never escape the configured root.
        let root = std::fs::canonicalize(dir).ok()?;
        let candidate = std::fs::canonicalize(dir.join(path)).ok()?;
        if !candidate.starts_with(&root) {
            return None;
        }
        return std::fs::read(candidate).ok();
    }
    Assets::get(path).map(|asset| asset.data.into_owned())
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let content_type = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

fn not_built_response() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "The user interface has not been built into this binary.\n\
         Run `npm install && npm run build` inside the web/ directory, then rebuild.\n",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use axum::body::to_bytes;

    use super::*;
    use crate::config::AuthProvider;
    use crate::test_support::{FakeRuntime, config_for, state_with_config};

    /// A temp directory with a `root` subdirectory used as the static root.
    /// The whole tree is removed when the guard is dropped.
    struct TempDir {
        base: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
            let base = std::env::temp_dir()
                .join(format!("dolomi-assets-{}-{sequence}", std::process::id()));
            std::fs::create_dir_all(base.join("root")).expect("create temp static root");
            Self { base }
        }

        fn root(&self) -> PathBuf {
            self.base.join("root")
        }

        fn write_root(&self, name: &str, contents: &str) {
            let path = self.root().join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create asset parent directory");
            }
            std::fs::write(path, contents).expect("write static asset");
        }

        fn write_sibling(&self, name: &str, contents: &str) {
            std::fs::write(self.base.join(name), contents).expect("write sibling file");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn state_for(dir: &TempDir) -> AppState {
        let mut config = config_for(AuthProvider::None);
        config.static_dir = Some(dir.root());
        state_with_config(config, FakeRuntime::new())
    }

    async fn body_string(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        String::from_utf8(bytes.to_vec()).expect("utf8 body")
    }

    #[tokio::test]
    async fn a_static_file_is_served_with_its_content_type() {
        let dir = TempDir::new();
        dir.write_root("app.css", "body{}");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/app.css")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/css")
        );
        assert_eq!(body_string(response).await, "body{}");
    }

    #[tokio::test]
    async fn hashed_assets_are_cached_immutably() {
        let dir = TempDir::new();
        dir.write_root("assets/main.css", "body{}");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/assets/main.css")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
    }

    #[tokio::test]
    async fn the_root_serves_the_application_shell() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_string(response).await, "shell");
    }

    #[tokio::test]
    async fn a_client_side_route_falls_back_to_the_application_shell() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/containers/abc")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_string(response).await, "shell");
    }

    #[tokio::test]
    async fn a_missing_asset_with_an_extension_is_404() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/missing.js")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_api_route_is_not_served_as_an_asset() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/api/unknown")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(body_string(response).await, "{\"error\":\"not found\"}");
    }

    #[tokio::test]
    async fn the_bare_api_path_is_not_served_as_an_asset() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/api")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_path_traversal_attempt_does_not_escape_the_static_root() {
        let dir = TempDir::new();
        dir.write_root("index.html", "shell");
        dir.write_sibling("secret.txt", "classified");
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/../secret.txt")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_missing_shell_reports_that_the_interface_was_not_built() {
        let dir = TempDir::new();
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/containers")).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_missing_root_shell_reports_that_the_interface_was_not_built() {
        let dir = TempDir::new();
        let state = state_for(&dir);
        let response = serve(State(state), Uri::from_static("/")).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
