use tauri::{AppHandle, Emitter, State};
use zenvio_protocol::{
    ApprovalDecisionInput, ApprovalDecisionOutput, ApprovalRequest, Conversation, MessageEnvelope,
    Principal, SendMessageInput, SendMessageOutput, WorkbenchSnapshot,
};

use crate::db::Database;

#[tauri::command]
pub fn workbench_bootstrap(db: State<'_, Database>) -> Result<WorkbenchSnapshot, String> {
    db.load_workbench_snapshot().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn conversation_list(db: State<'_, Database>) -> Result<Vec<Conversation>, String> {
    db.list_conversations().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn message_list(
    db: State<'_, Database>,
    conversation_id: String,
) -> Result<Vec<MessageEnvelope>, String> {
    db.list_messages(&conversation_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn principal_list(db: State<'_, Database>) -> Result<Vec<Principal>, String> {
    db.list_principals().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn approval_list(db: State<'_, Database>) -> Result<Vec<ApprovalRequest>, String> {
    db.list_approvals().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn message_send(
    app: AppHandle,
    db: State<'_, Database>,
    input: SendMessageInput,
) -> Result<SendMessageOutput, String> {
    let output = db.send_local_message(input).map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://message/received", &output.message);
    Ok(output)
}

#[tauri::command]
pub fn approval_decide(
    app: AppHandle,
    db: State<'_, Database>,
    input: ApprovalDecisionInput,
) -> Result<ApprovalDecisionOutput, String> {
    let output = db.decide_approval(input).map_err(|e| e.to_string())?;
    let _ = app.emit("zenvio://approval/updated", &output.approval);
    if let Some(ref msg) = output.emitted_message {
        let _ = app.emit("zenvio://message/received", msg);
    }
    Ok(output)
}
