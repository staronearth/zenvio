use std::net::SocketAddr;
use std::path::PathBuf;

use tracing_subscriber::EnvFilter;
use zenvio_server::{build_router, AppState};

fn parse_token_bindings() -> Result<Vec<(String, String)>, String> {
    // 1. Multi-principal token map: ZENVIO_PRINCIPAL_TOKENS="human_lin=tok1,human_chen=tok2"
    if let Ok(raw) = std::env::var("ZENVIO_PRINCIPAL_TOKENS") {
        let mut pairs = Vec::new();
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Some((principal_id, token)) = item.split_once('=') else {
                return Err(format!(
                    "invalid ZENVIO_PRINCIPAL_TOKENS entry '{item}'; expected principal_id=token"
                ));
            };
            let pid = principal_id.trim();
            let tok = token.trim();
            if pid.is_empty() || tok.is_empty() {
                return Err("ZENVIO_PRINCIPAL_TOKENS contains empty principal or token".to_string());
            }
            pairs.push((tok.to_string(), pid.to_string()));
        }
        if !pairs.is_empty() {
            return Ok(pairs);
        }
    }

    // 2. Explicit single-principal workspace token via env
    if let Ok(token) = std::env::var("ZENVIO_WORKSPACE_TOKEN") {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            let principal_id = std::env::var("ZENVIO_DEFAULT_PRINCIPAL_ID")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "human_lin".to_string());
            return Ok(vec![(trimmed.to_string(), principal_id)]);
        }
    }

    // 3. Explicit CLI --dev-token <token> (fail closed by default — never accept hardcoded secrets)
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--dev-token") {
        let token = args
            .get(pos + 1)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "--dev-token requires a non-empty token value".to_string())?;
        return Ok(vec![(token.to_string(), "human_lin".to_string())]);
    }

    Err(
        "Refusing to start zenvio-server without explicit auth configuration. \
         Set ZENVIO_PRINCIPAL_TOKENS (e.g. human_lin=tok1,human_chen=tok2), \
         ZENVIO_WORKSPACE_TOKEN, or pass --dev-token <token>."
            .to_string(),
    )
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let addr: SocketAddr = std::env::var("ZENVIO_BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8787".to_string())
        .parse()
        .expect("invalid ZENVIO_BIND_ADDR");

    let token_bindings = match parse_token_bindings() {
        Ok(bindings) => bindings,
        Err(msg) => {
            eprintln!("error: {msg}");
            std::process::exit(2);
        }
    };

    let db_path = PathBuf::from(
        std::env::var("ZENVIO_SERVER_DB").unwrap_or_else(|_| "zenvio-server.sqlite3".to_string()),
    );

    let state = AppState::open_with_tokens(&db_path, token_bindings)
        .expect("open zenvio-server sqlite");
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
