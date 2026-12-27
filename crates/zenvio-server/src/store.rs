use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use thiserror::Error;
use uuid::Uuid;
use zenvio_protocol::{
    Conversation, ConversationKind, CreateConversationInput, DeliveryState, MessageEnvelope,
    MessageType, Principal, PrincipalKind, PrincipalStatus, RelayMessageAck, RelayMessageRequest,
    SyncEvent, SyncEventKind, SyncPullResponse,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("store lock poisoned")]
    LockPoisoned,
    #[error("invalid request: {0}")]
    InvalidInput(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

const SERVER_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS principals (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  owner_human_id TEXT,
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
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  created_by TEXT NOT NULL,
  last_message_id TEXT,
  last_activity_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS conversation_members (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  principal_id TEXT NOT NULL,
  joined_at TEXT NOT NULL,
  PRIMARY KEY (conversation_id, principal_id)
);

CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY,
  client_msg_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  sender_principal_id TEXT NOT NULL,
  on_behalf_of_human_id TEXT,
  reply_to_message_id TEXT,
  msg_type TEXT NOT NULL,
  content_json TEXT NOT NULL,
  server_seq INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE (sender_principal_id, client_msg_id)
);

CREATE TABLE IF NOT EXISTS events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  event_type TEXT NOT NULL,
  conversation_id TEXT,
  payload_json TEXT NOT NULL,
  created_at TEXT NOT NULL
);
"#;

pub struct RelayStore {
    conn: Mutex<Connection>,
}

impl RelayStore {
    pub fn open(path: &Path) -> StoreResult<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    StoreError::InvalidInput(format!("failed to create db dir: {err}"))
                })?;
            }
        }
        let conn = Connection::open(path)?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init()?;
        Ok(store)
    }

    pub fn in_memory() -> StoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init()?;
        Ok(store)
    }

    fn init(&self) -> StoreResult<()> {
        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SERVER_SCHEMA)?;

        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM principals", [], |row| row.get(0))?;
        if count == 0 {
            let tx = conn.transaction()?;
            let t0 = "2026-12-27T09:00:00Z";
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

            let conversations = [
                ("conv_group_rnd", "group", "产品研发协同群", "human_lin"),
                ("conv_dm_chen", "human_dm", "陈序", "human_lin"),
            ];
            for (id, kind, title, created_by) in conversations {
                tx.execute(
                    "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5)",
                    params![id, kind, title, created_by, t0],
                )?;
            }

            let members = [
                ("conv_group_rnd", "human_lin"),
                ("conv_group_rnd", "agent_lin"),
                ("conv_group_rnd", "human_chen"),
                ("conv_group_rnd", "agent_chen"),
                ("conv_group_rnd", "human_shen"),
                ("conv_group_rnd", "agent_shen"),
                ("conv_dm_chen", "human_lin"),
                ("conv_dm_chen", "human_chen"),
            ];
            for (conv_id, principal_id) in members {
                tx.execute(
                    "INSERT INTO conversation_members (conversation_id, principal_id, joined_at)
                     VALUES (?1, ?2, ?3)",
                    params![conv_id, principal_id, t0],
                )?;
            }

            tx.commit()?;
        }

        Ok(())
    }

    pub fn list_principals(&self) -> StoreResult<Vec<Principal>> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, owner_human_id, display_name, handle, avatar_url, workspace_id, status, created_at, updated_at
             FROM principals ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind_str: String = row.get(1)?;
            let status_str: String = row.get(7)?;
            Ok(Principal {
                id: row.get(0)?,
                kind: if kind_str == "personal_agent" {
                    PrincipalKind::PersonalAgent
                } else {
                    PrincipalKind::Human
                },
                owner_human_id: row.get(2)?,
                display_name: row.get(3)?,
                handle: row.get(4)?,
                avatar_url: row.get(5)?,
                workspace_id: row.get(6)?,
                status: match status_str.as_str() {
                    "idle" => PrincipalStatus::Idle,
                    "offline" => PrincipalStatus::Offline,
                    _ => PrincipalStatus::Online,
                },
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_conversations(&self) -> StoreResult<Vec<Conversation>> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, title, created_by, last_message_id, last_activity_at, created_at
             FROM conversations ORDER BY last_activity_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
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

        let mut out = Vec::new();
        for item in rows {
            let mut conv = item?;
            let mut mstmt = conn.prepare(
                "SELECT principal_id FROM conversation_members WHERE conversation_id = ?1 ORDER BY joined_at ASC, principal_id ASC",
            )?;
            conv.member_ids = mstmt
                .query_map(params![&conv.id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            out.push(conv);
        }
        Ok(out)
    }

    pub fn conversation_member_ids(&self, conversation_id: &str) -> StoreResult<Vec<String>> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT principal_id FROM conversation_members WHERE conversation_id = ?1",
        )?;
        let ids = stmt
            .query_map(params![conversation_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    pub fn create_conversation(
        &self,
        input: CreateConversationInput,
    ) -> StoreResult<(Conversation, Option<SyncEvent>)> {
        let title = input.title.trim().to_string();
        if title.is_empty() {
            return Err(StoreError::InvalidInput(
                "conversation title cannot be empty".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let conv_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("conv_{}", Uuid::now_v7()));

        let existing: Option<(String, String, String, Option<String>, String, String)> = tx
            .query_row(
                "SELECT kind, title, created_by, last_message_id, last_activity_at, created_at
                 FROM conversations WHERE id = ?1",
                params![&conv_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()?;

        if let Some((kind_str, existing_title, created_by, last_msg, last_at, created_at)) =
            existing
        {
            let mut mstmt = tx.prepare(
                "SELECT principal_id FROM conversation_members WHERE conversation_id = ?1 ORDER BY joined_at ASC, principal_id ASC",
            )?;
            let member_ids = mstmt
                .query_map(params![&conv_id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(mstmt);
            tx.commit()?;
            return Ok((
                Conversation {
                    id: conv_id,
                    kind: parse_conversation_kind(&kind_str),
                    title: existing_title,
                    created_by,
                    last_message_id: last_msg,
                    last_activity_at: last_at,
                    created_at,
                    member_ids,
                },
                None,
            ));
        }

        let now = Utc::now().to_rfc3339();
        let kind_str = conversation_kind_str(&input.kind);
        tx.execute(
            "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5)",
            params![&conv_id, kind_str, &title, &input.created_by, &now],
        )?;

        let mut dedup_members = Vec::new();
        if !input.created_by.trim().is_empty() {
            dedup_members.push(input.created_by.clone());
        }
        for m in input.member_ids {
            if !m.trim().is_empty() && !dedup_members.contains(&m) {
                dedup_members.push(m);
            }
        }
        for member_id in &dedup_members {
            tx.execute(
                "INSERT OR IGNORE INTO conversation_members (conversation_id, principal_id, joined_at)
                 VALUES (?1, ?2, ?3)",
                params![&conv_id, member_id, &now],
            )?;
        }

        let conversation = Conversation {
            id: conv_id.clone(),
            kind: input.kind,
            title,
            created_by: input.created_by,
            last_message_id: None,
            last_activity_at: now.clone(),
            created_at: now.clone(),
            member_ids: dedup_members,
        };

        let payload = serde_json::to_value(&conversation)?;
        tx.execute(
            "INSERT INTO events (event_type, conversation_id, payload_json, created_at)
             VALUES ('conversation_created', ?1, ?2, ?3)",
            params![&conv_id, payload.to_string(), &now],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;

        let event = SyncEvent {
            seq,
            event_type: SyncEventKind::ConversationCreated,
            conversation_id: Some(conv_id),
            payload,
            created_at: now,
        };

        Ok((conversation, Some(event)))
    }

    pub fn record_message(
        &self,
        input: RelayMessageRequest,
    ) -> StoreResult<(RelayMessageAck, Option<SyncEvent>)> {
        if input.client_msg_id.trim().is_empty()
            || input.conversation_id.trim().is_empty()
            || input.sender_principal_id.trim().is_empty()
        {
            return Err(StoreError::InvalidInput(
                "clientMsgId, conversationId, and senderPrincipalId are required".to_string(),
            ));
        }

        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let existing: Option<(String, i64, String)> = tx
            .query_row(
                "SELECT id, server_seq, created_at FROM messages
                 WHERE sender_principal_id = ?1 AND client_msg_id = ?2",
                params![&input.sender_principal_id, &input.client_msg_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        if let Some((server_msg_id, server_seq, created_at)) = existing {
            tx.commit()?;
            return Ok((
                RelayMessageAck {
                    client_msg_id: input.client_msg_id,
                    server_msg_id,
                    server_seq,
                    created_at,
                },
                None,
            ));
        }

        let now = Utc::now().to_rfc3339();
        let server_msg_id = format!("smsg_{}", Uuid::now_v7());
        let msg_type_str = message_type_str(&input.msg_type);

        // Ensure conversation exists if a client sends to an unannounced local conversation
        let conv_exists: Option<String> = tx
            .query_row(
                "SELECT id FROM conversations WHERE id = ?1",
                params![&input.conversation_id],
                |row| row.get(0),
            )
            .optional()?;
        if conv_exists.is_none() {
            tx.execute(
                "INSERT INTO conversations (id, kind, title, created_by, last_message_id, last_activity_at, created_at)
                 VALUES (?1, 'group', ?1, ?2, NULL, ?3, ?3)",
                params![&input.conversation_id, &input.sender_principal_id, &now],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO conversation_members (conversation_id, principal_id, joined_at)
                 VALUES (?1, ?2, ?3)",
                params![&input.conversation_id, &input.sender_principal_id, &now],
            )?;
        }

        let placeholder_envelope = MessageEnvelope {
            id: server_msg_id.clone(),
            client_msg_id: input.client_msg_id.clone(),
            conversation_id: input.conversation_id.clone(),
            sender_principal_id: input.sender_principal_id.clone(),
            on_behalf_of_human_id: input.on_behalf_of_human_id.clone(),
            reply_to_message_id: input.reply_to_message_id.clone(),
            msg_type: input.msg_type.clone(),
            content: input.content.clone(),
            server_seq: None,
            delivery_state: DeliveryState::Delivered,
            created_at: now.clone(),
        };

        // Reserve monotonic seq first via events table
        tx.execute(
            "INSERT INTO events (event_type, conversation_id, payload_json, created_at)
             VALUES ('message_created', ?1, '{}', ?2)",
            params![&input.conversation_id, &now],
        )?;
        let seq = tx.last_insert_rowid();

        let mut envelope = placeholder_envelope;
        envelope.server_seq = Some(seq);
        let payload = json!({ "message": envelope });

        tx.execute(
            "UPDATE events SET payload_json = ?1 WHERE seq = ?2",
            params![payload.to_string(), seq],
        )?;

        tx.execute(
            "INSERT INTO messages (id, client_msg_id, conversation_id, sender_principal_id, on_behalf_of_human_id, reply_to_message_id, msg_type, content_json, server_seq, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &server_msg_id,
                &input.client_msg_id,
                &input.conversation_id,
                &input.sender_principal_id,
                &input.on_behalf_of_human_id,
                &input.reply_to_message_id,
                msg_type_str,
                input.content.to_string(),
                seq,
                &now
            ],
        )?;

        tx.execute(
            "UPDATE conversations SET last_message_id = ?1, last_activity_at = ?2 WHERE id = ?3",
            params![&server_msg_id, &now, &input.conversation_id],
        )?;

        tx.commit()?;

        let ack = RelayMessageAck {
            client_msg_id: input.client_msg_id,
            server_msg_id,
            server_seq: seq,
            created_at: now.clone(),
        };
        let event = SyncEvent {
            seq,
            event_type: SyncEventKind::MessageCreated,
            conversation_id: Some(input.conversation_id),
            payload,
            created_at: now,
        };

        Ok((ack, Some(event)))
    }

    pub fn pull_events(&self, cursor: i64, limit: usize) -> StoreResult<SyncPullResponse> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let capped_limit = limit.clamp(1, 500);
        let fetch_limit = (capped_limit + 1) as i64;

        let mut stmt = conn.prepare(
            "SELECT seq, event_type, conversation_id, payload_json, created_at
             FROM events WHERE seq > ?1 ORDER BY seq ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cursor, fetch_limit], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;

        let mut events = Vec::new();
        for row in rows {
            let (seq, event_type_str, conversation_id, payload_raw, created_at) = row?;
            let payload: Value = serde_json::from_str(&payload_raw)?;
            events.push(SyncEvent {
                seq,
                event_type: parse_sync_event_kind(&event_type_str),
                conversation_id,
                payload,
                created_at,
            });
        }

        let has_more = events.len() > capped_limit;
        if has_more {
            events.truncate(capped_limit);
        }
        let next_seq = events.last().map(|e| e.seq).unwrap_or(cursor);

        Ok(SyncPullResponse {
            events,
            next_seq,
            has_more,
        })
    }
}

fn conversation_kind_str(kind: &ConversationKind) -> &'static str {
    match kind {
        ConversationKind::AgentDm => "agent_dm",
        ConversationKind::Group => "group",
        ConversationKind::HumanDm => "human_dm",
    }
}

fn parse_conversation_kind(raw: &str) -> ConversationKind {
    match raw {
        "agent_dm" => ConversationKind::AgentDm,
        "group" => ConversationKind::Group,
        _ => ConversationKind::HumanDm,
    }
}

fn message_type_str(msg_type: &MessageType) -> &'static str {
    match msg_type {
        MessageType::Markdown => "markdown",
        MessageType::ApprovalCard => "approval_card",
        MessageType::A2aTask => "a2a_task",
        MessageType::System => "system",
        MessageType::Text => "text",
    }
}

fn parse_sync_event_kind(raw: &str) -> SyncEventKind {
    match raw {
        "principal_upserted" => SyncEventKind::PrincipalUpserted,
        "conversation_created" => SyncEventKind::ConversationCreated,
        "conversation_updated" => SyncEventKind::ConversationUpdated,
        "approval_updated" => SyncEventKind::ApprovalUpdated,
        "presence_changed" => SyncEventKind::PresenceChanged,
        _ => SyncEventKind::MessageCreated,
    }
}
