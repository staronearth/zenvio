use std::sync::Arc;

use serde_json::json;
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;
use zenvio_protocol::{
    A2aDelegateInput, A2aDelegateOutput, A2aTask, AgentCapabilityCard, AgentChatInput,
    AgentChatStartOutput, AgentConfigSummary, ApprovalActionType, ApprovalDecisionInput,
    ApprovalDecisionOutput, ApprovalRequest, Conversation, CreateConversationInput,
    DelegationRule, DeleteApiKeyInput, DeleteDelegationRuleInput, DeleteMcpServerInput,
    DeleteMcpTokenInput, McpServerSummary, McpToolCallInput, MessageEnvelope, Principal,
    ProposalOutcome, ProposeActionInput, RelayConfigSummary, SaveAgentConfigInput,
    SaveMcpServerInput, SaveRelayConfigInput, SendMessageInput, SendMessageOutput, SetApiKeyInput,
    SetMcpTokenInput, SetRelayTokenInput, SyncStatusSnapshot, ToggleDelegationRuleInput,
    WorkbenchSnapshot,
};

use crate::agent::a2a::LocalA2aRuntime;
use crate::agent::runtime::{execute_personal_agent_turn, AgentTurnContext, AgentTurnManager};
use crate::approval::ApprovalGateEngine;
use crate::db::Database;
use crate::mcp::McpManager;
use crate::secrets::SecretStore;
use crate::sync::SyncEngine;

pub struct AppServices {
    pub db: Arc<Database>,
    pub secrets: Arc<dyn SecretStore>,
    pub turns: Arc<AgentTurnManager>,
    pub sync: Arc<SyncEngine>,
    pub mcp: Arc<McpManager>,
}

#[tauri::command]
pub fn workbench_bootstrap(services: State<'_, AppServices>) -> Result<WorkbenchSnapshot, String> {
    let status = services.sync.current_status();
    let mut snapshot = services
        .db
        .load_workbench_snapshot(services.secrets.as_ref(), Some(status))
        .map_err(|e| e.to_string())?;
    snapshot.mcp_servers = services.mcp.enrich_servers(snapshot.mcp_servers);
    Ok(snapshot)
}

#[tauri::command]
pub fn conversation_list(services: State<'_, AppServices>) -> Result<Vec<Conversation>, String> {
    services.db.list_conversations().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn conversation_create(
    app: AppHandle,
    services: State<'_, AppServices>,
    mut input: CreateConversationInput,
) -> Result<Conversation, String> {
    let active_human = services
        .db
        .get_active_human_id()
        .map_err(|e| e.to_string())?;
    input.created_by = active_human;
    let (conv, _outbox) = services
        .db
        .create_local_conversation(input)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://conversation/updated", &conv);
    services.sync.notify_outbox_ready();
    Ok(conv)
}

#[tauri::command]
pub fn message_list(
    services: State<'_, AppServices>,
    conversation_id: String,
) -> Result<Vec<MessageEnvelope>, String> {
    services
        .db
        .list_messages(&conversation_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn principal_list(services: State<'_, AppServices>) -> Result<Vec<Principal>, String> {
    services.db.list_principals().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn approval_list(services: State<'_, AppServices>) -> Result<Vec<ApprovalRequest>, String> {
    services.db.list_approvals().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn message_send(
    app: AppHandle,
    services: State<'_, AppServices>,
    mut input: SendMessageInput,
) -> Result<SendMessageOutput, String> {
    // P0-2: Derive human sender from active local profile; never allow PersonalAgent bypass
    let active_human = services
        .db
        .get_active_human_id()
        .map_err(|e| e.to_string())?;
    let requested = input.sender_principal_id.trim();
    if !requested.is_empty() && requested != active_human {
        return Err(
            "message_send 仅允许以当前人类身份发送，静使外发必须经 Approval Gate 审批门禁"
                .to_string(),
        );
    }
    input.sender_principal_id = active_human;

    let output = services
        .db
        .send_local_message(input)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://message/received", &output.message);
    if output.outbox_item.is_some() {
        services.sync.notify_outbox_ready();
    }
    Ok(output)
}

#[tauri::command]
pub async fn approval_decide(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: ApprovalDecisionInput,
) -> Result<ApprovalDecisionOutput, String> {
    let (output, updated_task) = ApprovalGateEngine::decide_and_execute(
        &services.db,
        services.secrets.as_ref(),
        &services.mcp,
        &services.sync,
        input,
    )
    .await?;

    let _ = app.emit("zenvio://approval/updated", &output.approval);
    if let Some(ref msg) = output.emitted_message {
        let _ = app.emit("zenvio://message/received", msg);
    }
    if let Some(ref task) = updated_task {
        let _ = app.emit("zenvio://a2a/task", task);
    }
    Ok(output)
}

#[tauri::command]
pub fn delegation_rule_list(services: State<'_, AppServices>) -> Result<Vec<DelegationRule>, String> {
    services.db.list_delegation_rules().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delegation_rule_toggle(
    services: State<'_, AppServices>,
    input: ToggleDelegationRuleInput,
) -> Result<DelegationRule, String> {
    services
        .db
        .toggle_delegation_rule(&input.rule_id, input.enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delegation_rule_delete(
    services: State<'_, AppServices>,
    input: DeleteDelegationRuleInput,
) -> Result<(), String> {
    services
        .db
        .delete_delegation_rule(&input.rule_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mcp_server_list(services: State<'_, AppServices>) -> Result<Vec<McpServerSummary>, String> {
    let servers = services
        .db
        .list_mcp_servers(services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    Ok(services.mcp.enrich_servers(servers))
}

#[tauri::command]
pub fn mcp_server_save(
    services: State<'_, AppServices>,
    input: SaveMcpServerInput,
) -> Result<McpServerSummary, String> {
    let saved = services
        .db
        .save_mcp_server(input, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    // P2-2: Evict stale cached tools whenever server config changes or is disabled
    services.mcp.invalidate(&saved.id);
    services
        .mcp
        .enrich_servers(vec![saved])
        .into_iter()
        .next()
        .ok_or_else(|| "failed to load saved MCP server".to_string())
}

#[tauri::command]
pub fn mcp_server_delete(
    services: State<'_, AppServices>,
    input: DeleteMcpServerInput,
) -> Result<(), String> {
    services
        .db
        .delete_mcp_server(&input.server_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    services.mcp.invalidate(&input.server_id);
    Ok(())
}

#[tauri::command]
pub fn mcp_token_set(
    services: State<'_, AppServices>,
    input: SetMcpTokenInput,
) -> Result<McpServerSummary, String> {
    let server = services
        .db
        .get_mcp_server(&input.server_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    let token_ref = server
        .token_ref
        .ok_or_else(|| "stdio MCP server does not use HTTP auth token".to_string())?;
    services
        .secrets
        .set_secret(&token_ref, &input.token)
        .map_err(|e| e.to_string())?;
    let refreshed = services
        .db
        .get_mcp_server(&input.server_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    services
        .mcp
        .enrich_servers(vec![refreshed])
        .into_iter()
        .next()
        .ok_or_else(|| "failed to reload MCP server".to_string())
}

#[tauri::command]
pub fn mcp_token_delete(
    services: State<'_, AppServices>,
    input: DeleteMcpTokenInput,
) -> Result<McpServerSummary, String> {
    let server = services
        .db
        .get_mcp_server(&input.server_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    if let Some(token_ref) = server.token_ref {
        services
            .secrets
            .delete_secret(&token_ref)
            .map_err(|e| e.to_string())?;
    }
    let refreshed = services
        .db
        .get_mcp_server(&input.server_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    services
        .mcp
        .enrich_servers(vec![refreshed])
        .into_iter()
        .next()
        .ok_or_else(|| "failed to reload MCP server".to_string())
}

#[tauri::command]
pub async fn mcp_tools_refresh(
    services: State<'_, AppServices>,
    server_id: String,
) -> Result<McpServerSummary, String> {
    services
        .mcp
        .refresh_server_tools(&services.db, services.secrets.as_ref(), &server_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn mcp_tool_call(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: McpToolCallInput,
) -> Result<ProposalOutcome, String> {
    let db_clone = Arc::clone(&services.db);
    let secrets_clone = Arc::clone(&services.secrets);
    let sid_clone = input.server_id.clone();
    let (server, active_agent_id) = tokio::task::spawn_blocking(move || {
        let server = db_clone
            .get_mcp_server(&sid_clone, secrets_clone.as_ref())
            .map_err(|e| e.to_string())?;
        let agent_id = db_clone
            .get_active_personal_agent_id()
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((server, agent_id))
    })
    .await
    .map_err(|e| e.to_string())??;

    let read_only = services.mcp.is_tool_read_only(&server.id, &input.tool_name);
    let target_summary = format!("{} / {}", server.name, input.tool_name);
    let rationale = input
        .rationale
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("调用 MCP 工具 {}，默认须经审批门禁确认。", target_summary));

    let outcome = ApprovalGateEngine::propose_action(
        &services.db,
        services.secrets.as_ref(),
        &services.mcp,
        &services.sync,
        ProposeActionInput {
            conversation_id: input.conversation_id,
            agent_principal_id: active_agent_id,
            action_type: ApprovalActionType::McpToolCall,
            target_summary,
            payload: json!({
                "serverId": server.id,
                "server": server.name,
                "tool": input.tool_name,
                "arguments": input.arguments,
                "readOnly": read_only,
            }),
            rationale,
        },
    )
    .await?;

    let _ = app.emit("zenvio://approval/updated", &outcome.approval);
    if let Some(ref card_msg) = outcome.card_message {
        let _ = app.emit("zenvio://message/received", card_msg);
    }
    Ok(outcome)
}

#[tauri::command]
pub fn a2a_cards_list(
    services: State<'_, AppServices>,
) -> Result<Vec<AgentCapabilityCard>, String> {
    LocalA2aRuntime::list_cards(&services.db)
}

#[tauri::command]
pub fn a2a_tasks_list(services: State<'_, AppServices>) -> Result<Vec<A2aTask>, String> {
    services.db.list_a2a_tasks().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn a2a_task_delegate(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: A2aDelegateInput,
) -> Result<A2aDelegateOutput, String> {
    let (output, card_msg) = LocalA2aRuntime::delegate_collaboration(
        &services.db,
        services.secrets.as_ref(),
        &services.mcp,
        &services.sync,
        input,
    )
    .await?;

    let _ = app.emit("zenvio://a2a/task", &output.task);
    if let Some(ref appr) = output.approval {
        let _ = app.emit("zenvio://approval/updated", appr);
    }
    if let Some(ref msg) = card_msg {
        let _ = app.emit("zenvio://message/received", msg);
    }
    if let Some(ref msg) = output.emitted_message {
        let _ = app.emit("zenvio://message/received", msg);
    }
    Ok(output)
}

#[tauri::command]
pub fn agent_config_get(
    services: State<'_, AppServices>,
    principal_id: Option<String>,
) -> Result<Option<AgentConfigSummary>, String> {
    let target = match principal_id {
        Some(pid) if !pid.trim().is_empty() => pid,
        _ => services
            .db
            .get_active_personal_agent_id()
            .map_err(|e| e.to_string())?,
    };
    services
        .db
        .get_default_agent_config(&target, services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn agent_config_save(
    services: State<'_, AppServices>,
    input: SaveAgentConfigInput,
) -> Result<AgentConfigSummary, String> {
    services
        .db
        .save_agent_config(input, services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn agent_api_key_set(
    services: State<'_, AppServices>,
    input: SetApiKeyInput,
) -> Result<AgentConfigSummary, String> {
    let cfg = services
        .db
        .get_default_agent_config(&input.principal_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("agent config not found for {}", input.principal_id))?;

    services
        .secrets
        .set_secret(&cfg.api_key_ref, &input.api_key)
        .map_err(|e| e.to_string())?;

    services
        .db
        .get_default_agent_config(&input.principal_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("agent config not found for {}", input.principal_id))
}

#[tauri::command]
pub fn agent_api_key_delete(
    services: State<'_, AppServices>,
    input: DeleteApiKeyInput,
) -> Result<AgentConfigSummary, String> {
    let cfg = services
        .db
        .get_default_agent_config(&input.principal_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("agent config not found for {}", input.principal_id))?;

    services
        .secrets
        .delete_secret(&cfg.api_key_ref)
        .map_err(|e| e.to_string())?;

    services
        .db
        .get_default_agent_config(&input.principal_id, services.secrets.as_ref())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("agent config not found for {}", input.principal_id))
}

#[tauri::command]
pub fn agent_chat_send(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: AgentChatInput,
) -> Result<AgentChatStartOutput, String> {
    let active_human = services
        .db
        .get_active_human_id()
        .map_err(|e| e.to_string())?;
    let active_agent = services
        .db
        .get_active_personal_agent_id()
        .map_err(|e| e.to_string())?;

    let sent = services
        .db
        .send_local_message(SendMessageInput {
            conversation_id: input.conversation_id.clone(),
            sender_principal_id: active_human,
            text: input.text,
            reply_to_message_id: None,
        })
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://message/received", &sent.message);

    // P2-5: cancel any prior active turn for this conversation so streams never interleave
    services.turns.cancel_conversation(&input.conversation_id);

    let turn_id = format!("turn_{}", Uuid::now_v7());
    let cancel_rx = services.turns.register(&turn_id, &input.conversation_id);

    let db = Arc::clone(&services.db);
    let secrets = Arc::clone(&services.secrets);
    let turns = Arc::clone(&services.turns);
    let mcp_tools_ctx = services.mcp.discovered_tools_prompt_summary();
    let conv_id = input.conversation_id;
    let spawn_turn_id = turn_id.clone();

    tauri::async_runtime::spawn(async move {
        let app_for_events = app.clone();
        let ctx = AgentTurnContext {
            db,
            secret_store: secrets,
            mcp_tools_context: if mcp_tools_ctx.is_empty() {
                None
            } else {
                Some(mcp_tools_ctx)
            },
            turn_id: spawn_turn_id.clone(),
            conversation_id: conv_id,
            agent_principal_id: active_agent,
            cancel_rx,
        };
        let result = execute_personal_agent_turn(ctx, move |event| {
            let _ = app_for_events.emit("zenvio://agent/stream", &event);
        })
        .await;

        if let Ok(agent_msg) = result {
            let _ = app.emit("zenvio://message/received", &agent_msg);
        }
        turns.finish(&spawn_turn_id);
    });

    Ok(AgentChatStartOutput {
        turn_id,
        user_message: sent.message,
    })
}

#[tauri::command]
pub fn agent_chat_cancel(services: State<'_, AppServices>, turn_id: String) -> bool {
    services.turns.cancel(&turn_id)
}

#[tauri::command]
pub fn relay_config_get(services: State<'_, AppServices>) -> Result<RelayConfigSummary, String> {
    services
        .db
        .get_relay_config(services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn relay_config_save(
    services: State<'_, AppServices>,
    input: SaveRelayConfigInput,
) -> Result<RelayConfigSummary, String> {
    services
        .db
        .save_relay_config(input, services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn relay_token_set(
    services: State<'_, AppServices>,
    input: SetRelayTokenInput,
) -> Result<RelayConfigSummary, String> {
    let cfg = services
        .db
        .get_relay_config(services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    services
        .secrets
        .set_secret(&cfg.token_ref, &input.token)
        .map_err(|e| e.to_string())?;
    services
        .db
        .get_relay_config(services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn relay_token_delete(services: State<'_, AppServices>) -> Result<RelayConfigSummary, String> {
    let cfg = services
        .db
        .get_relay_config(services.secrets.as_ref())
        .map_err(|e| e.to_string())?;
    services
        .secrets
        .delete_secret(&cfg.token_ref)
        .map_err(|e| e.to_string())?;
    services
        .db
        .get_relay_config(services.secrets.as_ref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn sync_status_get(services: State<'_, AppServices>) -> SyncStatusSnapshot {
    services.sync.current_status()
}

#[tauri::command]
pub fn sync_connect(services: State<'_, AppServices>) -> Result<SyncStatusSnapshot, String> {
    services.sync.connect().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn sync_disconnect(services: State<'_, AppServices>) -> SyncStatusSnapshot {
    services.sync.disconnect()
}

#[tauri::command]
pub async fn sync_trigger(services: State<'_, AppServices>) -> Result<SyncStatusSnapshot, String> {
    services.sync.sync_once().await.map_err(|e| e.to_string())
}
