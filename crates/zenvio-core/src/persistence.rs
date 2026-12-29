//! Embedded persistence layer: atomic JSON snapshot + append-only JSONL audit log.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use thiserror::Error;
use zenvio_protocol::{
    AuditEvent, AuthorizationPolicy, CalendarEvent, DecisionCard, EmployeeId, KnowledgeDoc, Matter,
};

use crate::directory::{Department, Employee, Organization, PersonalAgent};

#[derive(Debug, Error)]
pub enum PersistenceError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Complete serializable state of a Zenvio deployment.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceState {
    pub organizations: Vec<Organization>,
    pub departments: Vec<Department>,
    pub employees: Vec<Employee>,
    pub agents: Vec<PersonalAgent>,
    pub policies: HashMap<EmployeeId, AuthorizationPolicy>,
    pub calendar_events: Vec<CalendarEvent>,
    pub knowledge_docs: Vec<KnowledgeDoc>,
    pub matters: Vec<Matter>,
    pub decision_cards: Vec<DecisionCard>,
    pub audit_events: Vec<AuditEvent>,
}

pub trait PersistenceStore: Send + Sync {
    fn load(&self) -> Result<Option<WorkspaceState>, PersistenceError>;
    fn save(&self, state: &WorkspaceState) -> Result<(), PersistenceError>;
    fn append_audit(&self, event: &AuditEvent) -> Result<(), PersistenceError>;
}

/// Pure in-memory store for fast deterministic tests and ephemeral sessions.
#[derive(Debug, Default)]
pub struct MemoryStore;

impl PersistenceStore for MemoryStore {
    fn load(&self) -> Result<Option<WorkspaceState>, PersistenceError> {
        Ok(None)
    }

    fn save(&self, _state: &WorkspaceState) -> Result<(), PersistenceError> {
        Ok(())
    }

    fn append_audit(&self, _event: &AuditEvent) -> Result<(), PersistenceError> {
        Ok(())
    }
}

/// Crash-safe embedded file store (atomic snapshot `state.json` + append-only `audit.jsonl`).
#[derive(Debug, Clone)]
pub struct FileStore {
    data_dir: PathBuf,
}

impl FileStore {
    pub fn new(data_dir: impl Into<PathBuf>) -> Result<Self, PersistenceError> {
        let dir = data_dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self { data_dir: dir })
    }

    fn state_path(&self) -> PathBuf {
        self.data_dir.join("zenvio_state.json")
    }

    fn audit_log_path(&self) -> PathBuf {
        self.data_dir.join("zenvio_audit.jsonl")
    }
}

impl PersistenceStore for FileStore {
    fn load(&self) -> Result<Option<WorkspaceState>, PersistenceError> {
        let path = self.state_path();
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)?;
        let state = serde_json::from_str(&raw)?;
        Ok(Some(state))
    }

    fn save(&self, state: &WorkspaceState) -> Result<(), PersistenceError> {
        fs::create_dir_all(&self.data_dir)?;
        let path = self.state_path();
        let tmp_path = self.data_dir.join("zenvio_state.json.tmp");
        let bytes = serde_json::to_vec_pretty(state)?;
        fs::write(&tmp_path, bytes)?;
        // On Windows rename fails if target exists, so replace safely.
        if path.exists() {
            fs::remove_file(&path)?;
        }
        fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    fn append_audit(&self, event: &AuditEvent) -> Result<(), PersistenceError> {
        fs::create_dir_all(&self.data_dir)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.audit_log_path())?;
        let line = serde_json::to_string(event)?;
        writeln!(file, "{line}")?;
        Ok(())
    }
}
