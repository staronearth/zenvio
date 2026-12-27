use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use thiserror::Error;
use uuid::Uuid;
use zenvio_protocol::{
    A2aTask, A2aTaskStatus, AgentConfigSummary, ApprovalActionType, ApprovalDecisionInput,
    ApprovalDecisionKind, ApprovalDecisionOutput, ApprovalRequest, ApprovalStatus, Conversation,
    ConversationKind, DelegationDecision, DelegationRule, DeliveryState, LlmProviderKind,
    McpServerSummary, McpToolPolicy, McpTransport, MessageEnvelope, MessageType, OutboxItem,
    OutboxStatus, Principal, PrincipalKind, PrincipalStatus, SaveAgentConfigInput,
    SendMessageInput, SendMessageOutput, SyncCursor, WorkbenchSnapshot,
};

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
  client_msg_id TEXT NOT NULL UNIQUE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  sender_principal_id TEXT NOT NULL REFERENCES principals(id),
  on_behalf_of_human_id TEXT REFERENCES principals(id),
  reply_to_message_id TEXT REFERENCES messages(id),
  msg_type TEXT NOT NULL CHECK (msg_type IN ('text', 'markdown', 'approval_card', 'a2a_task', 'system')),
  content_json TEXT NOT NULL,
  server_seq INTEGER,
  delivery_state TEXT NOT NULL CHECK (delivery_state IN ('local_pending', 'sent', 'delivered', 'failed')),
  created_at TEXT NOT NULL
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
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(MIGRATION_001_INIT)?;

        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if applied.is_none() {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![Utc::now().to_rfc3339()],
            )?;
        }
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
        let messages: Vec<(&str, &str, &str, &str, Option<&str>, &str, Value, Option<i64>, &str, &str)> = vec![
            (
                "msg_seed_1",
                "cmsg_seed_1",
                "conv_agent_dm",
                "agent_lin",
                Some("human_lin"),
                "markdown",
                json!({
                    "text": "早上好，林岚。已为你静默整理今日 3 条跨群同步：\n1. 陈序确认 M1 协议层与 SQLite 迁移方案已定稿。\n2. 沈微建议将周三架构评审提前至 15:00。\n3. 我已起草一条群同步回复，等待你的审批确认。"
                }),
                Some(1),
                "delivered",
                t1,
            ),
            (
                "msg_seed_2",
                "cmsg_seed_2",
                "conv_agent_dm",
                "agent_lin",
                Some("human_lin"),
                "approval_card",
                json!({
                    "approvalId": "appr_seed_send_recap",
                    "text": "建议向「产品研发协同群」发送 M1 评审时间与交付确认草稿。"
                }),
                Some(2),
                "delivered",
                t3,
            ),
            (
                "msg_seed_3",
                "cmsg_seed_3",
                "conv_group_rnd",
                "human_chen",
                None,
                "text",
                json!({
                    "text": "各位，zenvio-protocol 的消息信封和 SQLite Schema 已经按架构文档对齐，周三下午评审前需要确认桌面三栏审批卡片的交互细节。"
                }),
                Some(3),
                "delivered",
                t1,
            ),
            (
                "msg_seed_4",
                "cmsg_seed_4",
                "conv_group_rnd",
                "agent_chen",
                Some("human_chen"),
                "text",
                json!({
                    "text": "已同步整理本群近 24 小时待确认事项：1) 三栏审批卡片双向状态同步；2) MCP stdio 写入类工具默认拦截策略。"
                }),
                Some(4),
                "delivered",
                t2,
            ),
            (
                "msg_seed_5",
                "cmsg_seed_5",
                "conv_group_rnd",
                "agent_lin",
                Some("human_lin"),
                "approval_card",
                json!({
                    "approvalId": "appr_seed_mcp_doc",
                    "text": "建议调用 enterprise-docs-mcp 创建周三评审议程文档。"
                }),
                Some(5),
                "delivered",
                t4,
            ),
            (
                "msg_seed_6",
                "cmsg_seed_6",
                "conv_dm_chen",
                "human_chen",
                None,
                "text",
                json!({
                    "text": "本地优先的 outbox 幂等重放测试跑通了，稍后我们可以直接接上 zenvio-server 的 WebSocket 网关。"
                }),
                Some(6),
                "delivered",
                t2,
            ),
        ];

        for (id, cmsg, conv_id, sender, obo, msg_type, content, seq, state, created_at) in messages {
            tx.execute(
                "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10)",
                params![id, cmsg, conv_id, sender, obo, msg_type, content.to_string(), seq, state, created_at],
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

        // Seed MCP servers
        tx.execute(
            "INSERT INTO mcp_servers (id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled, created_at, updated_at)
             VALUES ('mcp_calendar', 'calendar-mcp', 'stdio', 'npx -y @zenvio/mcp-calendar', '[]', '{}', 'read_only_auto', 1, ?1, ?1)",
            params![t0],
        )?;
        tx.execute(
            "INSERT INTO mcp_servers (id, name, transport, command_or_url, args_json, env_key_refs_json, default_tool_policy, enabled, created_at, updated_at)
             VALUES ('mcp_docs', 'enterprise-docs-mcp', 'http', 'https://mcp.internal.zenvio.local/docs', '[]', '{}', 'require_approval', 1, ?1, ?1)",
            params![t0],
        )?;

        // Seed sync cursor
        tx.execute(
            "INSERT INTO sync_cursors (scope, last_seq, updated_at) VALUES ('workspace:ws_zenvio', 6, ?1)",
            params![t4],
        )?;

        tx.commit()?;
        Ok(())
    }

    pub fn load_workbench_snapshot(
        &self,
        secret_store: &dyn SecretStore,
    ) -> DbResult<WorkbenchSnapshot> {
        let principals = self.list_principals()?;
        let current_human = principals
            .iter()
            .find(|p| p.id == "human_lin")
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
        let mcp_servers = self.list_mcp_servers()?;
        let sync_cursor = self.get_sync_cursor("workspace:ws_zenvio")?;
        let outbox_pending_count = self.count_pending_outbox()?;

        let active_tasks = vec![
            A2aTask {
                id: "a2a_sync_review".to_string(),
                initiator_principal_id: personal_agent.id.clone(),
                target_agent_id: "agent_chen".to_string(),
                title: "与 静使 · 陈序 协调周三 M1 评审议程".to_string(),
                status: A2aTaskStatus::WaitingApproval,
                approval_request_id: Some("appr_seed_send_recap".to_string()),
                created_at: "2026-12-27T09:20:00Z".to_string(),
                updated_at: "2026-12-27T09:24:00Z".to_string(),
            },
            A2aTask {
                id: "a2a_digest_daily".to_string(),
                initiator_principal_id: personal_agent.id.clone(),
                target_agent_id: "agent_shen".to_string(),
                title: "汇总跨群未读上下文并静默归档".to_string(),
                status: A2aTaskStatus::Working,
                approval_request_id: None,
                created_at: "2026-12-27T09:05:00Z".to_string(),
                updated_at: "2026-12-27T09:12:00Z".to_string(),
            },
        ];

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
            active_tasks,
        })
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
                    payload_json, edited_payload_json, rationale, status, matched_rule_id, decided_at, created_at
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
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, String>(12)?,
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
                rationale,
                status: parse_approval_status(&status_str),
                matched_rule_id,
                decided_at,
                created_at,
            });
        }
        Ok(out)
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

    pub fn list_mcp_servers(&self) -> DbResult<Vec<McpServerSummary>> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, command_or_url, default_tool_policy, enabled
             FROM mcp_servers ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let transport_str: String = row.get(2)?;
            let policy_str: String = row.get(4)?;
            let enabled = row.get::<_, i64>(5)? != 0;
            Ok(McpServerSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                transport: if transport_str == "http" {
                    McpTransport::Http
                } else {
                    McpTransport::Stdio
                },
                command_or_url: row.get(3)?,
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
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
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
            "SELECT COUNT(*) FROM outbox WHERE status IN ('queued', 'in_flight')",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn send_local_message(&self, input: SendMessageInput) -> DbResult<SendMessageOutput> {
        let trimmed = input.text.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput(
                "message text cannot be empty".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let now = Utc::now().to_rfc3339();
        let msg_id = format!("msg_{}", Uuid::now_v7());
        let client_msg_id = format!("cmsg_{}", Uuid::now_v7());
        let outbox_id = format!("out_{}", Uuid::now_v7());
        let content = json!({ "text": trimmed });

        let on_behalf_of: Option<String> = tx
            .query_row(
                "SELECT owner_human_id FROM principals WHERE id = ?1",
                params![&input.sender_principal_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();

        tx.execute(
            "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'text', ?7, NULL, 'local_pending', ?8)",
            params![
                &msg_id,
                &client_msg_id,
                &input.conversation_id,
                &input.sender_principal_id,
                &on_behalf_of,
                &input.reply_to_message_id,
                content.to_string(),
                &now
            ],
        )?;

        let outbox_payload = json!({
            "messageId": msg_id,
            "clientMsgId": client_msg_id,
            "conversationId": input.conversation_id,
            "senderPrincipalId": input.sender_principal_id,
            "content": content,
        });

        tx.execute(
            "INSERT INTO outbox (id, client_msg_id, conversation_id, payload_json, status, retry_count, next_retry_at, last_error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'queued', 0, NULL, NULL, ?5, ?5)",
            params![
                &outbox_id,
                &client_msg_id,
                &input.conversation_id,
                outbox_payload.to_string(),
                &now
            ],
        )?;

        tx.execute(
            "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
            params![&msg_id, &now, &input.conversation_id],
        )?;

        tx.commit()?;

        let message = MessageEnvelope {
            id: msg_id,
            client_msg_id: client_msg_id.clone(),
            conversation_id: input.conversation_id.clone(),
            sender_principal_id: input.sender_principal_id,
            on_behalf_of_human_id: on_behalf_of,
            reply_to_message_id: input.reply_to_message_id,
            msg_type: MessageType::Text,
            content,
            server_seq: None,
            delivery_state: DeliveryState::LocalPending,
            created_at: now.clone(),
        };

        let outbox_item = OutboxItem {
            id: outbox_id,
            client_msg_id,
            conversation_id: input.conversation_id,
            payload: outbox_payload,
            status: OutboxStatus::Queued,
            retry_count: 0,
            next_retry_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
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
            _prev_status,
            mut matched_rule_id,
            _prev_decided_at,
            created_at,
        ) = existing;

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
            input.edited_payload.clone()
        } else {
            None
        };
        let edited_payload_str = edited_payload
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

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
            let scope = json!({
                "targetSummary": target_summary,
                "actionType": action_type_str,
            });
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

        tx.execute(
            "UPDATE approval_requests
             SET status = ?1, edited_payload_json = ?2, matched_rule_id = ?3, decided_at = ?4
             WHERE id = ?5",
            params![
                next_status_str,
                &edited_payload_str,
                &matched_rule_id,
                &now,
                &id
            ],
        )?;

        // When a send_message approval is approved or edited-and-sent, persist the resulting message + outbox entry
        let mut emitted_message = None;
        if matches!(
            input.decision,
            ApprovalDecisionKind::Approve | ApprovalDecisionKind::EditAndSend
        ) && action_type == ApprovalActionType::SendMessage
        {
            let effective_payload = edited_payload.as_ref().unwrap_or(&payload);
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

            if !text.is_empty() {
                let msg_id = format!("msg_{}", Uuid::now_v7());
                let cmsg_id = format!("cmsg_{}", Uuid::now_v7());
                let outbox_id = format!("out_{}", Uuid::now_v7());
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

                tx.execute(
                    "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, delivery_state, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'text', ?6, NULL, 'local_pending', ?7)",
                    params![
                        &msg_id,
                        &cmsg_id,
                        &target_conv,
                        &agent_principal_id,
                        &owner_human_id,
                        content.to_string(),
                        &now
                    ],
                )?;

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
                            "content": content,
                        })
                        .to_string(),
                        &now
                    ],
                )?;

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
                    delivery_state: DeliveryState::LocalPending,
                    created_at: now.clone(),
                });
            }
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
                rationale,
                status: next_status,
                matched_rule_id,
                decided_at: Some(now),
                created_at,
            },
            created_rule,
            emitted_message,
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

        let snapshot = db.load_workbench_snapshot(&secrets).expect("load snapshot");
        assert_eq!(snapshot.current_human.id, "human_lin");
        assert_eq!(snapshot.personal_agent.id, "agent_lin");
        assert_eq!(snapshot.conversations.len(), 3);
        assert_eq!(snapshot.approvals.len(), 2);
        assert_eq!(snapshot.mcp_servers.len(), 2);
        assert_eq!(snapshot.delegation_rules.len(), 1);
        assert_eq!(snapshot.sync_cursor.last_seq, 6);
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

        let out = db
            .send_local_message(SendMessageInput {
                conversation_id: "conv_agent_dm".to_string(),
                sender_principal_id: "human_lin".to_string(),
                text: "请帮我准备下午的评审要点".to_string(),
                reply_to_message_id: None,
            })
            .expect("send message");

        assert_eq!(out.message.delivery_state, DeliveryState::LocalPending);
        assert_eq!(out.outbox_item.status, OutboxStatus::Queued);
        assert_eq!(out.message.client_msg_id, out.outbox_item.client_msg_id);
        assert_eq!(db.count_pending_outbox().expect("outbox count"), 1);

        let msgs = db.list_messages("conv_agent_dm").expect("list messages");
        assert!(msgs.iter().any(|m| m.id == out.message.id));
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
