//! Axum HTTP/JSON REST server for private & hybrid deployments of **Zenvio（静使）**.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use zenvio_core::{
    AddNoteInput, AgentCommandInput, CreateCalendarEventInput, CreateKnowledgeDocInput,
    EngineError, InquiryRequestInput, MeetingRequestInput, ResolveDecisionInput, ZenvioEngine,
};
use zenvio_protocol::{AuthorizationPolicy, DecisionAction};

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<ZenvioEngine>,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
    code: &'static str,
}

struct ApiError(EngineError);

impl From<EngineError> for ApiError {
    fn from(value: EngineError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self.0 {
            EngineError::EmployeeNotFound(_)
            | EngineError::MatterNotFound(_)
            | EngineError::DecisionCardNotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            EngineError::PermissionDenied(_) => (StatusCode::FORBIDDEN, "permission_denied"),
            EngineError::InvalidRequest(_) | EngineError::Protocol(_) => {
                (StatusCode::BAD_REQUEST, "invalid_request")
            }
            EngineError::Persistence(_) => (StatusCode::INTERNAL_SERVER_ERROR, "persistence_error"),
        };
        (
            status,
            Json(ErrorBody {
                error: self.0.to_string(),
                code,
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
struct ResolveDecisionBody {
    actor_employee_id: String,
    action: DecisionAction,
    reply: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AddNoteBody {
    actor_employee_id: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ToggleActionBody {
    actor_employee_id: String,
}

pub fn build_router(engine: Arc<ZenvioEngine>, static_ui_dir: Option<PathBuf>) -> Router {
    let state = AppState { engine };

    let api = Router::new()
        .route("/health", get(health))
        .route("/employees", get(list_employees))
        .route("/workspace/{employee_id}", get(get_workspace))
        .route("/intents/command", post(execute_command))
        .route("/intents/meeting", post(coordinate_meeting))
        .route("/intents/inquiry", post(inquire_cross_dept))
        .route("/decisions/{card_id}/resolve", post(resolve_decision))
        .route("/matters/{matter_id}/notes", post(add_inline_note))
        .route(
            "/matters/{matter_id}/actions/{action_id}/toggle",
            post(toggle_action_item),
        )
        .route("/policies/{employee_id}", put(update_policy))
        .route("/knowledge", post(add_knowledge_doc))
        .route("/calendar", post(add_calendar_event))
        .route("/demo/reset", post(reset_demo))
        .with_state(state);

    let mut router = Router::new().nest("/api", api).layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
            .allow_headers(Any),
    );

    if let Some(dir) = static_ui_dir {
        if dir.exists() {
            router = router.fallback_service(ServeDir::new(dir));
        }
    }

    router
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "service": "zenvio-server",
        "version": env!("CARGO_PKG_VERSION"),
        "model_provider": state.engine.provider_name()
    }))
}

async fn list_employees(State(state): State<AppState>) -> impl IntoResponse {
    let employees = state.engine.list_org_employees("org_nebula").await;
    Json(employees)
}

async fn get_workspace(
    State(state): State<AppState>,
    Path(employee_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let view = state.engine.get_workspace_view(&employee_id).await?;
    Ok(Json(view))
}

async fn execute_command(
    State(state): State<AppState>,
    Json(input): Json<AgentCommandInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state.engine.execute_agent_command(input).await?;
    Ok(Json(res))
}

async fn coordinate_meeting(
    State(state): State<AppState>,
    Json(input): Json<MeetingRequestInput>,
) -> Result<impl IntoResponse, ApiError> {
    let matter = state.engine.coordinate_meeting(input).await?;
    Ok(Json(matter))
}

async fn inquire_cross_dept(
    State(state): State<AppState>,
    Json(input): Json<InquiryRequestInput>,
) -> Result<impl IntoResponse, ApiError> {
    let matter = state.engine.inquire_cross_dept(input).await?;
    Ok(Json(matter))
}

async fn resolve_decision(
    State(state): State<AppState>,
    Path(card_id): Path<String>,
    Json(body): Json<ResolveDecisionBody>,
) -> Result<impl IntoResponse, ApiError> {
    let (card, matter) = state
        .engine
        .resolve_decision(ResolveDecisionInput {
            actor_employee_id: body.actor_employee_id,
            decision_card_id: card_id,
            action: body.action,
            reply: body.reply,
        })
        .await?;
    Ok(Json(serde_json::json!({ "decision_card": card, "matter": matter })))
}

async fn add_inline_note(
    State(state): State<AppState>,
    Path(matter_id): Path<String>,
    Json(body): Json<AddNoteBody>,
) -> Result<impl IntoResponse, ApiError> {
    let matter = state
        .engine
        .add_inline_note(AddNoteInput {
            actor_employee_id: body.actor_employee_id,
            matter_id,
            content: body.content,
        })
        .await?;
    Ok(Json(matter))
}

async fn toggle_action_item(
    State(state): State<AppState>,
    Path((matter_id, action_id)): Path<(String, String)>,
    Json(body): Json<ToggleActionBody>,
) -> Result<impl IntoResponse, ApiError> {
    let matter = state
        .engine
        .toggle_action_item(&body.actor_employee_id, &matter_id, &action_id)
        .await?;
    Ok(Json(matter))
}

async fn update_policy(
    State(state): State<AppState>,
    Path(employee_id): Path<String>,
    Json(mut policy): Json<AuthorizationPolicy>,
) -> Result<impl IntoResponse, ApiError> {
    policy.employee_id = employee_id;
    let updated = state.engine.update_policy(policy).await?;
    Ok(Json(updated))
}

async fn add_knowledge_doc(
    State(state): State<AppState>,
    Json(input): Json<CreateKnowledgeDocInput>,
) -> Result<impl IntoResponse, ApiError> {
    let doc = state.engine.add_knowledge_doc(input).await?;
    Ok(Json(doc))
}

async fn add_calendar_event(
    State(state): State<AppState>,
    Json(input): Json<CreateCalendarEventInput>,
) -> Result<impl IntoResponse, ApiError> {
    let ev = state.engine.add_calendar_event(input).await?;
    Ok(Json(ev))
}

async fn reset_demo(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    state.engine.reset_demo_data().await?;
    Ok(Json(serde_json::json!({ "status": "reset" })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn read_json(resp: Response) -> serde_json::Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn server_http_endpoints_smoke_test() {
        let engine = Arc::new(ZenvioEngine::new_demo_in_memory());
        let app = build_router(engine, None);

        // 1. Health check
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = read_json(resp).await;
        assert_eq!(body["status"], "ok");

        // 2. Get Lin's workspace
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/workspace/emp_lin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ws = read_json(resp).await;
        assert_eq!(ws["current_employee"]["name"], "林知微");
        assert!(ws["colleagues"].as_array().unwrap().len() >= 4);

        // 3. Execute natural-language sensitive inquiry -> escalates to Zhou's Decision Inbox
        let cmd_payload = serde_json::json!({
            "actor_employee_id": "emp_lin",
            "instruction": "请帮我向周明远查询 Q2 区域毛利和部门预算剩余情况"
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/intents/command")
                    .header("content-type", "application/json")
                    .body(Body::from(cmd_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cmd_res = read_json(resp).await;
        let matter_id = cmd_res["matter"]["id"].as_str().unwrap().to_string();
        assert_eq!(cmd_res["matter"]["status"], "waiting_human_decision");

        // 4. Add inline human note on the matter
        let note_payload = serde_json::json!({
            "actor_employee_id": "emp_lin",
            "content": "明远，只需给大概区间用于产品规划评审即可。"
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/matters/{matter_id}/notes"))
                    .header("content-type", "application/json")
                    .body(Body::from(note_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let noted = read_json(resp).await;
        assert_eq!(noted["notes"].as_array().unwrap().len(), 1);

        // 5. Fetch Zhou's Decision Inbox & approve with redacted reply
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/workspace/emp_zhou")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let zhou_ws = read_json(resp).await;
        let card_id = zhou_ws["pending_decisions"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let resolve_payload = serde_json::json!({
            "actor_employee_id": "emp_zhou",
            "action": "approve_with_reply",
            "reply": "Q2 预计毛利在 45% 左右，预算余量充足。"
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/decisions/{card_id}/resolve"))
                    .header("content-type", "application/json")
                    .body(Body::from(resolve_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let resolved = read_json(resp).await;
        assert_eq!(resolved["matter"]["status"], "completed");

        // 6. Cross-org request returns 403 Forbidden
        let bad_payload = serde_json::json!({
            "initiator_employee_id": "emp_lin",
            "target_employee_ids": ["emp_ext_wu"],
            "topic": "跨租户测试",
            "question": "尝试越权读取"
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/intents/inquiry")
                    .header("content-type", "application/json")
                    .body(Body::from(bad_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }
}
