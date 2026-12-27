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

struct ActiveTurn {
    conversation_id: String,
    cancel_tx: watch::Sender<bool>,
}

#[derive(Default)]
pub struct AgentTurnManager {
    active_turns: Mutex<HashMap<String, ActiveTurn>>,
}

impl AgentTurnManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, turn_id: &str, conversation_id: &str) -> watch::Receiver<bool> {
        let (cancel_tx, rx) = watch::channel(false);
        if let Ok(mut guard) = self.active_turns.lock() {
            guard.insert(
                turn_id.to_string(),
                ActiveTurn {
                    conversation_id: conversation_id.to_string(),
                    cancel_tx,
                },
            );
        }
        rx
    }

    pub fn cancel(&self, turn_id: &str) -> bool {
        if let Ok(guard) = self.active_turns.lock() {
            if let Some(turn) = guard.get(turn_id) {
                let _ = turn.cancel_tx.send(true);
                return true;
            }
        }
        false
    }

    pub fn cancel_conversation(&self, conversation_id: &str) {
        if let Ok(guard) = self.active_turns.lock() {
            for turn in guard.values() {
                if turn.conversation_id == conversation_id {
                    let _ = turn.cancel_tx.send(true);
                }
            }
        }
    }

    pub fn finish(&self, turn_id: &str) {
        if let Ok(mut guard) = self.active_turns.lock() {
            guard.remove(turn_id);
        }
    }
}

pub struct AgentTurnContext {
    pub db: Arc<Database>,
    pub secret_store: Arc<dyn SecretStore>,
    pub mcp_tools_context: Option<String>,
    pub turn_id: String,
    pub conversation_id: String,
    pub agent_principal_id: String,
    pub cancel_rx: watch::Receiver<bool>,
}

fn emit_error<F>(turn_id: &str, conversation_id: &str, err: &LlmError, on_event: &mut F)
where
    F: FnMut(AgentStreamEvent),
{
    on_event(AgentStreamEvent {
        turn_id: turn_id.to_string(),
        conversation_id: conversation_id.to_string(),
        kind: AgentStreamEventKind::Error,
        delta: None,
        message: None,
        error: Some(err.to_string()),
        error_code: Some(err.error_code().to_string()),
    });
}

pub async fn execute_personal_agent_turn<F>(
    ctx: AgentTurnContext,
    mut on_event: F,
) -> Result<MessageEnvelope, LlmError>
where
    F: FnMut(AgentStreamEvent) + Send,
{
    let AgentTurnContext {
        db,
        secret_store,
        mcp_tools_context,
        turn_id,
        conversation_id,
        agent_principal_id,
        cancel_rx,
    } = ctx;

    let config = match db
        .get_default_agent_config(&agent_principal_id, secret_store.as_ref())
        .map_err(|err| LlmError::Network(err.to_string()))
    {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            let err = LlmError::MissingApiKey;
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
        Err(err) => {
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
    };

    let api_key = match secret_store
        .get_secret(&config.api_key_ref)
        .map_err(|err| LlmError::Network(err.to_string()))
    {
        Ok(Some(v)) if !v.trim().is_empty() => v,
        Ok(_) => {
            let err = LlmError::MissingApiKey;
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
        Err(err) => {
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
    };

    let principals = match db
        .list_principals()
        .map_err(|err| LlmError::Network(err.to_string()))
    {
        Ok(p) => p,
        Err(err) => {
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
    };
    let history = match db
        .list_messages(&conversation_id)
        .map_err(|err| LlmError::Network(err.to_string()))
    {
        Ok(h) => h,
        Err(err) => {
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
            return Err(err);
        }
    };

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
            let persisted = match db
                .append_agent_message(&conversation_id, &agent_principal_id, &final_text)
                .map_err(|err| LlmError::Network(err.to_string()))
            {
                Ok(m) => m,
                Err(err) => {
                    emit_error(&turn_id, &conversation_id, &err, &mut on_event);
                    return Err(err);
                }
            };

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
            emit_error(&turn_id, &conversation_id, &err, &mut on_event);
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
    use axum::{Json, Router};
    use futures_util::stream;
    use serde_json::Value;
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
    async fn openai_compatible_sse_streaming_handles_split_utf8_chunks_and_isolates_secret() {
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

                    // P1-6: Split a 3-byte UTF-8 Chinese character ("静" = E9 9D 99) right across two TCP chunks!
                    let full_sse = "data: {\"choices\":[{\"delta\":{\"content\":\"你好，静使！\"}}]}\n\ndata: [DONE]\n\n";
                    let raw = full_sse.as_bytes();
                    let jing_pos = full_sse.find('静').expect("find CJK char");
                    // Split right after the first byte of '静'
                    let split_at = jing_pos + 1;
                    let chunks: Vec<Result<Bytes, Infallible>> = vec![
                        Ok(Bytes::copy_from_slice(&raw[..split_at])),
                        Ok(Bytes::copy_from_slice(&raw[split_at..])),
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
            AgentTurnContext {
                db: Arc::clone(&db),
                secret_store: secrets.clone(),
                mcp_tools_context: None,
                turn_id: "turn_openai_1".to_string(),
                conversation_id: "conv_agent_dm".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                cancel_rx,
            },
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
        assert_eq!(deltas, vec!["你好，静使！"]);
        assert_eq!(
            reply.content.get("text").and_then(|v| v.as_str()),
            Some("你好，静使！")
        );
        assert!(
            !reply
                .content
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .contains('\u{FFFD}'),
            "multi-byte UTF-8 character was corrupted across chunk boundary!"
        );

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
    async fn anthropic_normalizes_assistant_first_seeded_history_and_streams_reply() {
        let secret_key = "sk-ant-mock-key-1234";

        let app = Router::new().route(
            "/v1/messages",
            post(move |headers: HeaderMap, Json(payload): Json<Value>| async move {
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

                // P1-6: Anthropic strictly requires first message to be role="user" and alternating roles
                let msgs = payload
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if msgs.first().and_then(|m| m.get("role")).and_then(Value::as_str)
                    != Some("user")
                {
                    return (
                        StatusCode::BAD_REQUEST,
                        "messages: first message must use the user role",
                    )
                        .into_response();
                }
                for pair in msgs.windows(2) {
                    if pair[0].get("role") == pair[1].get("role") {
                        return (
                            StatusCode::BAD_REQUEST,
                            "messages: consecutive roles must alternate",
                        )
                            .into_response();
                    }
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

        // Send TWO consecutive user messages after seeded assistant greeting -> must still pass Anthropic!
        db.send_local_message(SendMessageInput {
            conversation_id: "conv_agent_dm".to_string(),
            sender_principal_id: "human_lin".to_string(),
            text: "第一条追问".to_string(),
            reply_to_message_id: None,
        })
        .expect("msg 1");
        db.send_local_message(SendMessageInput {
            conversation_id: "conv_agent_dm".to_string(),
            sender_principal_id: "human_lin".to_string(),
            text: "第二条追问：请锁定周三 15:00".to_string(),
            reply_to_message_id: None,
        })
        .expect("msg 2");

        let (_tx, cancel_rx) = watch::channel(false);
        let mut deltas = Vec::new();
        let reply = execute_personal_agent_turn(
            AgentTurnContext {
                db: Arc::clone(&db),
                secret_store: secrets,
                mcp_tools_context: None,
                turn_id: "turn_ant_1".to_string(),
                conversation_id: "conv_agent_dm".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                cancel_rx,
            },
            |ev| {
                if let (AgentStreamEventKind::Delta, Some(d)) = (ev.kind, ev.delta) {
                    deltas.push(d);
                }
            },
        )
        .await
        .expect("anthropic turn succeeds with assistant-first seeded history");

        assert_eq!(deltas, vec!["已收到，", "周三 15:00 已锁定。"]);
        assert_eq!(
            reply.content.get("text").and_then(|v| v.as_str()),
            Some("已收到，周三 15:00 已锁定。")
        );
    }

    #[tokio::test]
    async fn missing_and_invalid_api_keys_return_clean_sanitized_errors() {
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let secrets = Arc::new(InMemorySecretStore::new());
        db.seed_if_empty().expect("seed db");

        let (_tx, cancel_rx) = watch::channel(false);
        let mut error_codes = Vec::new();
        let missing = execute_personal_agent_turn(
            AgentTurnContext {
                db: Arc::clone(&db),
                secret_store: secrets.clone(),
                mcp_tools_context: None,
                turn_id: "turn_missing".to_string(),
                conversation_id: "conv_agent_dm".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                cancel_rx,
            },
            |ev| {
                if let Some(code) = ev.error_code {
                    error_codes.push(code);
                }
            },
        )
        .await;
        assert!(matches!(missing, Err(LlmError::MissingApiKey)));
        assert_eq!(error_codes, vec!["missing_api_key"]);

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
            AgentTurnContext {
                db: Arc::clone(&db),
                secret_store: secrets,
                mcp_tools_context: None,
                turn_id: "turn_401".to_string(),
                conversation_id: "conv_agent_dm".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                cancel_rx: cancel_rx2,
            },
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
    async fn turn_manager_cancels_before_headers_and_in_flight() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async move {
                // Delay response headers to verify pre-header cancellation (P1-6)
                tokio::time::sleep(Duration::from_secs(5)).await;
                (StatusCode::OK, "late").into_response()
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
        let cancel_rx = manager.register("turn_cancel_1", "conv_agent_dm");
        let mgr_clone = Arc::clone(&manager);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            assert!(mgr_clone.cancel("turn_cancel_1"));
        });

        let started = std::time::Instant::now();
        let result = execute_personal_agent_turn(
            AgentTurnContext {
                db,
                secret_store: secrets,
                mcp_tools_context: None,
                turn_id: "turn_cancel_1".to_string(),
                conversation_id: "conv_agent_dm".to_string(),
                agent_principal_id: "agent_lin".to_string(),
                cancel_rx,
            },
            |_| {},
        )
        .await;

        assert!(matches!(result, Err(LlmError::Cancelled)));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "pre-header cancellation should abort promptly"
        );
        manager.finish("turn_cancel_1");
    }
}
