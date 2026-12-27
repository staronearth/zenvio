use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ApprovalRequest, MessageEnvelope};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2aTaskStatus {
    Submitted,
    Working,
    WaitingApproval,
    InputRequired,
    Completed,
    Rejected,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilityCard {
    pub agent_id: String,
    pub name: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub protocol_version: String,
    pub local_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aMessage {
    pub id: String,
    pub task_id: String,
    pub from_agent_id: String,
    pub to_agent_id: String,
    pub summary: String,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aTask {
    pub id: String,
    pub initiator_principal_id: String,
    pub target_agent_id: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    pub title: String,
    pub status: A2aTaskStatus,
    #[serde(default)]
    pub summary: Option<String>,
    pub approval_request_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aDelegateInput {
    pub target_conversation_id: String,
    pub target_agent_id: String,
    pub instruction: String,
    #[serde(default)]
    pub draft_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aDelegateOutput {
    pub task: A2aTask,
    pub approval: Option<ApprovalRequest>,
    pub emitted_message: Option<MessageEnvelope>,
    pub auto_approved: bool,
}
