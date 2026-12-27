use std::collections::HashMap;
use std::sync::Mutex;

use thiserror::Error;

const KEYRING_SERVICE_NAME: &str = "com.staronearth.zenvio";

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("keyring operation failed: {0}")]
    Backend(String),
    #[error("secret store lock poisoned")]
    LockPoisoned,
    #[error("invalid secret reference: {0}")]
    InvalidRef(String),
}

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key_ref: &str, value: &str) -> Result<(), SecretError>;
    fn get_secret(&self, key_ref: &str) -> Result<Option<String>, SecretError>;
    fn delete_secret(&self, key_ref: &str) -> Result<(), SecretError>;

    fn has_secret(&self, key_ref: &str) -> Result<bool, SecretError> {
        Ok(self
            .get_secret(key_ref)?
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false))
    }
}

/// Production OS Keyring-backed secret store (macOS Keychain / Windows Credential Manager / Linux Secret Service).
pub struct OsKeyringSecretStore {
    service_name: String,
}

impl Default for OsKeyringSecretStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE_NAME)
    }
}

impl OsKeyringSecretStore {
    pub fn new(service_name: impl Into<String>) -> Self {
        Self {
            service_name: service_name.into(),
        }
    }

    fn entry(&self, key_ref: &str) -> Result<keyring::Entry, SecretError> {
        let trimmed = key_ref.trim();
        if trimmed.is_empty() {
            return Err(SecretError::InvalidRef(
                "key reference cannot be empty".to_string(),
            ));
        }
        keyring::Entry::new(&self.service_name, trimmed)
            .map_err(|err| SecretError::Backend(err.to_string()))
    }
}

impl SecretStore for OsKeyringSecretStore {
    fn set_secret(&self, key_ref: &str, value: &str) -> Result<(), SecretError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return self.delete_secret(key_ref);
        }
        let entry = self.entry(key_ref)?;
        entry
            .set_password(trimmed)
            .map_err(|err| SecretError::Backend(err.to_string()))
    }

    fn get_secret(&self, key_ref: &str) -> Result<Option<String>, SecretError> {
        let entry = self.entry(key_ref)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }

    fn delete_secret(&self, key_ref: &str) -> Result<(), SecretError> {
        let entry = self.entry(key_ref)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }
}

/// In-memory secret store for tests so unit/integration tests never touch the host OS Keychain.
#[derive(Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(&self, key_ref: &str, value: &str) -> Result<(), SecretError> {
        let trimmed_ref = key_ref.trim();
        if trimmed_ref.is_empty() {
            return Err(SecretError::InvalidRef(
                "key reference cannot be empty".to_string(),
            ));
        }
        let mut guard = self.entries.lock().map_err(|_| SecretError::LockPoisoned)?;
        let trimmed_val = value.trim();
        if trimmed_val.is_empty() {
            guard.remove(trimmed_ref);
        } else {
            guard.insert(trimmed_ref.to_string(), trimmed_val.to_string());
        }
        Ok(())
    }

    fn get_secret(&self, key_ref: &str) -> Result<Option<String>, SecretError> {
        let guard = self.entries.lock().map_err(|_| SecretError::LockPoisoned)?;
        Ok(guard.get(key_ref.trim()).cloned())
    }

    fn delete_secret(&self, key_ref: &str) -> Result<(), SecretError> {
        let mut guard = self.entries.lock().map_err(|_| SecretError::LockPoisoned)?;
        guard.remove(key_ref.trim());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_secret_store_lifecycle_never_touches_os_keychain() {
        let store = InMemorySecretStore::new();
        let key_ref = "zenvio:keyring:llm:default";

        assert!(!store.has_secret(key_ref).expect("check empty"));
        assert_eq!(store.get_secret(key_ref).expect("get empty"), None);

        store.set_secret(key_ref, "sk-test-12345").expect("set key");
        assert!(store.has_secret(key_ref).expect("check set"));
        assert_eq!(
            store.get_secret(key_ref).expect("get set").as_deref(),
            Some("sk-test-12345")
        );

        store.delete_secret(key_ref).expect("delete key");
        assert!(!store.has_secret(key_ref).expect("check deleted"));
        assert_eq!(store.get_secret(key_ref).expect("get deleted"), None);
    }
}
