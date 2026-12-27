use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use thiserror::Error;
use uuid::Uuid;
use zenvio_protocol::{
    A2aTask, A2aTaskStatus, AgentCapabilityCard, AgentConfigSummary, ApprovalActionType,
    ApprovalDecisionInput, ApprovalDecisionKind, ApprovalDecisionOutput, ApprovalRequest,
    ApprovalStatus, Conversation, ConversationKind, CreateConversationInput, DelegationDecision,
    DelegationRule, DeliveryState, LlmProviderKind, McpServerSummary, McpToolPolicy, McpTransport,
    MessageEnvelope, MessageType, OutboxItem, OutboxStatus, Principal, PrincipalKind,
    PrincipalStatus, RelayConfigSummary, RelayConnectionState, SaveAgentConfigInput,
    SaveMcpServerInput, SaveRelayConfigInput, SendMessageInput, SendMessageOutput, SyncCursor,
    SyncEvent, SyncEventKind, SyncStatusSnapshot, WorkbenchSnapshot,
};

pub const DEFAULT_RELAY_URL: &str = "http://127.0.0.1:8787";
pub const DEFAULT_RELAY_TOKEN_REF: &str = "zenvio:keyring:relay:workspace_token";
pub const WORKSPACE_SYNC_SCOPE: &str = "workspace:ws_zenvio";
pub const MAX_OUTBOX_RETRIES: i64 = 5;

const BLOCKED_STDIO_SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ash",
    "csh",
    "tcsh",
    "ksh",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
    "wsl",
    "wsl.exe",
];

#[derive(Debug, Clone)]
pub enum AppliedSyncEvent {
    Conversation(Conversation),
    Message(MessageEnvelope),
    Other,
}

pub struct AuditedApprovalInput<'a> {
    pub conversation_id: &'a str,
    pub agent_principal_id: &'a str,
    pub action_type: ApprovalActionType,
    pub target_summary: &'a str,
    pub payload: Value,
    pub rationale: &'a str,
    pub status: ApprovalStatus,
    pub matched_rule_id: Option<String>,
    pub execution_result: Option<Value>,
}

struct SeedMessageRow<'a> {
    id: &'a str,
    client_msg_id: &'a str,
    conversation_id: &'a str,
    sender_principal_id: &'a str,
    on_behalf_of_human_id: Option<&'a str>,
    msg_type: &'a str,
    content: Value,
    server_seq: Option<i64>,
    delivery_state: &'a str,
    created_at: &'a str,
}

use crate::secrets::SecretStore;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("database lock poisoned")]
    LockPoisoned,
    #[error("entity not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("conflict: {0}")]
    Conflict(String),
}

pub type DbResult<T> = Result<T, DbError>;

const MIGRATION_001_INIT: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
  version INTEGER PRIMARY KEY,
  applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS principals (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('human', 'personal_agent')),
  owner_human_id TEXT REFERENCES principals(id),
  display_name TEXT NOT NULL,
  handle TEXT NOT NULL UNIQUE,
  avatar_url TEXT,
  workspace_id TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'online',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS conversations (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('agent_dm', 'human_dm', 'group')),
  title TEXT NOT NULL,
  created_by TEXT NOT NULL REFERENCES principals(id),
  last_message_id TEXT,
  last_activity_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS conversation_members (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('owner', 'admin', 'member', 'agent')),
  joined_at TEXT NOT NULL,
  muted INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (conversation_id, principal_id)
);

CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY,
  client_msg_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  sender_principal_id TEXT NOT NULL REFERENCES principals(id),
  on_behalf_of_human_id TEXT REFERENCES principals(id),
  reply_to_message_id TEXT REFERENCES messages(id),
  msg_type TEXT NOT NULL CHECK (msg_type IN ('text', 'markdown', 'approval_card', 'a2a_task', 'system')),
  content_json TEXT NOT NULL,
  server_seq INTEGER,
  delivery_state TEXT NOT NULL CHECK (delivery_state IN ('local_pending', 'sent', 'delivered', 'failed')),
  created_at TEXT NOT NULL,
  UNIQUE (sender_principal_id, client_msg_id)
);

CREATE INDEX IF NOT EXISTS idx_messages_conversation_created
  ON messages (conversation_id, created_at);

CREATE TABLE IF NOT EXISTS outbox (
  id TEXT PRIMARY KEY,
  client_msg_id TEXT NOT NULL UNIQUE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  payload_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('queued', 'in_flight', 'acked', 'failed')),
  retry_count INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_cursors (
  scope TEXT PRIMARY KEY,
  last_seq INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS approval_requests (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message_id TEXT REFERENCES messages(id),
  agent_principal_id TEXT NOT NULL REFERENCES principals(id),
  action_type TEXT NOT NULL CHECK (action_type IN ('send_message', 'mcp_tool_call', 'a2a_delegate')),
  target_summary TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  edited_payload_json TEXT,
  rationale TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'edited_approved', 'rejected', 'auto_approved', 'expired', 'executed', 'failed')),
  matched_rule_id TEXT REFERENCES delegation_rules(id),
  decided_at TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS delegation_rules (
  id TEXT PRIMARY KEY,
  owner_human_id TEXT NOT NULL REFERENCES principals(id),
  name TEXT NOT NULL,
  action_type TEXT NOT NULL CHECK (action_type IN ('send_message', 'mcp_tool_call', 'a2a_delegate')),
  scope_json TEXT NOT NULL,
  decision TEXT NOT NULL CHECK (decision IN ('allow', 'deny')),
  enabled INTEGER NOT NULL DEFAULT 1,
  hit_count INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_configs (
  id TEXT PRIMARY KEY,
  principal_id TEXT NOT NULL REFERENCES principals(id),
  provider_kind TEXT NOT NULL CHECK (provider_kind IN ('openai_compatible', 'anthropic')),
  base_url TEXT,
  model_name TEXT NOT NULL,
  api_key_ref TEXT NOT NULL,
  system_prompt TEXT NOT NULL,
  temperature REAL NOT NULL DEFAULT 0.3,
  is_default INTEGER NOT NULL DEFAULT 1,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  transport TEXT NOT NULL CHECK (transport IN ('stdio', 'http')),
  command_or_url TEXT NOT NULL,
  args_json TEXT NOT NULL DEFAULT '[]',
  env_key_refs_json TEXT NOT NULL DEFAULT '{}',
  default_tool_policy TEXT NOT NULL CHECK (default_tool_policy IN ('require_approval', 'read_only_auto')),
  enabled INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS relay_configs (
  id TEXT PRIMARY KEY,
  server_url TEXT NOT NULL,
  token_ref TEXT NOT NULL,
  auto_connect INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS a2a_tasks (
  id TEXT PRIMARY KEY,
  initiator_principal_id TEXT NOT NULL,
  target_agent_id TEXT NOT NULL,
  conversation_id TEXT,
  title TEXT NOT NULL,
  status TEXT NOT NULL,
  summary TEXT,
  approval_request_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
"#;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> DbResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                DbError::InvalidInput(format!("failed to create db directory: {err}"))
            })?;
        }
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.configure_and_migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> DbResult<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.configure_and_migrate()?;
        Ok(db)
    }

    fn configure_and_migrate(&self) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        {
            let tx = conn.transaction()?;
            tx.execute_batch(MIGRATION_001_INIT)?;
            let applied: Option<i64> = tx
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if applied.is_none() {
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                    params![Utc::now().to_rfc3339()],
                )?;
            }
            tx.commit()?;
        }

        {
            let tx = conn.transaction()?;
            let applied_v2: Option<i64> = tx
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = 2",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if applied_v2.is_none() {
                let now = Utc::now().to_rfc3339();
                tx.execute(
                    "INSERT OR IGNORE INTO relay_configs (id, server_url, token_ref, auto_connect, updated_at)
                     VALUES ('default', ?1, ?2, 0, ?3)",
                    params![DEFAULT_RELAY_URL, DEFAULT_RELAY_TOKEN_REF, &now],
                )?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                    params![&now],
                )?;
            }
            tx.commit()?;
        }

        {
            let tx = conn.transaction()?;
            let applied_v3: Option<i64> = tx
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = 3",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if applied_v3.is_none() {
                let has_result_col = {
                    let mut stmt = tx.prepare("PRAGMA table_info(approval_requests)")?;
                    let cols = stmt
                        .query_map([], |r| r.get::<_, String>(1))?
                        .collect::<Result<Vec<_>, _>>()?;
                    cols.iter().any(|c| c == "result_json")
                };
                if !has_result_col {
                    tx.execute(
                        "ALTER TABLE approval_requests ADD COLUMN result_json TEXT",
                        [],
                    )?;
                }
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
                    params![Utc::now().to_rfc3339()],
                )?;
            }
            tx.commit()?;
        }

        // Migration v4: upgrade legacy global client_msg_id UNIQUE to (sender_principal_id, client_msg_id)
        // and ensure app_settings table exists.
        let applied_v4: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 4",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if applied_v4.is_none() {
            let needs_messages_rebuild = {
                let sql: Option<String> = conn
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'messages'",
                        [],
                        |row| row.get(0),
                    )
                    .optional()?;
                sql.as_deref()
                    .map(|s| s.contains("client_msg_id TEXT NOT NULL UNIQUE"))
                    .unwrap_or(false)
            };

            if needs_messages_rebuild {
                conn.pragma_update(None, "foreign_keys", "OFF")?;
            }
            let migration_result = (|| -> DbResult<()> {
                let tx = conn.transaction()?;
                tx.execute_batch(
                    "CREATE TABLE IF NOT EXISTS app_settings (
                       key TEXT PRIMARY KEY,
                       value TEXT NOT NULL,
                       updated_at TEXT NOT NULL
                     );",
                )?;
                if needs_messages_rebuild {
                    tx.execute_batch(
                        "CREATE TABLE messages_v4 (
                           id TEXT PRIMARY KEY,
                           client_msg_id TEXT NOT NULL,
                           conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                           sender_principal_id TEXT NOT NULL REFERENCES principals(id),
                           on_behalf_of_human_id TEXT REFERENCES principals(id),
                           reply_to_message_id TEXT REFERENCES messages_v4(id),
                           msg_type TEXT NOT NULL CHECK (msg_type IN ('text', 'markdown', 'approval_card', 'a2a_task', 'system')),
                           content_json TEXT NOT NULL,
                           server_seq INTEGER,
                           delivery_state TEXT NOT NULL CHECK (delivery_state IN ('local_pending', 'sent', 'delivered', 'failed')),
                           created_at TEXT NOT NULL,
                           UNIQUE (sender_principal_id, client_msg_id)
                         );
                         INSERT INTO messages_v4 SELECT * FROM messages;
                         DROP TABLE messages;
                         ALTER TABLE messages_v4 RENAME TO messages;
                         CREATE INDEX IF NOT EXISTS idx_messages_conversation_created
                           ON messages (conversation_id, created_at);",
                    )?;
                }
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
                    params![Utc::now().to_rfc3339()],
                )?;
                tx.commit()?;
                Ok(())
            })();
            if needs_messages_rebuild {
                conn.pragma_update(None, "foreign_keys", "ON")?;
            }
            migration_result?;
        }

        Ok(())
    }

    pub fn get_active_human_id(&self) -> DbResult<String> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let configured: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'active_human_id'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = configured.filter(|s| !s.trim().is_empty()) {
            return Ok(id);
        }
        if let Ok(env_id) = std::env::var("ZENVIO_ACTIVE_HUMAN_ID") {
            let trimmed = env_id.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
        let fallback: Option<String> = conn
            .query_row(
                "SELECT id FROM principals WHERE kind = 'human' ORDER BY created_at ASC, id ASC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(fallback.unwrap_or_else(|| "human_lin".to_string()))
    }

    pub fn set_active_human_id(&self, human_id: &str) -> DbResult<()> {
        let trimmed = human_id.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput("human_id cannot be empty".to_string()));
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES ('active_human_id', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![trimmed, &now],
        )?;
        Ok(())
    }

    pub fn get_active_personal_agent_id(&self) -> DbResult<String> {
        let human_id = self.get_active_human_id()?;
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let agent_id: Option<String> = conn
            .query_row(
                "SELECT id FROM principals WHERE owner_human_id = ?1 AND kind = 'personal_agent' LIMIT 1",
                params![&human_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = agent_id {
            return Ok(id);
        }
        let fallback: Option<String> = conn
            .query_row(
                "SELECT id FROM principals WHERE kind = 'personal_agent' ORDER BY created_at ASC, id ASC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(fallback.unwrap_or_else(|| "agent_lin".to_string()))
    }

    pub fn upsert_remote_principals(&self, principals: &[Principal]) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        // Insert humans first, then agents so owner_human_id FK always succeeds
        for pass_agents in [false, true] {
            for p in principals {
                let is_agent = p.kind == PrincipalKind::PersonalAgent;
                if is_agent != pass_agents {
                    continue;
                }
                let kind_str = if is_agent { "personal_agent" } else { "human" };
                let status_str = match p.status {
                    PrincipalStatus::Idle => "idle",
                    PrincipalStatus::Offline => "offline",
                    PrincipalStatus::Online => "online",
                };
                tx.execute(
                    "INSERT INTO principals (id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(id) DO UPDATE SET
                       kind = excluded.kind,
                       owner_human_id = excluded.owner_human_id,
                       display_name = excluded.display_name,
                       avatar_url = excluded.avatar_url,
                       status = excluded.status,
                       updated_at = excluded.updated_at",
                    params![
                        &p.id,
                        kind_str,
                        &p.owner_human_id,
                        &p.display_name,
                        &p.handle,
                        &p.avatar_url,
                        &p.workspace_id,
                        status_str,
                        &p.created_at,
                        &p.updated_at
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn seed_if_empty(&self) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let principal_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM principals", [], |row| row.get(0))?;
        if principal_count > 0 {
            return Ok(());
        }

        let tx = conn.transaction()?;
        let t0 = "2026-12-27T09:00:00Z";
        let t1 = "2026-12-27T09:12:00Z";
        let t2 = "2026-12-27T09:18:00Z";
        let t3 = "2026-12-27T09:24:00Z";
        let t4 = "2026-12-27T09:29:00Z";

        // Dual-entity principals: Humans + their Personal Agents (静使)
        let principals = [
            ("human_lin", "human", None, "林岚", "@linlan", "online"),
            (
                "agent_lin",
                "personal_agent",
                Some("human_lin"),
                "静使 · 林岚",
                "@agent.linlan",
                "online",
            ),
            ("human_chen", "human", None, "陈序", "@chenxu", "online"),
            (
                "agent_chen",
                "personal_agent",
                Some("human_chen"),
                "静使 · 陈序",
                "@agent.chenxu",
                "online",
            ),
            ("human_shen", "human", None, "沈微", "@shenwei", "idle"),
            (
                "agent_shen",
                "personal_agent",
                Some("human_shen"),
                "静使 · 沈微",
                "@agent.shenwei",
                "online",
            ),
        ];

        for (id, kind, owner, name, handle, status) in principals {
            tx.execute(
                "INSERT INTO principals (id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'ws_zenvio', ?6, ?7, ?7)",
                params![id, kind, owner, name, handle, status, t0],
            )?;
        }

        // Conversations: personal agent DM, group collaboration, direct human chat
        let conversations = [
            ("conv_agent_dm", "agent_dm", "我的静使", "human_lin", Some("msg_seed_2"), t3),
            ("conv_group_rnd", "group", "产品研发协同群", "human_lin", Some("msg_seed_5"), t4),
            ("conv_dm_chen", "human_dm", "陈序", "human_lin", Some("msg_seed_6"), t2),
        ];
        for (id, kind, title, created_by, last_msg, last_at) in conversations {
            tx.execute(
                "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, kind, title, created_by, last_msg, last_at, t0],
            )?;
        }

        let members = [
            ("conv_agent_dm", "human_lin", "owner"),
            ("conv_agent_dm", "agent_lin", "agent"),
            ("conv_group_rnd", "human_lin", "owner"),
            ("conv_group_rnd", "agent_lin", "agent"),
            ("conv_group_rnd", "human_chen", "member"),
            ("conv_group_rnd", "agent_chen", "agent"),
            ("conv_group_rnd", "human_shen", "member"),
            ("conv_group_rnd", "agent_shen", "agent"),
            ("conv_dm_chen", "human_lin", "owner"),
            ("conv_dm_chen", "human_chen", "member"),
        ];
        for (conv_id, principal_id, role) in members {
            tx.execute(
                "INSERT INTO conversation_members (conversation_id, principal_id, role, joined_at, muted)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![conv_id, principal_id, role, t0],
            )?;
        }

        // Initial delegation rule (read-only MCP auto-allow)
        tx.execute(
            "INSERT INTO delegation_rules (id, owner_human_id, name, action_type, scope_json, decision, enabled, hit_count, created_at, updated_at)
             VALUES (?1, 'human_lin', ?2, 'mcp_tool_call', ?3, 'allow', 1, 3, ?4, ?4)",
            params![
                "rule_readonly_calendar",
                "允许只读查询日历空闲时段",
                json!({ "server": "calendar-mcp", "mode": "read_only" }).to_string(),
                t0
            ],
        )?;

        // Seed messages
        let messages = vec![
            SeedMessageRow {
                id: "msg_seed_1",
                client_msg_id: "cmsg_seed_1",
                conversation_id: "conv_agent_dm",
                sender_principal_id: "agent_lin",
                on_behalf_of_human_id: Some("human_lin"),
                msg_type: "markdown",
                content: json!({
                    "text": "早上好，林岚。已为你静默整理今日 3 条跨群同步：\n1. 陈序确认 M1 协议层与 SQLite 迁移方案已定稿。\n2. 沈微建议将周三架构评审提前至 15:00。\n3. 我已起草一条群同步回复，等待你的审批确认。"
                }),
                server_seq: Some(1),
                delivery_state: "delivered",
                created_at: t1,
            },
            SeedMessageRow {
                id: "msg_seed_2",
                client_msg_id: "cmsg_seed_2",
                conversation_id: "conv_agent_dm",
                sender_principal_id: "agent_lin",
                on_behalf_of_human_id: Some("human_lin"),
                msg_type: "approval_card",
                content: json!({
                    "approvalId": "appr_seed_send_recap",
                    "text": "建议向「产品研发协同群」发送 M1 评审时间与交付确认草稿。"
                }),
                server_seq: Some(2),
                delivery_state: "delivered",
                created_at: t3,
            },
            SeedMessageRow {
                id: "msg_seed_3",
                client_msg_id: "cmsg_seed_3",
                conversation_id: "conv_group_rnd",
                sender_principal_id: "human_chen",
                on_behalf_of_human_id: None,
                msg_type: "text",
                content: json!({
                    "text": "各位，zenvio-protocol 的消息信封和 SQLite Schema 已经按架构文档对齐，周三下午评审前需要确认桌面三栏审批卡片的交互细节。"
                }),
                server_seq: Some(3),
                delivery_state: "delivered",
                created_at: t1,
            },
            SeedMessageRow {
                id: "msg_seed_4",
                client_msg_id: "cmsg_seed_4",
                conversation_id: "conv_group_rnd",
                sender_principal_id: "agent_chen",
                on_behalf_of_human_id: Some("human_chen"),
                msg_type: "text",
                content: json!({
                    "text": "已同步整理本群近 24 小时待确认事项：1) 三栏审批卡片双向状态同步；2) MCP stdio 写入类工具默认拦截策略。"
                }),
                server_seq: Some(4),
                delivery_state: "delivered",
                created_at: t2,
            },
            SeedMessageRow {
                id: "msg_seed_5",
                client_msg_id: "cmsg_seed_5",
                conversation_id: "conv_group_rnd",
                sender_principal_id: "agent_lin",
                on_behalf_of_human_id: Some("human_lin"),
                msg_type: "approval_card",
                content: json!({
                    "approvalId": "appr_seed_mcp_doc",
                    "text": "建议调用 enterprise-docs-mcp 创建周三评审议程文档。"
                }),
                server_seq: Some(5),
                delivery_state: "delivered",
                created_at: t4,
            },
            SeedMessageRow {
                id: "msg_seed_6",
                client_msg_id: "cmsg_seed_6",
                conversation_id: "conv_dm_chen",
                sender_principal_id: "human_chen",
                on_behalf_of_human_id: None,
                msg_type: "text",
                content: json!({
                    "text": "本地优先的 outbox 幂等重放测试跑通了，稍后我们可以直接接上 zenvio-server 的 WebSocket 网关。"
                }),
                server_seq: Some(6),
                delivery_state: "delivered",
                created_at: t2,
            },
        ];

        for row in messages {
            tx.execute(
                "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10)",
                params![
                    row.id,
                    row.client_msg_id,
                    row.conversation_id,
                    row.sender_principal_id,
                    row.on_behalf_of_human_id,
                    row.msg_type,
                    row.content.to_string(),
                    row.server_seq,
                    row.delivery_state,
                    row.created_at
                ],
            )?;
        }

        // Seed pending approval requests (inline + right panel)
        tx.execute(
            "INSERT INTO approval_requests (id, conversation_id, message_id, agent_principal_id, action_type, target_summary, payload_json, edited_payload_json, rationale, status, matched_rule_id, decided_at, created_at)
             VALUES (?1, ?2, ?3, 'agent_lin', 'send_message', ?4, ?5, NULL, ?6, 'pending', NULL, NULL, ?7)",
            params![
                "appr_seed_send_recap",
                "conv_agent_dm",
                "msg_seed_2",
                "产品研发协同群 (@channel)",
                json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "收到，周三 15:00 评审 M1 桌面工作台与 Approval Gate 交互；我这边会提前把 SQLite 与三栏审批卡片的验收清单放到群里。"
                })
                .to_string(),
                "代表你向「产品研发协同群」外发消息，依据默认安全策略需你确认后投递 Outbox。",
                t3
            ],
        )?;

        tx.execute(
            "INSERT INTO approval_requests (id, conversation_id, message_id, agent_principal_id, action_type, target_summary, payload_json, edited_payload_json, rationale, status, matched_rule_id, decided_at, created_at)
             VALUES (?1, ?2, ?3, 'agent_lin', 'mcp_tool_call', ?4, ?5, NULL, ?6, 'pending', NULL, NULL, ?7)",
            params![
                "appr_seed_mcp_doc",
                "conv_group_rnd",
                "msg_seed_5",
                "enterprise-docs-mcp / docs.create_note",
                json!({
                    "server": "enterprise-docs-mcp",
                    "tool": "docs.create_note",
                    "arguments": {
                        "space": "Zenvio-RND",
                        "title": "M1 架构与审批流评审议程",
                        "visibility": "team"
                    }
                })
                .to_string(),
                "该 MCP 工具会在企业文档库写入新页面，属于有副作用的外部工具调用，默认需要主人审批。",
                t4
            ],
        )?;

        // Seed default agent config (keyring reference ONLY, never plaintext secrets)
        tx.execute(
            "INSERT INTO agent_configs (id, principal_id, provider_kind, base_url, model_name, api_key_ref, system_prompt, temperature, is_default, updated_at)
             VALUES ('cfg_default', 'agent_lin', 'openai_compatible', 'https://api.openai.com/v1', 'gpt-4.1-mini', 'zenvio:keyring:llm:default', ?1, 0.3, 1, ?2)",
            params![
                "你是林岚的个人静使（Personal Agent）。保持安静、克制、清晰，所有外发消息和写操作工具必须先经审批门禁。",
                t0
            ],
        )?;

        // Seed MCP servers (tokens stored strictly in OS Keyring via env_key_refs_json)
        tx.execute(
            "INSERT INTO mcp_servers (id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled, created_at, updated_at)
             VALUES ('mcp_calendar', 'calendar-mcp', 'stdio', 'npx', '[\"-y\", \"@zenvio/mcp-calendar\"]', '{}', 'read_only_auto', 1, ?1, ?1)",
            params![t0],
        )?;
        tx.execute(
            "INSERT INTO mcp_servers (id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled, created_at, updated_at)
             VALUES ('mcp_docs', 'enterprise-docs-mcp', 'http', 'https://mcp.internal.zenvio.local/docs', '[]', '{\"authTokenRef\":\"zenvio:keyring:mcp:mcp_docs\"}', 'require_approval', 1, ?1, ?1)",
            params![t0],
        )?;

        // Seed initial local A2A tasks
        tx.execute(
            "INSERT INTO a2a_tasks (id, initiator_principal_id, target_agent_id, conversation_id, title, status, summary, approval_request_id, created_at, updated_at)
             VALUES ('a2a_sync_review', 'agent_lin', 'agent_chen', 'conv_group_rnd', '与 静使 · 陈序 协调周三 M1 评审议程', 'waiting_approval', '已起草群同步回复，等待主人确认发送。', 'appr_seed_send_recap', '2026-12-27T09:20:00Z', ?1)",
            params![t3],
        )?;
        tx.execute(
            "INSERT INTO a2a_tasks (id, initiator_principal_id, target_agent_id, conversation_id, title, status, summary, approval_request_id, created_at, updated_at)
             VALUES ('a2a_digest_daily', 'agent_lin', 'agent_shen', 'conv_agent_dm', '汇总跨群未读上下文并静默归档', 'working', '持续静默整理跨群上下文，不打扰主人。', NULL, '2026-12-27T09:05:00Z', ?1)",
            params![t1],
        )?;

        // Seed sync cursor starting at 0 for real relay catch-up sync
        tx.execute(
            "INSERT OR IGNORE INTO sync_cursors (scope, last_seq, updated_at) VALUES (?1, 0, ?2)",
            params![WORKSPACE_SYNC_SCOPE, t4],
        )?;

        // Seed default active local human profile
        tx.execute(
            "INSERT OR IGNORE INTO app_settings (key, value, updated_at) VALUES ('active_human_id', 'human_lin', ?1)",
            params![t0],
        )?;

        tx.commit()?;
        Ok(())
    }

    pub fn load_workbench_snapshot(
        &self,
        secret_store: &dyn SecretStore,
        sync_status: Option<SyncStatusSnapshot>,
    ) -> DbResult<WorkbenchSnapshot> {
        let principals = self.list_principals()?;
        let active_human_id = self.get_active_human_id()?;
        let current_human = principals
            .iter()
            .find(|p| p.id == active_human_id)
            .or_else(|| principals.iter().find(|p| p.kind == PrincipalKind::Human))
            .cloned()
            .ok_or_else(|| DbError::NotFound("current human principal".to_string()))?;
        let personal_agent = principals
            .iter()
            .find(|p| {
                p.kind == PrincipalKind::PersonalAgent
                    && p.owner_human_id.as_deref() == Some(current_human.id.as_str())
            })
            .cloned()
            .ok_or_else(|| DbError::NotFound("personal agent principal".to_string()))?;

        let conversations = self.list_conversations()?;
        let mut messages_by_conversation = BTreeMap::new();
        for conv in &conversations {
            let msgs = self.list_messages(&conv.id)?;
            messages_by_conversation.insert(conv.id.clone(), msgs);
        }

        let approvals = self.list_approvals()?;
        let delegation_rules = self.list_delegation_rules()?;
        let agent_config = self.get_default_agent_config(&personal_agent.id, secret_store)?;
        let mcp_servers = self.list_mcp_servers(secret_store)?;
        let sync_cursor = self.get_sync_cursor(WORKSPACE_SYNC_SCOPE)?;
        let outbox_pending_count = self.count_pending_outbox()?;
        let relay_config = self.get_relay_config(secret_store)?;
        let sync_status = sync_status.unwrap_or_else(|| SyncStatusSnapshot {
            state: RelayConnectionState::Offline,
            server_url: relay_config.server_url.clone(),
            last_seq: sync_cursor.last_seq,
            outbox_pending_count,
            last_synced_at: None,
            last_error: None,
        });
        let active_tasks = self.list_a2a_tasks()?;
        let agent_cards = self.list_local_agent_cards()?;

        Ok(WorkbenchSnapshot {
            workspace_name: "Zenvio 静使".to_string(),
            current_human,
            personal_agent,
            principals,
            conversations,
            messages_by_conversation,
            approvals,
            delegation_rules,
            agent_config,
            mcp_servers,
            sync_cursor,
            outbox_pending_count,
            relay_config,
            sync_status,
            active_tasks,
            agent_cards,
        })
    }

    pub fn get_relay_config(&self, secret_store: &dyn SecretStore) -> DbResult<RelayConfigSummary> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let row = conn
            .query_row(
                "SELECT server_url, token_ref, auto_connect, updated_at FROM relay_configs WHERE id = 'default'",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)? != 0,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let (server_url, token_ref, auto_connect, updated_at) = row.unwrap_or_else(|| {
            (
                DEFAULT_RELAY_URL.to_string(),
                DEFAULT_RELAY_TOKEN_REF.to_string(),
                false,
                Utc::now().to_rfc3339(),
            )
        });
        let has_token = secret_store.has_secret(&token_ref).unwrap_or(false);
        Ok(RelayConfigSummary {
            server_url,
            token_ref,
            has_token,
            auto_connect,
            updated_at,
        })
    }

    pub fn save_relay_config(
        &self,
        input: SaveRelayConfigInput,
        secret_store: &dyn SecretStore,
    ) -> DbResult<RelayConfigSummary> {
        let server_url = input.server_url.trim().trim_end_matches('/').to_string();
        if server_url.is_empty()
            || (!server_url.starts_with("http://") && !server_url.starts_with("https://"))
        {
            return Err(DbError::InvalidInput(
                "serverUrl must start with http:// or https://".to_string(),
            ));
        }

        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            conn.execute(
                "INSERT INTO relay_configs (id, server_url, token_ref, auto_connect, updated_at)
                 VALUES ('default', ?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET server_url = excluded.server_url, auto_connect = excluded.auto_connect, updated_at = excluded.updated_at",
                params![
                    &server_url,
                    DEFAULT_RELAY_TOKEN_REF,
                    if input.auto_connect { 1 } else { 0 },
                    &now
                ],
            )?;
        }
        self.get_relay_config(secret_store)
    }

    pub fn create_local_conversation(
        &self,
        input: CreateConversationInput,
    ) -> DbResult<(Conversation, OutboxItem)> {
        let title = input.title.trim().to_string();
        if title.is_empty() {
            return Err(DbError::InvalidInput(
                "conversation title cannot be empty".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let now = Utc::now().to_rfc3339();
        let conv_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("conv_{}", Uuid::now_v7()));
        let kind_str = match input.kind {
            ConversationKind::AgentDm => "agent_dm",
            ConversationKind::Group => "group",
            ConversationKind::HumanDm => "human_dm",
        };

        tx.execute(
            "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5)",
            params![&conv_id, kind_str, &title, &input.created_by, &now],
        )?;

        let mut dedup_members = Vec::new();
        if !input.created_by.trim().is_empty() {
            dedup_members.push(input.created_by.clone());
        }
        for member_id in input.member_ids {
            if !member_id.trim().is_empty() && !dedup_members.contains(&member_id) {
                dedup_members.push(member_id);
            }
        }

        for member_id in &dedup_members {
            let role = if member_id == &input.created_by {
                "owner"
            } else {
                let kind: Option<String> = tx
                    .query_row(
                        "SELECT kind FROM principals WHERE id = ?1",
                        params![member_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if kind.as_deref() == Some("personal_agent") {
                    "agent"
                } else {
                    "member"
                }
            };
            tx.execute(
                "INSERT OR IGNORE INTO conversation_members (conversation_id, principal_id, role, joined_at, muted)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![&conv_id, member_id, role, &now],
            )?;
        }

        let conversation = Conversation {
            id: conv_id.clone(),
            kind: input.kind.clone(),
            title: title.clone(),
            created_by: input.created_by.clone(),
            last_message_id: None,
            last_activity_at: now.clone(),
            created_at: now.clone(),
            member_ids: dedup_members.clone(),
        };

        let outbox_id = format!("out_{}", Uuid::now_v7());
        let client_op_id = format!("cconv_{}", Uuid::now_v7());
        let outbox_payload = json!({
            "kind": "conversation",
            "conversation": {
                "id": conv_id,
                "kind": input.kind,
                "title": title,
                "createdBy": input.created_by,
                "memberIds": dedup_members,
            }
        });

        tx.execute(
            "INSERT INTO outbox (id, client_msg_id, conversation_id, payload_json, status, retry_count, next_retry_at, last_error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'queued', 0, NULL, NULL, ?5, ?5)",
            params![
                &outbox_id,
                &client_op_id,
                &conversation.id,
                outbox_payload.to_string(),
                &now
            ],
        )?;

        tx.commit()?;

        let outbox_item = OutboxItem {
            id: outbox_id,
            client_msg_id: client_op_id,
            conversation_id: conversation.id.clone(),
            payload: outbox_payload,
            status: OutboxStatus::Queued,
            retry_count: 0,
            next_retry_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };

        Ok((conversation, outbox_item))
    }

    pub fn recover_stale_in_flight_outbox(&self) -> DbResult<usize> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        let recovered = conn.execute(
            "UPDATE outbox SET status = 'queued', updated_at = ?1 WHERE status = 'in_flight'",
            params![&now],
        )?;
        Ok(recovered)
    }

    pub fn list_pending_outbox(&self) -> DbResult<Vec<OutboxItem>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        let mut stmt = conn.prepare(
            "SELECT id, client_msg_id, conversation_id, payload_json, status, retry_count, next_retry_at, last_error, created_at, updated_at
             FROM outbox
             WHERE status IN ('queued', 'failed')
               AND retry_count < ?1
               AND (next_retry_at IS NULL OR next_retry_at <= ?2)
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![MAX_OUTBOX_RETRIES, &now], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (
                id,
                client_msg_id,
                conversation_id,
                payload_raw,
                status_str,
                retry_count,
                next_retry_at,
                last_error,
                created_at,
                updated_at,
            ) = item?;
            out.push(OutboxItem {
                id,
                client_msg_id,
                conversation_id,
                payload: serde_json::from_str(&payload_raw)?,
                status: match status_str.as_str() {
                    "in_flight" => OutboxStatus::InFlight,
                    "acked" => OutboxStatus::Acked,
                    "failed" => OutboxStatus::Failed,
                    _ => OutboxStatus::Queued,
                },
                retry_count,
                next_retry_at,
                last_error,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn mark_outbox_in_flight(&self, outbox_id: &str) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE outbox SET status = 'in_flight', updated_at = ?1 WHERE id = ?2",
            params![&now, outbox_id],
        )?;
        Ok(())
    }

    pub fn mark_outbox_acked(
        &self,
        outbox_id: &str,
        client_msg_id: &str,
        sender_principal_id: Option<&str>,
        server_seq: Option<i64>,
    ) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "UPDATE outbox SET status = 'acked', last_error = NULL, next_retry_at = NULL, updated_at = ?1 WHERE id = ?2",
            params![&now, outbox_id],
        )?;
        if let Some(seq) = server_seq {
            if let Some(sender) = sender_principal_id {
                tx.execute(
                    "UPDATE messages SET server_seq = ?1, delivery_state = 'sent'
                     WHERE sender_principal_id = ?2 AND client_msg_id = ?3",
                    params![seq, sender, client_msg_id],
                )?;
            } else {
                tx.execute(
                    "UPDATE messages SET server_seq = ?1, delivery_state = 'sent' WHERE client_msg_id = ?2",
                    params![seq, client_msg_id],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_outbox_failed(&self, outbox_id: &str, err_msg: &str, permanent: bool) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let now = Utc::now();
        let now_str = now.to_rfc3339();

        let row: Option<(String, i64)> = tx
            .query_row(
                "SELECT client_msg_id, retry_count FROM outbox WHERE id = ?1",
                params![outbox_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((client_msg_id, prev_retries)) = row else {
            tx.commit()?;
            return Ok(());
        };

        let next_retries = if permanent {
            MAX_OUTBOX_RETRIES
        } else {
            prev_retries + 1
        };

        let next_retry_at = if permanent || next_retries >= MAX_OUTBOX_RETRIES {
            None
        } else {
            let backoff_secs = (2_i64).saturating_pow(next_retries.min(8) as u32).min(300);
            Some((now + ChronoDuration::seconds(backoff_secs)).to_rfc3339())
        };

        tx.execute(
            "UPDATE outbox
             SET status = 'failed', retry_count = ?1, next_retry_at = ?2, last_error = ?3, updated_at = ?4
             WHERE id = ?5",
            params![next_retries, &next_retry_at, err_msg, &now_str, outbox_id],
        )?;

        if permanent || next_retries >= MAX_OUTBOX_RETRIES {
            tx.execute(
                "UPDATE messages SET delivery_state = 'failed' WHERE client_msg_id = ?1 AND delivery_state = 'local_pending'",
                params![&client_msg_id],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn advance_sync_cursor(&self, scope: &str, seq: i64) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO sync_cursors (scope, last_seq, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(scope) DO UPDATE SET last_seq = MAX(sync_cursors.last_seq, excluded.last_seq), updated_at = excluded.updated_at",
            params![scope, seq, &now],
        )?;
        Ok(())
    }

    pub fn apply_remote_sync_event(
        &self,
        event: &SyncEvent,
        advance_cursor: bool,
    ) -> DbResult<AppliedSyncEvent> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let now = Utc::now().to_rfc3339();

        let ensure_principal_stub =
            |tx: &rusqlite::Transaction<'_>, principal_id: &str, owner_hint: Option<&str>| -> DbResult<()> {
                let is_agent = owner_hint.is_some() || principal_id.starts_with("agent_");
                let kind_str = if is_agent { "personal_agent" } else { "human" };
                if let Some(owner_id) = owner_hint {
                    tx.execute(
                        "INSERT OR IGNORE INTO principals (id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at)
                         VALUES (?1, 'human', NULL, ?1, ?2, NULL, 'ws_zenvio', 'online', ?3, ?3)",
                        params![owner_id, format!("@{owner_id}"), &now],
                    )?;
                }
                tx.execute(
                    "INSERT OR IGNORE INTO principals (id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?1, ?4, NULL, 'ws_zenvio', 'online', ?5, ?5)",
                    params![principal_id, kind_str, owner_hint, format!("@{principal_id}"), &now],
                )?;
                Ok(())
            };

        let applied = match event.event_type {
            SyncEventKind::ConversationCreated | SyncEventKind::ConversationUpdated => {
                let conv: Conversation = serde_json::from_value(event.payload.clone())?;
                let kind_str = match conv.kind {
                    ConversationKind::AgentDm => "agent_dm",
                    ConversationKind::Group => "group",
                    ConversationKind::HumanDm => "human_dm",
                };

                ensure_principal_stub(&tx, &conv.created_by, None)?;

                tx.execute(
                    "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET title = excluded.title, last_activity_at = MAX(conversations.last_activity_at, excluded.last_activity_at)",
                    params![
                        &conv.id,
                        kind_str,
                        &conv.title,
                        &conv.created_by,
                        &conv.last_message_id,
                        &conv.last_activity_at,
                        &conv.created_at
                    ],
                )?;

                for member_id in &conv.member_ids {
                    ensure_principal_stub(&tx, member_id, None)?;
                    let role = if member_id == &conv.created_by {
                        "owner"
                    } else if member_id.starts_with("agent_") {
                        "agent"
                    } else {
                        "member"
                    };
                    tx.execute(
                        "INSERT OR IGNORE INTO conversation_members (conversation_id, principal_id, role, joined_at, muted)
                         VALUES (?1, ?2, ?3, ?4, 0)",
                        params![&conv.id, member_id, role, &conv.created_at],
                    )?;
                }
                AppliedSyncEvent::Conversation(conv)
            }
            SyncEventKind::MessageCreated => {
                let raw_msg = event
                    .payload
                    .get("message")
                    .cloned()
                    .unwrap_or_else(|| event.payload.clone());
                let mut msg: MessageEnvelope = serde_json::from_value(raw_msg)?;
                msg.server_seq = Some(event.seq);
                msg.delivery_state = DeliveryState::Delivered;

                ensure_principal_stub(
                    &tx,
                    &msg.sender_principal_id,
                    msg.on_behalf_of_human_id.as_deref(),
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
                     VALUES (?1, 'group', ?1, ?2, NULL, ?3, ?3)",
                    params![&msg.conversation_id, &msg.sender_principal_id, &msg.created_at],
                )?;

                // Avoid FK violation if reply_to_message_id references an unseen/older message
                let safe_reply_to: Option<String> = match msg.reply_to_message_id.as_deref() {
                    Some(ref_id) => {
                        let exists: Option<String> = tx
                            .query_row(
                                "SELECT id FROM messages WHERE id = ?1",
                                params![ref_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        exists
                    }
                    None => None,
                };
                msg.reply_to_message_id = safe_reply_to.clone();

                let existing_id: Option<String> = tx
                    .query_row(
                        "SELECT id FROM messages WHERE sender_principal_id = ?1 AND client_msg_id = ?2",
                        params![&msg.sender_principal_id, &msg.client_msg_id],
                        |r| r.get(0),
                    )
                    .optional()?;

                let effective_msg_id = if let Some(local_id) = existing_id {
                    tx.execute(
                        "UPDATE messages SET server_seq = ?1, delivery_state = 'delivered' WHERE id = ?2",
                        params![event.seq, &local_id],
                    )?;
                    tx.execute(
                        "UPDATE outbox SET status = 'acked', last_error = NULL, next_retry_at = NULL, updated_at = ?1 WHERE client_msg_id = ?2",
                        params![&now, &msg.client_msg_id],
                    )?;
                    msg.id = local_id.clone();
                    local_id
                } else {
                    let msg_type_str = match msg.msg_type {
                        MessageType::Markdown => "markdown",
                        MessageType::ApprovalCard => "approval_card",
                        MessageType::A2aTask => "a2a_task",
                        MessageType::System => "system",
                        MessageType::Text => "text",
                    };
                    tx.execute(
                        "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'delivered', ?10)",
                        params![
                            &msg.id,
                            &msg.client_msg_id,
                            &msg.conversation_id,
                            &msg.sender_principal_id,
                            &msg.on_behalf_of_human_id,
                            &safe_reply_to,
                            msg_type_str,
                            msg.content.to_string(),
                            event.seq,
                            &msg.created_at
                        ],
                    )?;
                    msg.id.clone()
                };

                tx.execute(
                    "UPDATE conversations SET last_message_id = ?1, last_activity_at = MAX(last_activity_at, ?2) WHERE id = ?3",
                    params![&effective_msg_id, &msg.created_at, &msg.conversation_id],
                )?;

                AppliedSyncEvent::Message(msg)
            }
            _ => AppliedSyncEvent::Other,
        };

        if advance_cursor {
            tx.execute(
                "INSERT INTO sync_cursors (scope, last_seq, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(scope) DO UPDATE SET last_seq = MAX(sync_cursors.last_seq, excluded.last_seq), updated_at = excluded.updated_at",
                params![WORKSPACE_SYNC_SCOPE, event.seq, &now],
            )?;
        }

        tx.commit()?;
        Ok(applied)
    }

    pub fn list_principals(&self) -> DbResult<Vec<Principal>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at
             FROM principals ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind_str: String = row.get(1)?;
            let status_str: String = row.get(7)?;
            Ok(Principal {
                id: row.get(0)?,
                kind: parse_principal_kind(&kind_str),
                owner_human_id: row.get(2)?,
                display_name: row.get(3)?,
                handle: row.get(4)?,
                avatar_url: row.get(5)?,
                workspace_id: row.get(6)?,
                status: parse_principal_status(&status_str),
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn list_conversations(&self) -> DbResult<Vec<Conversation>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, title, created_by, last_message_id, last_activity_at, created_at
             FROM conversations
             ORDER BY CASE WHEN kind = 'agent_dm' THEN 0 ELSE 1 END, last_activity_at DESC",
        )?;
        let conv_rows = stmt.query_map([], |row| {
            let kind_str: String = row.get(1)?;
            Ok(Conversation {
                id: row.get(0)?,
                kind: parse_conversation_kind(&kind_str),
                title: row.get(2)?,
                created_by: row.get(3)?,
                last_message_id: row.get(4)?,
                last_activity_at: row.get(5)?,
                created_at: row.get(6)?,
                member_ids: Vec::new(),
            })
        })?;

        let mut conversations = Vec::new();
        for item in conv_rows {
            let mut conv = item?;
            let mut mstmt = conn.prepare(
                "SELECT principal_id FROM conversation_members WHERE conversation_id = ?1 ORDER BY joined_at ASC, principal_id ASC",
            )?;
            let members = mstmt
                .query_map(params![&conv.id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            conv.member_ids = members;
            conversations.push(conv);
        }
        Ok(conversations)
    }

    pub fn list_messages(&self, conversation_id: &str) -> DbResult<Vec<MessageEnvelope>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id,
                    reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![conversation_id], |row| {
            let msg_type_str: String = row.get(6)?;
            let content_raw: String = row.get(7)?;
            let state_str: String = row.get(9)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                msg_type_str,
                content_raw,
                row.get::<_, Option<i64>>(8)?,
                state_str,
                row.get::<_, String>(10)?,
            ))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (
                id,
                client_msg_id,
                conversation_id,
                sender_principal_id,
                on_behalf_of_human_id,
                reply_to_message_id,
                msg_type_str,
                content_raw,
                server_seq,
                state_str,
                created_at,
            ) = item?;
            let content: Value = serde_json::from_str(&content_raw)?;
            out.push(MessageEnvelope {
                id,
                client_msg_id,
                conversation_id,
                sender_principal_id,
                on_behalf_of_human_id,
                reply_to_message_id,
                msg_type: parse_message_type(&msg_type_str),
                content,
                server_seq,
                delivery_state: parse_delivery_state(&state_str),
                created_at,
            });
        }
        Ok(out)
    }

    pub fn list_approvals(&self) -> DbResult<Vec<ApprovalRequest>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, message_id, agent_principal_id, action_type, target_summary,
                    payload_json, edited_payload_json, result_json, rationale, status, matched_rule_id, decided_at, created_at
             FROM approval_requests
             ORDER BY CASE WHEN status = 'pending' THEN 0 ELSE 1 END, created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, Option<String>>(12)?,
                row.get::<_, String>(13)?,
            ))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (
                id,
                conversation_id,
                message_id,
                agent_principal_id,
                action_type_str,
                target_summary,
                payload_raw,
                edited_raw,
                result_raw,
                rationale,
                status_str,
                matched_rule_id,
                decided_at,
                created_at,
            ) = item?;
            out.push(ApprovalRequest {
                id,
                conversation_id,
                message_id,
                agent_principal_id,
                action_type: parse_approval_action(&action_type_str),
                target_summary,
                payload: serde_json::from_str(&payload_raw)?,
                edited_payload: edited_raw
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?,
                execution_result: result_raw
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?,
                rationale,
                status: parse_approval_status(&status_str),
                matched_rule_id,
                decided_at,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn get_approval(&self, approval_id: &str) -> DbResult<ApprovalRequest> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let row = conn
            .query_row(
                "SELECT id, conversation_id, message_id, agent_principal_id, action_type, target_summary,
                        payload_json, edited_payload_json, result_json, rationale, status, matched_rule_id, decided_at, created_at
                 FROM approval_requests WHERE id = ?1",
                params![approval_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, String>(13)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound(format!("approval {approval_id}")))?;

        let (
            id,
            conversation_id,
            message_id,
            agent_principal_id,
            action_type_str,
            target_summary,
            payload_raw,
            edited_raw,
            result_raw,
            rationale,
            status_str,
            matched_rule_id,
            decided_at,
            created_at,
        ) = row;
        Ok(ApprovalRequest {
            id,
            conversation_id,
            message_id,
            agent_principal_id,
            action_type: parse_approval_action(&action_type_str),
            target_summary,
            payload: serde_json::from_str(&payload_raw)?,
            edited_payload: edited_raw
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?,
            execution_result: result_raw
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?,
            rationale,
            status: parse_approval_status(&status_str),
            matched_rule_id,
            decided_at,
            created_at,
        })
    }

    pub fn find_matching_delegation_rule(
        &self,
        owner_human_id: &str,
        action_type: &ApprovalActionType,
        target_summary: &str,
        payload: &Value,
    ) -> DbResult<Option<DelegationRule>> {
        let rules = self.list_delegation_rules()?;
        let active: Vec<DelegationRule> = rules
            .into_iter()
            .filter(|r| {
                r.enabled && r.owner_human_id == owner_human_id && &r.action_type == action_type
            })
            .collect();

        // Explicit deny takes priority over allow
        for rule in active.iter().filter(|r| r.decision == DelegationDecision::Deny) {
            if rule_matches_scope(&rule.scope, target_summary, payload) {
                return Ok(Some(rule.clone()));
            }
        }
        for rule in active.iter().filter(|r| r.decision == DelegationDecision::Allow) {
            if rule_matches_scope(&rule.scope, target_summary, payload) {
                return Ok(Some(rule.clone()));
            }
        }
        Ok(None)
    }

    pub fn increment_rule_hit_count(&self, rule_id: &str) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE delegation_rules SET hit_count = hit_count + 1, updated_at = ?1 WHERE id = ?2",
            params![&now, rule_id],
        )?;
        Ok(())
    }

    pub fn toggle_delegation_rule(&self, rule_id: &str, enabled: bool) -> DbResult<DelegationRule> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            let changed = conn.execute(
                "UPDATE delegation_rules SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                params![if enabled { 1 } else { 0 }, &now, rule_id],
            )?;
            if changed == 0 {
                return Err(DbError::NotFound(format!("delegation rule {rule_id}")));
            }
        }
        self.list_delegation_rules()?
            .into_iter()
            .find(|r| r.id == rule_id)
            .ok_or_else(|| DbError::NotFound(format!("delegation rule {rule_id}")))
    }

    #[cfg(test)]
    pub fn insert_delegation_rule_for_test(
        &self,
        id: &str,
        owner_human_id: &str,
        name: &str,
        action_type: ApprovalActionType,
        scope: Value,
        decision: DelegationDecision,
    ) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        let decision_str = match decision {
            DelegationDecision::Deny => "deny",
            DelegationDecision::Allow => "allow",
        };
        conn.execute(
            "INSERT INTO delegation_rules (id, owner_human_id, name, action_type, scope_json, decision, enabled, hit_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 0, ?7, ?7)",
            params![
                id,
                owner_human_id,
                name,
                approval_action_str(&action_type),
                scope.to_string(),
                decision_str,
                &now
            ],
        )?;
        Ok(())
    }

    pub fn delete_delegation_rule(&self, rule_id: &str) -> DbResult<()> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE approval_requests SET matched_rule_id = NULL WHERE matched_rule_id = ?1",
            params![rule_id],
        )?;
        let deleted = tx.execute(
            "DELETE FROM delegation_rules WHERE id = ?1",
            params![rule_id],
        )?;
        if deleted == 0 {
            return Err(DbError::NotFound(format!("delegation rule {rule_id}")));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn create_pending_approval_with_card(
        &self,
        conversation_id: &str,
        agent_principal_id: &str,
        action_type: ApprovalActionType,
        target_summary: &str,
        payload: Value,
        rationale: &str,
    ) -> DbResult<(ApprovalRequest, MessageEnvelope)> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let now = Utc::now().to_rfc3339();
        let approval_id = format!("appr_{}", Uuid::now_v7());
        let msg_id = format!("msg_{}", Uuid::now_v7());
        let client_msg_id = format!("cmsg_{}", Uuid::now_v7());
        let action_type_str = approval_action_str(&action_type);

        let owner_human_id: Option<String> = tx
            .query_row(
                "SELECT owner_human_id FROM principals WHERE id = ?1",
                params![agent_principal_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let card_content = json!({
            "approvalId": approval_id,
            "text": format!("请求审批（{}）：{}", target_summary, rationale),
        });

        tx.execute(
            "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'approval_card', ?6, NULL, 'delivered', ?7)",
            params![
                &msg_id,
                &client_msg_id,
                conversation_id,
                agent_principal_id,
                &owner_human_id,
                card_content.to_string(),
                &now
            ],
        )?;

        tx.execute(
            "INSERT INTO approval_requests (id, conversation_id, message_id, agent_principal_id, action_type, target_summary, payload_json, edited_payload_json, result_json, rationale, status, matched_rule_id, decided_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, ?8, 'pending', NULL, NULL, ?9)",
            params![
                &approval_id,
                conversation_id,
                &msg_id,
                agent_principal_id,
                action_type_str,
                target_summary,
                payload.to_string(),
                rationale,
                &now
            ],
        )?;

        tx.execute(
            "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
            params![&msg_id, &now, conversation_id],
        )?;

        tx.commit()?;

        let approval = ApprovalRequest {
            id: approval_id,
            conversation_id: conversation_id.to_string(),
            message_id: Some(msg_id.clone()),
            agent_principal_id: agent_principal_id.to_string(),
            action_type,
            target_summary: target_summary.to_string(),
            payload,
            edited_payload: None,
            execution_result: None,
            rationale: rationale.to_string(),
            status: ApprovalStatus::Pending,
            matched_rule_id: None,
            decided_at: None,
            created_at: now.clone(),
        };
        let card_message = MessageEnvelope {
            id: msg_id,
            client_msg_id,
            conversation_id: conversation_id.to_string(),
            sender_principal_id: agent_principal_id.to_string(),
            on_behalf_of_human_id: owner_human_id,
            reply_to_message_id: None,
            msg_type: MessageType::ApprovalCard,
            content: card_content,
            server_seq: None,
            delivery_state: DeliveryState::Delivered,
            created_at: now,
        };
        Ok((approval, card_message))
    }

    pub fn create_audited_approval(&self, input: AuditedApprovalInput<'_>) -> DbResult<ApprovalRequest> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().to_rfc3339();
        let approval_id = format!("appr_{}", Uuid::now_v7());
        let action_type_str = approval_action_str(&input.action_type);
        let status_str = approval_status_str(&input.status);
        let result_str = input
            .execution_result
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        conn.execute(
            "INSERT INTO approval_requests (id, conversation_id, message_id, agent_principal_id, action_type, target_summary, payload_json, edited_payload_json, result_json, rationale, status, matched_rule_id, decided_at, created_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?11)",
            params![
                &approval_id,
                input.conversation_id,
                input.agent_principal_id,
                action_type_str,
                input.target_summary,
                input.payload.to_string(),
                &result_str,
                input.rationale,
                status_str,
                &input.matched_rule_id,
                &now
            ],
        )?;

        Ok(ApprovalRequest {
            id: approval_id,
            conversation_id: input.conversation_id.to_string(),
            message_id: None,
            agent_principal_id: input.agent_principal_id.to_string(),
            action_type: input.action_type,
            target_summary: input.target_summary.to_string(),
            payload: input.payload,
            edited_payload: None,
            execution_result: input.execution_result,
            rationale: input.rationale.to_string(),
            status: input.status,
            matched_rule_id: input.matched_rule_id,
            decided_at: Some(now.clone()),
            created_at: now,
        })
    }

    pub fn mark_approval_execution(
        &self,
        approval_id: &str,
        succeeded: bool,
        result: Value,
    ) -> DbResult<ApprovalRequest> {
        let status_str = if succeeded { "executed" } else { "failed" };
        {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            conn.execute(
                "UPDATE approval_requests SET status = ?1, result_json = ?2 WHERE id = ?3",
                params![status_str, result.to_string(), approval_id],
            )?;
        }
        self.get_approval(approval_id)
    }

    pub fn list_delegation_rules(&self) -> DbResult<Vec<DelegationRule>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, owner_human_id, name, action_type, scope_json, decision, enabled, hit_count, created_at, updated_at
             FROM delegation_rules ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
            ))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (
                id,
                owner_human_id,
                name,
                action_type_str,
                scope_raw,
                decision_str,
                enabled_int,
                hit_count,
                created_at,
                updated_at,
            ) = item?;
            out.push(DelegationRule {
                id,
                owner_human_id,
                name,
                action_type: parse_approval_action(&action_type_str),
                scope: serde_json::from_str(&scope_raw)?,
                decision: if decision_str == "deny" {
                    DelegationDecision::Deny
                } else {
                    DelegationDecision::Allow
                },
                enabled: enabled_int != 0,
                hit_count,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn get_default_agent_config(
        &self,
        principal_id: &str,
        secret_store: &dyn SecretStore,
    ) -> DbResult<Option<AgentConfigSummary>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let row = conn
            .query_row(
                "SELECT id, principal_id, provider_kind, base_url, model_name, api_key_ref, system_prompt, temperature, is_default, updated_at
                 FROM agent_configs WHERE principal_id = ?1 ORDER BY is_default DESC LIMIT 1",
                params![principal_id],
                |row| {
                    let provider_str: String = row.get(2)?;
                    Ok(AgentConfigSummary {
                        id: row.get(0)?,
                        principal_id: row.get(1)?,
                        provider_kind: if provider_str == "anthropic" {
                            LlmProviderKind::Anthropic
                        } else {
                            LlmProviderKind::OpenaiCompatible
                        },
                        base_url: row.get(3)?,
                        model_name: row.get(4)?,
                        api_key_ref: row.get(5)?,
                        has_api_key: false,
                        system_prompt: row.get(6)?,
                        temperature: row.get(7)?,
                        is_default: row.get::<_, i64>(8)? != 0,
                        updated_at: row.get(9)?,
                    })
                },
            )
            .optional()?;
        Ok(row.map(|mut cfg| {
            cfg.has_api_key = secret_store.has_secret(&cfg.api_key_ref).unwrap_or(false);
            cfg
        }))
    }

    pub fn save_agent_config(
        &self,
        input: SaveAgentConfigInput,
        secret_store: &dyn SecretStore,
    ) -> DbResult<AgentConfigSummary> {
        let model_name = input.model_name.trim().to_string();
        if model_name.is_empty() {
            return Err(DbError::InvalidInput(
                "model name cannot be empty".to_string(),
            ));
        }
        let temperature = input.temperature.clamp(0.0, 2.0);
        let provider_str = match input.provider_kind {
            LlmProviderKind::OpenaiCompatible => "openai_compatible",
            LlmProviderKind::Anthropic => "anthropic",
        };
        let normalized_base_url = input
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let now = Utc::now().to_rfc3339();

        let (cfg_id, api_key_ref) = {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            let existing: Option<(String, String)> = conn
                .query_row(
                    "SELECT id, api_key_ref FROM agent_configs WHERE principal_id = ?1 ORDER BY is_default DESC LIMIT 1",
                    params![&input.principal_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;

            if let Some((existing_id, existing_ref)) = existing {
                conn.execute(
                    "UPDATE agent_configs
                     SET provider_kind = ?1, base_url = ?2, model_name = ?3, system_prompt = ?4, temperature = ?5, updated_at = ?6
                     WHERE id = ?7",
                    params![
                        provider_str,
                        &normalized_base_url,
                        &model_name,
                        input.system_prompt.trim(),
                        temperature,
                        &now,
                        &existing_id
                    ],
                )?;
                (existing_id, existing_ref)
            } else {
                let new_id = format!("cfg_{}", Uuid::now_v7());
                let new_ref = format!("zenvio:keyring:llm:{}", input.principal_id);
                conn.execute(
                    "INSERT INTO agent_configs (id, principal_id, provider_kind, base_url, model_name, api_key_ref, system_prompt, temperature, is_default, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)",
                    params![
                        &new_id,
                        &input.principal_id,
                        provider_str,
                        &normalized_base_url,
                        &model_name,
                        &new_ref,
                        input.system_prompt.trim(),
                        temperature,
                        &now
                    ],
                )?;
                (new_id, new_ref)
            }
        };

        let has_api_key = secret_store.has_secret(&api_key_ref).unwrap_or(false);
        Ok(AgentConfigSummary {
            id: cfg_id,
            principal_id: input.principal_id,
            provider_kind: input.provider_kind,
            base_url: normalized_base_url,
            model_name,
            api_key_ref,
            has_api_key,
            system_prompt: input.system_prompt.trim().to_string(),
            temperature,
            is_default: true,
            updated_at: now,
        })
    }

    pub fn append_agent_message(
        &self,
        conversation_id: &str,
        agent_principal_id: &str,
        text: &str,
    ) -> DbResult<MessageEnvelope> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput(
                "agent message text cannot be empty".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let now = Utc::now().to_rfc3339();
        let msg_id = format!("msg_{}", Uuid::now_v7());
        let client_msg_id = format!("cmsg_{}", Uuid::now_v7());
        let content = json!({ "text": trimmed });

        let owner_human_id: Option<String> = tx
            .query_row(
                "SELECT owner_human_id FROM principals WHERE id = ?1",
                params![agent_principal_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();

        tx.execute(
            "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'markdown', ?6, NULL, 'delivered', ?7)",
            params![
                &msg_id,
                &client_msg_id,
                conversation_id,
                agent_principal_id,
                &owner_human_id,
                content.to_string(),
                &now
            ],
        )?;

        tx.execute(
            "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
            params![&msg_id, &now, conversation_id],
        )?;

        tx.commit()?;

        Ok(MessageEnvelope {
            id: msg_id,
            client_msg_id,
            conversation_id: conversation_id.to_string(),
            sender_principal_id: agent_principal_id.to_string(),
            on_behalf_of_human_id: owner_human_id,
            reply_to_message_id: None,
            msg_type: MessageType::Markdown,
            content,
            server_seq: None,
            delivery_state: DeliveryState::Delivered,
            created_at: now,
        })
    }

    pub fn list_mcp_servers(
        &self,
        secret_store: &dyn SecretStore,
    ) -> DbResult<Vec<McpServerSummary>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled
             FROM mcp_servers ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)? != 0,
            ))
        })?;
        let mut out = Vec::new();
        for item in rows {
            let (id, name, transport_str, command_or_url, args_raw, refs_raw, policy_str, enabled) =
                item?;
            let args: Vec<String> = serde_json::from_str(&args_raw).unwrap_or_default();
            let refs_val: Value = serde_json::from_str(&refs_raw).unwrap_or_else(|_| json!({}));
            let token_ref = refs_val
                .get("authTokenRef")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let has_auth_token = token_ref
                .as_deref()
                .map(|r| secret_store.has_secret(r).unwrap_or(false))
                .unwrap_or(false);
            out.push(McpServerSummary {
                id,
                name,
                transport: if transport_str == "http" {
                    McpTransport::Http
                } else {
                    McpTransport::Stdio
                },
                command_or_url,
                args,
                default_tool_policy: if policy_str == "read_only_auto" {
                    McpToolPolicy::ReadOnlyAuto
                } else {
                    McpToolPolicy::RequireApproval
                },
                enabled,
                status: if enabled {
                    "configured".to_string()
                } else {
                    "disabled".to_string()
                },
                token_ref,
                has_auth_token,
                tools: Vec::new(),
                last_error: None,
            });
        }
        Ok(out)
    }

    pub fn get_mcp_server(
        &self,
        server_id: &str,
        secret_store: &dyn SecretStore,
    ) -> DbResult<McpServerSummary> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let row = conn
            .query_row(
                "SELECT id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled
                 FROM mcp_servers WHERE id = ?1 OR name = ?1 LIMIT 1",
                params![server_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, i64>(7)? != 0,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound(format!("mcp server {server_id}")))?;

        let (id, name, transport_str, command_or_url, args_raw, refs_raw, policy_str, enabled) = row;
        let args: Vec<String> = serde_json::from_str(&args_raw).unwrap_or_default();
        let refs_val: Value = serde_json::from_str(&refs_raw).unwrap_or_else(|_| json!({}));
        let token_ref = refs_val
            .get("authTokenRef")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let has_auth_token = token_ref
            .as_deref()
            .map(|r| secret_store.has_secret(r).unwrap_or(false))
            .unwrap_or(false);
        Ok(McpServerSummary {
            id,
            name,
            transport: if transport_str == "http" {
                McpTransport::Http
            } else {
                McpTransport::Stdio
            },
            command_or_url,
            args,
            default_tool_policy: if policy_str == "read_only_auto" {
                McpToolPolicy::ReadOnlyAuto
            } else {
                McpToolPolicy::RequireApproval
            },
            enabled,
            status: if enabled {
                "configured".to_string()
            } else {
                "disabled".to_string()
            },
            token_ref,
            has_auth_token,
            tools: Vec::new(),
            last_error: None,
        })
    }

    pub fn save_mcp_server(
        &self,
        input: SaveMcpServerInput,
        secret_store: &dyn SecretStore,
    ) -> DbResult<McpServerSummary> {
        let name = input.name.trim().to_string();
        let command_or_url = input.command_or_url.trim().to_string();
        if name.is_empty() || command_or_url.is_empty() {
            return Err(DbError::InvalidInput(
                "MCP server name and commandOrUrl are required".to_string(),
            ));
        }

        // Security validation (P0-4): enforce safe HTTP scheme and reject bare shell interpreters for stdio
        match input.transport {
            McpTransport::Http => {
                let lower = command_or_url.to_ascii_lowercase();
                let is_https = lower.starts_with("https://");
                let is_local_dev = lower.starts_with("http://127.0.0.1")
                    || lower.starts_with("http://localhost")
                    || lower.starts_with("http://[::1]");
                if !is_https && !is_local_dev {
                    return Err(DbError::InvalidInput(
                        "HTTP MCP 服务仅允许 https://（或本地开发 http://127.0.0.1 / http://localhost）".to_string(),
                    ));
                }
            }
            McpTransport::Stdio => {
                if input.enabled && !input.trusted_stdio {
                    return Err(DbError::InvalidInput(
                        "启用本地 stdio MCP 服务前必须先显式确认信任该命令".to_string(),
                    ));
                }
                let executable = command_or_url
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches('"')
                    .trim_matches('\'');
                let basename = Path::new(executable)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(executable)
                    .to_ascii_lowercase();
                if basename.is_empty()
                    || BLOCKED_STDIO_SHELLS.iter().any(|shell| *shell == basename)
                {
                    return Err(DbError::InvalidInput(format!(
                        "安全策略禁止将通用 Shell 解释器 ({basename}) 配置为 stdio MCP 启动命令"
                    )));
                }
            }
        }

        let server_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("mcp_{}", Uuid::now_v7()));

        // Clean up any orphaned HTTP keyring token if switching an existing server from http -> stdio
        if input.transport == McpTransport::Stdio {
            if let Ok(prev) = self.get_mcp_server(&server_id, secret_store) {
                if let Some(old_ref) = prev.token_ref {
                    let _ = secret_store.delete_secret(&old_ref);
                }
            }
        }

        let transport_str = match input.transport {
            McpTransport::Http => "http",
            McpTransport::Stdio => "stdio",
        };
        let policy_str = match input.default_tool_policy {
            McpToolPolicy::ReadOnlyAuto => "read_only_auto",
            McpToolPolicy::RequireApproval => "require_approval",
        };
        let token_ref = format!("zenvio:keyring:mcp:{server_id}");
        let refs_json = if input.transport == McpTransport::Http {
            json!({ "authTokenRef": token_ref }).to_string()
        } else {
            "{}".to_string()
        };
        let args_json = serde_json::to_string(&input.args)?;
        let now = Utc::now().to_rfc3339();

        {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            conn.execute(
                "INSERT INTO mcp_servers (id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   transport = excluded.transport,
                   command_or_url = excluded.command_or_url,
                   args_json = excluded.args_json,
                   env_key_refs_json = excluded.env_key_refs_json,
                   default_tool_policy = excluded.default_tool_policy,
                   enabled = excluded.enabled,
                   updated_at = excluded.updated_at",
                params![
                    &server_id,
                    &name,
                    transport_str,
                    &command_or_url,
                    &args_json,
                    &refs_json,
                    policy_str,
                    if input.enabled { 1 } else { 0 },
                    &now
                ],
            )?;
        }
        self.get_mcp_server(&server_id, secret_store)
    }

    pub fn delete_mcp_server(
        &self,
        server_id: &str,
        secret_store: &dyn SecretStore,
    ) -> DbResult<()> {
        let existing = self.get_mcp_server(server_id, secret_store)?;
        if let Some(ref token_ref) = existing.token_ref {
            let _ = secret_store.delete_secret(token_ref);
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.execute("DELETE FROM mcp_servers WHERE id = ?1", params![&existing.id])?;
        Ok(())
    }

    pub fn list_a2a_tasks(&self) -> DbResult<Vec<A2aTask>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, initiator_principal_id, target_agent_id, conversation_id, title, status, summary, approval_request_id, created_at, updated_at
             FROM a2a_tasks ORDER BY updated_at DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let status_str: String = row.get(5)?;
            Ok(A2aTask {
                id: row.get(0)?,
                initiator_principal_id: row.get(1)?,
                target_agent_id: row.get(2)?,
                conversation_id: row.get(3)?,
                title: row.get(4)?,
                status: parse_a2a_status(&status_str),
                summary: row.get(6)?,
                approval_request_id: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn upsert_a2a_task(&self, task: &A2aTask) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.execute(
            "INSERT INTO a2a_tasks (id, initiator_principal_id, target_agent_id, conversation_id, title, status, summary, approval_request_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
               status = excluded.status,
               summary = excluded.summary,
               approval_request_id = excluded.approval_request_id,
               updated_at = excluded.updated_at",
            params![
                &task.id,
                &task.initiator_principal_id,
                &task.target_agent_id,
                &task.conversation_id,
                &task.title,
                a2a_status_str(&task.status),
                &task.summary,
                &task.approval_request_id,
                &task.created_at,
                &task.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn update_a2a_task_for_approval(
        &self,
        approval_id: &str,
        status: A2aTaskStatus,
        summary: Option<String>,
    ) -> DbResult<Option<A2aTask>> {
        let now = Utc::now().to_rfc3339();
        let changed = {
            let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
            conn.execute(
                "UPDATE a2a_tasks SET status = ?1, summary = COALESCE(?2, summary), updated_at = ?3 WHERE approval_request_id = ?4",
                params![a2a_status_str(&status), &summary, &now, approval_id],
            )?
        };
        if changed == 0 {
            return Ok(None);
        }
        Ok(self
            .list_a2a_tasks()?
            .into_iter()
            .find(|t| t.approval_request_id.as_deref() == Some(approval_id)))
    }

    pub fn list_local_agent_cards(&self) -> DbResult<Vec<AgentCapabilityCard>> {
        let principals = self.list_principals()?;
        let active_agent_id = self.get_active_personal_agent_id()?;
        let cards = principals
            .into_iter()
            .filter(|p| p.kind == PrincipalKind::PersonalAgent)
            .map(|agent| {
                let capabilities = if agent.id == active_agent_id {
                    vec![
                        "summarize".to_string(),
                        "draft_reply".to_string(),
                        "mcp_tools".to_string(),
                        "local_a2a_coordinate".to_string(),
                    ]
                } else {
                    vec![
                        "schedule_coordinate".to_string(),
                        "context_digest".to_string(),
                        "local_a2a_delegate".to_string(),
                    ]
                };
                AgentCapabilityCard {
                    agent_id: agent.id,
                    name: agent.display_name,
                    description: "企业工作区内本地个人静使，支持静默摘要、草拟与审批门禁协同"
                        .to_string(),
                    capabilities,
                    protocol_version: "0.1".to_string(),
                    local_only: true,
                }
            })
            .collect();
        Ok(cards)
    }

    pub fn get_sync_cursor(&self, scope: &str) -> DbResult<SyncCursor> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let existing = conn
            .query_row(
                "SELECT scope, last_seq, updated_at FROM sync_cursors WHERE scope = ?1",
                params![scope],
                |row| {
                    Ok(SyncCursor {
                        scope: row.get(0)?,
                        last_seq: row.get(1)?,
                        updated_at: row.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(existing.unwrap_or_else(|| SyncCursor {
            scope: scope.to_string(),
            last_seq: 0,
            updated_at: Utc::now().to_rfc3339(),
        }))
    }

    pub fn count_pending_outbox(&self) -> DbResult<i64> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM outbox
             WHERE status IN ('queued', 'in_flight')
                OR (status = 'failed' AND retry_count < ?1)",
            params![MAX_OUTBOX_RETRIES],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn send_local_message(&self, input: SendMessageInput) -> DbResult<SendMessageOutput> {
        let sender_id = if input.sender_principal_id.trim().is_empty() {
            self.get_active_human_id()?
        } else {
            input.sender_principal_id.trim().to_string()
        };
        self.insert_local_message_internal(
            &input.conversation_id,
            &sender_id,
            &input.text,
            input.reply_to_message_id,
            false,
        )
    }

    pub fn send_approved_agent_message(
        &self,
        conversation_id: &str,
        agent_principal_id: &str,
        text: &str,
        reply_to_message_id: Option<String>,
    ) -> DbResult<SendMessageOutput> {
        self.insert_local_message_internal(
            conversation_id,
            agent_principal_id,
            text,
            reply_to_message_id,
            true,
        )
    }

    fn insert_local_message_internal(
        &self,
        conversation_id: &str,
        sender_principal_id: &str,
        text: &str,
        reply_to_message_id: Option<String>,
        allow_agent_sender: bool,
    ) -> DbResult<SendMessageOutput> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput(
                "message text cannot be empty".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let sender_meta: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT kind, owner_human_id FROM principals WHERE id = ?1",
                params![sender_principal_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((sender_kind, on_behalf_of)) = sender_meta else {
            return Err(DbError::NotFound(format!("principal {sender_principal_id}")));
        };

        // P0-2 invariant: PersonalAgent outbound messages MUST go through ApprovalGateEngine
        if !allow_agent_sender && sender_kind == "personal_agent" {
            return Err(DbError::InvalidInput(
                "个人静使外发消息必须经过 Approval Gate 审批门禁，禁止直接通过 message_send 发送"
                    .to_string(),
            ));
        }

        let conv_kind: Option<String> = tx
            .query_row(
                "SELECT kind FROM conversations WHERE id = ?1",
                params![conversation_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(conv_kind) = conv_kind else {
            return Err(DbError::NotFound(format!("conversation {conversation_id}")));
        };

        // P1-3 invariant: private local agent_dm messages never enqueue into shared relay outbox
        let is_private_agent_dm = conv_kind == "agent_dm";
        let delivery_state = if is_private_agent_dm {
            DeliveryState::Delivered
        } else {
            DeliveryState::LocalPending
        };
        let delivery_state_str = if is_private_agent_dm {
            "delivered"
        } else {
            "local_pending"
        };

        let now = Utc::now().to_rfc3339();
        let msg_id = format!("msg_{}", Uuid::now_v7());
        let client_msg_id = format!("cmsg_{}", Uuid::now_v7());
        let content = json!({ "text": trimmed });

        tx.execute(
            "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'text', ?7, NULL, ?8, ?9)",
            params![
                &msg_id,
                &client_msg_id,
                conversation_id,
                sender_principal_id,
                &on_behalf_of,
                &reply_to_message_id,
                content.to_string(),
                delivery_state_str,
                &now
            ],
        )?;

        let outbox_item = if is_private_agent_dm {
            None
        } else {
            let outbox_id = format!("out_{}", Uuid::now_v7());
            let outbox_payload = json!({
                "messageId": msg_id,
                "clientMsgId": client_msg_id,
                "conversationId": conversation_id,
                "senderPrincipalId": sender_principal_id,
                "onBehalfOfHumanId": on_behalf_of,
                "replyToMessageId": reply_to_message_id,
                "msgType": "text",
                "content": content,
            });
            tx.execute(
                "INSERT INTO outbox (id, client_msg_id, conversation_id, payload_json, status, retry_count, next_retry_at, last_error, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'queued', 0, NULL, NULL, ?5, ?5)",
                params![
                    &outbox_id,
                    &client_msg_id,
                    conversation_id,
                    outbox_payload.to_string(),
                    &now
                ],
            )?;
            Some(OutboxItem {
                id: outbox_id,
                client_msg_id: client_msg_id.clone(),
                conversation_id: conversation_id.to_string(),
                payload: outbox_payload,
                status: OutboxStatus::Queued,
                retry_count: 0,
                next_retry_at: None,
                last_error: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
        };

        tx.execute(
            "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
            params![&msg_id, &now, conversation_id],
        )?;

        tx.commit()?;

        let message = MessageEnvelope {
            id: msg_id,
            client_msg_id,
            conversation_id: conversation_id.to_string(),
            sender_principal_id: sender_principal_id.to_string(),
            on_behalf_of_human_id: on_behalf_of,
            reply_to_message_id,
            msg_type: MessageType::Text,
            content,
            server_seq: None,
            delivery_state,
            created_at: now,
        };

        Ok(SendMessageOutput {
            message,
            outbox_item,
        })
    }

    pub fn decide_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> DbResult<ApprovalDecisionOutput> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let existing = tx
            .query_row(
                "SELECT id, conversation_id, message_id, agent_principal_id, action_type, target_summary,
                        payload_json, edited_payload_json, rationale, status, matched_rule_id, decided_at, created_at
                 FROM approval_requests WHERE id = ?1",
                params![&input.approval_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, String>(12)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound(format!("approval {}", input.approval_id)))?;

        let (
            id,
            conversation_id,
            message_id,
            agent_principal_id,
            action_type_str,
            target_summary,
            payload_raw,
            _prev_edited,
            rationale,
            prev_status,
            mut matched_rule_id,
            _prev_decided_at,
            created_at,
        ) = existing;

        if prev_status != "pending" {
            return Err(DbError::Conflict(format!(
                "approval {id} already decided with status {prev_status}"
            )));
        }

        let payload: Value = serde_json::from_str(&payload_raw)?;
        let action_type = parse_approval_action(&action_type_str);
        let now = Utc::now().to_rfc3339();

        let (next_status, next_status_str) = match input.decision {
            ApprovalDecisionKind::Approve => (ApprovalStatus::Approved, "approved"),
            ApprovalDecisionKind::EditAndSend => {
                (ApprovalStatus::EditedApproved, "edited_approved")
            }
            ApprovalDecisionKind::Reject => (ApprovalStatus::Rejected, "rejected"),
        };

        let edited_payload = if input.decision == ApprovalDecisionKind::EditAndSend {
            Some(input.edited_payload.clone().ok_or_else(|| {
                DbError::InvalidInput("EditAndSend 必须提供编辑后的内容或参数".to_string())
            })?)
        } else {
            None
        };

        let effective_payload = edited_payload.as_ref().unwrap_or(&payload);

        // P1-5: validate effective payload BEFORE committing status, rules, or side effects
        if matches!(
            input.decision,
            ApprovalDecisionKind::Approve | ApprovalDecisionKind::EditAndSend
        ) {
            match action_type {
                ApprovalActionType::SendMessage | ApprovalActionType::A2aDelegate => {
                    let text = effective_payload
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if text.is_empty() {
                        return Err(DbError::InvalidInput(
                            "审批发送的消息内容不能为空".to_string(),
                        ));
                    }
                }
                ApprovalActionType::McpToolCall => {
                    let server = effective_payload
                        .get("serverId")
                        .or_else(|| effective_payload.get("server"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    let tool = effective_payload
                        .get("tool")
                        .or_else(|| effective_payload.get("toolName"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if server.is_empty() || tool.is_empty() {
                        return Err(DbError::InvalidInput(
                            "MCP 工具审批参数缺少有效的 serverId/server 或 tool 字段".to_string(),
                        ));
                    }
                }
            }
        }

        let edited_payload_str = edited_payload
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        // P0-3: atomic CAS ensures a concurrent second decision can NEVER execute twice
        let updated_rows = tx.execute(
            "UPDATE approval_requests
             SET status = ?1, edited_payload_json = ?2, decided_at = ?3
             WHERE id = ?4 AND status = 'pending'",
            params![next_status_str, &edited_payload_str, &now, &id],
        )?;
        if updated_rows == 0 {
            return Err(DbError::Conflict(format!(
                "approval {id} was concurrently decided"
            )));
        }

        let mut created_rule = None;
        if input.remember_rule && input.decision != ApprovalDecisionKind::Reject {
            let owner_human_id: String = tx
                .query_row(
                    "SELECT owner_human_id FROM principals WHERE id = ?1",
                    params![&agent_principal_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten()
                .unwrap_or_else(|| "human_lin".to_string());

            let rule_id = format!("rule_{}", Uuid::now_v7());
            let rule_name = input
                .rule_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("允许自动执行：{}", target_summary));

            // P1-4: scope rules strictly by immutable IDs instead of mutable display titles
            let scope = match action_type {
                ApprovalActionType::SendMessage | ApprovalActionType::A2aDelegate => {
                    let target_conv = effective_payload
                        .get("targetConversationId")
                        .and_then(Value::as_str)
                        .unwrap_or(&conversation_id);
                    json!({
                        "targetConversationId": target_conv,
                    })
                }
                ApprovalActionType::McpToolCall => {
                    let server_id = effective_payload
                        .get("serverId")
                        .or_else(|| effective_payload.get("server"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let tool = effective_payload
                        .get("tool")
                        .or_else(|| effective_payload.get("toolName"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    json!({
                        "serverId": server_id,
                        "tool": tool,
                    })
                }
            };

            tx.execute(
                "INSERT INTO delegation_rules (id, owner_human_id, name, action_type, scope_json, decision, enabled, hit_count, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'allow', 1, 1, ?6, ?6)",
                params![
                    &rule_id,
                    &owner_human_id,
                    &rule_name,
                    &action_type_str,
                    scope.to_string(),
                    &now
                ],
            )?;
            tx.execute(
                "UPDATE approval_requests SET matched_rule_id = ?1 WHERE id = ?2",
                params![&rule_id, &id],
            )?;
            matched_rule_id = Some(rule_id.clone());
            created_rule = Some(DelegationRule {
                id: rule_id,
                owner_human_id,
                name: rule_name,
                action_type: action_type.clone(),
                scope,
                decision: DelegationDecision::Allow,
                enabled: true,
                hit_count: 1,
                created_at: now.clone(),
                updated_at: now.clone(),
            });
        }

        // Emit outbound message + outbox entry for approved SendMessage or A2aDelegate actions
        let mut emitted_message = None;
        if matches!(
            input.decision,
            ApprovalDecisionKind::Approve | ApprovalDecisionKind::EditAndSend
        ) && matches!(
            action_type,
            ApprovalActionType::SendMessage | ApprovalActionType::A2aDelegate
        ) {
            let target_conv = effective_payload
                .get("targetConversationId")
                .and_then(Value::as_str)
                .unwrap_or(&conversation_id)
                .to_string();
            let text = effective_payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();

            let msg_id = format!("msg_{}", Uuid::now_v7());
            let cmsg_id = format!("cmsg_{}", Uuid::now_v7());
            let content = json!({
                "text": text,
                "approvedByApprovalId": id,
            });
            let owner_human_id: Option<String> = tx
                .query_row(
                    "SELECT owner_human_id FROM principals WHERE id = ?1",
                    params![&agent_principal_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();

            let target_conv_kind: Option<String> = tx
                .query_row(
                    "SELECT kind FROM conversations WHERE id = ?1",
                    params![&target_conv],
                    |row| row.get(0),
                )
                .optional()?;
            let is_private_agent_dm = target_conv_kind.as_deref() == Some("agent_dm");
            let delivery_state = if is_private_agent_dm {
                DeliveryState::Delivered
            } else {
                DeliveryState::LocalPending
            };
            let delivery_state_str = if is_private_agent_dm {
                "delivered"
            } else {
                "local_pending"
            };

            tx.execute(
                "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'text', ?6, NULL, ?7, ?8)",
                params![
                    &msg_id,
                    &cmsg_id,
                    &target_conv,
                    &agent_principal_id,
                    &owner_human_id,
                    content.to_string(),
                    delivery_state_str,
                    &now
                ],
            )?;

            if !is_private_agent_dm {
                let outbox_id = format!("out_{}", Uuid::now_v7());
                tx.execute(
                    "INSERT INTO outbox (id, client_msg_id, conversation_id, payload_json, status, retry_count, next_retry_at, last_error, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'queued', 0, NULL, NULL, ?5, ?5)",
                    params![
                        &outbox_id,
                        &cmsg_id,
                        &target_conv,
                        json!({
                            "messageId": msg_id,
                            "clientMsgId": cmsg_id,
                            "conversationId": target_conv,
                            "senderPrincipalId": agent_principal_id,
                            "onBehalfOfHumanId": owner_human_id,
                            "replyToMessageId": Value::Null,
                            "msgType": "text",
                            "content": content,
                        })
                        .to_string(),
                        &now
                    ],
                )?;
            }

            tx.execute(
                "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
                params![&msg_id, &now, &target_conv],
            )?;

            emitted_message = Some(MessageEnvelope {
                id: msg_id,
                client_msg_id: cmsg_id,
                conversation_id: target_conv,
                sender_principal_id: agent_principal_id.clone(),
                on_behalf_of_human_id: owner_human_id,
                reply_to_message_id: None,
                msg_type: MessageType::Text,
                content,
                server_seq: None,
                delivery_state,
                created_at: now.clone(),
            });
        }

        tx.commit()?;

        Ok(ApprovalDecisionOutput {
            approval: ApprovalRequest {
                id,
                conversation_id,
                message_id,
                agent_principal_id,
                action_type,
                target_summary,
                payload,
                edited_payload,
                execution_result: None,
                rationale,
                status: next_status,
                matched_rule_id,
                decided_at: Some(now),
                created_at,
            },
            created_rule,
            emitted_message,
            tool_output: None,
        })
    }
}

fn parse_principal_kind(raw: &str) -> PrincipalKind {
    match raw {
        "personal_agent" => PrincipalKind::PersonalAgent,
        _ => PrincipalKind::Human,
    }
}

fn parse_principal_status(raw: &str) -> PrincipalStatus {
    match raw {
        "idle" => PrincipalStatus::Idle,
        "offline" => PrincipalStatus::Offline,
        _ => PrincipalStatus::Online,
    }
}

fn parse_conversation_kind(raw: &str) -> ConversationKind {
    match raw {
        "agent_dm" => ConversationKind::AgentDm,
        "group" => ConversationKind::Group,
        _ => ConversationKind::HumanDm,
    }
}

fn parse_message_type(raw: &str) -> MessageType {
    match raw {
        "markdown" => MessageType::Markdown,
        "approval_card" => MessageType::ApprovalCard,
        "a2a_task" => MessageType::A2aTask,
        "system" => MessageType::System,
        _ => MessageType::Text,
    }
}

fn parse_delivery_state(raw: &str) -> DeliveryState {
    match raw {
        "sent" => DeliveryState::Sent,
        "delivered" => DeliveryState::Delivered,
        "failed" => DeliveryState::Failed,
        _ => DeliveryState::LocalPending,
    }
}

fn parse_approval_action(raw: &str) -> ApprovalActionType {
    match raw {
        "mcp_tool_call" => ApprovalActionType::McpToolCall,
        "a2a_delegate" => ApprovalActionType::A2aDelegate,
        _ => ApprovalActionType::SendMessage,
    }
}

fn parse_approval_status(raw: &str) -> ApprovalStatus {
    match raw {
        "approved" => ApprovalStatus::Approved,
        "edited_approved" => ApprovalStatus::EditedApproved,
        "rejected" => ApprovalStatus::Rejected,
        "auto_approved" => ApprovalStatus::AutoApproved,
        "expired" => ApprovalStatus::Expired,
        "executed" => ApprovalStatus::Executed,
        "failed" => ApprovalStatus::Failed,
        _ => ApprovalStatus::Pending,
    }
}

fn approval_action_str(action: &ApprovalActionType) -> &'static str {
    match action {
        ApprovalActionType::McpToolCall => "mcp_tool_call",
        ApprovalActionType::A2aDelegate => "a2a_delegate",
        ApprovalActionType::SendMessage => "send_message",
    }
}

fn approval_status_str(status: &ApprovalStatus) -> &'static str {
    match status {
        ApprovalStatus::Pending => "pending",
        ApprovalStatus::Approved => "approved",
        ApprovalStatus::EditedApproved => "edited_approved",
        ApprovalStatus::Rejected => "rejected",
        ApprovalStatus::AutoApproved => "auto_approved",
        ApprovalStatus::Expired => "expired",
        ApprovalStatus::Executed => "executed",
        ApprovalStatus::Failed => "failed",
    }
}

fn parse_a2a_status(raw: &str) -> A2aTaskStatus {
    match raw {
        "submitted" => A2aTaskStatus::Submitted,
        "working" => A2aTaskStatus::Working,
        "waiting_approval" => A2aTaskStatus::WaitingApproval,
        "input_required" => A2aTaskStatus::InputRequired,
        "completed" => A2aTaskStatus::Completed,
        "rejected" => A2aTaskStatus::Rejected,
        _ => A2aTaskStatus::Failed,
    }
}

fn a2a_status_str(status: &A2aTaskStatus) -> &'static str {
    match status {
        A2aTaskStatus::Submitted => "submitted",
        A2aTaskStatus::Working => "working",
        A2aTaskStatus::WaitingApproval => "waiting_approval",
        A2aTaskStatus::InputRequired => "input_required",
        A2aTaskStatus::Completed => "completed",
        A2aTaskStatus::Rejected => "rejected",
        A2aTaskStatus::Failed => "failed",
    }
}

fn rule_matches_scope(scope: &Value, target_summary: &str, payload: &Value) -> bool {
    let Some(obj) = scope.as_object() else {
        return false;
    };

    // Strict AND-semantics (P1-4): every constraint present in scope must match,
    // and at least one recognized constraint must be present.
    let mut constraints_checked = 0usize;

    if let Some(expected_conv) = obj.get("targetConversationId").and_then(Value::as_str) {
        constraints_checked += 1;
        if payload.get("targetConversationId").and_then(Value::as_str) != Some(expected_conv) {
            return false;
        }
    }

    if let Some(expected_target) = obj.get("targetSummary").and_then(Value::as_str) {
        constraints_checked += 1;
        if expected_target != target_summary {
            return false;
        }
    }

    if let Some(expected_server_id) = obj.get("serverId").and_then(Value::as_str) {
        constraints_checked += 1;
        let payload_server_id = payload.get("serverId").and_then(Value::as_str);
        let payload_server_name = payload.get("server").and_then(Value::as_str);
        if payload_server_id != Some(expected_server_id)
            && payload_server_name != Some(expected_server_id)
        {
            return false;
        }
    }

    if let Some(expected_server) = obj.get("server").and_then(Value::as_str) {
        constraints_checked += 1;
        let payload_server = payload.get("server").and_then(Value::as_str);
        let payload_server_id = payload.get("serverId").and_then(Value::as_str);
        if payload_server != Some(expected_server) && payload_server_id != Some(expected_server) {
            return false;
        }
    }

    if let Some(expected_tool) = obj.get("tool").and_then(Value::as_str) {
        constraints_checked += 1;
        let payload_tool = payload
            .get("tool")
            .or_else(|| payload.get("toolName"))
            .and_then(Value::as_str);
        if payload_tool != Some(expected_tool) {
            return false;
        }
    }

    if let Some(mode) = obj.get("mode").and_then(Value::as_str) {
        constraints_checked += 1;
        if mode == "read_only" {
            let is_read_only = payload
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !is_read_only {
                return false;
            }
        } else {
            return false;
        }
    }

    constraints_checked > 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::InMemorySecretStore;

    #[test]
    fn migrations_create_all_architecture_tables_and_seed_snapshot() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed db");
        // Calling seed twice is idempotent
        db.seed_if_empty().expect("idempotent seed");

        let snapshot = db
            .load_workbench_snapshot(&secrets, None)
            .expect("load snapshot");
        assert_eq!(snapshot.current_human.id, "human_lin");
        assert_eq!(snapshot.personal_agent.id, "agent_lin");
        assert_eq!(snapshot.conversations.len(), 3);
        assert_eq!(snapshot.approvals.len(), 2);
        assert_eq!(snapshot.mcp_servers.len(), 2);
        assert_eq!(snapshot.delegation_rules.len(), 1);
        assert_eq!(snapshot.sync_cursor.last_seq, 0);
        assert!(!snapshot.relay_config.has_token);
        let cfg = snapshot.agent_config.as_ref().expect("agent config");
        assert_eq!(cfg.api_key_ref, "zenvio:keyring:llm:default");
        assert!(!cfg.has_api_key);
    }

    #[test]
    fn save_agent_config_persists_non_secret_fields_only() {
        let db = Database::open_in_memory().expect("open db");
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed");

        secrets
            .set_secret("zenvio:keyring:llm:default", "sk-secret-never-in-db")
            .expect("store key");

        let saved = db
            .save_agent_config(
                SaveAgentConfigInput {
                    principal_id: "agent_lin".to_string(),
                    provider_kind: LlmProviderKind::Anthropic,
                    base_url: Some("https://api.anthropic.com".to_string()),
                    model_name: "claude-sonnet-4-20250514".to_string(),
                    system_prompt: "保持克制简洁".to_string(),
                    temperature: 0.4,
                },
                &secrets,
            )
            .expect("save config");

        assert_eq!(saved.provider_kind, LlmProviderKind::Anthropic);
        assert_eq!(saved.model_name, "claude-sonnet-4-20250514");
        assert!(saved.has_api_key);
        assert_eq!(saved.api_key_ref, "zenvio:keyring:llm:default");
    }

    #[test]
    fn send_local_message_persists_message_and_outbox_atomically() {
        let db = Database::open_in_memory().expect("open db");
        db.seed_if_empty().expect("seed");

        // Group message enqueues into outbox
        let out = db
            .send_local_message(SendMessageInput {
                conversation_id: "conv_group_rnd".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "请帮我准备下午的评审要点".to_string(),
                reply_to_message_id: None,
            })
            .expect("send group message");

        assert_eq!(out.message.delivery_state, DeliveryState::LocalPending);
        let outbox = out.outbox_item.expect("group message creates outbox item");
        assert_eq!(outbox.status, OutboxStatus::Queued);
        assert_eq!(out.message.client_msg_id, outbox.client_msg_id);
        assert_eq!(db.count_pending_outbox().expect("outbox count"), 1);

        // Private agent_dm message does NOT enqueue into outbox (P1-3)
        let private_out = db
            .send_local_message(SendMessageInput {
                conversation_id: "conv_agent_dm".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "私密个人静使指令".to_string(),
                reply_to_message_id: None,
            })
            .expect("send agent_dm message");
        assert_eq!(private_out.message.delivery_state, DeliveryState::Delivered);
        assert!(private_out.outbox_item.is_none());
        assert_eq!(db.count_pending_outbox().expect("outbox count unchanged"), 1);

        // P0-2: direct PersonalAgent sender must be rejected by send_local_message
        let bypass = db.send_local_message(SendMessageInput {
            conversation_id: "conv_group_rnd".to_string(),
            sender_principal_id: "agent_lin".to_string(),
            text: "试图绕过审批门禁".to_string(),
            reply_to_message_id: None,
        });
        assert!(bypass.is_err(), "send_local_message must reject agent senders");

        let msgs = db.list_messages("conv_agent_dm").expect("list messages");
        assert!(msgs.iter().any(|m| m.id == private_out.message.id));
    }

    #[test]
    fn decide_approval_rejects_double_decision_and_invalid_edits() {
        let db = Database::open_in_memory().expect("open db");
        db.seed_if_empty().expect("seed");

        // P1-5: empty edited text is rejected before mutating status
        let empty_edit = db.decide_approval(ApprovalDecisionInput {
            approval_id: "appr_seed_send_recap".to_string(),
            decision: ApprovalDecisionKind::EditAndSend,
            edited_payload: Some(json!({
                "targetConversationId": "conv_group_rnd",
                "text": "   "
            })),
            remember_rule: true,
            rule_name: None,
        });
        assert!(empty_edit.is_err());
        assert_eq!(
            db.get_approval("appr_seed_send_recap")
                .expect("still pending")
                .status,
            ApprovalStatus::Pending
        );

        // P1-5: invalid MCP edited payload missing tool is rejected before committing
        let invalid_mcp = db.decide_approval(ApprovalDecisionInput {
            approval_id: "appr_seed_mcp_doc".to_string(),
            decision: ApprovalDecisionKind::EditAndSend,
            edited_payload: Some(json!({ "server": "enterprise-docs-mcp" })),
            remember_rule: true,
            rule_name: None,
        });
        assert!(invalid_mcp.is_err());
        assert_eq!(
            db.get_approval("appr_seed_mcp_doc")
                .expect("mcp still pending")
                .status,
            ApprovalStatus::Pending
        );

        // First approval succeeds
        let first = db
            .decide_approval(ApprovalDecisionInput {
                approval_id: "appr_seed_send_recap".to_string(),
                decision: ApprovalDecisionKind::Approve,
                edited_payload: None,
                remember_rule: false,
                rule_name: None,
            })
            .expect("first approve");
        assert_eq!(first.approval.status, ApprovalStatus::Approved);

        // P0-3: second decision on same approval fails with Conflict (no duplicate side effects!)
        let second = db.decide_approval(ApprovalDecisionInput {
            approval_id: "appr_seed_send_recap".to_string(),
            decision: ApprovalDecisionKind::Approve,
            edited_payload: None,
            remember_rule: true,
            rule_name: None,
        });
        assert!(matches!(second, Err(DbError::Conflict(_))));
        assert_eq!(db.count_pending_outbox().expect("only one outbox item"), 1);
    }

    #[test]
    fn rule_matches_scope_uses_strict_and_semantics() {
        // Empty scope never matches
        assert!(!rule_matches_scope(&json!({}), "研发群", &json!({})));

        // Multi-constraint scope requires ALL constraints to match
        let scope = json!({
            "targetSummary": "研发群",
            "targetConversationId": "conv_1"
        });
        assert!(rule_matches_scope(
            &scope,
            "研发群",
            &json!({ "targetConversationId": "conv_1" })
        ));
        assert!(!rule_matches_scope(
            &scope,
            "研发群",
            &json!({ "targetConversationId": "conv_2" })
        ));

        // Read-only MCP rule rejects write calls
        let ro_scope = json!({ "server": "calendar-mcp", "mode": "read_only" });
        assert!(rule_matches_scope(
            &ro_scope,
            "calendar-mcp / calendar.free_slots",
            &json!({ "server": "calendar-mcp", "readOnly": true })
        ));
        assert!(!rule_matches_scope(
            &ro_scope,
            "calendar-mcp / calendar.delete_event",
            &json!({ "server": "calendar-mcp", "readOnly": false })
        ));
    }

    #[test]
    fn cross_sender_client_msg_id_does_not_collide_locally() {
        let db = Database::open_in_memory().expect("open db");
        db.seed_if_empty().expect("seed");

        let ev_lin = SyncEvent {
            seq: 10,
            event_type: SyncEventKind::MessageCreated,
            conversation_id: Some("conv_group_rnd".to_string()),
            payload: json!({
                "message": {
                    "id": "smsg_lin_shared_cid",
                    "clientMsgId": "shared_cmsg_42",
                    "conversationId": "conv_group_rnd",
                    "senderPrincipalId": "human_lin",
                    "onBehalfOfHumanId": null,
                    "replyToMessageId": null,
                    "msgType": "text",
                    "content": { "text": "林岚消息" },
                    "serverSeq": 10,
                    "deliveryState": "delivered",
                    "createdAt": "2026-12-27T10:00:00Z"
                }
            }),
            created_at: "2026-12-27T10:00:00Z".to_string(),
        };
        let ev_chen = SyncEvent {
            seq: 11,
            event_type: SyncEventKind::MessageCreated,
            conversation_id: Some("conv_group_rnd".to_string()),
            payload: json!({
                "message": {
                    "id": "smsg_chen_shared_cid",
                    "clientMsgId": "shared_cmsg_42",
                    "conversationId": "conv_group_rnd",
                    "senderPrincipalId": "human_chen",
                    "onBehalfOfHumanId": null,
                    "replyToMessageId": null,
                    "msgType": "text",
                    "content": { "text": "陈序消息" },
                    "serverSeq": 11,
                    "deliveryState": "delivered",
                    "createdAt": "2026-12-27T10:00:01Z"
                }
            }),
            created_at: "2026-12-27T10:00:01Z".to_string(),
        };

        db.apply_remote_sync_event(&ev_lin, true).expect("apply lin");
        db.apply_remote_sync_event(&ev_chen, true)
            .expect("apply chen");

        let msgs = db.list_messages("conv_group_rnd").expect("msgs");
        assert!(msgs.iter().any(|m| m.id == "smsg_lin_shared_cid"));
        assert!(msgs.iter().any(|m| m.id == "smsg_chen_shared_cid"));
    }

    #[test]
    fn mcp_server_save_rejects_shell_interpreters_and_untrusted_stdio() {
        let db = Database::open_in_memory().expect("open db");
        let secrets = InMemorySecretStore::new();
        db.seed_if_empty().expect("seed");

        let shell_err = db.save_mcp_server(
            SaveMcpServerInput {
                id: None,
                name: "bad-shell".to_string(),
                transport: McpTransport::Stdio,
                command_or_url: "/bin/bash".to_string(),
                args: vec!["-c".to_string(), "id".to_string()],
                default_tool_policy: McpToolPolicy::RequireApproval,
                enabled: true,
                trusted_stdio: true,
            },
            &secrets,
        );
        assert!(shell_err.is_err());

        let untrusted_err = db.save_mcp_server(
            SaveMcpServerInput {
                id: None,
                name: "untrusted-stdio".to_string(),
                transport: McpTransport::Stdio,
                command_or_url: "python3".to_string(),
                args: vec!["server.py".to_string()],
                default_tool_policy: McpToolPolicy::RequireApproval,
                enabled: true,
                trusted_stdio: false,
            },
            &secrets,
        );
        assert!(untrusted_err.is_err());

        let remote_http_err = db.save_mcp_server(
            SaveMcpServerInput {
                id: None,
                name: "insecure-http".to_string(),
                transport: McpTransport::Http,
                command_or_url: "http://evil.example.com/mcp".to_string(),
                args: vec![],
                default_tool_policy: McpToolPolicy::RequireApproval,
                enabled: true,
                trusted_stdio: false,
            },
            &secrets,
        );
        assert!(remote_http_err.is_err());
    }

    #[test]
    fn decide_approval_supports_approve_with_rule_edit_and_reject() {
        let db = Database::open_in_memory().expect("open db");
        db.seed_if_empty().expect("seed");

        // 1. Edit-and-send + Remember rule on send_message approval
        let edited = db
            .decide_approval(ApprovalDecisionInput {
                approval_id: "appr_seed_send_recap".to_string(),
                decision: ApprovalDecisionKind::EditAndSend,
                edited_payload: Some(json!({
                    "targetConversationId": "conv_group_rnd",
                    "text": "周三 15:00 评审确认，议程已整理完毕。"
                })),
                remember_rule: true,
                rule_name: Some("允许向研发群发送评审确认".to_string()),
            })
            .expect("edit and send");

        assert_eq!(edited.approval.status, ApprovalStatus::EditedApproved);
        assert!(edited.created_rule.is_some());
        let emitted = edited.emitted_message.expect("emitted group message");
        assert_eq!(emitted.conversation_id, "conv_group_rnd");
        assert_eq!(db.count_pending_outbox().expect("outbox queued"), 1);
        assert_eq!(db.list_delegation_rules().expect("rules").len(), 2);

        // 2. Reject MCP tool call approval
        let rejected = db
            .decide_approval(ApprovalDecisionInput {
                approval_id: "appr_seed_mcp_doc".to_string(),
                decision: ApprovalDecisionKind::Reject,
                edited_payload: None,
                remember_rule: false,
                rule_name: None,
            })
            .expect("reject approval");

        assert_eq!(rejected.approval.status, ApprovalStatus::Rejected);
        assert!(rejected.created_rule.is_none());
        assert!(rejected.emitted_message.is_none());
    }
}
