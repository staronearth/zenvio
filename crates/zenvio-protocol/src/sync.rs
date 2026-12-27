use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Conversation, ConversationKind, MessageType, Principal};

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
    PrincipalUpserted,
    ConversationCreated,
    ConversationUpdated,
    MessageCreated,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayConnectionState {
    Offline,
    Connecting,
    Connected,
    Reconnecting,
    AuthFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayConfigSummary {
    pub server_url: String,
    pub token_ref: String,
    pub has_token: bool,
    pub auto_connect: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRelayConfigInput {
    pub server_url: String,
    pub auto_connect: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetRelayTokenInput {
    pub token: String,
}

impl fmt::Debug for SetRelayTokenInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetRelayTokenInput")
            .field("token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusSnapshot {
    pub state: RelayConnectionState,
    pub server_url: String,
    pub last_seq: i64,
    pub outbox_pending_count: i64,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateConversationInput {
    pub id: Option<String>,
    pub kind: ConversationKind,
    pub title: String,
    pub created_by: String,
    pub member_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayMessageRequest {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub sender_principal_id: String,
    #[serde(default)]
    pub on_behalf_of_human_id: Option<String>,
    #[serde(default)]
    pub reply_to_message_id: Option<String>,
    #[serde(default = "default_message_type")]
    pub msg_type: MessageType,
    pub content: Value,
}

fn default_message_type() -> MessageType {
    MessageType::Text
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayMessageAck {
    pub client_msg_id: String,
    pub server_msg_id: String,
    pub server_seq: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectorySnapshot {
    pub principals: Vec<Principal>,
    pub conversations: Vec<Conversation>,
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
        #[serde(default)]
        on_behalf_of_human_id: Option<String>,
        #[serde(default)]
        reply_to_message_id: Option<String>,
        #[serde(default = "default_message_type")]
        msg_type: MessageType,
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
