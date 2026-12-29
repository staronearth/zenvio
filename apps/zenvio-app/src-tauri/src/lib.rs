//! Tauri v2 desktop & mobile runtime for **Zenvio（静使）**.
//!
//! Integrates directly with `zenvio-core` by default and supports optional runtime switching
//! to a private-deployed `zenvio-server` endpoint.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::State;
use tokio::sync::RwLock;
use zenvio_core::{
    AddNoteInput, AgentCommandInput, AgentCommandResult, CreateCalendarEventInput,
    CreateKnowledgeDocInput, Employee, EmployeeWorkspaceView, InquiryRequestInput,
    MeetingRequestInput, ResolveDecisionInput, ZenvioEngine,
};
use zenvio_protocol::{AuthorizationPolicy, CalendarEvent, DecisionCard, KnowledgeDoc, Matter};

pub struct AppBackend {
    pub engine: Arc<ZenvioEngine>,
    pub remote_server_url: RwLock<Option<String>>,
    pub http: reqwest::Client,
}

impl AppBackend {
    pub fn new() -> Self {
        let initial_url = std::env::var("ZENVIO_SERVER_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        Self {
            engine: Arc::new(ZenvioEngine::new_demo_in_memory()),
            remote_server_url: RwLock::new(initial_url),
            http: reqwest::Client::new(),
        }
    }

    async fn server_url(&self) -> Option<String> {
        self.remote_server_url.read().await.clone()
    }
}

impl Default for AppBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionMode {
    pub mode: String,
    pub server_url: Option<String>,
    pub model_provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveDecisionResponse {
    pub decision_card: DecisionCard,
    pub matter: Matter,
}

#[tauri::command]
async fn get_connection_mode(state: State<'_, AppBackend>) -> Result<ConnectionMode, String> {
    let url = state.server_url().await;
    Ok(ConnectionMode {
        mode: if url.is_some() {
            "remote_server".into()
        } else {
            "embedded_core".into()
        },
        server_url: url,
        model_provider: state.engine.provider_name().to_string(),
    })
}

#[tauri::command]
async fn set_server_url(
    state: State<'_, AppBackend>,
    server_url: Option<String>,
) -> Result<ConnectionMode, String> {
    let normalized = server_url
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    *state.remote_server_url.write().await = normalized.clone();
    Ok(ConnectionMode {
        mode: if normalized.is_some() {
            "remote_server".into()
        } else {
            "embedded_core".into()
        },
        server_url: normalized,
        model_provider: state.engine.provider_name().to_string(),
    })
}

#[tauri::command]
async fn list_employees(state: State<'_, AppBackend>) -> Result<Vec<Employee>, String> {
    if let Some(base) = state.server_url().await {
        return remote_get(&state.http, &format!("{base}/api/employees")).await;
    }
    Ok(state.engine.list_org_employees("org_nebula").await)
}

#[tauri::command]
async fn get_workspace_view(
    state: State<'_, AppBackend>,
    employee_id: String,
) -> Result<EmployeeWorkspaceView, String> {
    if let Some(base) = state.server_url().await {
        return remote_get(&state.http, &format!("{base}/api/workspace/{employee_id}")).await;
    }
    state
        .engine
        .get_workspace_view(&employee_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn execute_agent_command(
    state: State<'_, AppBackend>,
    input: AgentCommandInput,
) -> Result<AgentCommandResult, String> {
    if let Some(base) = state.server_url().await {
        return remote_post(&state.http, &format!("{base}/api/intents/command"), &input).await;
    }
    state
        .engine
        .execute_agent_command(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn coordinate_meeting(
    state: State<'_, AppBackend>,
    input: MeetingRequestInput,
) -> Result<Matter, String> {
    if let Some(base) = state.server_url().await {
        return remote_post(&state.http, &format!("{base}/api/intents/meeting"), &input).await;
    }
    state
        .engine
        .coordinate_meeting(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn inquire_cross_dept(
    state: State<'_, AppBackend>,
    input: InquiryRequestInput,
) -> Result<Matter, String> {
    if let Some(base) = state.server_url().await {
        return remote_post(&state.http, &format!("{base}/api/intents/inquiry"), &input).await;
    }
    state
        .engine
        .inquire_cross_dept(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn resolve_decision(
    state: State<'_, AppBackend>,
    input: ResolveDecisionInput,
) -> Result<ResolveDecisionResponse, String> {
    if let Some(base) = state.server_url().await {
        let url = format!("{base}/api/decisions/{}/resolve", input.decision_card_id);
        let body = serde_json::json!({
            "actor_employee_id": input.actor_employee_id,
            "action": input.action,
            "reply": input.reply
        });
        return remote_post(&state.http, &url, &body).await;
    }
    let (decision_card, matter) = state
        .engine
        .resolve_decision(input)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ResolveDecisionResponse {
        decision_card,
        matter,
    })
}

#[tauri::command]
async fn add_inline_note(
    state: State<'_, AppBackend>,
    input: AddNoteInput,
) -> Result<Matter, String> {
    if let Some(base) = state.server_url().await {
        let url = format!("{base}/api/matters/{}/notes", input.matter_id);
        let body = serde_json::json!({
            "actor_employee_id": input.actor_employee_id,
            "content": input.content
        });
        return remote_post(&state.http, &url, &body).await;
    }
    state
        .engine
        .add_inline_note(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn toggle_action_item(
    state: State<'_, AppBackend>,
    actor_employee_id: String,
    matter_id: String,
    action_item_id: String,
) -> Result<Matter, String> {
    if let Some(base) = state.server_url().await {
        let url = format!("{base}/api/matters/{matter_id}/actions/{action_item_id}/toggle");
        let body = serde_json::json!({ "actor_employee_id": actor_employee_id });
        return remote_post(&state.http, &url, &body).await;
    }
    state
        .engine
        .toggle_action_item(&actor_employee_id, &matter_id, &action_item_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_policy(
    state: State<'_, AppBackend>,
    policy: AuthorizationPolicy,
) -> Result<AuthorizationPolicy, String> {
    if let Some(base) = state.server_url().await {
        let url = format!("{base}/api/policies/{}", policy.employee_id);
        let resp = state
            .http
            .put(&url)
            .json(&policy)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        return parse_remote_response(resp).await;
    }
    state
        .engine
        .update_policy(policy)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_knowledge_doc(
    state: State<'_, AppBackend>,
    input: CreateKnowledgeDocInput,
) -> Result<KnowledgeDoc, String> {
    if let Some(base) = state.server_url().await {
        return remote_post(&state.http, &format!("{base}/api/knowledge"), &input).await;
    }
    state
        .engine
        .add_knowledge_doc(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_calendar_event(
    state: State<'_, AppBackend>,
    input: CreateCalendarEventInput,
) -> Result<CalendarEvent, String> {
    if let Some(base) = state.server_url().await {
        return remote_post(&state.http, &format!("{base}/api/calendar"), &input).await;
    }
    state
        .engine
        .add_calendar_event(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reset_demo_data(state: State<'_, AppBackend>) -> Result<(), String> {
    if let Some(base) = state.server_url().await {
        let _: serde_json::Value =
            remote_post(&state.http, &format!("{base}/api/demo/reset"), &serde_json::json!({}))
                .await?;
        return Ok(());
    }
    state
        .engine
        .reset_demo_data()
        .await
        .map_err(|e| e.to_string())
}

async fn remote_get<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
) -> Result<T, String> {
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    parse_remote_response(resp).await
}

async fn remote_post<B: Serialize, T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    body: &B,
) -> Result<T, String> {
    let resp = client
        .post(url)
        .json(body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    parse_remote_response(resp).await
}

async fn parse_remote_response<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, String> {
    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_else(|_| "remote error".into());
        return Err(txt);
    }
    resp.json::<T>().await.map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppBackend::new())
        .invoke_handler(tauri::generate_handler![
            get_connection_mode,
            set_server_url,
            list_employees,
            get_workspace_view,
            execute_agent_command,
            coordinate_meeting,
            inquire_cross_dept,
            resolve_decision,
            add_inline_note,
            toggle_action_item,
            update_policy,
            add_knowledge_doc,
            add_calendar_event,
            reset_demo_data,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Zenvio Tauri application");
}

/// Explicit exported C symbol for desktop `cdylib` targets on GNU/LLVM toolchains
/// (prevents PE linker auto-export-all overflow while keeping `cdylib` mobile-ready).
#[cfg(not(mobile))]
#[no_mangle]
pub extern "C" fn zenvio_abi_version() -> u32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn app_backend_defaults_to_embedded_core_and_loads_demo_workspace() {
        let backend = AppBackend::new();
        assert!(backend.server_url().await.is_none());
        let view = backend.engine.get_workspace_view("emp_lin").await.unwrap();
        assert_eq!(view.current_employee.name, "林知微");
        assert!(view.colleagues.len() >= 4);
    }
}
