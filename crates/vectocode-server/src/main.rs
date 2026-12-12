use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;
use vectocode_core::db::resolve_data_dir;
use vectocode_server::{AppState, build_router, resolve_ui_dist_dir};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let port: u16 = std::env::var("VECTOCODE_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4177);
    let data_dir = resolve_data_dir();
    let ui_dist = resolve_ui_dist_dir();

    let state = Arc::new(
        AppState::new(data_dir.clone(), ui_dist.clone())
            .expect("failed to initialize VectoCode state"),
    );
    let app = build_router(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    tracing::info!(
        "VectoCode local server listening on http://{} (UI dist: {})",
        addr,
        ui_dist.display()
    );
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind localhost port");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("Shutting down VectoCode local server cleanly...");
}
