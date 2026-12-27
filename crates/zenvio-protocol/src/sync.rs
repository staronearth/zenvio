use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    Queued,
    InFlight,
    Acked,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxItem {
    pub id: String,
    pub client_msg_id: String,
    pub conversation_id: String,
    pub payload: Value,
    pub status: OutboxStatus,
    pub retry_count: i64,
    pub next_retry_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCursor {
    pub scope: String,
    pub last_seq: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncEventKind {
    MessageCreated,
    ConversationUpdated,
    ApprovalUpdated,
    PresenceChanged,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEvent {
    pub seq: i64,
    pub event_type: SyncEventKind,
    pub conversation_id: Option<String>,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPullResponse {
    pub events: Vec<SyncEvent>,
    pub next_seq: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WsClientFrame {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "message.send", rename_all = "camelCase")]
    MessageSend {
        client_msg_id: String,
        conversation_id: String,
        sender_principal_id: String,
        content: Value,
    },
    #[serde(rename = "ack.seq", rename_all = "camelCase")]
    AckSeq { seq: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WsServerFrame {
    #[serde(rename = "pong")]
    Pong,
    #[serde(rename = "message.ack", rename_all = "camelCase")]
    MessageAck {
        client_msg_id: String,
        server_msg_id: String,
        server_seq: i64,
    },
    #[serde(rename = "event")]
    Event(SyncEvent),
    #[serde(rename = "error")]
    Error { code: String, message: String },
}
