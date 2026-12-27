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
use tokio::sync::mpsc;
use uuid::Uuid;
use zenvio_protocol::{
    Conversation, CreateConversationInput, DirectorySnapshot, MessageType, Principal,
    RelayMessageAck, RelayMessageRequest, SyncEvent, SyncPullResponse, WsClientFrame,
    WsServerFrame,
};

use crate::store::{RelayStore, StoreError};

pub const DEFAULT_WORKSPACE_TOKEN: &str = "zenvio-dev-token";

struct ConnectedSession {
    principal_id: Option<String>,
    tx: mpsc::UnboundedSender<WsServerFrame>,
}

#[derive(Default)]
struct WsHub {
    sessions: Mutex<HashMap<String, ConnectedSession>>,
}

impl WsHub {
    fn register(
        &self,
        principal_id: Option<String>,
    ) -> (String, mpsc::UnboundedReceiver<WsServerFrame>) {
        let conn_id = format!("ws_{}", Uuid::now_v7());
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(conn_id.clone(), ConnectedSession { principal_id, tx });
        }
        (conn_id, rx)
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
                let should_deliver = match &session.principal_id {
                    None => true,
                    Some(pid) => member_ids.is_empty() || member_ids.iter().any(|m| m == pid),
                };
                if should_deliver && session.tx.send(frame.clone()).is_err() {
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
    workspace_token: Arc<String>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::in_memory_with_token(DEFAULT_WORKSPACE_TOKEN)
            .expect("initialize default in-memory zenvio-server")
    }
}

impl AppState {
    pub fn open(db_path: &Path, workspace_token: impl Into<String>) -> Result<Self, StoreError> {
        let store = RelayStore::open(db_path)?;
        Ok(Self {
            store: Arc::new(store),
            hub: Arc::new(WsHub::default()),
            workspace_token: Arc::new(workspace_token.into()),
        })
    }

    pub fn in_memory_with_token(workspace_token: impl Into<String>) -> Result<Self, StoreError> {
        let store = RelayStore::in_memory()?;
        Ok(Self {
            store: Arc::new(store),
            hub: Arc::new(WsHub::default()),
            workspace_token: Arc::new(workspace_token.into()),
        })
    }

    fn is_authorized(&self, headers: &HeaderMap, query_token: Option<&str>) -> bool {
        let bearer = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| raw.strip_prefix("Bearer "))
            .map(str::trim);

        let provided = bearer.or_else(|| query_token.map(str::trim));
        provided
            .map(|token| !token.is_empty() && token == self.workspace_token.as_str())
            .unwrap_or(false)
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

fn unauthorized_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized", "message": "missing or invalid workspace token" })),
    )
        .into_response()
}

fn store_error_response(err: StoreError) -> Response {
    let status = match err {
        StoreError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

async fn health_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        service: "zenvio-server".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn directory_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    match (
        state.store.list_principals(),
        state.store.list_conversations(),
    ) {
        (Ok(principals), Ok(conversations)) => Json(DirectorySnapshot {
            principals,
            conversations,
        })
        .into_response(),
        (Err(err), _) | (_, Err(err)) => store_error_response(err),
    }
}

async fn contacts_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    match state.store.list_principals() {
        Ok(principals) => Json::<Vec<Principal>>(principals).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn conversations_list_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    match state.store.list_conversations() {
        Ok(conversations) => Json::<Vec<Conversation>>(conversations).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn conversations_create_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CreateConversationInput>,
) -> Response {
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    match state.store.create_conversation(input) {
        Ok((conversation, maybe_event)) => {
            if let Some(event) = maybe_event {
                state.fan_out_event(&event);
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
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    match state.store.record_message(input) {
        Ok((ack, maybe_event)) => {
            if let Some(event) = maybe_event {
                state.fan_out_event(&event);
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
    if !state.is_authorized(&headers, None) {
        return unauthorized_response();
    }
    let cursor = query.cursor.or(query.after_seq).unwrap_or(0);
    match state.store.pull_events(cursor, query.limit) {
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
    if !state.is_authorized(&headers, query.token.as_deref()) {
        return unauthorized_response();
    }

    let ws = match ws {
        Ok(upgrade) => upgrade,
        Err(rejection) => return rejection.into_response(),
    };

    let principal_id = query.principal_id.or_else(|| {
        headers
            .get("x-zenvio-principal")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    });

    ws.on_upgrade(move |socket| handle_socket(socket, state, principal_id))
}

async fn handle_socket(mut socket: WebSocket, state: AppState, principal_id: Option<String>) {
    let (conn_id, mut rx) = state.hub.register(principal_id);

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
                                content,
                            }) => {
                                let req = RelayMessageRequest {
                                    client_msg_id: client_msg_id.clone(),
                                    conversation_id,
                                    sender_principal_id,
                                    on_behalf_of_human_id: None,
                                    reply_to_message_id: None,
                                    msg_type: MessageType::Text,
                                    content,
                                };
                                match state.store.record_message(req) {
                                    Ok((ack, maybe_event)) => {
                                        if let Some(event) = maybe_event {
                                            state.fan_out_event(&event);
                                        }
                                        Some(WsServerFrame::MessageAck {
                                            client_msg_id: ack.client_msg_id,
                                            server_msg_id: ack.server_msg_id,
                                            server_seq: ack.server_seq,
                                        })
                                    }
                                    Err(err) => Some(WsServerFrame::Error {
                                        code: "message_failed".to_string(),
                                        message: err.to_string(),
                                    }),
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
    use zenvio_protocol::{ConversationKind, SyncEventKind};

    use super::*;

    const TEST_TOKEN: &str = "test-workspace-token-m3";

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = build_router(AppState::in_memory_with_token(TEST_TOKEN).expect("state"));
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
    async fn auth_rejects_missing_and_invalid_tokens_on_rest_and_ws() {
        let app = build_router(AppState::in_memory_with_token(TEST_TOKEN).expect("state"));

        // Missing token on REST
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

        // Wrong token on REST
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

        // Missing token on WS upgrade
        let bad_ws = app
            .oneshot(
                Request::builder()
                    .uri("/ws?principal_id=human_lin")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bad_ws.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn relay_message_is_idempotent_and_sync_pulls_incrementally_with_cursor() {
        let state = AppState::in_memory_with_token(TEST_TOKEN).expect("state");
        let app = build_router(state);
        let auth = format!("Bearer {TEST_TOKEN}");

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

        // Pulling with cursor=1 returns empty delta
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
    async fn two_clients_receive_realtime_ws_fanout_and_clean_disconnect() {
        let state = AppState::in_memory_with_token(TEST_TOKEN).expect("state");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let app = build_router(state.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let connect_ws = |principal: &str| {
            let url = format!("ws://{addr}/ws?principal_id={principal}");
            let mut req = url.into_client_request().expect("ws req");
            req.headers_mut().insert(
                "authorization",
                format!("Bearer {TEST_TOKEN}").parse().expect("header"),
            );
            tokio_tungstenite::connect_async(req)
        };

        let (mut ws_lin, _) = connect_ws("human_lin").await.expect("connect lin");
        let (mut ws_chen, _) = connect_ws("human_chen").await.expect("connect chen");

        // Create a group conversation including both humans via store + fan-out
        let (conv, maybe_ev) = state
            .store
            .create_conversation(CreateConversationInput {
                id: Some("conv_ws_test".to_string()),
                kind: ConversationKind::Group,
                title: "M3 实时测试群".to_string(),
                created_by: "human_lin".to_string(),
                member_ids: vec!["human_lin".to_string(), "human_chen".to_string()],
            })
            .expect("create conv");
        if let Some(ev) = maybe_ev {
            state.fan_out_event(&ev);
        }

        // Both clients receive ConversationCreated event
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

        // Cleanly disconnect Chen and verify Lin still gets Pong
        let _ = ws_chen.close(None).await;
        ws_lin
            .send(TungMessage::Text(
                serde_json::to_string(&WsClientFrame::Ping)
                    .expect("ping")
                    .into(),
            ))
            .await
            .expect("send ping");

        // Drain event/ack frames until Pong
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
