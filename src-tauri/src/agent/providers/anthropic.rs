use serde_json::{json, Value};
use tokio::sync::watch;

use super::{
    build_llm_http_client, consume_sse_data_lines, sanitize_error_text, send_with_cancel,
    BoxFuture, DeltaCallback, LlmError, LlmMessage, LlmProvider, LlmRequest, LlmRole,
};

const DEFAULT_ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const DEFAULT_MAX_TOKENS: u32 = 4096;

#[derive(Clone)]
pub struct AnthropicProvider {
    client: reqwest::Client,
}

impl Default for AnthropicProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl AnthropicProvider {
    pub fn new() -> Self {
        Self {
            client: build_llm_http_client(),
        }
    }

    fn endpoint_url(base_url: Option<&str>) -> String {
        let base = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_ANTHROPIC_BASE_URL)
            .trim_end_matches('/');
        if base.ends_with("/v1/messages") || base.ends_with("/messages") {
            base.to_string()
        } else if base.ends_with("/v1") {
            format!("{base}/messages")
        } else {
            format!("{base}/v1/messages")
        }
    }

    /// Normalize message history for Anthropic Messages API:
    /// 1. Extract `System` messages into the top-level `system` string.
    /// 2. Strip leading `Assistant` messages (Anthropic requires the first turn to be `user`),
    ///    preserving them as prior context inside `system`.
    /// 3. Coalesce consecutive same-role messages with `\n\n` so roles strictly alternate.
    pub(crate) fn normalize_messages(raw: &[LlmMessage]) -> (Option<String>, Vec<Value>) {
        let mut system_parts: Vec<String> = Vec::new();
        let mut alternating: Vec<(&'static str, String)> = Vec::new();

        for msg in raw {
            let trimmed = msg.content.trim();
            if trimmed.is_empty() {
                continue;
            }
            match msg.role {
                LlmRole::System => {
                    system_parts.push(trimmed.to_string());
                }
                LlmRole::User => {
                    if let Some((last_role, last_content)) = alternating.last_mut() {
                        if *last_role == "user" {
                            last_content.push_str("\n\n");
                            last_content.push_str(&msg.content);
                            continue;
                        }
                    }
                    alternating.push(("user", msg.content.clone()));
                }
                LlmRole::Assistant => {
                    if alternating.is_empty() {
                        // Move leading assistant greetings into system context instead of violating Anthropic's user-first rule
                        system_parts.push(format!("此前静使摘要：\n{trimmed}"));
                        continue;
                    }
                    if let Some((last_role, last_content)) = alternating.last_mut() {
                        if *last_role == "assistant" {
                            last_content.push_str("\n\n");
                            last_content.push_str(&msg.content);
                            continue;
                        }
                    }
                    alternating.push(("assistant", msg.content.clone()));
                }
            }
        }

        let system = if system_parts.is_empty() {
            None
        } else {
            Some(system_parts.join("\n\n"))
        };
        let messages = alternating
            .into_iter()
            .map(|(role, content)| json!({ "role": role, "content": content }))
            .collect();
        (system, messages)
    }
}

impl LlmProvider for AnthropicProvider {
    fn stream_chat<'a>(
        &'a self,
        request: LlmRequest,
        mut cancel_rx: watch::Receiver<bool>,
        mut on_delta: DeltaCallback<'a>,
    ) -> BoxFuture<'a, Result<String, LlmError>> {
        Box::pin(async move {
            if request.api_key.trim().is_empty() {
                return Err(LlmError::MissingApiKey);
            }

            let url = Self::endpoint_url(request.base_url.as_deref());
            let (system, messages) = Self::normalize_messages(&request.messages);

            let mut body = json!({
                "model": request.model,
                "max_tokens": DEFAULT_MAX_TOKENS,
                "temperature": request.temperature,
                "messages": messages,
                "stream": true,
            });
            if let Some(sys) = system {
                body["system"] = json!(sys);
            }

            let builder = self
                .client
                .post(&url)
                .header("x-api-key", &request.api_key)
                .header("anthropic-version", ANTHROPIC_API_VERSION)
                .json(&body);
            let response = send_with_cancel(builder, &mut cancel_rx, &request.api_key).await?;

            let status = response.status();
            if !status.is_success() {
                let raw = response.text().await.unwrap_or_default();
                let clean = sanitize_error_text(&raw, &request.api_key);
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(LlmError::InvalidApiKey(clean));
                }
                return Err(LlmError::ApiError {
                    status: status.as_u16(),
                    message: clean,
                });
            }

            let mut full_text = String::new();
            consume_sse_data_lines(response, cancel_rx, &request.api_key, |data| {
                if data.is_empty() {
                    return Ok(true);
                }
                let parsed: Value = serde_json::from_str(data)
                    .map_err(|err| LlmError::ParseError(err.to_string()))?;

                let event_type = parsed.get("type").and_then(Value::as_str).unwrap_or("");
                match event_type {
                    "content_block_delta" => {
                        let delta = parsed.get("delta");
                        if delta.and_then(|d| d.get("type")).and_then(Value::as_str)
                            == Some("text_delta")
                        {
                            if let Some(text) = delta
                                .and_then(|d| d.get("text"))
                                .and_then(Value::as_str)
                            {
                                if !text.is_empty() {
                                    full_text.push_str(text);
                                    on_delta(text.to_string());
                                }
                            }
                        }
                    }
                    "message_stop" => return Ok(false),
                    "error" => {
                        let msg = parsed
                            .get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(Value::as_str)
                            .unwrap_or("Anthropic stream error");
                        return Err(LlmError::ApiError {
                            status: 500,
                            message: sanitize_error_text(msg, &request.api_key),
                        });
                    }
                    _ => {}
                }
                Ok(true)
            })
            .await?;

            Ok(full_text)
        })
    }
}
