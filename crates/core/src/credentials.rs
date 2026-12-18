//! Credential storage abstraction. Secrets live only in the OS credential store (Windows
//! Credential Manager, macOS Keychain, Linux Secret Service); config files only reference a
//! credential key *name*. An in-memory store exists for tests.

use crate::error::CoreError;
use std::collections::HashMap;
use std::sync::Mutex;

pub const SERVICE_NAME: &str = "HiveRoute";

pub trait CredentialStore: Send + Sync {
    fn set(&self, key: &str, secret: &str) -> Result<(), CoreError>;
    fn get(&self, key: &str) -> Result<Option<String>, CoreError>;
    fn delete(&self, key: &str) -> Result<(), CoreError>;
}

/// Process-local credential store for tests only. Never persisted to disk.
#[derive(Default)]
pub struct MemoryCredentialStore {
    values: Mutex<HashMap<String, String>>,
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn set(&self, key: &str, secret: &str) -> Result<(), CoreError> {
        if key.trim().is_empty() {
            return Err(CoreError::Invalid(
                "credential key must not be empty".into(),
            ));
        }
        self.values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.to_string(), secret.to_string());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, CoreError> {
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned())
    }

    fn delete(&self, key: &str) -> Result<(), CoreError> {
        self.values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(key);
        Ok(())
    }
}

#[cfg(any(windows, target_os = "macos", unix))]
mod os_impl {
    use super::*;

    /// OS credential store backed by the `keyring` crate. Never writes plaintext to the repo.
    #[derive(Default)]
    pub struct OsCredentialStore;

    impl OsCredentialStore {
        pub fn new() -> Self {
            Self
        }

        fn entry(key: &str) -> Result<keyring::Entry, CoreError> {
            if key.trim().is_empty() {
                return Err(CoreError::Invalid(
                    "credential key must not be empty".into(),
                ));
            }
            keyring::Entry::new(SERVICE_NAME, key)
                .map_err(|e| CoreError::Invalid(format!("credential store unavailable: {e}")))
        }
    }

    impl CredentialStore for OsCredentialStore {
        fn set(&self, key: &str, secret: &str) -> Result<(), CoreError> {
            Self::entry(key)?
                .set_password(secret)
                .map_err(|e| CoreError::Invalid(format!("failed to store credential {key}: {e}")))
        }

        fn get(&self, key: &str) -> Result<Option<String>, CoreError> {
            match Self::entry(key)?.get_password() {
                Ok(secret) => Ok(Some(secret)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(CoreError::Invalid(format!(
                    "failed to read credential {key}: {e}"
                ))),
            }
        }

        fn delete(&self, key: &str) -> Result<(), CoreError> {
            match Self::entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(CoreError::Invalid(format!(
                    "failed to delete credential {key}: {e}"
                ))),
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos", unix))]
pub use os_impl::OsCredentialStore;

/// Mask every secret value configured in an arbitrary string before logging/auditing it.
pub fn redact_config_secrets(config_toml: &str) -> String {
    // Config never holds raw keys (only credential_key names); this is a belt-and-braces guard for
    // accidental `api_key = "..."` lines in hand-edited files.
    let mut out = String::new();
    for line in config_toml.lines() {
        let trimmed = line.trim_start();
        let lower = trimmed.to_ascii_lowercase();
        if (lower.starts_with("api_key")
            || lower.starts_with("apikey")
            || lower.starts_with("token")
            || lower.starts_with("secret"))
            && trimmed.contains('=')
        {
            if let Some(eq) = line.find('=') {
                out.push_str(&line[..=eq]);
                out.push_str(" \"[REDACTED]\"\n");
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}
