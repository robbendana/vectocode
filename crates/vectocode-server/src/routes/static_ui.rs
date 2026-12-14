use axum::Json;
use axum::Router;
use axum::handler::HandlerWithoutStateExt;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use serde_json::json;
use std::path::{Path, PathBuf};
use tower_http::services::ServeDir;

const NO_STORE: &str = "no-store, no-cache, must-revalidate, max-age=0";
const IMMUTABLE_ASSET: &str = "public, max-age=31536000, immutable";

pub(crate) async fn ui_cache_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if !path.starts_with("/api/") && !path.starts_with("/ws/") {
        if path.starts_with("/assets/") && res.status() == StatusCode::OK {
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE_ASSET));
        } else {
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
            res.headers_mut()
                .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
            res.headers_mut()
                .insert(header::EXPIRES, HeaderValue::from_static("0"));
            res.headers_mut().remove(header::LAST_MODIFIED);
            res.headers_mut().remove(header::ETAG);
        }
    }
    res
}

async fn missing_asset_404() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8")),
            (header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE)),
        ],
        "Asset not found.",
    )
        .into_response()
}

async fn spa_not_found(uri: Uri, index_html: PathBuf) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/ws/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "API route not found.", "code": "not_found" })),
        )
            .into_response();
    }
    // Missing hashed/static assets must NEVER fall back to index.html (prevents 200 text/html cache poisoning).
    if path.starts_with("/assets/") {
        return missing_asset_404().await;
    }
    match tokio::fs::read(&index_html).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            bytes,
        )
            .into_response(),
        Err(err) => {
            tracing::warn!(
                path = %index_html.display(),
                error = %err,
                "failed to read SPA index.html fallback"
            );
            (StatusCode::NOT_FOUND, "UI index not found.").into_response()
        }
    }
}

pub(crate) fn attach_ui_fallback(api: Router, ui_dist_dir: &Path) -> Router {
    let index_html = ui_dist_dir.join("index.html");
    let app = if index_html.is_file() {
        let index_for_fallback = index_html.clone();
        let not_found =
            (move |uri: Uri| spa_not_found(uri, index_for_fallback.clone())).into_service();
        let serve = ServeDir::new(ui_dist_dir).fallback(not_found);
        api.fallback_service(serve)
    } else {
        api.fallback(ui_placeholder_fallback)
    };
    app.layer(axum::middleware::from_fn(ui_cache_headers))
}

pub(crate) async fn ui_placeholder_fallback(uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/ws/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "API route not found.", "code": "not_found" })),
        )
            .into_response();
    }
    if path.starts_with("/assets/") {
        return missing_asset_404().await;
    }
    let html = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>VectoCode Local Server</title>
<style>
  body { background:#0b0c0e; color:#e6e8ec; font-family:Inter,system-ui,sans-serif; display:grid; place-items:center; min-height:100vh; margin:0; }
  .card { background:#111214; border:1px solid #24262d; border-radius:12px; padding:28px 32px; max-width:520px; }
  h1 { margin:0 0 10px; font-size:20px; }
  p { margin:0 0 14px; color:#a2a7b4; line-height:1.5; }
  code { background:#18191d; padding:3px 7px; border-radius:6px; font-family:monospace; color:#d7dce6; }
</style>
</head>
<body>
  <div class="card">
    <h1>VectoCode Core Server is Running</h1>
    <p>The local Rust API and WebSocket engine is online. Build the frontend bundle to load the full workbench UI:</p>
    <p><code>npm --prefix ui run build</code></p>
  </div>
</body>
</html>"#;
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
        .into_response()
}

pub fn resolve_ui_dist_dir() -> PathBuf {
    if let Ok(p) = std::env::var("VECTOCODE_UI_DIR")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    let cwd_dist = Path::new("ui").join("dist");
    if cwd_dist.exists() {
        return cwd_dist;
    }
    PathBuf::from("ui/dist")
}
