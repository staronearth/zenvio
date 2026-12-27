use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::{watch, Notify};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use zenvio_protocol::{
    Conversation, CreateConversationInput, MessageEnvelope, MessageType, OutboxItem,
    RelayConnectionState, RelayMessageAck, RelayMessageRequest, SyncEvent, SyncPullResponse,
    SyncStatusSnapshot, WsClientFrame, WsServerFrame,
};

use crate::db::{AppliedSyncEvent, Database, WORKSPACE_SYNC_SCOPE};
use crate::secrets::SecretStore;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("尚未配置工作区 Token，请先在中继设置中保存至系统钥匙串")]
    MissingToken,
    #[error("中继服务端认证失败 (HTTP 401)，请检查工作区 Token")]
    Unauthorized,
    #[error("中继服务请求失败：{0}")]
    Transport(String),
    #[error("本地存储错误：{0}")]
    Db(String),
}

#[derive(Debug, Clone)]
pub enum SyncNotification {
    Status(SyncStatusSnapshot),
    Event(SyncEvent),
    Message(MessageEnvelope),
    Conversation(Conversation),
}

type NotificationSink = Arc<dyn Fn(SyncNotification) + Send + Sync>;

struct ActiveLoopHandle {
    stop_tx: watch::Sender<bool>,
    flush_notify: Arc<Notify>,
}

pub struct SyncEngine {
    db: Arc<Database>,
    secrets: Arc<dyn SecretStore>,
    principal_id: String,
    http: reqwest::Client,
    status: Arc<Mutex<SyncStatusSnapshot>>,
    active_loop: Mutex<Option<ActiveLoopHandle>>,
    sink: NotificationSink,
}

impl SyncEngine {
    pub fn new(
        db: Arc<Database>,
        secrets: Arc<dyn SecretStore>,
        principal_id: impl Into<String>,
        sink: NotificationSink,
    ) -> Self {
        let server_url = db
            .get_relay_config(secrets.as_ref())
            .map(|c| c.server_url)
            .unwrap_or_else(|_| crate::db::DEFAULT_RELAY_URL.to_string());
        let last_seq = db
            .get_sync_cursor(WORKSPACE_SYNC_SCOPE)
            .map(|c| c.last_seq)
            .unwrap_or(0);
        let outbox_pending_count = db.count_pending_outbox().unwrap_or(0);

        Self {
            db,
            secrets,
            principal_id: principal_id.into(),
            http: reqwest::Client::new(),
            status: Arc::new(Mutex::new(SyncStatusSnapshot {
                state: RelayConnectionState::Offline,
                server_url,
                last_seq,
                outbox_pending_count,
                last_synced_at: None,
                last_error: None,
            })),
            active_loop: Mutex::new(None),
            sink,
        }
    }

    pub fn current_status(&self) -> SyncStatusSnapshot {
        let mut snap = self
            .status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| SyncStatusSnapshot {
                state: RelayConnectionState::Offline,
                server_url: crate::db::DEFAULT_RELAY_URL.to_string(),
                last_seq: 0,
                outbox_pending_count: 0,
                last_synced_at: None,
                last_error: None,
            });
        if let Ok(cfg) = self.db.get_relay_config(self.secrets.as_ref()) {
            snap.server_url = cfg.server_url;
        }
        if let Ok(cursor) = self.db.get_sync_cursor(WORKSPACE_SYNC_SCOPE) {
            snap.last_seq = cursor.last_seq;
        }
        if let Ok(pending) = self.db.count_pending_outbox() {
            snap.outbox_pending_count = pending;
        }
        snap
    }

    fn update_status(&self, mutate: impl FnOnce(&mut SyncStatusSnapshot)) -> SyncStatusSnapshot {
        let snap = {
            let mut guard = self.status.lock().expect("sync status lock poisoned");
            mutate(&mut guard);
            if let Ok(cfg) = self.db.get_relay_config(self.secrets.as_ref()) {
                guard.server_url = cfg.server_url;
            }
            if let Ok(cursor) = self.db.get_sync_cursor(WORKSPACE_SYNC_SCOPE) {
                guard.last_seq = cursor.last_seq;
            }
            if let Ok(pending) = self.db.count_pending_outbox() {
                guard.outbox_pending_count = pending;
            }
            guard.clone()
        };
        (self.sink)(SyncNotification::Status(snap.clone()));
        snap
    }

    fn resolve_relay_credentials(&self) -> Result<(String, String), SyncError> {
        let cfg = self
            .db
            .get_relay_config(self.secrets.as_ref())
            .map_err(|e| SyncError::Db(e.to_string()))?;
        let token = self
            .secrets
            .get_secret(&cfg.token_ref)
            .map_err(|e| SyncError::Transport(e.to_string()))?
            .filter(|t| !t.trim().is_empty())
            .ok_or(SyncError::MissingToken)?;
        Ok((cfg.server_url, token))
    }

    pub async fn flush_outbox(&self) -> Result<usize, SyncError> {
        let (server_url, token) = self.resolve_relay_credentials()?;
        let pending = self
            .db
            .list_pending_outbox()
            .map_err(|e| SyncError::Db(e.to_string()))?;

        let mut flushed = 0usize;
        for item in pending {
            match self.flush_single_outbox_item(&server_url, &token, &item).await {
                Ok(()) => {
                    flushed += 1;
                }
                Err(SyncError::Unauthorized) => {
                    let _ = self.db.mark_outbox_failed(&item.id, "unauthorized");
                    return Err(SyncError::Unauthorized);
                }
                Err(err) => {
                    let _ = self.db.mark_outbox_failed(&item.id, &err.to_string());
                    return Err(err);
                }
            }
        }
        Ok(flushed)
    }

    async fn flush_single_outbox_item(
        &self,
        server_url: &str,
        token: &str,
        item: &OutboxItem,
    ) -> Result<(), SyncError> {
        let is_conv = item
            .payload
            .get("kind")
            .and_then(Value::as_str)
            .map(|k| k == "conversation")
            .unwrap_or(false);

        if is_conv {
            let conv_val = item
                .payload
                .get("conversation")
                .cloned()
                .ok_or_else(|| SyncError::Transport("missing conversation payload".to_string()))?;
            let create_input: CreateConversationInput = serde_json::from_value(conv_val)
                .map_err(|e| SyncError::Transport(e.to_string()))?;

            let resp = self
                .http
                .post(format!("{server_url}/api/v1/conversations"))
                .bearer_auth(token)
                .json(&create_input)
                .send()
                .await
                .map_err(|e| SyncError::Transport(sanitize_token(&e.to_string(), token)))?;

            if resp.status().as_u16() == 401 {
                return Err(SyncError::Unauthorized);
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "HTTP {status}: {}",
                    sanitize_token(&body, token)
                )));
            }

            self.db
                .mark_outbox_acked(&item.id, &item.client_msg_id, None)
                .map_err(|e| SyncError::Db(e.to_string()))?;
            return Ok(());
        }

        // Standard message outbox item
        let sender_principal_id = item
            .payload
            .get("senderPrincipalId")
            .and_then(Value::as_str)
            .unwrap_or(&self.principal_id)
            .to_string();
        let content = item
            .payload
            .get("content")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        let req_body = RelayMessageRequest {
            client_msg_id: item.client_msg_id.clone(),
            conversation_id: item.conversation_id.clone(),
            sender_principal_id,
            on_behalf_of_human_id: None,
            reply_to_message_id: None,
            msg_type: MessageType::Text,
            content,
        };

        let resp = self
            .http
            .post(format!("{server_url}/api/v1/messages"))
            .bearer_auth(token)
            .json(&req_body)
            .send()
            .await
            .map_err(|e| SyncError::Transport(sanitize_token(&e.to_string(), token)))?;

        if resp.status().as_u16() == 401 {
            return Err(SyncError::Unauthorized);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Transport(format!(
                "HTTP {status}: {}",
                sanitize_token(&body, token)
            )));
        }

        let ack: RelayMessageAck = resp
            .json()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?;

        self.db
            .mark_outbox_acked(&item.id, &item.client_msg_id, Some(ack.server_seq))
            .map_err(|e| SyncError::Db(e.to_string()))?;
        Ok(())
    }

    pub async fn catch_up(&self) -> Result<usize, SyncError> {
        let (server_url, token) = self.resolve_relay_credentials()?;
        let mut cursor = self
            .db
            .get_sync_cursor(WORKSPACE_SYNC_SCOPE)
            .map_err(|e| SyncError::Db(e.to_string()))?
            .last_seq;

        let mut total_applied = 0usize;
        loop {
            let resp = self
                .http
                .get(format!("{server_url}/api/v1/sync?cursor={cursor}&limit=200"))
                .bearer_auth(&token)
                .send()
                .await
                .map_err(|e| SyncError::Transport(sanitize_token(&e.to_string(), &token)))?;

            if resp.status().as_u16() == 401 {
                return Err(SyncError::Unauthorized);
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "HTTP {status}: {}",
                    sanitize_token(&body, &token)
                )));
            }

            let pull: SyncPullResponse = resp
                .json()
                .await
                .map_err(|e| SyncError::Transport(e.to_string()))?;

            for event in pull.events {
                self.apply_and_notify(&event)?;
                total_applied += 1;
            }

            if pull.next_seq > cursor {
                cursor = pull.next_seq;
                self.db
                    .advance_sync_cursor(WORKSPACE_SYNC_SCOPE, cursor)
                    .map_err(|e| SyncError::Db(e.to_string()))?;
            }

            if !pull.has_more {
                break;
            }
        }

        Ok(total_applied)
    }

    fn apply_and_notify(&self, event: &SyncEvent) -> Result<(), SyncError> {
        let applied = self
            .db
            .apply_remote_sync_event(event)
            .map_err(|e| SyncError::Db(e.to_string()))?;
        (self.sink)(SyncNotification::Event(event.clone()));
        match applied {
            AppliedSyncEvent::Conversation(conv) => {
                (self.sink)(SyncNotification::Conversation(conv));
            }
            AppliedSyncEvent::Message(msg) => {
                (self.sink)(SyncNotification::Message(msg));
            }
            AppliedSyncEvent::Other => {}
        }
        Ok(())
    }

    pub async fn sync_once(&self) -> Result<SyncStatusSnapshot, SyncError> {
        let flush_res = self.flush_outbox().await;
        if let Err(err) = flush_res {
            let is_auth = matches!(err, SyncError::Unauthorized | SyncError::MissingToken);
            self.update_status(|s| {
                if is_auth {
                    s.state = RelayConnectionState::AuthFailed;
                }
                s.last_error = Some(err.to_string());
            });
            return Err(err);
        }

        if let Err(err) = self.catch_up().await {
            let is_auth = matches!(err, SyncError::Unauthorized | SyncError::MissingToken);
            self.update_status(|s| {
                if is_auth {
                    s.state = RelayConnectionState::AuthFailed;
                }
                s.last_error = Some(err.to_string());
            });
            return Err(err);
        }

        let snap = self.update_status(|s| {
            s.last_synced_at = Some(Utc::now().to_rfc3339());
            s.last_error = None;
        });
        Ok(snap)
    }

    pub fn notify_outbox_ready(&self) {
        if let Ok(guard) = self.active_loop.lock() {
            if let Some(handle) = guard.as_ref() {
                handle.flush_notify.notify_one();
            }
        }
    }

    pub fn disconnect(&self) -> SyncStatusSnapshot {
        if let Ok(mut guard) = self.active_loop.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.stop_tx.send(true);
            }
        }
        self.update_status(|s| {
            s.state = RelayConnectionState::Offline;
            s.last_error = None;
        })
    }

    pub fn connect(self: &Arc<Self>) -> Result<SyncStatusSnapshot, SyncError> {
        // Validate credentials before spawning background loop
        let _ = self.resolve_relay_credentials()?;

        if let Ok(mut guard) = self.active_loop.lock() {
            if let Some(prev) = guard.take() {
                let _ = prev.stop_tx.send(true);
            }
            let (stop_tx, stop_rx) = watch::channel(false);
            let flush_notify = Arc::new(Notify::new());
            *guard = Some(ActiveLoopHandle {
                stop_tx,
                flush_notify: Arc::clone(&flush_notify),
            });

            let engine = Arc::clone(self);
            tokio::spawn(async move {
                engine.run_ws_loop(stop_rx, flush_notify).await;
            });
        }

        Ok(self.update_status(|s| {
            s.state = RelayConnectionState::Connecting;
            s.last_error = None;
        }))
    }

    async fn run_ws_loop(
        self: Arc<Self>,
        mut stop_rx: watch::Receiver<bool>,
        flush_notify: Arc<Notify>,
    ) {
        let mut backoff_ms = 250u64;

        loop {
            if *stop_rx.borrow() {
                break;
            }

            let (server_url, token) = match self.resolve_relay_credentials() {
                Ok(creds) => creds,
                Err(err) => {
                    self.update_status(|s| {
                        s.state = RelayConnectionState::AuthFailed;
                        s.last_error = Some(err.to_string());
                    });
                    break;
                }
            };

            let ws_url = http_to_ws_url(&server_url, &self.principal_id);
            let mut request = match ws_url.into_client_request() {
                Ok(req) => req,
                Err(err) => {
                    self.update_status(|s| {
                        s.state = RelayConnectionState::Offline;
                        s.last_error = Some(err.to_string());
                    });
                    break;
                }
            };
            if let Ok(header_val) = format!("Bearer {token}").parse() {
                request.headers_mut().insert("authorization", header_val);
            }

            let connect_res = tokio::select! {
                _ = stop_rx.changed() => break,
                res = tokio_tungstenite::connect_async(request) => res,
            };

            let (mut ws_stream, _) = match connect_res {
                Ok(pair) => pair,
                Err(err) => {
                    let err_text = sanitize_token(&err.to_string(), &token);
                    let is_auth_err = err_text.contains("401");
                    if is_auth_err {
                        self.update_status(|s| {
                            s.state = RelayConnectionState::AuthFailed;
                            s.last_error = Some(SyncError::Unauthorized.to_string());
                        });
                        break;
                    }
                    self.update_status(|s| {
                        s.state = RelayConnectionState::Reconnecting;
                        s.last_error = Some(err_text);
                    });
                    tokio::select! {
                        _ = stop_rx.changed() => break,
                        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                    }
                    backoff_ms = (backoff_ms * 2).min(5000);
                    continue;
                }
            };

            backoff_ms = 250;

            // Flush offline outbox and catch up via REST cursor immediately after WS handshake
            if let Err(err) = self.sync_once().await {
                if matches!(err, SyncError::Unauthorized | SyncError::MissingToken) {
                    let _ = ws_stream.close(None).await;
                    break;
                }
            }

            self.update_status(|s| {
                s.state = RelayConnectionState::Connected;
                s.last_error = None;
            });

            let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
            ping_interval.tick().await; // consume immediate first tick

            let mut should_stop = false;
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            let _ = ws_stream.close(None).await;
                            should_stop = true;
                            break;
                        }
                    }
                    _ = flush_notify.notified() => {
                        let _ = self.sync_once().await;
                    }
                    _ = ping_interval.tick() => {
                        if let Ok(ping) = serde_json::to_string(&WsClientFrame::Ping) {
                            if ws_stream.send(WsMessage::Text(ping.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    incoming = ws_stream.next() => {
                        match incoming {
                            Some(Ok(WsMessage::Text(text))) => {
                                if let Ok(WsServerFrame::Event(event)) = serde_json::from_str::<WsServerFrame>(&text) {
                                    let _ = self.apply_and_notify(&event);
                                    self.update_status(|s| {
                                        s.last_synced_at = Some(Utc::now().to_rfc3339());
                                    });
                                }
                            }
                            Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => {
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }

            if should_stop || *stop_rx.borrow() {
                break;
            }

            self.update_status(|s| {
                s.state = RelayConnectionState::Reconnecting;
            });
            tokio::select! {
                _ = stop_rx.changed() => break,
                _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
            }
            backoff_ms = (backoff_ms * 2).min(5000);
        }
    }
}

fn http_to_ws_url(server_url: &str, principal_id: &str) -> String {
    let trimmed = server_url.trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        trimmed.to_string()
    };
    format!("{ws_base}/ws?principal_id={principal_id}")
}

fn sanitize_token(raw: &str, token: &str) -> String {
    if token.is_empty() {
        raw.to_string()
    } else {
        raw.replace(token, "[REDACTED]")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zenvio_protocol::{
        ConversationKind, CreateConversationInput, SaveRelayConfigInput, SendMessageInput,
    };

    use super::*;
    use crate::db::DEFAULT_RELAY_TOKEN_REF;
    use crate::secrets::InMemorySecretStore;

    async fn spawn_relay_server(token: &str) -> String {
        let state = zenvio_server::AppState::in_memory_with_token(token).expect("relay state");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind relay");
        let addr = listener.local_addr().expect("addr");
        let app = zenvio_server::build_router(state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve relay");
        });
        format!("http://{addr}")
    }

    fn setup_client(
        db: Arc<Database>,
        server_url: &str,
        token: &str,
        principal_id: &str,
    ) -> (Arc<SyncEngine>, Arc<InMemorySecretStore>) {
        db.seed_if_empty().expect("seed client db");
        let secrets = Arc::new(InMemorySecretStore::new());
        secrets
            .set_secret(DEFAULT_RELAY_TOKEN_REF, token)
            .expect("store token");
        db.save_relay_config(
            SaveRelayConfigInput {
                server_url: server_url.to_string(),
                auto_connect: false,
            },
            secrets.as_ref(),
        )
        .expect("save relay url");

        let engine = Arc::new(SyncEngine::new(
            db,
            secrets.clone(),
            principal_id,
            Arc::new(|_| {}),
        ));
        (engine, secrets)
    }

    async fn wait_for_connected(engine: &SyncEngine) {
        for _ in 0..40 {
            if engine.current_status().state == RelayConnectionState::Connected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("engine did not connect in time: {:?}", engine.current_status());
    }

    #[tokio::test]
    async fn two_clients_realtime_websocket_messaging_and_group_creation() {
        let token = "ws-secret-e2e-realtime";
        let server_url = spawn_relay_server(token).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, token, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, token, "human_chen");

        engine_lin.connect().expect("connect lin");
        engine_chen.connect().expect("connect chen");
        wait_for_connected(&engine_lin).await;
        wait_for_connected(&engine_chen).await;

        // Lin creates a new group conversation locally + flushes via relay
        let (conv, _) = db_lin
            .create_local_conversation(CreateConversationInput {
                id: None,
                kind: ConversationKind::Group,
                title: "M3 端到端群组".to_string(),
                created_by: "human_lin".to_string(),
                member_ids: vec![
                    "human_lin".to_string(),
                    "human_chen".to_string(),
                    "agent_lin".to_string(),
                ],
            })
            .expect("create group");
        db_lin
            .send_local_message(SendMessageInput {
                conversation_id: conv.id.clone(),
                sender_principal_id: "human_lin".to_string(),
                text: "你好陈序，这是实时 WebSocket 消息！".to_string(),
                reply_to_message_id: None,
            })
            .expect("send msg");
        engine_lin.notify_outbox_ready();

        // Wait for Chen to receive both conversation and message in SQLite over live WS push
        let mut received = false;
        for _ in 0..50 {
            let msgs = db_chen.list_messages(&conv.id).unwrap_or_default();
            if msgs.iter().any(|m| {
                m.content.get("text").and_then(Value::as_str)
                    == Some("你好陈序，这是实时 WebSocket 消息！")
            }) {
                received = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(received, "Client B did not receive realtime WS message");
        assert!(db_chen
            .list_conversations()
            .expect("convs")
            .iter()
            .any(|c| c.id == conv.id && c.title == "M3 端到端群组"));
        assert_eq!(db_lin.count_pending_outbox().expect("outbox empty"), 0);

        engine_lin.disconnect();
        engine_chen.disconnect();
    }

    #[tokio::test]
    async fn offline_send_outbox_flush_reconnect_catchup_and_zero_duplicates() {
        let token = "ws-secret-e2e-offline";
        let server_url = spawn_relay_server(token).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, token, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, token, "human_chen");

        // Lin sends while completely offline -> queued in SQLite outbox
        let sent = db_lin
            .send_local_message(SendMessageInput {
                conversation_id: "conv_group_rnd".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "离线排队的可靠投递消息".to_string(),
                reply_to_message_id: None,
            })
            .expect("offline send");
        assert_eq!(db_lin.count_pending_outbox().expect("pending"), 1);

        // Lin reconnects -> outbox flushes cleanly
        engine_lin.connect().expect("reconnect lin");
        wait_for_connected(&engine_lin).await;
        assert_eq!(db_lin.count_pending_outbox().expect("flushed"), 0);

        // Chen syncs manually via REST cursor catch-up (and repeats sync to verify idempotency)
        engine_chen.sync_once().await.expect("chen sync 1");
        engine_chen.sync_once().await.expect("chen sync 2");
        engine_lin.sync_once().await.expect("lin re-sync");

        let chen_matches: Vec<_> = db_chen
            .list_messages("conv_group_rnd")
            .expect("chen msgs")
            .into_iter()
            .filter(|m| m.client_msg_id == sent.message.client_msg_id)
            .collect();
        assert_eq!(chen_matches.len(), 1, "expected exactly 1 synced copy on Chen");
        assert!(chen_matches[0].server_seq.is_some());

        let lin_matches: Vec<_> = db_lin
            .list_messages("conv_group_rnd")
            .expect("lin msgs")
            .into_iter()
            .filter(|m| m.client_msg_id == sent.message.client_msg_id)
            .collect();
        assert_eq!(lin_matches.len(), 1, "expected zero duplicates on Lin after catch-up");

        engine_lin.disconnect();
    }

    #[tokio::test]
    async fn relay_token_never_hits_sqlite_file() {
        let token = "zenvio-super-secret-workspace-token-776655";
        let server_url = spawn_relay_server(token).await;

        let tmp_path = std::env::temp_dir().join(format!(
            "zenvio_m3_token_isolation_{}.sqlite3",
            uuid::Uuid::now_v7()
        ));
        let db = Arc::new(Database::open(&tmp_path).expect("open temp sqlite"));
        let (engine, _secrets) = setup_client(Arc::clone(&db), &server_url, token, "human_lin");

        engine.sync_once().await.expect("sync ok");

        let db_bytes = std::fs::read(&tmp_path).expect("read sqlite bytes");
        assert!(
            !db_bytes
                .windows(token.len())
                .any(|window| window == token.as_bytes()),
            "Workspace token leaked into SQLite database file!"
        );

        let _ = std::fs::remove_file(&tmp_path);
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(tmp_path.with_extension("sqlite3-shm"));
    }
}
