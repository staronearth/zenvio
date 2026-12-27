pub mod store;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::ws::{rejection::WebSocketUpgradeRejection, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;
use uuid::Uuid;
use zenvio_protocol::{
    Conversation, CreateConversationInput, DirectorySnapshot, Principal, RelayMessageAck,
    RelayMessageRequest, SyncEvent, SyncPullResponse, WsClientFrame, WsServerFrame,
};

use crate::store::{AuthPrincipal, RelayStore, StoreError};

const MAX_WS_CONNECTIONS: usize = 1024;
const WS_CLIENT_CHANNEL_CAPACITY: usize = 256;
const WS_MAX_MESSAGE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
struct TokenBinding {
    token: String,
    principal: AuthPrincipal,
}

struct ConnectedSession {
    principal_ids: Vec<String>,
    tx: mpsc::Sender<WsServerFrame>,
}

#[derive(Default)]
struct WsHub {
    sessions: Mutex<HashMap<String, ConnectedSession>>,
}

impl WsHub {
    fn register(
        &self,
        principal_ids: Vec<String>,
    ) -> Result<(String, mpsc::Receiver<WsServerFrame>), &'static str> {
        let mut guard = self.sessions.lock().map_err(|_| "hub_lock_poisoned")?;
        if guard.len() >= MAX_WS_CONNECTIONS {
            return Err("too_many_connections");
        }
        let conn_id = format!("ws_{}", Uuid::now_v7());
        let (tx, rx) = mpsc::channel(WS_CLIENT_CHANNEL_CAPACITY);
        guard.insert(conn_id.clone(), ConnectedSession { principal_ids, tx });
        Ok((conn_id, rx))
    }

    fn unregister(&self, conn_id: &str) {
        if let Ok(mut guard) = self.sessions.lock() {
            guard.remove(conn_id);
        }
    }

    fn broadcast_to_members(&self, member_ids: &[String], event: &SyncEvent) {
        let frame = WsServerFrame::Event(event.clone());
        let mut stale = Vec::new();

        if let Ok(mut guard) = self.sessions.lock() {
            for (conn_id, session) in guard.iter() {
                let should_deliver = event.conversation_id.is_none()
                    || member_ids
                        .iter()
                        .any(|m| session.principal_ids.iter().any(|p| p == m));
                if should_deliver && session.tx.try_send(frame.clone()).is_err() {
                    // Disconnect slow or closed consumers cleanly
                    stale.push(conn_id.clone());
                }
            }
            for conn_id in stale {
                guard.remove(&conn_id);
            }
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    store: Arc<RelayStore>,
    hub: Arc<WsHub>,
    tokens: Arc<Vec<TokenBinding>>,
}

impl AppState {
    pub fn open_with_tokens(
        db_path: &Path,
        token_pairs: Vec<(String, String)>,
    ) -> Result<Self, StoreError> {
        let store = RelayStore::open(db_path)?;
        Self::from_store_and_tokens(store, token_pairs)
    }

    pub fn in_memory_with_tokens(token_pairs: Vec<(String, String)>) -> Result<Self, StoreError> {
        let store = RelayStore::in_memory()?;
        Self::from_store_and_tokens(store, token_pairs)
    }

    pub fn open(db_path: &Path, workspace_token: impl Into<String>) -> Result<Self, StoreError> {
        Self::open_with_tokens(
            db_path,
            vec![(workspace_token.into(), "human_lin".to_string())],
        )
    }

    pub fn in_memory_with_token(workspace_token: impl Into<String>) -> Result<Self, StoreError> {
        Self::in_memory_with_tokens(vec![(workspace_token.into(), "human_lin".to_string())])
    }

    fn from_store_and_tokens(
        store: RelayStore,
        token_pairs: Vec<(String, String)>,
    ) -> Result<Self, StoreError> {
        if token_pairs.is_empty() {
            return Err(StoreError::InvalidInput(
                "at least one principal bearer token must be configured".to_string(),
            ));
        }

        let mut bindings = Vec::with_capacity(token_pairs.len());
        for (raw_token, raw_human_id) in token_pairs {
            let token = raw_token.trim().to_string();
            let human_id = raw_human_id.trim().to_string();
            if token.is_empty() || human_id.is_empty() {
                return Err(StoreError::InvalidInput(
                    "token and principal id must be non-empty".to_string(),
                ));
            }
            let principal = store.resolve_auth_principal(&human_id)?;
            bindings.push(TokenBinding { token, principal });
        }

        Ok(Self {
            store: Arc::new(store),
            hub: Arc::new(WsHub::default()),
            tokens: Arc::new(bindings),
        })
    }

    fn authenticate(&self, headers: &HeaderMap) -> Option<AuthPrincipal> {
        let provided = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| raw.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())?;

        // Iterate through all bindings without short-circuiting so comparison timing
        // does not reveal which token matched.
        let mut matched: Option<AuthPrincipal> = None;
        for binding in self.tokens.iter() {
            if constant_time_str_eq(provided, &binding.token) {
                matched = Some(binding.principal.clone());
            }
        }
        matched
    }

    fn fan_out_event(&self, event: &SyncEvent) {
        let members = event
            .conversation_id
            .as_deref()
            .and_then(|cid| self.store.conversation_member_ids(cid).ok())
            .unwrap_or_default();
        self.hub.broadcast_to_members(&members, event);
    }
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len() != b_bytes.len() {
        return false;
    }
    bool::from(a_bytes.ct_eq(b_bytes))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub service: String,
    pub version: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SyncQuery {
    pub cursor: Option<i64>,
    pub after_seq: Option<i64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    200
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct WsQuery {
    pub token: Option<String>,
    #[allow(dead_code)]
    pub principal_id: Option<String>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/api/v1/directory", get(directory_handler))
        .route("/api/v1/contacts", get(contacts_handler))
        .route(
            "/api/v1/conversations",
            get(conversations_list_handler).post(conversations_create_handler),
        )
        .route("/api/v1/messages", post(relay_message_handler))
        .route("/api/v1/sync", get(sync_pull_handler))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

fn unauthorized_response(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized", "message": message })),
    )
        .into_response()
}

fn store_error_response(err: StoreError) -> Response {
    match err {
        StoreError::InvalidInput(msg) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        StoreError::Forbidden(msg) => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response()
        }
        StoreError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": msg }))).into_response()
        }
        other => {
            tracing::error!(error = %other, "zenvio-server internal store error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "internal server error" })),
            )
                .into_response()
        }
    }
}

async fn run_blocking_store<T, F>(f: F) -> Result<T, StoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, StoreError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| StoreError::LockPoisoned)?
}

async fn health_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        service: "zenvio-server".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn directory_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };
    let store = state.store.clone();
    match run_blocking_store(move || {
        let principals = store.list_principals()?;
        let conversations = store.list_conversations_for_caller(&caller)?;
        Ok(DirectorySnapshot {
            principals,
            conversations,
        })
    })
    .await
    {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn contacts_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state.authenticate(&headers).is_none() {
        return unauthorized_response("missing or invalid bearer token");
    }
    let store = state.store.clone();
    match run_blocking_store(move || store.list_principals()).await {
        Ok(principals) => Json::<Vec<Principal>>(principals).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn conversations_list_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };
    let store = state.store.clone();
    match run_blocking_store(move || store.list_conversations_for_caller(&caller)).await {
        Ok(conversations) => Json::<Vec<Conversation>>(conversations).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn conversations_create_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CreateConversationInput>,
) -> Response {
    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };
    let store = state.store.clone();
    match run_blocking_store(move || store.create_conversation_for_caller(&caller, input)).await {
        Ok((conversation, maybe_event)) => {
            if let Some(event) = maybe_event {
                let state_for_fanout = state.clone();
                let _ = tokio::task::spawn_blocking(move || state_for_fanout.fan_out_event(&event))
                    .await;
            }
            (StatusCode::OK, Json(conversation)).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

async fn relay_message_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<RelayMessageRequest>,
) -> Response {
    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };
    let store = state.store.clone();
    match run_blocking_store(move || store.record_message_for_caller(&caller, input)).await {
        Ok((ack, maybe_event)) => {
            if let Some(event) = maybe_event {
                let state_for_fanout = state.clone();
                let _ = tokio::task::spawn_blocking(move || state_for_fanout.fan_out_event(&event))
                    .await;
            }
            (StatusCode::OK, Json::<RelayMessageAck>(ack)).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

async fn sync_pull_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SyncQuery>,
) -> Response {
    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };
    let cursor = query.cursor.or(query.after_seq).unwrap_or(0);
    let limit = query.limit;
    let store = state.store.clone();
    match run_blocking_store(move || store.pull_events_for_caller(&caller, cursor, limit)).await {
        Ok(resp) => Json::<SyncPullResponse>(resp).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn ws_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    // Reject query-string tokens to avoid leaking bearer secrets into logs/proxies.
    if query.token.is_some() {
        return unauthorized_response(
            "query token authentication is disabled; use Authorization: Bearer header",
        );
    }

    let Some(caller) = state.authenticate(&headers) else {
        return unauthorized_response("missing or invalid bearer token");
    };

    let ws = match ws {
        Ok(upgrade) => upgrade,
        Err(rejection) => return rejection.into_response(),
    };

    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, state, caller))
}

async fn handle_socket(mut socket: WebSocket, state: AppState, caller: AuthPrincipal) {
    let Ok((conn_id, mut rx)) = state.hub.register(caller.member_ids()) else {
        let err_frame = WsServerFrame::Error {
            code: "too_many_connections".to_string(),
            message: "server WebSocket connection limit reached".to_string(),
        };
        if let Ok(encoded) = serde_json::to_string(&err_frame) {
            let _ = socket.send(Message::Text(encoded.into())).await;
        }
        return;
    };

    loop {
        tokio::select! {
            outgoing = rx.recv() => {
                let Some(frame) = outgoing else {
                    break;
                };
                let Ok(encoded) = serde_json::to_string(&frame) else {
                    continue;
                };
                if socket.send(Message::Text(encoded.into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                let Some(Ok(msg)) = incoming else {
                    break;
                };
                match msg {
                    Message::Text(text) => {
                        let reply = match serde_json::from_str::<WsClientFrame>(&text) {
                            Ok(WsClientFrame::Ping) => Some(WsServerFrame::Pong),
                            Ok(WsClientFrame::MessageSend {
                                client_msg_id,
                                conversation_id,
                                sender_principal_id,
                                on_behalf_of_human_id,
                                reply_to_message_id,
                                msg_type,
                                content,
                            }) => {
                                let req = RelayMessageRequest {
                                    client_msg_id: client_msg_id.clone(),
                                    conversation_id,
                                    sender_principal_id,
                                    on_behalf_of_human_id,
                                    reply_to_message_id,
                                    msg_type,
                                    content,
                                };
                                let store = state.store.clone();
                                let caller_clone = caller.clone();
                                match run_blocking_store(move || {
                                    store.record_message_for_caller(&caller_clone, req)
                                }).await {
                                    Ok((ack, maybe_event)) => {
                                        if let Some(event) = maybe_event {
                                            let state_for_fanout = state.clone();
                                            let _ = tokio::task::spawn_blocking(move || {
                                                state_for_fanout.fan_out_event(&event)
                                            }).await;
                                        }
                                        Some(WsServerFrame::MessageAck {
                                            client_msg_id: ack.client_msg_id,
                                            server_msg_id: ack.server_msg_id,
                                            server_seq: ack.server_seq,
                                        })
                                    }
                                    Err(StoreError::Forbidden(msg)) => Some(WsServerFrame::Error {
                                        code: "forbidden".to_string(),
                                        message: msg,
                                    }),
                                    Err(StoreError::NotFound(msg)) => Some(WsServerFrame::Error {
                                        code: "not_found".to_string(),
                                        message: msg,
                                    }),
                                    Err(StoreError::InvalidInput(msg)) => Some(WsServerFrame::Error {
                                        code: "invalid_request".to_string(),
                                        message: msg,
                                    }),
                                    Err(other) => {
                                        tracing::error!(error = %other, "ws message_send internal error");
                                        Some(WsServerFrame::Error {
                                            code: "internal_error".to_string(),
                                            message: "internal server error".to_string(),
                                        })
                                    }
                                }
                            }
                            Ok(WsClientFrame::AckSeq { .. }) => None,
                            Err(err) => Some(WsServerFrame::Error {
                                code: "invalid_frame".to_string(),
                                message: err.to_string(),
                            }),
                        };

                        if let Some(frame) = reply {
                            if let Ok(encoded) = serde_json::to_string(&frame) {
                                if socket.send(Message::Text(encoded.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }

    state.hub.unregister(&conn_id);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message as TungMessage;
    use tower::ServiceExt;
    use zenvio_protocol::{ConversationKind, MessageType, SyncEventKind};

    use super::*;

    const LIN_TOKEN: &str = "tok-lin-secret-m3";
    const CHEN_TOKEN: &str = "tok-chen-secret-m3";
    const SHEN_TOKEN: &str = "tok-shen-secret-m3";

    fn multi_user_state() -> AppState {
        AppState::in_memory_with_tokens(vec![
            (LIN_TOKEN.to_string(), "human_lin".to_string()),
            (CHEN_TOKEN.to_string(), "human_chen".to_string()),
            (SHEN_TOKEN.to_string(), "human_shen".to_string()),
        ])
        .expect("multi-user state")
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = build_router(multi_user_state());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("send request");

        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        let parsed: HealthResponse = serde_json::from_slice(&bytes).expect("parse health");
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.service, "zenvio-server");
    }

    #[tokio::test]
    async fn auth_rejects_missing_invalid_and_ws_query_tokens() {
        let app = build_router(multi_user_state());

        let no_auth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync?cursor=0")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(no_auth.status(), StatusCode::UNAUTHORIZED);

        let bad_auth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/contacts")
                    .header("authorization", "Bearer wrong-token")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bad_auth.status(), StatusCode::UNAUTHORIZED);

        // Even with a valid token in query param, /ws must reject ?token=
        let query_token_ws = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/ws?token={LIN_TOKEN}"))
                    .header("authorization", format!("Bearer {LIN_TOKEN}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(query_token_ws.status(), StatusCode::UNAUTHORIZED);

        // Empty token configuration is rejected
        assert!(AppState::in_memory_with_token("   ").is_err());
    }

    #[tokio::test]
    async fn cross_user_dm_idor_rejected_on_sync_conversations_and_messages() {
        let app = build_router(multi_user_state());

        // Lin sends a private DM message in conv_dm_chen (members: human_lin, human_chen — NOT human_shen)
        let dm_body = json!({
            "clientMsgId": "cmsg_private_dm_1",
            "conversationId": "conv_dm_chen",
            "senderPrincipalId": "human_lin",
            "content": { "text": "仅林岚与陈序可见的私密单聊" }
        })
        .to_string();
        let sent = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {LIN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(dm_body))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(sent.status(), StatusCode::OK);

        // Shen lists conversations -> must NOT see conv_dm_chen
        let shen_convs = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/conversations")
                    .header("authorization", format!("Bearer {SHEN_TOKEN}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(shen_convs.status(), StatusCode::OK);
        let convs: Vec<Conversation> = serde_json::from_slice(
            &to_bytes(shen_convs.into_body(), usize::MAX)
                .await
                .expect("bytes"),
        )
        .expect("parse convs");
        assert!(
            convs.iter().all(|c| c.id != "conv_dm_chen"),
            "non-member must not see private DM in conversation list"
        );

        // Shen pulls sync -> must NOT see Lin's private DM event
        let shen_sync = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync?cursor=0&limit=50")
                    .header("authorization", format!("Bearer {SHEN_TOKEN}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(shen_sync.status(), StatusCode::OK);
        let synced: SyncPullResponse = serde_json::from_slice(
            &to_bytes(shen_sync.into_body(), usize::MAX)
                .await
                .expect("bytes"),
        )
        .expect("parse sync");
        assert!(
            synced.events.is_empty(),
            "non-member must not receive private DM events on /api/v1/sync"
        );

        // Shen tries to post into conv_dm_chen -> 403 Forbidden
        let inject_dm = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {SHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "clientMsgId": "cmsg_shen_inject",
                            "conversationId": "conv_dm_chen",
                            "senderPrincipalId": "human_shen",
                            "content": { "text": "越权注入" }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(inject_dm.status(), StatusCode::FORBIDDEN);

        // Shen tries to probe existing conv_dm_chen via POST /api/v1/conversations -> 403 Forbidden
        let probe_dm = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/conversations")
                    .header("authorization", format!("Bearer {SHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "id": "conv_dm_chen",
                            "kind": "group",
                            "title": "probe",
                            "createdBy": "human_shen",
                            "memberIds": ["human_shen"]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(probe_dm.status(), StatusCode::FORBIDDEN);

        // Posting to a nonexistent conversation must return 404 (no implicit auto-create!)
        let missing_conv = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {LIN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "clientMsgId": "cmsg_missing_conv",
                            "conversationId": "conv_does_not_exist",
                            "senderPrincipalId": "human_lin",
                            "content": { "text": "不应自动建群" }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(missing_conv.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn sender_spoofing_and_forged_created_by_rejected_with_403() {
        let app = build_router(multi_user_state());

        // Chen tries to spoof human_lin in conv_group_rnd -> 403
        let spoof_human = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {CHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "clientMsgId": "cmsg_spoof_1",
                            "conversationId": "conv_group_rnd",
                            "senderPrincipalId": "human_lin",
                            "content": { "text": "冒充林岚" }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(spoof_human.status(), StatusCode::FORBIDDEN);

        // Chen tries to spoof agent_lin -> 403
        let spoof_agent = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {CHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "clientMsgId": "cmsg_spoof_2",
                            "conversationId": "conv_group_rnd",
                            "senderPrincipalId": "agent_lin",
                            "content": { "text": "冒充静使林岚" }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(spoof_agent.status(), StatusCode::FORBIDDEN);

        // Chen CAN send as their own personal_agent (agent_chen)
        let own_agent = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", format!("Bearer {CHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "clientMsgId": "cmsg_own_agent",
                            "conversationId": "conv_group_rnd",
                            "senderPrincipalId": "agent_chen",
                            "content": { "text": "陈序的静使发言" }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(own_agent.status(), StatusCode::OK);

        // Chen tries to forge createdBy = human_lin when creating a conversation -> 403
        let forged_create = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/conversations")
                    .header("authorization", format!("Bearer {CHEN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "kind": "group",
                            "title": "伪造创建者群",
                            "createdBy": "human_lin",
                            "memberIds": ["human_chen"]
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(forged_create.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn relay_message_is_idempotent_and_sync_pulls_incrementally_with_cursor() {
        let app = build_router(multi_user_state());
        let auth = format!("Bearer {LIN_TOKEN}");

        let body = json!({
            "clientMsgId": "cmsg_dedup_1",
            "conversationId": "conv_group_rnd",
            "senderPrincipalId": "human_lin",
            "content": { "text": "同步测试消息" }
        })
        .to_string();

        let first = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", &auth)
                    .header("content-type", "application/json")
                    .body(Body::from(body.clone()))
                    .expect("build first"),
            )
            .await
            .expect("first post");
        assert_eq!(first.status(), StatusCode::OK);
        let first_ack: RelayMessageAck = serde_json::from_slice(
            &to_bytes(first.into_body(), usize::MAX)
                .await
                .expect("first bytes"),
        )
        .expect("parse first ack");

        let duplicate = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/messages")
                    .header("authorization", &auth)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("build dup"),
            )
            .await
            .expect("dup post");
        let dup_ack: RelayMessageAck = serde_json::from_slice(
            &to_bytes(duplicate.into_body(), usize::MAX)
                .await
                .expect("dup bytes"),
        )
        .expect("parse dup ack");

        assert_eq!(first_ack.server_seq, 1);
        assert_eq!(first_ack.server_msg_id, dup_ack.server_msg_id);
        assert_eq!(first_ack.server_seq, dup_ack.server_seq);

        let pull = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync?cursor=0&limit=50")
                    .header("authorization", &auth)
                    .body(Body::empty())
                    .expect("build sync"),
            )
            .await
            .expect("sync get");
        assert_eq!(pull.status(), StatusCode::OK);
        let synced: SyncPullResponse = serde_json::from_slice(
            &to_bytes(pull.into_body(), usize::MAX)
                .await
                .expect("sync bytes"),
        )
        .expect("parse sync");

        assert_eq!(synced.events.len(), 1);
        assert_eq!(synced.next_seq, 1);
        assert!(!synced.has_more);

        let empty_pull = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync?cursor=1&limit=50")
                    .header("authorization", &auth)
                    .body(Body::empty())
                    .expect("build sync 2"),
            )
            .await
            .expect("sync get 2");
        let synced2: SyncPullResponse = serde_json::from_slice(
            &to_bytes(empty_pull.into_body(), usize::MAX)
                .await
                .expect("sync bytes 2"),
        )
        .expect("parse sync 2");
        assert!(synced2.events.is_empty());
        assert_eq!(synced2.next_seq, 1);
    }

    #[tokio::test]
    async fn two_clients_receive_realtime_ws_fanout_and_non_member_is_isolated() {
        let state = multi_user_state();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let app = build_router(state.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let connect_ws = |token: &str| {
            let url = format!("ws://{addr}/ws");
            let mut req = url.into_client_request().expect("ws req");
            req.headers_mut().insert(
                "authorization",
                format!("Bearer {token}").parse().expect("header"),
            );
            tokio_tungstenite::connect_async(req)
        };

        let (mut ws_lin, _) = connect_ws(LIN_TOKEN).await.expect("connect lin");
        let (mut ws_chen, _) = connect_ws(CHEN_TOKEN).await.expect("connect chen");
        let (mut ws_shen, _) = connect_ws(SHEN_TOKEN).await.expect("connect shen");

        let caller_lin = state
            .store
            .resolve_auth_principal("human_lin")
            .expect("caller lin");
        let (conv, maybe_ev) = state
            .store
            .create_conversation_for_caller(
                &caller_lin,
                CreateConversationInput {
                    id: Some("conv_ws_test".to_string()),
                    kind: ConversationKind::Group,
                    title: "M3 实时测试群".to_string(),
                    created_by: "human_lin".to_string(),
                    member_ids: vec!["human_lin".to_string(), "human_chen".to_string()],
                },
            )
            .expect("create conv");
        if let Some(ev) = maybe_ev {
            state.fan_out_event(&ev);
        }

        // Chen receives ConversationCreated event
        let ev_chen = tokio::time::timeout(Duration::from_secs(2), ws_chen.next())
            .await
            .expect("timeout chen")
            .expect("stream item")
            .expect("ws msg");
        let parsed_ev: WsServerFrame =
            serde_json::from_str(ev_chen.to_text().expect("text")).expect("parse frame");
        match parsed_ev {
            WsServerFrame::Event(ev) => {
                assert_eq!(ev.event_type, SyncEventKind::ConversationCreated);
                assert_eq!(ev.conversation_id.as_deref(), Some(conv.id.as_str()));
            }
            other => panic!("expected Event frame, got {other:?}"),
        }

        // Drain ConversationCreated on lin
        let _ = tokio::time::timeout(Duration::from_secs(2), ws_lin.next())
            .await
            .expect("timeout lin conv");

        // Lin sends a message over WS
        let send_frame = WsClientFrame::MessageSend {
            client_msg_id: "cmsg_ws_live_1".to_string(),
            conversation_id: conv.id.clone(),
            sender_principal_id: "human_lin".to_string(),
            on_behalf_of_human_id: None,
            reply_to_message_id: None,
            msg_type: MessageType::Text,
            content: json!({ "text": "实时推送测试" }),
        };
        ws_lin
            .send(TungMessage::Text(
                serde_json::to_string(&send_frame).expect("encode").into(),
            ))
            .await
            .expect("send ws");

        // Chen receives MessageCreated in real time
        let pushed_to_chen = tokio::time::timeout(Duration::from_secs(2), ws_chen.next())
            .await
            .expect("timeout push chen")
            .expect("chen item")
            .expect("chen ws ok");
        let pushed_frame: WsServerFrame =
            serde_json::from_str(pushed_to_chen.to_text().expect("text")).expect("parse");
        match pushed_frame {
            WsServerFrame::Event(ev) => {
                assert_eq!(ev.event_type, SyncEventKind::MessageCreated);
                assert_eq!(ev.seq, 2);
            }
            other => panic!("expected MessageCreated event, got {other:?}"),
        }

        // Shen (not a member of conv_ws_test) must receive NOTHING
        let shen_recv = tokio::time::timeout(Duration::from_millis(250), ws_shen.next()).await;
        assert!(
            shen_recv.is_err(),
            "non-member WS client must not receive private group events"
        );

        // Cleanly disconnect Chen and verify Lin still gets Pong
        let _ = ws_chen.close(None).await;
        let _ = ws_shen.close(None).await;
        ws_lin
            .send(TungMessage::Text(
                serde_json::to_string(&WsClientFrame::Ping)
                    .expect("ping")
                    .into(),
            ))
            .await
            .expect("send ping");

        let mut got_pong = false;
        for _ in 0..4 {
            if let Ok(Some(Ok(msg))) =
                tokio::time::timeout(Duration::from_secs(2), ws_lin.next()).await
            {
                if let Ok(WsServerFrame::Pong) =
                    serde_json::from_str::<WsServerFrame>(msg.to_text().unwrap_or(""))
                {
                    got_pong = true;
                    break;
                }
            }
        }
        assert!(got_pong, "expected Pong after peer disconnect");
    }
}
