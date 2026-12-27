use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
use zenvio_protocol::{
    SyncEvent, SyncEventKind, SyncPullResponse, WsClientFrame, WsServerFrame,
};

#[derive(Debug, Default)]
struct RelayStore {
    next_seq: i64,
    events: Vec<SyncEvent>,
    idempotency: HashMap<(String, String), (String, i64)>,
}

#[derive(Clone, Default)]
pub struct AppState {
    store: Arc<Mutex<RelayStore>>,
}

impl AppState {
    pub fn record_message(
        &self,
        sender_principal_id: String,
        client_msg_id: String,
        conversation_id: String,
        content: Value,
    ) -> (String, i64) {
        let mut store = self.store.lock().expect("relay store poisoned");
        let key = (sender_principal_id.clone(), client_msg_id.clone());
        if let Some(existing) = store.idempotency.get(&key) {
            return existing.clone();
        }

        store.next_seq += 1;
        let seq = store.next_seq;
        let server_msg_id = format!("smsg_{}", Uuid::now_v7());
        let event = SyncEvent {
            seq,
            event_type: SyncEventKind::MessageCreated,
            conversation_id: Some(conversation_id.clone()),
            payload: json!({
                "serverMsgId": server_msg_id,
                "clientMsgId": client_msg_id,
                "conversationId": conversation_id,
                "senderPrincipalId": sender_principal_id,
                "content": content,
            }),
            created_at: Utc::now().to_rfc3339(),
        };
        store.events.push(event);
        store
            .idempotency
            .insert(key, (server_msg_id.clone(), seq));
        (server_msg_id, seq)
    }

    pub fn pull_events(&self, after_seq: i64, limit: usize) -> SyncPullResponse {
        let store = self.store.lock().expect("relay store poisoned");
        let capped_limit = limit.clamp(1, 500);
        let matching: Vec<SyncEvent> = store
            .events
            .iter()
            .filter(|e| e.seq > after_seq)
            .cloned()
            .collect();

        let has_more = matching.len() > capped_limit;
        let events: Vec<SyncEvent> = matching.into_iter().take(capped_limit).collect();
        let next_seq = events.last().map(|e| e.seq).unwrap_or(after_seq);

        SyncPullResponse {
            events,
            next_seq,
            has_more,
        }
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
    #[serde(default)]
    pub after_seq: i64,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    200
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayMessageInput {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub sender_principal_id: String,
    pub content: Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayMessageAck {
    pub client_msg_id: String,
    pub server_msg_id: String,
    pub server_seq: i64,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/api/v1/sync", get(sync_pull_handler))
        .route("/api/v1/messages", post(relay_message_handler))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

async fn health_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        service: "zenvio-server".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn sync_pull_handler(
    State(state): State<AppState>,
    Query(query): Query<SyncQuery>,
) -> Json<SyncPullResponse> {
    Json(state.pull_events(query.after_seq, query.limit))
}

async fn relay_message_handler(
    State(state): State<AppState>,
    Json(input): Json<RelayMessageInput>,
) -> (StatusCode, Json<RelayMessageAck>) {
    let (server_msg_id, server_seq) = state.record_message(
        input.sender_principal_id,
        input.client_msg_id.clone(),
        input.conversation_id,
        input.content,
    );
    (
        StatusCode::OK,
        Json(RelayMessageAck {
            client_msg_id: input.client_msg_id,
            server_msg_id,
            server_seq,
        }),
    )
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: AppState) {
    while let Some(Ok(msg)) = socket.recv().await {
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
                        let (server_msg_id, server_seq) = state.record_message(
                            sender_principal_id,
                            client_msg_id.clone(),
                            conversation_id,
                            content,
                        );
                        Some(WsServerFrame::MessageAck {
                            client_msg_id,
                            server_msg_id,
                            server_seq,
                        })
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

#[cfg(test)]
mod tests {
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = build_router(AppState::default());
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
    async fn relay_message_is_idempotent_and_sync_pulls_incrementally() {
        let state = AppState::default();
        let app = build_router(state);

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
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync?after_seq=0&limit=50")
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
    }
}
