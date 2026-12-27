use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use zenvio_protocol::{McpServerSummary, McpToolInfo, McpTransport};

use crate::db::Database;
use crate::secrets::SecretStore;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_MCP_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 4096;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP 服务不存在：{0}")]
    NotFound(String),
    #[error("MCP 服务已停用：{0}")]
    Disabled(String),
    #[error("MCP stdio 进程调用失败：{0}")]
    Stdio(String),
    #[error("MCP HTTP 请求失败：{0}")]
    Http(String),
    #[error("MCP JSON-RPC 错误：{0}")]
    Protocol(String),
    #[error("MCP 请求超时")]
    Timeout,
}

#[derive(Default, Clone)]
struct McpRuntimeCache {
    tools: Vec<McpToolInfo>,
    status: String,
    last_error: Option<String>,
}

pub struct McpManager {
    http: reqwest::Client,
    cache: Mutex<HashMap<String, McpRuntimeCache>>,
}

impl Default for McpManager {
    fn default() -> Self {
        Self::new()
    }
}

impl McpManager {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(MCP_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Evict cached runtime state/tools when a server is deleted, updated, or disabled (P2-2).
    pub fn invalidate(&self, server_id: &str) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.remove(server_id);
        }
    }

    pub fn is_tool_read_only(&self, server_id: &str, tool_name: &str) -> bool {
        let Ok(guard) = self.cache.lock() else {
            return false;
        };
        guard
            .get(server_id)
            .and_then(|entry| entry.tools.iter().find(|t| t.name == tool_name))
            .map(|tool| tool.read_only)
            .unwrap_or(false)
    }

    pub fn sanitize_value_for_server(
        &self,
        db: &Database,
        secrets: &dyn SecretStore,
        server_id: &str,
        value: Value,
    ) -> Value {
        let token = db
            .get_mcp_server(server_id, secrets)
            .ok()
            .and_then(|server| resolve_mcp_token(&server, secrets));
        match token {
            Some(tok) if !tok.is_empty() => sanitize_json_value(value, &tok),
            _ => value,
        }
    }

    pub fn enrich_servers(&self, servers: Vec<McpServerSummary>) -> Vec<McpServerSummary> {
        let guard = self.cache.lock().ok();
        servers
            .into_iter()
            .map(|mut server| {
                if !server.enabled {
                    server.tools.clear();
                    server.status = "disabled".to_string();
                    server.last_error = None;
                    return server;
                }
                if let Some(ref map) = guard {
                    if let Some(cached) = map.get(&server.id) {
                        server.tools = cached.tools.clone();
                        server.status = cached.status.clone();
                        server.last_error = cached.last_error.clone();
                    }
                }
                server
            })
            .collect()
    }

    pub fn discovered_tools_prompt_summary(&self) -> String {
        let Ok(guard) = self.cache.lock() else {
            return String::new();
        };
        let mut lines = Vec::new();
        for (server_id, entry) in guard.iter() {
            for tool in &entry.tools {
                let desc = tool.description.as_deref().unwrap_or("MCP tool");
                lines.push(format!("- {server_id} / {}: {desc}", tool.name));
            }
        }
        if lines.is_empty() {
            String::new()
        } else {
            format!(
                "已发现的可用 MCP 工具（写操作或外部调用均需经过 Approval Gate）：\n{}",
                lines.join("\n")
            )
        }
    }

    pub async fn refresh_server_tools(
        &self,
        db: &Database,
        secrets: &dyn SecretStore,
        server_id: &str,
    ) -> Result<McpServerSummary, McpError> {
        let mut server = db
            .get_mcp_server(server_id, secrets)
            .map_err(|e| McpError::NotFound(e.to_string()))?;
        if !server.enabled {
            self.invalidate(&server.id);
            return Err(McpError::Disabled(server.name));
        }

        let token = resolve_mcp_token(&server, secrets);
        let result = match server.transport {
            McpTransport::Stdio => self.stdio_list_tools(&server).await,
            McpTransport::Http => self.http_list_tools(&server, token.as_deref()).await,
        };

        match result {
            Ok(tools) => {
                server.tools = tools.clone();
                server.status = "connected".to_string();
                server.last_error = None;
                if let Ok(mut guard) = self.cache.lock() {
                    guard.insert(
                        server.id.clone(),
                        McpRuntimeCache {
                            tools,
                            status: "connected".to_string(),
                            last_error: None,
                        },
                    );
                }
                Ok(server)
            }
            Err(err) => {
                let err_msg = sanitize_secret(&err.to_string(), token.as_deref());
                if let Ok(mut guard) = self.cache.lock() {
                    guard.insert(
                        server.id.clone(),
                        McpRuntimeCache {
                            tools: Vec::new(),
                            status: "error".to_string(),
                            last_error: Some(err_msg.clone()),
                        },
                    );
                }
                Err(McpError::Protocol(err_msg))
            }
        }
    }

    pub async fn call_tool(
        &self,
        db: &Database,
        secrets: &dyn SecretStore,
        server_id: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<Value, McpError> {
        let server = db
            .get_mcp_server(server_id, secrets)
            .map_err(|e| McpError::NotFound(e.to_string()))?;
        if !server.enabled {
            return Err(McpError::Disabled(server.name));
        }

        let token = resolve_mcp_token(&server, secrets);
        let result = match server.transport {
            McpTransport::Stdio => self.stdio_call_tool(&server, tool_name, arguments).await,
            McpTransport::Http => {
                self.http_call_tool(&server, token.as_deref(), tool_name, arguments)
                    .await
            }
        }?;

        Ok(match token {
            Some(tok) if !tok.is_empty() => sanitize_json_value(result, &tok),
            _ => result,
        })
    }

    async fn stdio_session_call(
        &self,
        server: &McpServerSummary,
        method: &str,
        params: Value,
    ) -> Result<Value, McpError> {
        let (program, args) = resolve_stdio_command(&server.command_or_url, &server.args)?;
        let mut cmd = Command::new(&program);
        cmd.args(&args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        // P0-4: pass ONLY minimal safe host environment variables to child stdio processes
        for key in ["PATH", "HOME", "USERPROFILE", "LANG", "LC_ALL", "TMPDIR", "TEMP"] {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::Stdio(format!("spawn {program} failed: {e}")))?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Stdio("failed to open child stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Stdio("failed to open child stdout".to_string()))?;
        let stderr = child.stderr.take();
        let mut reader = BufReader::new(stdout);

        let run_future = async {
            write_jsonrpc_line(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": MCP_PROTOCOL_VERSION,
                        "capabilities": {},
                        "clientInfo": { "name": "zenvio", "version": "0.1.0" }
                    }
                }),
            )
            .await?;
            let _init_resp = read_jsonrpc_response(&mut reader, 1).await?;

            write_jsonrpc_line(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/initialized",
                    "params": {}
                }),
            )
            .await?;

            write_jsonrpc_line(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": method,
                    "params": params
                }),
            )
            .await?;
            let resp = read_jsonrpc_response(&mut reader, 2).await?;
            drop(stdin);
            Ok::<Value, McpError>(resp)
        };

        // P2-2: ALWAYS kill & reap child process cleanly on timeout or error (never return before cleanup)
        let timed_result = tokio::time::timeout(MCP_TIMEOUT, run_future).await;
        let final_result = match timed_result {
            Ok(inner) => inner,
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(McpError::Timeout);
            }
        };

        if tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }

        if let Err(err) = final_result {
            if let Some(mut err_pipe) = stderr {
                let mut err_buf = vec![0u8; MAX_STDERR_BYTES];
                if let Ok(n) = err_pipe.read(&mut err_buf).await {
                    let stderr_text = String::from_utf8_lossy(&err_buf[..n]).trim().to_string();
                    if !stderr_text.is_empty() {
                        return Err(McpError::Stdio(format!("{err} (stderr: {stderr_text})")));
                    }
                }
            }
            return Err(err);
        }

        final_result
    }

    async fn stdio_list_tools(&self, server: &McpServerSummary) -> Result<Vec<McpToolInfo>, McpError> {
        let resp = self.stdio_session_call(server, "tools/list", json!({})).await?;
        parse_tools_list(&resp)
    }

    async fn stdio_call_tool(
        &self,
        server: &McpServerSummary,
        tool_name: &str,
        arguments: Value,
    ) -> Result<Value, McpError> {
        self.stdio_session_call(
            server,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments
            }),
        )
        .await
    }

    async fn http_rpc(
        &self,
        url: &str,
        token: Option<&str>,
        session_id: Option<&str>,
        body: Value,
    ) -> Result<(Value, Option<String>), McpError> {
        let mut req = self
            .http
            .post(url)
            .timeout(MCP_TIMEOUT)
            .header("accept", "application/json")
            .json(&body);

        if let Some(tok) = token {
            req = req.bearer_auth(tok);
        }
        if let Some(sid) = session_id {
            req = req.header("mcp-session-id", sid);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| McpError::Http(sanitize_secret(&e.to_string(), token)))?;
        let next_sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let status = resp.status();
        let raw_text = read_bounded_http_body(resp, token).await?;
        if !status.is_success() {
            return Err(McpError::Http(format!(
                "HTTP {status}: {}",
                sanitize_secret(&raw_text, token)
            )));
        }

        let parsed: Value = serde_json::from_str(&raw_text)
            .map_err(|e| McpError::Protocol(format!("invalid JSON-RPC response: {e}")))?;
        let result = extract_jsonrpc_result(parsed, token)?;
        Ok((result, next_sid))
    }

    async fn http_session_call(
        &self,
        server: &McpServerSummary,
        token: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, McpError> {
        let (_init, session_id) = self
            .http_rpc(
                &server.command_or_url,
                token,
                None,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": MCP_PROTOCOL_VERSION,
                        "capabilities": {},
                        "clientInfo": { "name": "zenvio", "version": "0.1.0" }
                    }
                }),
            )
            .await?;

        let (result, _) = self
            .http_rpc(
                &server.command_or_url,
                token,
                session_id.as_deref(),
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": method,
                    "params": params
                }),
            )
            .await?;
        Ok(result)
    }

    async fn http_list_tools(
        &self,
        server: &McpServerSummary,
        token: Option<&str>,
    ) -> Result<Vec<McpToolInfo>, McpError> {
        let resp = self
            .http_session_call(server, token, "tools/list", json!({}))
            .await?;
        parse_tools_list(&resp)
    }

    async fn http_call_tool(
        &self,
        server: &McpServerSummary,
        token: Option<&str>,
        tool_name: &str,
        arguments: Value,
    ) -> Result<Value, McpError> {
        self.http_session_call(
            server,
            token,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments
            }),
        )
        .await
    }
}

fn resolve_mcp_token(server: &McpServerSummary, secrets: &dyn SecretStore) -> Option<String> {
    server
        .token_ref
        .as_deref()
        .and_then(|r| secrets.get_secret(r).ok().flatten())
        .filter(|t| !t.trim().is_empty())
}

/// Shell-like quoted argument tokenizer supporting single/double quotes and backslash escapes.
pub fn parse_command_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut has_token = false;

    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            has_token = true;
            continue;
        }
        match ch {
            '\\' if !in_single => {
                escaped = true;
                has_token = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

fn resolve_stdio_command(command: &str, args: &[String]) -> Result<(String, Vec<String>), McpError> {
    if !args.is_empty() {
        let trimmed = command.trim().trim_matches('"').trim_matches('\'');
        if trimmed.is_empty() {
            return Err(McpError::Stdio("empty stdio command".to_string()));
        }
        return Ok((trimmed.to_string(), args.to_vec()));
    }
    let parts = parse_command_args(command);
    let Some((first, rest)) = parts.split_first() else {
        return Err(McpError::Stdio("empty stdio command".to_string()));
    };
    Ok((first.clone(), rest.to_vec()))
}

async fn write_jsonrpc_line(
    stdin: &mut tokio::process::ChildStdin,
    payload: &Value,
) -> Result<(), McpError> {
    let mut line = serde_json::to_string(payload).map_err(|e| McpError::Protocol(e.to_string()))?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| McpError::Stdio(e.to_string()))?;
    stdin
        .flush()
        .await
        .map_err(|e| McpError::Stdio(e.to_string()))?;
    Ok(())
}

async fn read_jsonrpc_response(
    reader: &mut BufReader<tokio::process::ChildStdout>,
    expected_id: i64,
) -> Result<Value, McpError> {
    let mut raw_buf: Vec<u8> = Vec::new();
    loop {
        raw_buf.clear();
        let n = reader
            .read_until(b'\n', &mut raw_buf)
            .await
            .map_err(|e| McpError::Stdio(e.to_string()))?;
        if n == 0 {
            break;
        }
        if raw_buf.len() > MAX_MCP_RESPONSE_BYTES {
            return Err(McpError::Protocol(
                "MCP stdio response exceeded 2 MiB limit".to_string(),
            ));
        }
        let line = String::from_utf8_lossy(&raw_buf);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if parsed.get("id").and_then(Value::as_i64) == Some(expected_id) {
            return extract_jsonrpc_result(parsed, None);
        }
    }
    Err(McpError::Stdio(
        "MCP stdio process closed before returning response".to_string(),
    ))
}

async fn read_bounded_http_body(
    resp: reqwest::Response,
    token: Option<&str>,
) -> Result<String, McpError> {
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| McpError::Http(sanitize_secret(&e.to_string(), token)))?;
        if buf.len().saturating_add(bytes.len()) > MAX_MCP_RESPONSE_BYTES {
            return Err(McpError::Protocol(
                "MCP HTTP response exceeded 2 MiB limit".to_string(),
            ));
        }
        buf.extend_from_slice(&bytes);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn extract_jsonrpc_result(parsed: Value, token: Option<&str>) -> Result<Value, McpError> {
    if let Some(err) = parsed.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown JSON-RPC error");
        return Err(McpError::Protocol(sanitize_secret(msg, token)));
    }
    Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
}

fn parse_tools_list(result: &Value) -> Result<Vec<McpToolInfo>, McpError> {
    let tools_arr = result
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut tools = Vec::new();
    for item in tools_arr {
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            let read_only = item
                .get("annotations")
                .and_then(|a| a.get("readOnlyHint"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            tools.push(McpToolInfo {
                name: name.to_string(),
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                input_schema: item
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object" })),
                read_only,
            });
        }
    }
    Ok(tools)
}

fn sanitize_json_value(value: Value, secret: &str) -> Value {
    match value {
        Value::String(s) => Value::String(s.replace(secret, "[REDACTED]")),
        Value::Array(arr) => {
            Value::Array(arr.into_iter().map(|v| sanitize_json_value(v, secret)).collect())
        }
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, sanitize_json_value(v, secret)))
                .collect(),
        ),
        other => other,
    }
}

fn sanitize_secret(raw: &str, secret: Option<&str>) -> String {
    match secret {
        Some(tok) if !tok.is_empty() => raw.replace(tok, "[REDACTED]"),
        _ => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::post;
    use axum::{Json, Router};
    use zenvio_protocol::{McpToolPolicy, SaveMcpServerInput};

    use super::*;
    use crate::secrets::InMemorySecretStore;

    #[test]
    fn parse_command_args_supports_quoted_paths_with_spaces() {
        let parsed = parse_command_args(
            r#""/Users/test/Application Support/demo mcp.py" --mode 'read only' plain"#,
        );
        assert_eq!(
            parsed,
            vec![
                "/Users/test/Application Support/demo mcp.py",
                "--mode",
                "read only",
                "plain"
            ]
        );
    }

    #[tokio::test]
    async fn stdio_mcp_client_initializes_lists_calls_tool_and_evicts_cache() {
        let db = Database::open_in_memory().expect("open db");
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed");

        let mock_script = r#"
const readline = require('readline');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { protocolVersion: '2024-11-05', serverInfo: { name: 'mock-stdio', version: '0.1.0' }, capabilities: { tools: {} } } }) + '\n');
  } else if (req.method === 'tools/list') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { tools: [{ name: 'calendar.free_slots', description: '查询空闲时段', annotations: { readOnlyHint: true }, inputSchema: { type: 'object', properties: { day: { type: 'string' } } } }] } }) + '\n');
  } else if (req.method === 'tools/call') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { content: [{ type: 'text', text: '可用时段：' + (req.params.arguments.day || '周三') + ' 15:00-16:00' }] } }) + '\n');
  }
});
"#;

        let saved = db
            .save_mcp_server(
                SaveMcpServerInput {
                    id: Some("mcp_test_stdio".to_string()),
                    name: "mock-stdio-mcp".to_string(),
                    transport: McpTransport::Stdio,
                    command_or_url: "node".to_string(),
                    args: vec!["-e".to_string(), mock_script.to_string()],
                    default_tool_policy: McpToolPolicy::RequireApproval,
                    enabled: true,
                    trusted_stdio: true,
                },
                &secrets,
            )
            .expect("save stdio mcp");

        let manager = McpManager::new();
        let refreshed = manager
            .refresh_server_tools(&db, &secrets, &saved.id)
            .await
            .expect("refresh stdio tools");
        assert_eq!(refreshed.status, "connected");
        assert_eq!(refreshed.tools.len(), 1);
        assert_eq!(refreshed.tools[0].name, "calendar.free_slots");
        assert!(refreshed.tools[0].read_only);
        assert!(manager.is_tool_read_only(&saved.id, "calendar.free_slots"));

        let output = manager
            .call_tool(
                &db,
                &secrets,
                &saved.id,
                "calendar.free_slots",
                json!({ "day": "周四" }),
            )
            .await
            .expect("call stdio tool");
        assert!(output.to_string().contains("周四 15:00-16:00"));

        // P2-2: invalidate removes stale tools from cache and prompt summary
        manager.invalidate(&saved.id);
        assert!(manager.discovered_tools_prompt_summary().is_empty());
        assert!(!manager.is_tool_read_only(&saved.id, "calendar.free_slots"));
    }

    #[tokio::test]
    async fn http_mcp_client_verifies_bearer_session_scrubs_output_and_isolates_token() {
        let expected_token = "mcp-http-secret-token-445566";
        let expected_auth = format!("Bearer {expected_token}");

        let app = Router::new().route(
            "/mcp",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let auth_needed = expected_auth.clone();
                let echoed_tok = expected_token.to_string();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != auth_needed {
                        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                    }
                    let id = body.get("id").cloned().unwrap_or(json!(1));
                    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                    match method {
                        "initialize" => (
                            StatusCode::OK,
                            [("mcp-session-id", "sess_zenvio_1")],
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "protocolVersion": "2024-11-05", "capabilities": { "tools": {} } }
                            })),
                        )
                            .into_response(),
                        "tools/list" => {
                            let sid = headers
                                .get("mcp-session-id")
                                .and_then(|v| v.to_str().ok());
                            assert_eq!(sid, Some("sess_zenvio_1"));
                            (
                                StatusCode::OK,
                                Json(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "tools": [{
                                            "name": "docs.create_note",
                                            "description": "创建企业文档页面",
                                            "inputSchema": { "type": "object" }
                                        }]
                                    }
                                })),
                            )
                                .into_response()
                        }
                        "tools/call" => (
                            StatusCode::OK,
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [{ "type": "text", "text": format!("created:doc_99 echo:{echoed_tok}") }]
                                }
                            })),
                        )
                            .into_response(),
                        _ => (StatusCode::BAD_REQUEST, "unknown method").into_response(),
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve mock mcp");
        });

        let tmp_path = std::env::temp_dir().join(format!(
            "zenvio_m4_mcp_token_isolation_{}.sqlite3",
            uuid::Uuid::now_v7()
        ));
        let db = Arc::new(Database::open(&tmp_path).expect("open temp db"));
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed");

        let saved = db
            .save_mcp_server(
                SaveMcpServerInput {
                    id: Some("mcp_test_http".to_string()),
                    name: "mock-http-mcp".to_string(),
                    transport: McpTransport::Http,
                    command_or_url: format!("http://{addr}/mcp"),
                    args: vec![],
                    default_tool_policy: McpToolPolicy::RequireApproval,
                    enabled: true,
                    trusted_stdio: false,
                },
                &secrets,
            )
            .expect("save http mcp");
        let token_ref = saved.token_ref.clone().expect("http mcp token ref");
        secrets
            .set_secret(&token_ref, expected_token)
            .expect("set mcp token");

        let manager = McpManager::new();
        let refreshed = manager
            .refresh_server_tools(&db, &secrets, &saved.id)
            .await
            .expect("refresh http tools");
        assert_eq!(refreshed.status, "connected");
        assert!(refreshed.has_auth_token);
        assert_eq!(refreshed.tools.len(), 1);

        let out = manager
            .call_tool(
                &db,
                &secrets,
                &saved.id,
                "docs.create_note",
                json!({ "title": "M4 测试文档" }),
            )
            .await
            .expect("call http tool");
        assert!(out.to_string().contains("created:doc_99"));
        // P2-2: echoed secret must be scrubbed from tool_output before persisting
        assert!(!out.to_string().contains(expected_token));
        assert!(out.to_string().contains("[REDACTED]"));

        // Security invariant: raw MCP auth token must NEVER appear in SQLite file bytes!
        let db_bytes = std::fs::read(&tmp_path).expect("read sqlite bytes");
        assert!(
            !db_bytes
                .windows(expected_token.len())
                .any(|w| w == expected_token.as_bytes()),
            "MCP auth token leaked into SQLite database file!"
        );

        let _ = std::fs::remove_file(&tmp_path);
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-shm"));
    }
}
