use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use zenvio_protocol::{
    Conversation, CreateConversationInput, DirectorySnapshot, MessageEnvelope, MessageType,
    OutboxItem, RelayConnectionState, RelayMessageAck, RelayMessageRequest, SyncEvent,
    SyncPullResponse, SyncStatusSnapshot, WsClientFrame, WsServerFrame,
};

use crate::db::{AppliedSyncEvent, Database, WORKSPACE_SYNC_SCOPE};
use crate::secrets::SecretStore;

const SYNC_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SYNC_HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("尚未配置工作区 Token，请先在中继设置中保存至系统钥匙串")]
    MissingToken,
    #[error("中继服务端认证失败 (HTTP 401)，请检查工作区 Token")]
    Unauthorized,
    #[error("中继服务拒绝请求 (HTTP {status})：{message}")]
    Permanent { status: u16, message: String },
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
    generation: u64,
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
    flush_mutex: AsyncMutex<()>,
    generation_counter: AtomicU64,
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
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(SYNC_HTTP_CONNECT_TIMEOUT)
            .timeout(SYNC_HTTP_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            db,
            secrets,
            principal_id: principal_id.into(),
            http,
            status: Arc::new(Mutex::new(SyncStatusSnapshot {
                state: RelayConnectionState::Offline,
                server_url,
                last_seq,
                outbox_pending_count,
                last_synced_at: None,
                last_error: None,
            })),
            active_loop: Mutex::new(None),
            flush_mutex: AsyncMutex::new(()),
            generation_counter: AtomicU64::new(0),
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
        let snap = match self.status.lock() {
            Ok(mut guard) => {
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
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                mutate(&mut guard);
                guard.clone()
            }
        };
        (self.sink)(SyncNotification::Status(snap.clone()));
        snap
    }

    fn is_current_generation(&self, gen: u64) -> bool {
        self.active_loop
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.generation == gen))
            .unwrap_or(false)
    }

    fn update_status_if_current(
        &self,
        gen: u64,
        mutate: impl FnOnce(&mut SyncStatusSnapshot),
    ) -> Option<SyncStatusSnapshot> {
        if !self.is_current_generation(gen) {
            return None;
        }
        Some(self.update_status(mutate))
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

    /// Sync workspace directory principals from `/api/v1/directory` (P2-3)
    pub async fn sync_directory(&self) -> Result<(), SyncError> {
        let (server_url, token) = self.resolve_relay_credentials()?;
        let resp = self
            .http
            .get(format!("{server_url}/api/v1/directory"))
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| SyncError::Transport(sanitize_token(&e.to_string(), &token)))?;

        if resp.status().as_u16() == 401 {
            return Err(SyncError::Unauthorized);
        }
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = read_bounded_text(resp, &token).await;
            return Err(SyncError::Transport(format!("HTTP {status}: {body}")));
        }
        let body = read_bounded_text(resp, &token).await;
        let dir: DirectorySnapshot =
            serde_json::from_str(&body).map_err(|e| SyncError::Transport(e.to_string()))?;
        self.db
            .upsert_remote_principals(&dir.principals)
            .map_err(|e| SyncError::Db(e.to_string()))?;
        Ok(())
    }

    pub async fn flush_outbox(&self) -> Result<usize, SyncError> {
        // P1-2: serialize concurrent flushes so two tasks never race on the same outbox item
        let _guard = self.flush_mutex.lock().await;
        let (server_url, token) = self.resolve_relay_credentials()?;
        let pending = self
            .db
            .list_pending_outbox()
            .map_err(|e| SyncError::Db(e.to_string()))?;

        let mut flushed = 0usize;
        let mut last_transient_err: Option<SyncError> = None;

        for item in pending {
            let _ = self.db.mark_outbox_in_flight(&item.id);
            match self.flush_single_outbox_item(&server_url, &token, &item).await {
                Ok(()) => {
                    flushed += 1;
                }
                Err(SyncError::Unauthorized) => {
                    let _ = self.db.mark_outbox_failed(&item.id, "unauthorized", false);
                    return Err(SyncError::Unauthorized);
                }
                Err(SyncError::Permanent { status, message }) => {
                    // P1-2: dead-letter permanent 4xx errors so poison-pill items never block subsequent messages
                    let _ = self.db.mark_outbox_failed(
                        &item.id,
                        &format!("HTTP {status}: {message}"),
                        true,
                    );
                }
                Err(err) => {
                    // Schedule exponential backoff for transient errors and keep flushing independent items
                    let _ = self
                        .db
                        .mark_outbox_failed(&item.id, &err.to_string(), false);
                    last_transient_err = Some(err);
                }
            }
        }

        if let Some(err) = last_transient_err {
            if flushed == 0 {
                return Err(err);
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
                .ok_or_else(|| SyncError::Permanent {
                    status: 400,
                    message: "missing conversation payload".to_string(),
                })?;
            let create_input: CreateConversationInput =
                serde_json::from_value(conv_val).map_err(|e| SyncError::Permanent {
                    status: 400,
                    message: e.to_string(),
                })?;

            let resp = self
                .http
                .post(format!("{server_url}/api/v1/conversations"))
                .bearer_auth(token)
                .json(&create_input)
                .send()
                .await
                .map_err(|e| SyncError::Transport(sanitize_token(&e.to_string(), token)))?;

            let status_code = resp.status().as_u16();
            if status_code == 401 {
                return Err(SyncError::Unauthorized);
            }
            if !resp.status().is_success() {
                let body = read_bounded_text(resp, token).await;
                if (400..500).contains(&status_code) && status_code != 408 && status_code != 429 {
                    return Err(SyncError::Permanent {
                        status: status_code,
                        message: body,
                    });
                }
                return Err(SyncError::Transport(format!("HTTP {status_code}: {body}")));
            }

            self.db
                .mark_outbox_acked(&item.id, &item.client_msg_id, None, None)
                .map_err(|e| SyncError::Db(e.to_string()))?;
            return Ok(());
        }

        // Standard message outbox item (P1-7: preserve dual-entity metadata)
        let sender_principal_id = item
            .payload
            .get("senderPrincipalId")
            .and_then(Value::as_str)
            .unwrap_or(&self.principal_id)
            .to_string();
        let on_behalf_of_human_id = item
            .payload
            .get("onBehalfOfHumanId")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let reply_to_message_id = item
            .payload
            .get("replyToMessageId")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let msg_type = match item.payload.get("msgType").and_then(Value::as_str) {
            Some("markdown") => MessageType::Markdown,
            Some("approval_card") => MessageType::ApprovalCard,
            Some("a2a_task") => MessageType::A2aTask,
            Some("system") => MessageType::System,
            _ => MessageType::Text,
        };
        let content = item
            .payload
            .get("content")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        let req_body = RelayMessageRequest {
            client_msg_id: item.client_msg_id.clone(),
            conversation_id: item.conversation_id.clone(),
            sender_principal_id: sender_principal_id.clone(),
            on_behalf_of_human_id,
            reply_to_message_id,
            msg_type,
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

        let status_code = resp.status().as_u16();
        if status_code == 401 {
            return Err(SyncError::Unauthorized);
        }
        if !resp.status().is_success() {
            let body = read_bounded_text(resp, token).await;
            if (400..500).contains(&status_code) && status_code != 408 && status_code != 429 {
                return Err(SyncError::Permanent {
                    status: status_code,
                    message: body,
                });
            }
            return Err(SyncError::Transport(format!("HTTP {status_code}: {body}")));
        }

        let body = read_bounded_text(resp, token).await;
        let ack: RelayMessageAck =
            serde_json::from_str(&body).map_err(|e| SyncError::Transport(e.to_string()))?;

        self.db
            .mark_outbox_acked(
                &item.id,
                &item.client_msg_id,
                Some(&sender_principal_id),
                Some(ack.server_seq),
            )
            .map_err(|e| SyncError::Db(e.to_string()))?;
        Ok(())
    }

    pub async fn catch_up(&self) -> Result<usize, SyncError> {
        let (server_url, token) = self.resolve_relay_credentials()?;
        // Best-effort directory sync so newly joined principals are known locally
        if let Err(SyncError::Unauthorized) = self.sync_directory().await {
            return Err(SyncError::Unauthorized);
        }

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

            let status_code = resp.status().as_u16();
            if status_code == 401 {
                return Err(SyncError::Unauthorized);
            }
            if !resp.status().is_success() {
                let body = read_bounded_text(resp, &token).await;
                return Err(SyncError::Transport(format!("HTTP {status_code}: {body}")));
            }

            let body = read_bounded_text(resp, &token).await;
            let pull: SyncPullResponse =
                serde_json::from_str(&body).map_err(|e| SyncError::Transport(e.to_string()))?;

            for event in pull.events {
                self.apply_and_notify(&event, true)?;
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

    fn apply_and_notify(&self, event: &SyncEvent, advance_cursor: bool) -> Result<(), SyncError> {
        let applied = self
            .db
            .apply_remote_sync_event(event, advance_cursor)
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

    /// Process a live WS push event safely (P1-1):
    /// If `event.seq > local_cursor + 1`, NEVER jump `sync_cursors.last_seq`;
    /// apply the event without advancing the cursor and trigger a contiguous REST `catch_up()`.
    pub async fn handle_live_ws_event(&self, event: &SyncEvent) -> Result<(), SyncError> {
        let current_seq = self
            .db
            .get_sync_cursor(WORKSPACE_SYNC_SCOPE)
            .map_err(|e| SyncError::Db(e.to_string()))?
            .last_seq;

        if event.seq > current_seq + 1 {
            // Sequence gap detected: apply event without jumping cursor, then catch up missing range!
            self.apply_and_notify(event, false)?;
            self.catch_up().await?;
        } else {
            self.apply_and_notify(event, true)?;
        }
        Ok(())
    }

    pub async fn sync_once(&self) -> Result<SyncStatusSnapshot, SyncError> {
        // P1-2: run catch-up first (and independently of non-auth outbox errors) so incoming
        // messages are never starved by a failing outbox item.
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

        // Catch up any server-assigned events created by our flushed outbox items
        let _ = self.catch_up().await;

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
        let _ = self.resolve_relay_credentials()?;
        let gen = self.generation_counter.fetch_add(1, Ordering::SeqCst) + 1;

        if let Ok(mut guard) = self.active_loop.lock() {
            if let Some(prev) = guard.take() {
                let _ = prev.stop_tx.send(true);
            }
            let (stop_tx, stop_rx) = watch::channel(false);
            let flush_notify = Arc::new(Notify::new());
            *guard = Some(ActiveLoopHandle {
                generation: gen,
                stop_tx,
                flush_notify: Arc::clone(&flush_notify),
            });

            let engine = Arc::clone(self);
            tokio::spawn(async move {
                engine.run_ws_loop(gen, stop_rx, flush_notify).await;
            });
        }

        Ok(self.update_status(|s| {
            s.state = RelayConnectionState::Connecting;
            s.last_error = None;
        }))
    }

    async fn run_ws_loop(
        self: Arc<Self>,
        gen: u64,
        mut stop_rx: watch::Receiver<bool>,
        flush_notify: Arc<Notify>,
    ) {
        let mut backoff_ms = 250u64;

        loop {
            if *stop_rx.borrow() || !self.is_current_generation(gen) {
                break;
            }

            let (server_url, token) = match self.resolve_relay_credentials() {
                Ok(creds) => creds,
                Err(err) => {
                    self.update_status_if_current(gen, |s| {
                        s.state = RelayConnectionState::AuthFailed;
                        s.last_error = Some(err.to_string());
                    });
                    break;
                }
            };

            let ws_url = http_to_ws_url(&server_url);
            let mut request = match ws_url.into_client_request() {
                Ok(req) => req,
                Err(err) => {
                    self.update_status_if_current(gen, |s| {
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
                        self.update_status_if_current(gen, |s| {
                            s.state = RelayConnectionState::AuthFailed;
                            s.last_error = Some(SyncError::Unauthorized.to_string());
                        });
                        break;
                    }
                    self.update_status_if_current(gen, |s| {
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

            // P1-1: Never swallow catch-up errors on connect; if initial sync fails,
            // close socket and reconnect with backoff rather than risking cursor gaps!
            if let Err(err) = self.sync_once().await {
                let _ = ws_stream.close(None).await;
                if matches!(err, SyncError::Unauthorized | SyncError::MissingToken) {
                    self.update_status_if_current(gen, |s| {
                        s.state = RelayConnectionState::AuthFailed;
                        s.last_error = Some(err.to_string());
                    });
                    break;
                }
                self.update_status_if_current(gen, |s| {
                    s.state = RelayConnectionState::Reconnecting;
                    s.last_error = Some(err.to_string());
                });
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                }
                backoff_ms = (backoff_ms * 2).min(5000);
                continue;
            }

            backoff_ms = 250;
            self.update_status_if_current(gen, |s| {
                s.state = RelayConnectionState::Connected;
                s.last_error = None;
            });

            let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
            ping_interval.tick().await;

            let mut should_stop = false;
            loop {
                if !self.is_current_generation(gen) {
                    let _ = ws_stream.close(None).await;
                    should_stop = true;
                    break;
                }
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            let _ = ws_stream.close(None).await;
                            should_stop = true;
                            break;
                        }
                    }
                    _ = flush_notify.notified() => {
                        if let Err(SyncError::Unauthorized | SyncError::MissingToken) = self.sync_once().await {
                            let _ = ws_stream.close(None).await;
                            should_stop = true;
                            break;
                        }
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
                                    match self.handle_live_ws_event(&event).await {
                                        Ok(()) => {
                                            self.update_status_if_current(gen, |s| {
                                                s.last_synced_at = Some(Utc::now().to_rfc3339());
                                            });
                                        }
                                        Err(SyncError::Unauthorized | SyncError::MissingToken) => {
                                            let _ = ws_stream.close(None).await;
                                            should_stop = true;
                                            break;
                                        }
                                        Err(_) => {
                                            // Trigger reconnect + catch-up on apply/gap-fill failure
                                            break;
                                        }
                                    }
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

            if should_stop || *stop_rx.borrow() || !self.is_current_generation(gen) {
                break;
            }

            self.update_status_if_current(gen, |s| {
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

fn http_to_ws_url(server_url: &str) -> String {
    let trimmed = server_url.trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        trimmed.to_string()
    };
    format!("{ws_base}/ws")
}

async fn read_bounded_text(resp: reqwest::Response, token: &str) -> String {
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(Ok(chunk)) = stream.next().await {
        let remaining = MAX_HTTP_BODY_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
    }
    let raw = String::from_utf8_lossy(&buf);
    sanitize_token(&raw, token)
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
        SyncEventKind,
    };

    use super::*;
    use crate::db::DEFAULT_RELAY_TOKEN_REF;
    use crate::secrets::InMemorySecretStore;

    async fn spawn_multi_user_relay_server(lin_token: &str, chen_token: &str) -> String {
        let state = zenvio_server::AppState::in_memory_with_tokens(vec![
            (lin_token.to_string(), "human_lin".to_string()),
            (chen_token.to_string(), "human_chen".to_string()),
        ])
        .expect("relay state");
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
        db.set_active_human_id(principal_id).expect("set active human");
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
        panic!(
            "engine did not connect in time: {:?}",
            engine.current_status()
        );
    }

    #[tokio::test]
    async fn two_clients_realtime_websocket_messaging_and_group_creation() {
        let lin_tok = "ws-secret-e2e-lin";
        let chen_tok = "ws-secret-e2e-chen";
        let server_url = spawn_multi_user_relay_server(lin_tok, chen_tok).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, lin_tok, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, chen_tok, "human_chen");

        engine_lin.connect().expect("connect lin");
        engine_chen.connect().expect("connect chen");
        wait_for_connected(&engine_lin).await;
        wait_for_connected(&engine_chen).await;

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
        let lin_tok = "ws-secret-offline-lin";
        let chen_tok = "ws-secret-offline-chen";
        let server_url = spawn_multi_user_relay_server(lin_tok, chen_tok).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, lin_tok, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, chen_tok, "human_chen");

        let sent = db_lin
            .send_local_message(SendMessageInput {
                conversation_id: "conv_group_rnd".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "离线排队的可靠投递消息".to_string(),
                reply_to_message_id: None,
            })
            .expect("offline send");
        assert_eq!(db_lin.count_pending_outbox().expect("pending"), 1);

        engine_lin.connect().expect("reconnect lin");
        wait_for_connected(&engine_lin).await;
        assert_eq!(db_lin.count_pending_outbox().expect("flushed"), 0);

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
        assert_eq!(
            lin_matches.len(),
            1,
            "expected zero duplicates on Lin after catch-up"
        );

        engine_lin.disconnect();
    }

    #[tokio::test]
    async fn poison_pill_outbox_item_does_not_block_valid_messages_or_catchup() {
        let lin_tok = "ws-secret-poison-lin";
        let chen_tok = "ws-secret-poison-chen";
        let server_url = spawn_multi_user_relay_server(lin_tok, chen_tok).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, lin_tok, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, chen_tok, "human_chen");

        // Chen posts a valid message first on relay so Lin has incoming catch-up work
        db_chen
            .send_local_message(SendMessageInput {
                conversation_id: "conv_group_rnd".to_string(),
                sender_principal_id: "human_chen".to_string(),
                text: "陈序发出的待拉取消息".to_string(),
                reply_to_message_id: None,
            })
            .expect("chen msg");
        engine_chen.sync_once().await.expect("chen push");

        // Lin has a poison-pill message targeting a local-only nonexistent relay conversation (will 404)
        // followed by a valid message in conv_group_rnd!
        let (local_only_conv, _) = db_lin
            .create_local_conversation(CreateConversationInput {
                id: Some("conv_poison_404".to_string()),
                kind: ConversationKind::Group,
                title: "本地孤岛群".to_string(),
                created_by: "human_lin".to_string(),
                member_ids: vec!["human_lin".to_string()],
            })
            .expect("create local conv");
        // Mark the conversation creation outbox item acked so relay does NOT have conv_poison_404
        let conv_outbox = db_lin.list_pending_outbox().expect("list outbox");
        db_lin
            .mark_outbox_acked(&conv_outbox[0].id, &conv_outbox[0].client_msg_id, None, None)
            .expect("ack conv outbox artificially");

        db_lin
            .send_local_message(SendMessageInput {
                conversation_id: local_only_conv.id.clone(),
                sender_principal_id: "human_lin".to_string(),
                text: "会触发 404 的毒丸消息".to_string(),
                reply_to_message_id: None,
            })
            .expect("poison msg");
        db_lin
            .send_local_message(SendMessageInput {
                conversation_id: "conv_group_rnd".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "毒丸之后的正常消息必须顺利送达".to_string(),
                reply_to_message_id: None,
            })
            .expect("good msg");

        // Lin syncs -> poison pill dead-lettered (404), good message delivered, AND Chen's message caught up!
        engine_lin.sync_once().await.expect("sync succeeds despite poison pill");

        assert_eq!(db_lin.count_pending_outbox().expect("pending 0"), 0);
        assert!(db_lin
            .list_messages("conv_group_rnd")
            .expect("lin msgs")
            .iter()
            .any(|m| m.content.get("text").and_then(Value::as_str) == Some("陈序发出的待拉取消息")));

        engine_chen.sync_once().await.expect("chen sync");
        assert!(db_chen
            .list_messages("conv_group_rnd")
            .expect("chen msgs")
            .iter()
            .any(|m| m.content.get("text").and_then(Value::as_str)
                == Some("毒丸之后的正常消息必须顺利送达")));
    }

    #[tokio::test]
    async fn ws_sequence_gap_triggers_rest_catchup_without_losing_intermediate_events() {
        let lin_tok = "ws-secret-gap-lin";
        let chen_tok = "ws-secret-gap-chen";
        let server_url = spawn_multi_user_relay_server(lin_tok, chen_tok).await;

        let db_lin = Arc::new(Database::open_in_memory().expect("db lin"));
        let db_chen = Arc::new(Database::open_in_memory().expect("db chen"));
        let (engine_lin, _) = setup_client(Arc::clone(&db_lin), &server_url, lin_tok, "human_lin");
        let (engine_chen, _) =
            setup_client(Arc::clone(&db_chen), &server_url, chen_tok, "human_chen");

        // Lin pushes 2 messages (seq 1 and seq 2) to relay
        for text in ["第一条消息(seq1)", "第二条消息(seq2)"] {
            db_lin
                .send_local_message(SendMessageInput {
                    conversation_id: "conv_group_rnd".to_string(),
                    sender_principal_id: "human_lin".to_string(),
                    text: text.to_string(),
                    reply_to_message_id: None,
                })
                .expect("send");
        }
        engine_lin.sync_once().await.expect("lin flush");

        // Simulate Chen (at cursor=0) receiving live WS event seq=2 directly (skipping seq=1!)
        let out_of_order_ev = SyncEvent {
            seq: 2,
            event_type: SyncEventKind::MessageCreated,
            conversation_id: Some("conv_group_rnd".to_string()),
            payload: serde_json::json!({
                "message": {
                    "id": "smsg_gap_2",
                    "clientMsgId": "cmsg_gap_2_synthetic",
                    "conversationId": "conv_group_rnd",
                    "senderPrincipalId": "human_lin",
                    "onBehalfOfHumanId": null,
                    "replyToMessageId": null,
                    "msgType": "text",
                    "content": { "text": "第二条消息(seq2)" },
                    "serverSeq": 2,
                    "deliveryState": "delivered",
                    "createdAt": "2026-12-27T11:00:00Z"
                }
            }),
            created_at: "2026-12-27T11:00:00Z".to_string(),
        };

        engine_chen
            .handle_live_ws_event(&out_of_order_ev)
            .await
            .expect("gap fill succeeds");

        // Chen must have caught up seq=1 via REST instead of silently jumping past it!
        let chen_msgs = db_chen.list_messages("conv_group_rnd").expect("chen msgs");
        assert!(
            chen_msgs
                .iter()
                .any(|m| m.content.get("text").and_then(Value::as_str) == Some("第一条消息(seq1)")),
            "seq=1 message must be recovered via REST catch-up when seq=2 arrives with a gap"
        );
        assert_eq!(
            db_chen
                .get_sync_cursor(WORKSPACE_SYNC_SCOPE)
                .expect("cursor")
                .last_seq,
            2
        );
    }

    #[tokio::test]
    async fn relay_token_never_hits_sqlite_file() {
        let token = "zenvio-super-secret-workspace-token-776655";
        let server_url = spawn_multi_user_relay_server(token, "other-token").await;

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
