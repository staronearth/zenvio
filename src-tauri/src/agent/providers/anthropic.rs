use serde_json::{json, Value};
use tokio::sync::watch;

use super::{
    consume_sse_data_lines, sanitize_error_text, BoxFuture, DeltaCallback, LlmError, LlmProvider,
    LlmRequest, LlmRole,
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
            client: reqwest::Client::new(),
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
}

impl LlmProvider for AnthropicProvider {
    fn stream_chat<'a>(
        &'a self,
        request: LlmRequest,
        cancel_rx: watch::Receiver<bool>,
        mut on_delta: DeltaCallback<'a>,
    ) -> BoxFuture<'a, Result<String, LlmError>> {
        Box::pin(async move {
            if request.api_key.trim().is_empty() {
                return Err(LlmError::MissingApiKey);
            }

            let url = Self::endpoint_url(request.base_url.as_deref());
            let mut system_parts = Vec::new();
            let mut messages = Vec::new();

            for msg in &request.messages {
                match msg.role {
                    LlmRole::System => {
                        if !msg.content.trim().is_empty() {
                            system_parts.push(msg.content.trim().to_string());
                        }
                    }
                    LlmRole::User => {
                        messages.push(json!({ "role": "user", "content": msg.content }));
                    }
                    LlmRole::Assistant => {
                        messages.push(json!({ "role": "assistant", "content": msg.content }));
                    }
                }
            }

            let mut body = json!({
                "model": request.model,
                "max_tokens": DEFAULT_MAX_TOKENS,
                "temperature": request.temperature,
                "messages": messages,
                "stream": true,
            });
            if !system_parts.is_empty() {
                body["system"] = json!(system_parts.join("\n\n"));
            }

            let response = self
                .client
                .post(&url)
                .header("x-api-key", &request.api_key)
                .header("anthropic-version", ANTHROPIC_API_VERSION)
                .json(&body)
                .send()
                .await
                .map_err(|err| {
                    LlmError::Network(sanitize_error_text(&err.to_string(), &request.api_key))
                })?;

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
