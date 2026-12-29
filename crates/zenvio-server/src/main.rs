use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;
use zenvio_core::{build_default_gateway, FileStore, ZenvioEngine};
use zenvio_server::build_router;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let bind_addr: SocketAddr = std::env::var("ZENVIO_BIND")
        .unwrap_or_else(|_| "127.0.0.1:3721".to_string())
        .parse()?;

    let data_dir = PathBuf::from(
        std::env::var("ZENVIO_DATA_DIR").unwrap_or_else(|_| "./data".to_string()),
    );

    let store = Arc::new(FileStore::new(&data_dir)?);
    let gateway = build_default_gateway();
    let engine = Arc::new(ZenvioEngine::with_store_and_gateway(store, gateway)?);

    let ui_dir = PathBuf::from("apps/zenvio-app/ui");
    let static_dir = if ui_dir.exists() { Some(ui_dir) } else { None };

    let app = build_router(engine.clone(), static_dir);

    tracing::info!(
        "Zenvio (静使) server listening on http://{} (data_dir={}, model_provider={})",
        bind_addr,
        data_dir.display(),
        engine.provider_name()
    );

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
