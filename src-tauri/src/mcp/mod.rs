use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use zenvio_protocol::{McpServerSummary, McpToolInfo, McpTransport};

use crate::db::Database;
use crate::secrets::SecretStore;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_TIMEOUT: Duration = Duration::from_secs(15);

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

#[derive(Default)]
pub struct McpManager {
    http: reqwest::Client,
    cache: Mutex<HashMap<String, McpRuntimeCache>>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enrich_servers(&self, servers: Vec<McpServerSummary>) -> Vec<McpServerSummary> {
        let guard = self.cache.lock().ok();
        servers
            .into_iter()
            .map(|mut server| {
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
        match server.transport {
            McpTransport::Stdio => self.stdio_call_tool(&server, tool_name, arguments).await,
            McpTransport::Http => {
                self.http_call_tool(&server, token.as_deref(), tool_name, arguments)
                    .await
            }
        }
    }

    async fn stdio_session_call(
        &self,
        server: &McpServerSummary,
        method: &str,
        params: Value,
    ) -> Result<Value, McpError> {
        let (program, args) = resolve_stdio_command(&server.command_or_url, &server.args)?;
        let mut child = Command::new(&program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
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
        let mut reader = BufReader::new(stdout).lines();

        let run_future = async {
            // 1. initialize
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

            // 2. notifications/initialized
            write_jsonrpc_line(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/initialized",
                    "params": {}
                }),
            )
            .await?;

            // 3. target request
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

        let result = tokio::time::timeout(MCP_TIMEOUT, run_future)
            .await
            .map_err(|_| McpError::Timeout)?;

        // Clean process shutdown
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        let _ = child.kill().await;

        result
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
        let raw_text = resp.text().await.unwrap_or_default();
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

fn resolve_stdio_command(command: &str, args: &[String]) -> Result<(String, Vec<String>), McpError> {
    if !args.is_empty() {
        return Ok((command.trim().to_string(), args.to_vec()));
    }
    let parts: Vec<String> = command
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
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
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
) -> Result<Value, McpError> {
    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| McpError::Stdio(e.to_string()))?
    {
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
            });
        }
    }
    Ok(tools)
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

    #[tokio::test]
    async fn stdio_mcp_client_initializes_lists_and_calls_tool() {
        let db = Database::open_in_memory().expect("open db");
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed");

        // Tiny inline Node JSON-RPC 2.0 MCP server (zero external network calls)
        let mock_script = r#"
const readline = require('readline');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { protocolVersion: '2024-11-05', serverInfo: { name: 'mock-stdio', version: '0.1.0' }, capabilities: { tools: {} } } }) + '\n');
  } else if (req.method === 'tools/list') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { tools: [{ name: 'calendar.free_slots', description: '查询空闲时段', inputSchema: { type: 'object', properties: { day: { type: 'string' } } } }] } }) + '\n');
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
    }

    #[tokio::test]
    async fn http_mcp_client_verifies_bearer_session_and_isolates_token_from_sqlite() {
        let expected_token = "mcp-http-secret-token-445566";
        let expected_auth = format!("Bearer {expected_token}");

        let app = Router::new().route(
            "/mcp",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let auth_needed = expected_auth.clone();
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
                                    "content": [{ "type": "text", "text": "created:doc_99" }]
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
