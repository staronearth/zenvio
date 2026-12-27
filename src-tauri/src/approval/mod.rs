use serde_json::{json, Value};
use zenvio_protocol::{
    A2aTaskStatus, ApprovalActionType, ApprovalDecisionInput, ApprovalDecisionKind,
    ApprovalDecisionOutput, ApprovalStatus, DelegationDecision, McpToolPolicy, ProposalOutcome,
    ProposeActionInput,
};

use crate::db::{AuditedApprovalInput, Database};
use crate::mcp::McpManager;
use crate::secrets::SecretStore;
use crate::sync::SyncEngine;

pub struct ApprovalGateEngine;

impl ApprovalGateEngine {
    pub async fn propose_action(
        db: &Database,
        secrets: &dyn SecretStore,
        mcp: &McpManager,
        sync: &SyncEngine,
        input: ProposeActionInput,
    ) -> Result<ProposalOutcome, String> {
        let owner_human_id = db
            .list_principals()
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .find(|p| p.id == input.agent_principal_id)
                    .and_then(|p| p.owner_human_id)
            })
            .or_else(|| db.get_active_human_id().ok())
            .unwrap_or_else(|| "human_lin".to_string());

        let matched = db
            .find_matching_delegation_rule(
                &owner_human_id,
                &input.action_type,
                &input.target_summary,
                &input.payload,
            )
            .map_err(|e| e.to_string())?;

        // Check explicit Deny first (always takes priority over Allow or ReadOnlyAuto)
        if let Some(ref rule) = matched {
            if rule.decision == DelegationDecision::Deny {
                let _ = db.increment_rule_hit_count(&rule.id);
                let approval = db
                    .create_audited_approval(AuditedApprovalInput {
                        conversation_id: &input.conversation_id,
                        agent_principal_id: &input.agent_principal_id,
                        action_type: input.action_type,
                        target_summary: &input.target_summary,
                        payload: input.payload,
                        rationale: &format!("{}（命中拒绝规则：{}）", input.rationale, rule.name),
                        status: ApprovalStatus::Rejected,
                        matched_rule_id: Some(rule.id.clone()),
                        execution_result: None,
                    })
                    .map_err(|e| e.to_string())?;
                return Ok(ProposalOutcome {
                    approval,
                    auto_approved: false,
                    card_message: None,
                    emitted_message: None,
                    tool_output: None,
                });
            }
        }

        // Determine if auto-approved via explicit Allow delegation rule or server ReadOnlyAuto policy
        let auto_reason: Option<(String, Option<String>)> = if let Some(rule) = matched {
            let _ = db.increment_rule_hit_count(&rule.id);
            Some((format!("命中委托规则：{}", rule.name), Some(rule.id)))
        } else if input.action_type == ApprovalActionType::McpToolCall {
            let is_read_only = input
                .payload
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if is_read_only {
                let server_key = input
                    .payload
                    .get("serverId")
                    .or_else(|| input.payload.get("server"))
                    .and_then(Value::as_str);
                if let Some(sid) = server_key {
                    if let Ok(server) = db.get_mcp_server(sid, secrets) {
                        if server.enabled
                            && server.default_tool_policy == McpToolPolicy::ReadOnlyAuto
                        {
                            Some((
                                format!("命中只读自动放行策略：{}", server.name),
                                None,
                            ))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((reason_label, matched_rule_id)) = auto_reason {
            let mut emitted_message = None;
            let mut tool_output = None;
            let mut final_status = ApprovalStatus::AutoApproved;

            match input.action_type {
                ApprovalActionType::SendMessage | ApprovalActionType::A2aDelegate => {
                    let target_conv = input
                        .payload
                        .get("targetConversationId")
                        .and_then(Value::as_str)
                        .unwrap_or(&input.conversation_id)
                        .to_string();
                    let text = input
                        .payload
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !text.is_empty() {
                        let sent = db
                            .send_approved_agent_message(
                                &target_conv,
                                &input.agent_principal_id,
                                &text,
                                None,
                            )
                            .map_err(|e| e.to_string())?;
                        if sent.outbox_item.is_some() {
                            sync.notify_outbox_ready();
                        }
                        emitted_message = Some(sent.message);
                        final_status = ApprovalStatus::Executed;
                    }
                }
                ApprovalActionType::McpToolCall => {
                    let (server_id, tool_name, arguments) = extract_mcp_call_args(&input.payload)?;
                    match mcp
                        .call_tool(db, secrets, &server_id, &tool_name, arguments)
                        .await
                    {
                        Ok(out) => {
                            let scrubbed =
                                mcp.sanitize_value_for_server(db, secrets, &server_id, out);
                            tool_output = Some(scrubbed);
                            final_status = ApprovalStatus::Executed;
                        }
                        Err(err) => {
                            let err_val = mcp.sanitize_value_for_server(
                                db,
                                secrets,
                                &server_id,
                                json!({ "error": err.to_string() }),
                            );
                            tool_output = Some(err_val);
                            final_status = ApprovalStatus::Failed;
                        }
                    }
                }
            }

            let approval = db
                .create_audited_approval(AuditedApprovalInput {
                    conversation_id: &input.conversation_id,
                    agent_principal_id: &input.agent_principal_id,
                    action_type: input.action_type,
                    target_summary: &input.target_summary,
                    payload: input.payload,
                    rationale: &format!("{}（{}）", input.rationale, reason_label),
                    status: final_status,
                    matched_rule_id,
                    execution_result: tool_output.clone(),
                })
                .map_err(|e| e.to_string())?;

            return Ok(ProposalOutcome {
                approval,
                auto_approved: true,
                card_message: None,
                emitted_message,
                tool_output,
            });
        }

        // Default safety invariant: require explicit human approval via inline + right-panel card
        let (approval, card_message) = db
            .create_pending_approval_with_card(
                &input.conversation_id,
                &input.agent_principal_id,
                input.action_type,
                &input.target_summary,
                input.payload,
                &input.rationale,
            )
            .map_err(|e| e.to_string())?;

        Ok(ProposalOutcome {
            approval,
            auto_approved: false,
            card_message: Some(card_message),
            emitted_message: None,
            tool_output: None,
        })
    }

    pub async fn decide_and_execute(
        db: &Database,
        secrets: &dyn SecretStore,
        mcp: &McpManager,
        sync: &SyncEngine,
        input: ApprovalDecisionInput,
    ) -> Result<(ApprovalDecisionOutput, Option<zenvio_protocol::A2aTask>), String> {
        let mut output = db.decide_approval(input.clone()).map_err(|e| e.to_string())?;

        if output.emitted_message.is_some() {
            sync.notify_outbox_ready();
        }

        // Execute MCP tool call if approved or edited-and-approved
        if matches!(
            input.decision,
            ApprovalDecisionKind::Approve | ApprovalDecisionKind::EditAndSend
        ) && output.approval.action_type == ApprovalActionType::McpToolCall
        {
            let effective_payload = output
                .approval
                .edited_payload
                .as_ref()
                .unwrap_or(&output.approval.payload);
            let (server_id, tool_name, arguments) = extract_mcp_call_args(effective_payload)?;

            match mcp
                .call_tool(db, secrets, &server_id, &tool_name, arguments)
                .await
            {
                Ok(tool_result) => {
                    let scrubbed =
                        mcp.sanitize_value_for_server(db, secrets, &server_id, tool_result);
                    let updated = db
                        .mark_approval_execution(&output.approval.id, true, scrubbed.clone())
                        .map_err(|e| e.to_string())?;
                    output.approval = updated;
                    output.tool_output = Some(scrubbed);
                }
                Err(err) => {
                    let err_val = mcp.sanitize_value_for_server(
                        db,
                        secrets,
                        &server_id,
                        json!({ "error": err.to_string() }),
                    );
                    let updated = db
                        .mark_approval_execution(&output.approval.id, false, err_val.clone())
                        .map_err(|e| e.to_string())?;
                    output.approval = updated;
                    output.tool_output = Some(err_val);
                }
            }
        }

        // Sync linked A2A task status
        let next_task_status = match input.decision {
            ApprovalDecisionKind::Reject => (
                A2aTaskStatus::Rejected,
                Some("主人已拒绝该协同审批请求。".to_string()),
            ),
            ApprovalDecisionKind::Approve | ApprovalDecisionKind::EditAndSend => {
                if output.approval.status == ApprovalStatus::Failed {
                    (
                        A2aTaskStatus::Failed,
                        Some("已批准，但外部工具执行失败。".to_string()),
                    )
                } else {
                    (
                        A2aTaskStatus::Completed,
                        Some("主人已批准并完成外发/执行。".to_string()),
                    )
                }
            }
        };
        let updated_task = db
            .update_a2a_task_for_approval(&output.approval.id, next_task_status.0, next_task_status.1)
            .map_err(|e| e.to_string())?;

        Ok((output, updated_task))
    }
}

fn extract_mcp_call_args(payload: &Value) -> Result<(String, String, Value), String> {
    let server_id = payload
        .get("serverId")
        .or_else(|| payload.get("server"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MCP payload missing serverId/server".to_string())?
        .to_string();
    let tool_name = payload
        .get("tool")
        .or_else(|| payload.get("toolName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MCP payload missing tool name".to_string())?
        .to_string();
    let arguments = payload
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok((server_id, tool_name, arguments))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use zenvio_protocol::{RelayConnectionState, SaveRelayConfigInput};

    use super::*;
    use crate::db::DEFAULT_RELAY_TOKEN_REF;
    use crate::secrets::InMemorySecretStore;

    async fn spawn_multi_user_relay(lin_token: &str, chen_token: &str) -> String {
        let state = zenvio_server::AppState::in_memory_with_tokens(vec![
            (lin_token.to_string(), "human_lin".to_string()),
            (chen_token.to_string(), "human_chen".to_string()),
        ])
        .expect("state");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let app = zenvio_server::build_router(state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn outbound_agent_message_gated_edited_approved_and_delivered_to_relay() {
        let lin_token = "m4-approval-e2e-token-lin";
        let chen_token = "m4-approval-e2e-token-chen";
        let server_url = spawn_multi_user_relay(lin_token, chen_token).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        db_lin.seed_if_empty().expect("seed lin");
        db_chen.seed_if_empty().expect("seed chen");

        let secrets_lin = Arc::new(InMemorySecretStore::new());
        secrets_lin
            .set_secret(DEFAULT_RELAY_TOKEN_REF, lin_token)
            .expect("set lin token");
        let secrets_chen = Arc::new(InMemorySecretStore::new());
        secrets_chen
            .set_secret(DEFAULT_RELAY_TOKEN_REF, chen_token)
            .expect("set chen token");

        db_lin
            .save_relay_config(
                SaveRelayConfigInput {
                    server_url: server_url.clone(),
                    auto_connect: false,
                },
                secrets_lin.as_ref(),
            )
            .expect("save relay lin");
        db_chen
            .save_relay_config(
                SaveRelayConfigInput {
                    server_url,
                    auto_connect: false,
                },
                secrets_chen.as_ref(),
            )
            .expect("save relay chen");

        let sync_lin = Arc::new(SyncEngine::new(
            Arc::clone(&db_lin),
            secrets_lin.clone(),
            "human_lin",
            Arc::new(|_| {}),
        ));
        let sync_chen = Arc::new(SyncEngine::new(
            Arc::clone(&db_chen),
            secrets_chen.clone(),
            "human_chen",
            Arc::new(|_| {}),
        ));
        let mcp = McpManager::new();

        sync_lin.connect().expect("connect lin");
        for _ in 0..40 {
            if sync_lin.current_status().state == RelayConnectionState::Connected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // 1. Agent proposes outbound message -> blocked by Approval Gate by default
        let proposed = ApprovalGateEngine::propose_action(
            &db_lin,
            secrets_lin.as_ref(),
            &mcp,
            &sync_lin,
            ProposeActionInput {
                conversation_id: "conv_group_rnd".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::SendMessage,
                target_summary: "产品研发协同群".to_string(),
                payload: json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "原始草稿内容"
                }),
                rationale: "代表主人同步 M4 验收计划".to_string(),
            },
        )
        .await
        .expect("propose");
        assert!(!proposed.auto_approved);
        assert_eq!(proposed.approval.status, ApprovalStatus::Pending);
        assert!(proposed.emitted_message.is_none());

        // 2. Owner edits & approves -> persisted to SQLite + Outbox + flushed to relay server!
        let (decided, _) = ApprovalGateEngine::decide_and_execute(
            &db_lin,
            secrets_lin.as_ref(),
            &mcp,
            &sync_lin,
            ApprovalDecisionInput {
                approval_id: proposed.approval.id,
                decision: ApprovalDecisionKind::EditAndSend,
                edited_payload: Some(json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "已确认：M4 验收于今天 17:00 开始。"
                })),
                remember_rule: false,
                rule_name: None,
            },
        )
        .await
        .expect("edit and approve");
        assert_eq!(decided.approval.status, ApprovalStatus::EditedApproved);
        assert!(decided.emitted_message.is_some());

        // Wait for outbox flush then catch up on Chen's client
        for _ in 0..30 {
            if db_lin.count_pending_outbox().unwrap_or(1) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(db_lin.count_pending_outbox().expect("outbox empty"), 0);

        sync_chen.sync_once().await.expect("chen catch up");
        let chen_msgs = db_chen.list_messages("conv_group_rnd").expect("chen msgs");
        let delivered = chen_msgs
            .iter()
            .find(|m| {
                m.content.get("text").and_then(Value::as_str)
                    == Some("已确认：M4 验收于今天 17:00 开始。")
            })
            .expect("delivered agent message on Chen");
        // P1-7: on_behalf_of_human_id preserved across outbox -> relay -> sync
        assert_eq!(delivered.on_behalf_of_human_id.as_deref(), Some("human_lin"));

        sync_lin.disconnect();
    }

    #[tokio::test]
    async fn remember_rule_uses_immutable_conv_id_and_revoking_restores_gate() {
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

        // 1. First proposal blocked
        let first = ApprovalGateEngine::propose_action(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ProposeActionInput {
                conversation_id: "conv_dm_chen".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::SendMessage,
                target_summary: "陈序 (@chenxu)".to_string(),
                payload: json!({
                    "targetConversationId": "conv_dm_chen",
                    "text": "第一次确认同步"
                }),
                rationale: "首次外发需确认".to_string(),
            },
        )
        .await
        .expect("first propose");
        assert_eq!(first.approval.status, ApprovalStatus::Pending);

        // 2. Approve + Remember Rule -> scoped by immutable targetConversationId
        let (decided, _) = ApprovalGateEngine::decide_and_execute(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ApprovalDecisionInput {
                approval_id: first.approval.id,
                decision: ApprovalDecisionKind::Approve,
                edited_payload: None,
                remember_rule: true,
                rule_name: Some("自动放行给陈序的同步消息".to_string()),
            },
        )
        .await
        .expect("approve + rule");
        let rule = decided.created_rule.expect("created rule");
        assert_eq!(
            rule.scope.get("targetConversationId").and_then(Value::as_str),
            Some("conv_dm_chen")
        );

        // 3. Second matching proposal with DIFFERENT display summary still matches immutable ID!
        let second = ApprovalGateEngine::propose_action(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ProposeActionInput {
                conversation_id: "conv_dm_chen".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::SendMessage,
                target_summary: "陈序（已改名）".to_string(),
                payload: json!({
                    "targetConversationId": "conv_dm_chen",
                    "text": "第二次命中规则自动发送"
                }),
                rationale: "第二次同步".to_string(),
            },
        )
        .await
        .expect("second propose");
        assert!(second.auto_approved);
        assert_eq!(second.approval.status, ApprovalStatus::Executed);
        assert_eq!(second.approval.matched_rule_id.as_deref(), Some(rule.id.as_str()));
        assert!(second.emitted_message.is_some());

        // 4. Different conversation sharing old display title must NOT match!
        let different_conv = ApprovalGateEngine::propose_action(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ProposeActionInput {
                conversation_id: "conv_group_rnd".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::SendMessage,
                target_summary: "陈序 (@chenxu)".to_string(),
                payload: json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "不同会话不应误放行"
                }),
                rationale: "不同会话测试".to_string(),
            },
        )
        .await
        .expect("different conv");
        assert!(!different_conv.auto_approved);
        assert_eq!(different_conv.approval.status, ApprovalStatus::Pending);

        // 5. Revoke (delete) rule -> next proposal to conv_dm_chen is blocked again!
        db.delete_delegation_rule(&rule.id).expect("revoke rule");
        let third = ApprovalGateEngine::propose_action(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ProposeActionInput {
                conversation_id: "conv_dm_chen".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::SendMessage,
                target_summary: "陈序 (@chenxu)".to_string(),
                payload: json!({
                    "targetConversationId": "conv_dm_chen",
                    "text": "撤销规则后必须重新审批"
                }),
                rationale: "撤销规则后验证".to_string(),
            },
        )
        .await
        .expect("third propose");
        assert!(!third.auto_approved);
        assert_eq!(third.approval.status, ApprovalStatus::Pending);
        assert!(third.emitted_message.is_none());
    }

    #[tokio::test]
    async fn manual_a2a_delegate_approval_emits_outbound_message() {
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

        let proposed = ApprovalGateEngine::propose_action(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ProposeActionInput {
                conversation_id: "conv_group_rnd".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                action_type: ApprovalActionType::A2aDelegate,
                target_summary: "产品研发协同群".to_string(),
                payload: json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "A2A 手动审批后应实际外发的消息"
                }),
                rationale: "验证 A2aDelegate 手动审批外发".to_string(),
            },
        )
        .await
        .expect("propose a2a");
        assert_eq!(proposed.approval.status, ApprovalStatus::Pending);

        let (decided, _) = ApprovalGateEngine::decide_and_execute(
            &db,
            secrets.as_ref(),
            &mcp,
            &sync,
            ApprovalDecisionInput {
                approval_id: proposed.approval.id,
                decision: ApprovalDecisionKind::Approve,
                edited_payload: None,
                remember_rule: false,
                rule_name: None,
            },
        )
        .await
        .expect("approve a2a delegate");
        assert_eq!(decided.approval.status, ApprovalStatus::Approved);
        assert!(
            decided.emitted_message.is_some(),
            "manual A2aDelegate approval must emit outbound message"
        );
    }
}
