use chrono::Utc;
use serde_json::json;
use uuid::Uuid;
use zenvio_protocol::{
    A2aDelegateInput, A2aDelegateOutput, A2aTask, A2aTaskStatus, AgentCapabilityCard,
    ApprovalActionType, ApprovalStatus, ProposeActionInput,
};

use crate::approval::ApprovalGateEngine;
use crate::db::Database;
use crate::mcp::McpManager;
use crate::secrets::SecretStore;
use crate::sync::SyncEngine;

pub struct LocalA2aRuntime;

impl LocalA2aRuntime {
    pub fn list_cards(db: &Database) -> Result<Vec<AgentCapabilityCard>, String> {
        db.list_local_agent_cards().map_err(|e| e.to_string())
    }

    pub async fn delegate_collaboration(
        db: &Database,
        secrets: &dyn SecretStore,
        mcp: &McpManager,
        sync: &SyncEngine,
        input: A2aDelegateInput,
    ) -> Result<(A2aDelegateOutput, Option<zenvio_protocol::MessageEnvelope>), String> {
        let instruction = input.instruction.trim();
        if instruction.is_empty() {
            return Err("协同指令不能为空".to_string());
        }

        let conv = db
            .list_conversations()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|c| c.id == input.target_conversation_id)
            .ok_or_else(|| format!("目标会话不存在：{}", input.target_conversation_id))?;

        let active_agent_id = db
            .get_active_personal_agent_id()
            .map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        let task_id = format!("a2a_{}", Uuid::now_v7());
        let target_agent = if input.target_agent_id.trim().is_empty() {
            active_agent_id.clone()
        } else {
            input.target_agent_id.trim().to_string()
        };

        // 1. Submitted -> Working persisted in SQLite
        let mut task = A2aTask {
            id: task_id,
            initiator_principal_id: active_agent_id.clone(),
            target_agent_id: target_agent.clone(),
            conversation_id: Some(conv.id.clone()),
            title: format!("{} · {}", conv.title, truncate_chars(instruction, 28)),
            status: A2aTaskStatus::Submitted,
            summary: Some("已提交本地 A2A 协同任务".to_string()),
            approval_request_id: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db.upsert_a2a_task(&task).map_err(|e| e.to_string())?;

        task.status = A2aTaskStatus::Working;
        task.summary = Some(format!("正在由 {} 结合会话上下文起草协同内容", target_agent));
        task.updated_at = Utc::now().to_rfc3339();
        db.upsert_a2a_task(&task).map_err(|e| e.to_string())?;

        let clean_instruction = instruction.trim_end_matches(['。', '.', '！', '!']);
        let draft_body = input
            .draft_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "【静使协同草稿】各位好，关于「{}」：{}。如无异议，我们按该安排同步推进。",
                    conv.title, clean_instruction
                )
            });

        // 2. Route outbound collaborative message through mandatory Approval Gate
        let proposal = ApprovalGateEngine::propose_action(
            db,
            secrets,
            mcp,
            sync,
            ProposeActionInput {
                conversation_id: conv.id.clone(),
                agent_principal_id: active_agent_id,
                action_type: ApprovalActionType::SendMessage,
                target_summary: conv.title.clone(),
                payload: json!({
                    "targetConversationId": conv.id,
                    "targetAgentId": target_agent,
                    "a2aTaskId": task.id,
                    "text": draft_body,
                }),
                rationale: format!(
                    "响应你的协同委派（「{}」），向「{}」外发消息前须经审批门禁确认。",
                    truncate_chars(instruction, 40),
                    conv.title
                ),
            },
        )
        .await?;

        let now_after = Utc::now().to_rfc3339();
        task.approval_request_id = Some(proposal.approval.id.clone());
        task.updated_at = now_after;
        if proposal.approval.status == ApprovalStatus::Rejected {
            task.status = A2aTaskStatus::Rejected;
            task.summary = Some("命中拒绝委托规则，协同外发已被安全策略拦截。".to_string());
        } else if proposal.auto_approved {
            task.status = A2aTaskStatus::Completed;
            task.summary = Some("命中委托白名单规则，已自动执行并写入 Outbox。".to_string());
        } else {
            task.status = A2aTaskStatus::WaitingApproval;
            task.summary = Some("协同草稿已就绪，等待主人审批确认后发送。".to_string());
        }
        db.upsert_a2a_task(&task).map_err(|e| e.to_string())?;

        Ok((
            A2aDelegateOutput {
                task,
                approval: Some(proposal.approval),
                emitted_message: proposal.emitted_message,
                auto_approved: proposal.auto_approved,
            },
            proposal.card_message,
        ))
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars).collect();
        format!("{prefix}...")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use zenvio_protocol::{ApprovalDecisionInput, ApprovalDecisionKind, ApprovalStatus};

    use super::*;
    use crate::secrets::InMemorySecretStore;

    #[tokio::test]
    async fn local_a2a_delegation_lifecycle_and_approval_completion() {
        let db = Arc::new(Database::open_in_memory().expect("db"));
        db.seed_if_empty().expect("seed");
        let secrets = Arc::new(InMemorySecretStore::new());
        let sync = Arc::new(SyncEngine::new(
            Arc::clone(&db),
            secrets.clone(),
            "human_lin",
            Arc::new(|_| {}),
        ));
        let mcp = McpManager::new();

        let cards = LocalA2aRuntime::list_cards(&db).expect("cards");
        assert_eq!(cards.len(), 3);
        assert!(cards.iter().all(|c| c.local_only));

        // 1. Delegate collaboration task -> transitions to WaitingApproval + inline card
        let (delegated, card_msg) = LocalA2aRuntime::delegate_collaboration(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            A2aDelegateInput {
                target_conversation_id: "conv_group_rnd".to_string(),
                target_agent_id: "agent_chen".to_string(),
                instruction: "确认本周五下午发布窗口。".to_string(),
                draft_text: None,
            },
        )
        .await
        .expect("delegate a2a");

        assert!(!delegated.auto_approved);
        assert_eq!(delegated.task.status, A2aTaskStatus::WaitingApproval);
        assert!(card_msg.is_some());
        let approval = delegated.approval.expect("pending approval");
        assert_eq!(approval.status, ApprovalStatus::Pending);
        // Verify no double Chinese period "。。" in draft text
        let draft = approval
            .payload
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(!draft.contains("。。"), "draft should not contain double period: {draft}");

        // 2. Owner approves -> task transitions to Completed and outbound message is persisted
        let (decided, updated_task) = ApprovalGateEngine::decide_and_execute(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ApprovalDecisionInput {
                approval_id: approval.id,
                decision: ApprovalDecisionKind::Approve,
                edited_payload: None,
                remember_rule: false,
                rule_name: None,
            },
        )
        .await
        .expect("approve a2a");

        assert_eq!(decided.approval.status, ApprovalStatus::Approved);
        assert!(decided.emitted_message.is_some());
        let done_task = updated_task.expect("linked task updated");
        assert_eq!(done_task.id, delegated.task.id);
        assert_eq!(done_task.status, A2aTaskStatus::Completed);
    }

    #[tokio::test]
    async fn deny_rule_marks_a2a_task_rejected_instead_of_waiting_approval() {
        let db = Arc::new(Database::open_in_memory().expect("db"));
        db.seed_if_empty().expect("seed");
        // Insert an explicit Deny rule for conv_dm_chen
        db.insert_delegation_rule_for_test(
            "rule_deny_dm_chen",
            "human_lin",
            "禁止自动向陈序发送外发消息",
            ApprovalActionType::SendMessage,
            json!({ "targetConversationId": "conv_dm_chen" }),
            zenvio_protocol::DelegationDecision::Deny,
        )
        .expect("insert deny rule");

        let secrets = Arc::new(InMemorySecretStore::new());
        let sync = Arc::new(SyncEngine::new(
            Arc::clone(&db),
            secrets.clone(),
            "human_lin",
            Arc::new(|_| {}),
        ));
        let mcp = McpManager::new();

        let (delegated, card_msg) = LocalA2aRuntime::delegate_collaboration(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            A2aDelegateInput {
                target_conversation_id: "conv_dm_chen".to_string(),
                target_agent_id: "agent_chen".to_string(),
                instruction: "同步今日进展".to_string(),
                draft_text: None,
            },
        )
        .await
        .expect("delegate with deny rule");

        assert!(!delegated.auto_approved);
        assert!(card_msg.is_none());
        assert_eq!(delegated.task.status, A2aTaskStatus::Rejected);
        assert_eq!(
            delegated.approval.expect("audit approval").status,
            ApprovalStatus::Rejected
        );
    }
}
