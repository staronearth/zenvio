use std::net::SocketAddr;
use std::path::PathBuf;

use tracing_subscriber::EnvFilter;
use zenvio_server::{build_router, AppState, DEFAULT_WORKSPACE_TOKEN};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let addr: SocketAddr = std::env::var("ZENVIO_BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8787".to_string())
        .parse()
        .expect("invalid ZENVIO_BIND_ADDR");

    let workspace_token = std::env::var("ZENVIO_WORKSPACE_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_WORKSPACE_TOKEN.to_string());

    let db_path = PathBuf::from(
        std::env::var("ZENVIO_SERVER_DB").unwrap_or_else(|_| "zenvio-server.sqlite3".to_string()),
    );

    let state = AppState::open(&db_path, workspace_token).expect("open zenvio-server sqlite");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("bind zenvio-server listener");
    tracing::info!(
        "zenvio-server listening on http://{addr} (db={})",
        db_path.display()
    );

    let app = build_router(state);
    axum::serve(listener, app)
        .await
        .expect("serve zenvio-server");
}
