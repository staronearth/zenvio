use std::net::SocketAddr;

use tracing_subscriber::EnvFilter;
use zenvio_server::{build_router, AppState};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let addr: SocketAddr = std::env::var("ZENVIO_BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8787".to_string())
        .parse()
        .expect("invalid ZENVIO_BIND_ADDR");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("bind zenvio-server listener");
    tracing::info!("zenvio-server listening on http://{addr}");

    let app = build_router(AppState::default());
    axum::serve(listener, app)
        .await
        .expect("serve zenvio-server");
}
