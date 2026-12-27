use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    A2aTask, ApprovalRequest, Conversation, DelegationRule, MessageEnvelope, OutboxItem, Principal,
    RelayConfigSummary, SyncCursor, SyncStatusSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProviderKind {
    OpenaiCompatible,
    Anthropic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigSummary {
    pub id: String,
    pub principal_id: String,
    pub provider_kind: LlmProviderKind,
    pub base_url: Option<String>,
    pub model_name: String,
    pub api_key_ref: String,
    pub has_api_key: bool,
    pub system_prompt: String,
    pub temperature: f64,
    pub is_default: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAgentConfigInput {
    pub principal_id: String,
    pub provider_kind: LlmProviderKind,
    pub base_url: Option<String>,
    pub model_name: String,
    pub system_prompt: String,
    pub temperature: f64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetApiKeyInput {
    pub principal_id: String,
    pub api_key: String,
}

impl fmt::Debug for SetApiKeyInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetApiKeyInput")
            .field("principal_id", &self.principal_id)
            .field("api_key", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteApiKeyInput {
    pub principal_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChatInput {
    pub conversation_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChatStartOutput {
    pub turn_id: String,
    pub user_message: MessageEnvelope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStreamEventKind {
    Started,
    Delta,
    Completed,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStreamEvent {
    pub turn_id: String,
    pub conversation_id: String,
    pub kind: AgentStreamEventKind,
    pub delta: Option<String>,
    pub message: Option<MessageEnvelope>,
    pub error: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpToolPolicy {
    RequireApproval,
    ReadOnlyAuto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerSummary {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command_or_url: String,
    pub default_tool_policy: McpToolPolicy,
    pub enabled: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchSnapshot {
    pub workspace_name: String,
    pub current_human: Principal,
    pub personal_agent: Principal,
    pub principals: Vec<Principal>,
    pub conversations: Vec<Conversation>,
    pub messages_by_conversation: BTreeMap<String, Vec<MessageEnvelope>>,
    pub approvals: Vec<ApprovalRequest>,
    pub delegation_rules: Vec<DelegationRule>,
    pub agent_config: Option<AgentConfigSummary>,
    pub mcp_servers: Vec<McpServerSummary>,
    pub sync_cursor: SyncCursor,
    pub outbox_pending_count: i64,
    pub relay_config: RelayConfigSummary,
    pub sync_status: SyncStatusSnapshot,
    pub active_tasks: Vec<A2aTask>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageInput {
    pub conversation_id: String,
    pub sender_principal_id: String,
    pub text: String,
    pub reply_to_message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageOutput {
    pub message: MessageEnvelope,
    pub outbox_item: OutboxItem,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecisionOutput {
    pub approval: ApprovalRequest,
    pub created_rule: Option<DelegationRule>,
    pub emitted_message: Option<MessageEnvelope>,
}
