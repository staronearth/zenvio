pub mod anthropic;
pub mod openai;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use futures_util::StreamExt;
use thiserror::Error;
use tokio::sync::watch;

pub use anthropic::AnthropicProvider;
pub use openai::OpenAiCompatibleProvider;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmRole {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmMessage {
    pub role: LlmRole,
    pub content: String,
}

#[derive(Clone)]
pub struct LlmRequest {
    pub model: String,
    pub base_url: Option<String>,
    pub api_key: String,
    pub messages: Vec<LlmMessage>,
    pub temperature: f64,
}

impl fmt::Debug for LlmRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmRequest")
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .field("messages_len", &self.messages.len())
            .field("temperature", &self.temperature)
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("尚未配置模型 API Key，请先在模型设置中保存至系统钥匙串")]
    MissingApiKey,
    #[error("API Key 无效或无权限访问模型服务：{0}")]
    InvalidApiKey(String),
    #[error("模型服务返回错误 (HTTP {status})：{message}")]
    ApiError { status: u16, message: String },
    #[error("网络请求失败：{0}")]
    Network(String),
    #[error("已取消本次生成")]
    Cancelled,
    #[error("模型流式响应解析失败：{0}")]
    ParseError(String),
}

impl LlmError {
    pub fn error_code(&self) -> &'static str {
        match self {
            LlmError::MissingApiKey => "missing_api_key",
            LlmError::InvalidApiKey(_) => "invalid_api_key",
            LlmError::ApiError { .. } => "api_error",
            LlmError::Network(_) => "network_error",
            LlmError::Cancelled => "cancelled",
            LlmError::ParseError(_) => "parse_error",
        }
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type DeltaCallback<'a> = Box<dyn FnMut(String) + Send + 'a>;

pub trait LlmProvider: Send + Sync {
    fn stream_chat<'a>(
        &'a self,
        request: LlmRequest,
        cancel_rx: watch::Receiver<bool>,
        on_delta: DeltaCallback<'a>,
    ) -> BoxFuture<'a, Result<String, LlmError>>;
}

pub(crate) fn sanitize_error_text(raw: &str, api_key: &str) -> String {
    let trimmed = raw.trim();
    let redacted = if !api_key.is_empty() {
        trimmed.replace(api_key, "[REDACTED]")
    } else {
        trimmed.to_string()
    };
    if redacted.chars().count() > 280 {
        let shortened: String = redacted.chars().take(280).collect();
        format!("{shortened}...")
    } else if redacted.is_empty() {
        "empty error response".to_string()
    } else {
        redacted
    }
}

pub(crate) async fn consume_sse_data_lines<F>(
    response: reqwest::Response,
    mut cancel_rx: watch::Receiver<bool>,
    api_key: &str,
    mut on_data: F,
) -> Result<(), LlmError>
where
    F: FnMut(&str) -> Result<bool, LlmError>,
{
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();

    loop {
        if *cancel_rx.borrow() {
            return Err(LlmError::Cancelled);
        }

        let next_chunk = tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    return Err(LlmError::Cancelled);
                }
                continue;
            }
            chunk = stream.next() => chunk,
        };

        match next_chunk {
            Some(Ok(bytes)) => {
                let text = String::from_utf8_lossy(&bytes);
                buffer.push_str(&text);

                while let Some(newline_pos) = buffer.find('\n') {
                    let line = buffer[..newline_pos].trim_end_matches('\r').to_string();
                    buffer.drain(..=newline_pos);
                    if let Some(data) = line.strip_prefix("data:") {
                        let keep_going = on_data(data.trim())?;
                        if !keep_going {
                            return Ok(());
                        }
                    }
                }
            }
            Some(Err(err)) => {
                return Err(LlmError::Network(sanitize_error_text(
                    &err.to_string(),
                    api_key,
                )));
            }
            None => {
                let remaining = buffer.trim();
                if let Some(data) = remaining.strip_prefix("data:") {
                    let _ = on_data(data.trim())?;
                }
                return Ok(());
            }
        }
    }
}
