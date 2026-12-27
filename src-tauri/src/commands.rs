use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;
use zenvio_protocol::{
    AgentChatInput, AgentChatStartOutput, AgentConfigSummary, ApprovalDecisionInput,
    ApprovalDecisionOutput, ApprovalRequest, Conversation, CreateConversationInput,
    DeleteApiKeyInput, MessageEnvelope, Principal, RelayConfigSummary, SaveAgentConfigInput,
    SaveRelayConfigInput, SendMessageInput, SendMessageOutput, SetApiKeyInput, SetRelayTokenInput,
    SyncStatusSnapshot, WorkbenchSnapshot,
};

use crate::agent::runtime::{execute_personal_agent_turn, AgentTurnManager};
use crate::db::Database;
use crate::secrets::SecretStore;
use crate::sync::SyncEngine;

pub struct AppServices {
    pub db: Arc<Database>,
    pub secrets: Arc<dyn SecretStore>,
    pub turns: Arc<AgentTurnManager>,
    pub sync: Arc<SyncEngine>,
}

#[tauri::command]
pub fn workbench_bootstrap(services: State<'_, AppServices>) -> Result<WorkbenchSnapshot, String> {
    let status = services.sync.current_status();
    services
        .db
        .load_workbench_snapshot(services.secrets.as_ref(), Some(status))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn conversation_list(services: State<'_, AppServices>) -> Result<Vec<Conversation>, String> {
    services.db.list_conversations().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn conversation_create(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: CreateConversationInput,
) -> Result<Conversation, String> {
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
    input: SendMessageInput,
) -> Result<SendMessageOutput, String> {
    let output = services
        .db
        .send_local_message(input)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://message/received", &output.message);
    services.sync.notify_outbox_ready();
    Ok(output)
}

#[tauri::command]
pub fn approval_decide(
    app: AppHandle,
    services: State<'_, AppServices>,
    input: ApprovalDecisionInput,
) -> Result<ApprovalDecisionOutput, String> {
    let output = services
        .db
        .decide_approval(input)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://approval/updated", &output.approval);
    if let Some(ref msg) = output.emitted_message {
        let _ = app.emit("zenvio://message/received", msg);
        services.sync.notify_outbox_ready();
    }
    Ok(output)
}

#[tauri::command]
pub fn agent_config_get(
    services: State<'_, AppServices>,
    principal_id: Option<String>,
) -> Result<Option<AgentConfigSummary>, String> {
    let target = principal_id.unwrap_or_else(|| "agent_lin".to_string());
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
    let sent = services
        .db
        .send_local_message(SendMessageInput {
            conversation_id: input.conversation_id.clone(),
            sender_principal_id: "human_lin".to_string(),
            text: input.text,
            reply_to_message_id: None,
        })
        .map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://message/received", &sent.message);

    let turn_id = format!("turn_{}", Uuid::now_v7());
    let cancel_rx = services.turns.register(&turn_id);

    let db = Arc::clone(&services.db);
    let secrets = Arc::clone(&services.secrets);
    let turns = Arc::clone(&services.turns);
    let conv_id = input.conversation_id;
    let spawn_turn_id = turn_id.clone();

    tauri::async_runtime::spawn(async move {
        let app_for_events = app.clone();
        let result = execute_personal_agent_turn(
            db,
            secrets,
            spawn_turn_id.clone(),
            conv_id,
            "agent_lin".to_string(),
            cancel_rx,
            move |event| {
                let _ = app_for_events.emit("zenvio://agent/stream", &event);
            },
        )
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
