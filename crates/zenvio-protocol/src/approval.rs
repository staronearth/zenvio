use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::MessageEnvelope;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalActionType {
    SendMessage,
    McpToolCall,
    A2aDelegate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    EditedApproved,
    Rejected,
    AutoApproved,
    Expired,
    Executed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecisionKind {
    Approve,
    EditAndSend,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub conversation_id: String,
    pub message_id: Option<String>,
    pub agent_principal_id: String,
    pub action_type: ApprovalActionType,
    pub target_summary: String,
    pub payload: Value,
    pub edited_payload: Option<Value>,
    #[serde(default)]
    pub execution_result: Option<Value>,
    pub rationale: String,
    pub status: ApprovalStatus,
    pub matched_rule_id: Option<String>,
    pub decided_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecisionInput {
    pub approval_id: String,
    pub decision: ApprovalDecisionKind,
    pub edited_payload: Option<Value>,
    pub remember_rule: bool,
    pub rule_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationRule {
    pub id: String,
    pub owner_human_id: String,
    pub name: String,
    pub action_type: ApprovalActionType,
    pub scope: Value,
    pub decision: DelegationDecision,
    pub enabled: bool,
    pub hit_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleDelegationRuleInput {
    pub rule_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteDelegationRuleInput {
    pub rule_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposeActionInput {
    pub conversation_id: String,
    pub agent_principal_id: String,
    pub action_type: ApprovalActionType,
    pub target_summary: String,
    pub payload: Value,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalOutcome {
    pub approval: ApprovalRequest,
    pub auto_approved: bool,
    pub card_message: Option<MessageEnvelope>,
    pub emitted_message: Option<MessageEnvelope>,
    pub tool_output: Option<Value>,
}
