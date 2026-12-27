use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use zenvio_protocol::{
    AgentStreamEvent, AgentStreamEventKind, LlmProviderKind, MessageEnvelope, MessageType,
    PrincipalKind,
};

use crate::agent::providers::{
    AnthropicProvider, LlmError, LlmMessage, LlmProvider, LlmRequest, LlmRole,
    OpenAiCompatibleProvider,
};
use crate::db::Database;
use crate::secrets::SecretStore;

const MAX_CONTEXT_MESSAGES: usize = 20;

#[derive(Default)]
pub struct AgentTurnManager {
    active_turns: Mutex<HashMap<String, watch::Sender<bool>>>,
}

impl AgentTurnManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, turn_id: &str) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        if let Ok(mut guard) = self.active_turns.lock() {
            guard.insert(turn_id.to_string(), tx);
        }
        rx
    }

    pub fn cancel(&self, turn_id: &str) -> bool {
        if let Ok(guard) = self.active_turns.lock() {
            if let Some(tx) = guard.get(turn_id) {
                let _ = tx.send(true);
                return true;
            }
        }
        false
    }

    pub fn finish(&self, turn_id: &str) {
        if let Ok(mut guard) = self.active_turns.lock() {
            guard.remove(turn_id);
        }
    }
}

pub async fn execute_personal_agent_turn<F>(
    db: Arc<Database>,
    secret_store: Arc<dyn SecretStore>,
    mcp_tools_context: Option<String>,
    turn_id: String,
    conversation_id: String,
    agent_principal_id: String,
    cancel_rx: watch::Receiver<bool>,
    mut on_event: F,
) -> Result<MessageEnvelope, LlmError>
where
    F: FnMut(AgentStreamEvent) + Send,
{
    let config = db
        .get_default_agent_config(&agent_principal_id, secret_store.as_ref())
        .map_err(|err| LlmError::Network(err.to_string()))?
        .ok_or(LlmError::MissingApiKey)?;

    let api_key = secret_store
        .get_secret(&config.api_key_ref)
        .map_err(|err| LlmError::Network(err.to_string()))?
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            let err = LlmError::MissingApiKey;
            on_event(AgentStreamEvent {
                turn_id: turn_id.clone(),
                conversation_id: conversation_id.clone(),
                kind: AgentStreamEventKind::Error,
                delta: None,
                message: None,
                error: Some(err.to_string()),
                error_code: Some(err.error_code().to_string()),
            });
            err
        })?;

    let principals = db
        .list_principals()
        .map_err(|err| LlmError::Network(err.to_string()))?;
    let history = db
        .list_messages(&conversation_id)
        .map_err(|err| LlmError::Network(err.to_string()))?;

    let mut llm_messages = Vec::new();
    let mut system_prompt = config.system_prompt.trim().to_string();
    if let Some(tools_hint) = mcp_tools_context.filter(|s| !s.trim().is_empty()) {
        if !system_prompt.is_empty() {
            system_prompt.push_str("\n\n");
        }
        system_prompt.push_str(&tools_hint);
    }
    if !system_prompt.is_empty() {
        llm_messages.push(LlmMessage {
            role: LlmRole::System,
            content: system_prompt,
        });
    }

    let start_idx = history.len().saturating_sub(MAX_CONTEXT_MESSAGES);
    for msg in &history[start_idx..] {
        if !matches!(msg.msg_type, MessageType::Text | MessageType::Markdown) {
            continue;
        }
        let Some(text) = msg.content.get("text").and_then(|v| v.as_str()) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let is_agent = principals
            .iter()
            .find(|p| p.id == msg.sender_principal_id)
            .map(|p| p.kind == PrincipalKind::PersonalAgent)
            .unwrap_or(false);
        llm_messages.push(LlmMessage {
            role: if is_agent {
                LlmRole::Assistant
            } else {
                LlmRole::User
            },
            content: text.to_string(),
        });
    }

    on_event(AgentStreamEvent {
        turn_id: turn_id.clone(),
        conversation_id: conversation_id.clone(),
        kind: AgentStreamEventKind::Started,
        delta: None,
        message: None,
        error: None,
        error_code: None,
    });

    let request = LlmRequest {
        model: config.model_name.clone(),
        base_url: config.base_url.clone(),
        api_key,
        messages: llm_messages,
        temperature: config.temperature,
    };

    let provider: Box<dyn LlmProvider> = match config.provider_kind {
        LlmProviderKind::OpenaiCompatible => Box::new(OpenAiCompatibleProvider::new()),
        LlmProviderKind::Anthropic => Box::new(AnthropicProvider::new()),
    };

    let event_turn_id = turn_id.clone();
    let event_conv_id = conversation_id.clone();
    let stream_result = provider
        .stream_chat(
            request,
            cancel_rx,
            Box::new(|delta| {
                on_event(AgentStreamEvent {
                    turn_id: event_turn_id.clone(),
                    conversation_id: event_conv_id.clone(),
                    kind: AgentStreamEventKind::Delta,
                    delta: Some(delta),
                    message: None,
                    error: None,
                    error_code: None,
                });
            }),
        )
        .await;

    match stream_result {
        Ok(full_text) => {
            let final_text = if full_text.trim().is_empty() {
                "（模型未返回正文内容）".to_string()
            } else {
                full_text
            };
            let persisted = db
                .append_agent_message(&conversation_id, &agent_principal_id, &final_text)
                .map_err(|err| LlmError::Network(err.to_string()))?;

            on_event(AgentStreamEvent {
                turn_id,
                conversation_id,
                kind: AgentStreamEventKind::Completed,
                delta: None,
                message: Some(persisted.clone()),
                error: None,
                error_code: None,
            });
            Ok(persisted)
        }
        Err(err) => {
            on_event(AgentStreamEvent {
                turn_id,
                conversation_id,
                kind: AgentStreamEventKind::Error,
                delta: None,
                message: None,
                error: Some(err.to_string()),
                error_code: Some(err.error_code().to_string()),
            });
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::time::Duration;

    use axum::body::{Body, Bytes};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::post;
    use axum::Router;
    use futures_util::stream;
    use zenvio_protocol::{SaveAgentConfigInput, SendMessageInput};

    use super::*;
    use crate::secrets::InMemorySecretStore;

    async fn spawn_mock_server(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve mock llm");
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn openai_compatible_sse_streaming_persists_reply_and_isolates_secret() {
        let secret_key = "sk-zenvio-mock-secret-998877";
        let expected_auth = format!("Bearer {secret_key}");

        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap| {
                let expected = expected_auth.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != expected {
                        return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                    }

                    let chunks: Vec<Result<Bytes, Infallible>> = vec![
                        Ok(Bytes::from(
                            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
                        )),
                        Ok(Bytes::from(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"你好，\"}}]}\n\n",
                        )),
                        Ok(Bytes::from(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"我是你的静使。\"}}]}\n\n",
                        )),
                        Ok(Bytes::from("data: [DONE]\n\n")),
                    ];
                    let body = Body::from_stream(stream::iter(chunks));
                    (
                        StatusCode::OK,
                        [("content-type", "text/event-stream")],
                        body,
                    )
                        .into_response()
                }
            }),
        );
        let base_url = format!("{}/v1", spawn_mock_server(app).await);

        // Use a real temporary SQLite file so we can scan raw DB bytes for secret leakage!
        let tmp_path = std::env::temp_dir().join(format!(
            "zenvio_m2_secret_isolation_{}.sqlite3",
            uuid::Uuid::now_v7()
        ));
        let db = Arc::new(Database::open(&tmp_path).expect("open temp sqlite"));
        let secrets = Arc::new(InMemorySecretStore::new());
        db.seed_if_empty().expect("seed db");

        secrets
            .set_secret("zenvio:keyring:llm:default", secret_key)
            .expect("store api key in mock keyring");
        db.save_agent_config(
            SaveAgentConfigInput {
                principal_id: "agent_lin".to_string(),
                provider_kind: LlmProviderKind::OpenaiCompatible,
                base_url: Some(base_url),
                model_name: "mock-gpt".to_string(),
                system_prompt: "保持安静简洁".to_string(),
                temperature: 0.2,
            },
            secrets.as_ref(),
        )
        .expect("save openai config");

        db.send_local_message(SendMessageInput {
            conversation_id: "conv_agent_dm".to_string(),
            sender_principal_id: "human_lin".to_string(),
            text: "帮我总结今日安排".to_string(),
            reply_to_message_id: None,
        })
        .expect("persist user message");

        let (_tx, cancel_rx) = watch::channel(false);
        let mut deltas = Vec::new();
        let mut saw_started = false;
        let mut saw_completed = false;

        let reply = execute_personal_agent_turn(
            Arc::clone(&db),
            secrets.clone(),
            None,
            "turn_openai_1".to_string(),
            "conv_agent_dm".to_string(),
            "agent_lin".to_string(),
            cancel_rx,
            |ev| match ev.kind {
                AgentStreamEventKind::Started => saw_started = true,
                AgentStreamEventKind::Delta => {
                    if let Some(d) = ev.delta {
                        deltas.push(d);
                    }
                }
                AgentStreamEventKind::Completed => saw_completed = true,
                AgentStreamEventKind::Error => panic!("unexpected error event: {:?}", ev.error),
            },
        )
        .await
        .expect("openai streaming turn succeeds");

        assert!(saw_started);
        assert!(saw_completed);
        assert_eq!(deltas, vec!["你好，", "我是你的静使。"]);
        assert_eq!(
            reply.content.get("text").and_then(|v| v.as_str()),
            Some("你好，我是你的静使。")
        );

        let messages = db.list_messages("conv_agent_dm").expect("list messages");
        assert!(messages.iter().any(|m| m.id == reply.id));

        // Security invariant: raw API key must NEVER appear in the SQLite database file!
        let db_bytes = std::fs::read(&tmp_path).expect("read sqlite file bytes");
        assert!(
            !db_bytes
                .windows(secret_key.len())
                .any(|window| window == secret_key.as_bytes()),
            "API key leaked into SQLite database file!"
        );
        let _ = std::fs::remove_file(&tmp_path);
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-shm"));
    }

    #[tokio::test]
    async fn anthropic_sse_streaming_persists_reply() {
        let secret_key = "sk-ant-mock-key-1234";

        let app = Router::new().route(
            "/v1/messages",
            post(move |headers: HeaderMap| async move {
                let key = headers
                    .get("x-api-key")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let version = headers
                    .get("anthropic-version")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if key != secret_key || version != "2023-06-01" {
                    return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                }

                let chunks: Vec<Result<Bytes, Infallible>> = vec![
                    Ok(Bytes::from(
                        "event: message_start\ndata: {\"type\":\"message_start\"}\n\n",
                    )),
                    Ok(Bytes::from(
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"已收到，\"}}\n\n",
                    )),
                    Ok(Bytes::from(
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"周三 15:00 已锁定。\"}}\n\n",
                    )),
                    Ok(Bytes::from(
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                    )),
                ];
                let body = Body::from_stream(stream::iter(chunks));
                (
                    StatusCode::OK,
                    [("content-type", "text/event-stream")],
                    body,
                )
                    .into_response()
            }),
        );
        let base_url = spawn_mock_server(app).await;

        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let secrets = Arc::new(InMemorySecretStore::new());
        db.seed_if_empty().expect("seed db");
        secrets
            .set_secret("zenvio:keyring:llm:default", secret_key)
            .expect("set key");
        db.save_agent_config(
            SaveAgentConfigInput {
                principal_id: "agent_lin".to_string(),
                provider_kind: LlmProviderKind::Anthropic,
                base_url: Some(base_url),
                model_name: "claude-sonnet-4-20250514".to_string(),
                system_prompt: "你是静使".to_string(),
                temperature: 0.3,
            },
            secrets.as_ref(),
        )
        .expect("save anthropic config");

        let (_tx, cancel_rx) = watch::channel(false);
        let mut deltas = Vec::new();
        let reply = execute_personal_agent_turn(
            Arc::clone(&db),
            secrets,
            None,
            "turn_ant_1".to_string(),
            "conv_agent_dm".to_string(),
            "agent_lin".to_string(),
            cancel_rx,
            |ev| {
                if let (AgentStreamEventKind::Delta, Some(d)) = (ev.kind, ev.delta) {
                    deltas.push(d);
                }
            },
        )
        .await
        .expect("anthropic turn succeeds");

        assert_eq!(deltas, vec!["已收到，", "周三 15:00 已锁定。"]);
        assert_eq!(
            reply.content.get("text").and_then(|v| v.as_str()),
            Some("已收到，周三 15:00 已锁定。")
        );
    }

    #[tokio::test]
    async fn missing_and_invalid_api_keys_return_clean_sanitized_errors() {
        // 1. Missing key emits error event with error_code = missing_api_key
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let secrets = Arc::new(InMemorySecretStore::new());
        db.seed_if_empty().expect("seed db");

        let (_tx, cancel_rx) = watch::channel(false);
        let mut error_codes = Vec::new();
        let missing = execute_personal_agent_turn(
            Arc::clone(&db),
            secrets.clone(),
            None,
            "turn_missing".to_string(),
            "conv_agent_dm".to_string(),
            "agent_lin".to_string(),
            cancel_rx,
            |ev| {
                if let Some(code) = ev.error_code {
                    error_codes.push(code);
                }
            },
        )
        .await;
        assert!(matches!(missing, Err(LlmError::MissingApiKey)));
        assert_eq!(error_codes, vec!["missing_api_key"]);

        // 2. HTTP 401 echoing secret must be mapped to InvalidApiKey and sanitized
        let leaked_key = "sk-echo-secret-test-key";
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || async move {
                (
                    StatusCode::UNAUTHORIZED,
                    format!("invalid token: {leaked_key}"),
                )
            }),
        );
        let base_url = format!("{}/v1", spawn_mock_server(app).await);

        secrets
            .set_secret("zenvio:keyring:llm:default", leaked_key)
            .expect("set key");
        db.save_agent_config(
            SaveAgentConfigInput {
                principal_id: "agent_lin".to_string(),
                provider_kind: LlmProviderKind::OpenaiCompatible,
                base_url: Some(base_url),
                model_name: "mock-gpt".to_string(),
                system_prompt: "test".to_string(),
                temperature: 0.1,
            },
            secrets.as_ref(),
        )
        .expect("save config");

        let (_tx2, cancel_rx2) = watch::channel(false);
        let err = execute_personal_agent_turn(
            Arc::clone(&db),
            secrets,
            None,
            "turn_401".to_string(),
            "conv_agent_dm".to_string(),
            "agent_lin".to_string(),
            cancel_rx2,
            |_| {},
        )
        .await
        .expect_err("must fail with 401");

        assert_eq!(err.error_code(), "invalid_api_key");
        assert!(
            !err.to_string().contains(leaked_key),
            "error message leaked raw API key!"
        );
        assert!(err.to_string().contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn turn_manager_cancels_in_flight_stream() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async move {
                let slow_stream = stream::unfold(0u8, |state| async move {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    if state >= 10 {
                        None
                    } else {
                        Some((
                            Ok::<Bytes, Infallible>(Bytes::from(
                                "data: {\"choices\":[{\"delta\":{\"content\":\"chunk\"}}]}\n\n",
                            )),
                            state + 1,
                        ))
                    }
                });
                (
                    StatusCode::OK,
                    [("content-type", "text/event-stream")],
                    Body::from_stream(slow_stream),
                )
            }),
        );
        let base_url = format!("{}/v1", spawn_mock_server(app).await);

        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let secrets = Arc::new(InMemorySecretStore::new());
        db.seed_if_empty().expect("seed db");
        secrets
            .set_secret("zenvio:keyring:llm:default", "sk-cancel-test")
            .expect("set key");
        db.save_agent_config(
            SaveAgentConfigInput {
                principal_id: "agent_lin".to_string(),
                provider_kind: LlmProviderKind::OpenaiCompatible,
                base_url: Some(base_url),
                model_name: "mock-gpt".to_string(),
                system_prompt: "test".to_string(),
                temperature: 0.1,
            },
            secrets.as_ref(),
        )
        .expect("save config");

        let manager = Arc::new(AgentTurnManager::new());
        let cancel_rx = manager.register("turn_cancel_1");
        let mgr_clone = Arc::clone(&manager);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            assert!(mgr_clone.cancel("turn_cancel_1"));
        });

        let result = execute_personal_agent_turn(
            db,
            secrets,
            None,
            "turn_cancel_1".to_string(),
            "conv_agent_dm".to_string(),
            "agent_lin".to_string(),
            cancel_rx,
            |_| {},
        )
        .await;

        assert!(matches!(result, Err(LlmError::Cancelled)));
        manager.finish("turn_cancel_1");
    }
}
