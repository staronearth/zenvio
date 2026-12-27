pub mod anthropic;
pub mod openai;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use futures_util::StreamExt;
use thiserror::Error;
use tokio::sync::watch;

pub use anthropic::AnthropicProvider;
pub use openai::OpenAiCompatibleProvider;

const MAX_SSE_BUFFER_BYTES: usize = 1024 * 1024;
const LLM_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LLM_READ_TIMEOUT: Duration = Duration::from_secs(60);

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

pub(crate) fn build_llm_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .read_timeout(LLM_READ_TIMEOUT)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub(crate) async fn send_with_cancel(
    builder: reqwest::RequestBuilder,
    cancel_rx: &mut watch::Receiver<bool>,
    api_key: &str,
) -> Result<reqwest::Response, LlmError> {
    if *cancel_rx.borrow() {
        return Err(LlmError::Cancelled);
    }
    let send_fut = builder.send();
    tokio::pin!(send_fut);
    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    return Err(LlmError::Cancelled);
                }
            }
            res = &mut send_fut => {
                return res.map_err(|err| {
                    LlmError::Network(sanitize_error_text(&err.to_string(), api_key))
                });
            }
        }
    }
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

/// Byte-buffered WHATWG SSE parser:
/// - Buffers raw bytes until `\n` so multi-byte UTF-8 characters (CJK/emoji) split across
///   TCP chunks are NEVER corrupted.
/// - Enforces a maximum buffer size to bound memory usage.
/// - Accumulates multi-line `data:` fields per SSE spec and dispatches on blank line or EOF.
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
    let mut byte_buf: Vec<u8> = Vec::new();
    let mut data_lines: Vec<String> = Vec::new();

    let flush_event = |data_lines: &mut Vec<String>, on_data: &mut F| -> Result<bool, LlmError> {
        if data_lines.is_empty() {
            return Ok(true);
        }
        let payload = data_lines.join("\n");
        data_lines.clear();
        on_data(payload.trim())
    };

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
                if byte_buf.len().saturating_add(bytes.len()) > MAX_SSE_BUFFER_BYTES {
                    return Err(LlmError::ParseError(
                        "SSE stream buffer exceeded 1 MiB limit".to_string(),
                    ));
                }
                byte_buf.extend_from_slice(&bytes);

                while let Some(newline_pos) = byte_buf.iter().position(|&b| b == b'\n') {
                    let mut line_bytes = byte_buf.drain(..=newline_pos).collect::<Vec<u8>>();
                    // Strip trailing \n and optional \r
                    if line_bytes.last() == Some(&b'\n') {
                        line_bytes.pop();
                    }
                    if line_bytes.last() == Some(&b'\r') {
                        line_bytes.pop();
                    }
                    let line = String::from_utf8(line_bytes)
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());

                    if line.is_empty() {
                        if !flush_event(&mut data_lines, &mut on_data)? {
                            return Ok(());
                        }
                    } else if let Some(rest) = line.strip_prefix("data:") {
                        let data_part = rest.strip_prefix(' ').unwrap_or(rest);
                        data_lines.push(data_part.to_string());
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
                if !byte_buf.is_empty() {
                    if byte_buf.last() == Some(&b'\r') {
                        byte_buf.pop();
                    }
                    let tail = String::from_utf8(std::mem::take(&mut byte_buf))
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                    if let Some(rest) = tail.strip_prefix("data:") {
                        let data_part = rest.strip_prefix(' ').unwrap_or(rest);
                        data_lines.push(data_part.to_string());
                    }
                }
                let _ = flush_event(&mut data_lines, &mut on_data)?;
                return Ok(());
            }
        }
    }
}
