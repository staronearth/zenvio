use serde_json::{json, Value};
use tokio::sync::watch;

use super::{
    consume_sse_data_lines, sanitize_error_text, BoxFuture, DeltaCallback, LlmError, LlmProvider,
    LlmRequest, LlmRole,
};

const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Clone)]
pub struct OpenAiCompatibleProvider {
    client: reqwest::Client,
}

impl Default for OpenAiCompatibleProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenAiCompatibleProvider {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }

    fn endpoint_url(base_url: Option<&str>) -> String {
        let base = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_OPENAI_BASE_URL)
            .trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }
}

impl LlmProvider for OpenAiCompatibleProvider {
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
            let messages: Vec<Value> = request
                .messages
                .iter()
                .map(|m| {
                    let role = match m.role {
                        LlmRole::System => "system",
                        LlmRole::User => "user",
                        LlmRole::Assistant => "assistant",
                    };
                    json!({ "role": role, "content": m.content })
                })
                .collect();

            let body = json!({
                "model": request.model,
                "messages": messages,
                "temperature": request.temperature,
                "stream": true,
            });

            let response = self
                .client
                .post(&url)
                .bearer_auth(&request.api_key)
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
                if data == "[DONE]" {
                    return Ok(false);
                }
                let parsed: Value = serde_json::from_str(data)
                    .map_err(|err| LlmError::ParseError(err.to_string()))?;

                if let Some(err_msg) = parsed
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                {
                    return Err(LlmError::ApiError {
                        status: 500,
                        message: sanitize_error_text(err_msg, &request.api_key),
                    });
                }

                if let Some(delta_text) = parsed
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|choice| choice.get("delta"))
                    .and_then(|delta| delta.get("content"))
                    .and_then(Value::as_str)
                {
                    if !delta_text.is_empty() {
                        full_text.push_str(delta_text);
                        on_delta(delta_text.to_string());
                    }
                }
                Ok(true)
            })
            .await?;

            Ok(full_text)
        })
    }
}
