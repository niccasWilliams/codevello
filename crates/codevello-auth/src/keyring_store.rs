//! Credential storage behind a small trait, so tests never touch the real keychain.

#[cfg(target_os = "linux")]
mod linux;

use codevello_core::SecretRedactor;
#[cfg(not(target_os = "linux"))]
use keyring::Entry;
#[cfg(target_os = "linux")]
use linux::LinuxEntry as Entry;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A credential store operation that failed, named by what was attempted.
#[derive(Debug, thiserror::Error)]
#[error("cannot {action} '{account}' in the credential store: {error}")]
pub struct SecretStoreError {
    action: &'static str,
    account: String,
    error: keyring::Error,
}

type Result<T, E = SecretStoreError> = std::result::Result<T, E>;

pub trait SecretStore: Send + Sync {
    fn get_secret(&self, account: &str) -> Result<Option<String>>;
    fn set_secret(&self, account: &str, secret: &str) -> Result<()>;
    fn delete_secret(&self, account: &str) -> Result<()>;
}

/// The operating system's credential store: Keychain on macOS, Credential
/// Manager on Windows, and on Linux the Secret Service with the kernel keyring as
/// the fallback.
///
/// Every secret passing through is registered with the redactor.
#[derive(Clone)]
pub struct OsKeyringStore {
    service: String,
    redactor: SecretRedactor,
}

impl OsKeyringStore {
    pub fn new(service: impl Into<String>, redactor: SecretRedactor) -> Self {
        Self {
            service: service.into(),
            redactor,
        }
    }

    fn entry(&self, account: &str) -> Result<Entry> {
        Entry::new(&self.service, account).map_err(failed("open", account))
    }
}

fn failed(action: &'static str, account: &str) -> impl FnOnce(keyring::Error) -> SecretStoreError {
    let account = account.to_owned();
    move |error| SecretStoreError {
        action,
        account,
        error,
    }
}

impl SecretStore for OsKeyringStore {
    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        match self.entry(account)?.get_password() {
            Ok(secret) => {
                self.redactor.register_secret(&secret);
                Ok(Some(secret))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(failed("read", account)(error)),
        }
    }

    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        self.redactor.register_secret(secret);
        self.entry(account)?
            .set_password(secret)
            .map_err(failed("save", account))
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(failed("delete", account)(error)),
        }
    }
}

/// In-memory store for tests and sandboxes.
#[derive(Clone, Default)]
pub struct MemorySecretStore {
    entries: Arc<Mutex<HashMap<String, String>>>,
    redactor: SecretRedactor,
}

impl MemorySecretStore {
    pub fn new(redactor: SecretRedactor) -> Self {
        Self {
            redactor,
            ..Self::default()
        }
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SecretStore for MemorySecretStore {
    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let secret = self.entries().get(account).cloned();
        if let Some(secret) = &secret {
            self.redactor.register_secret(secret);
        }
        Ok(secret)
    }

    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        self.redactor.register_secret(secret);
        self.entries().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        self.entries().remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_keeps_secrets_per_account_and_teaches_the_redactor() {
        let redactor = SecretRedactor::new();
        let store = MemorySecretStore::new(redactor.clone());

        assert_eq!(store.get_secret("profile:team").unwrap(), None);
        store
            .set_secret("profile:team", "corp-token-12345")
            .unwrap();
        assert_eq!(
            store.get_secret("profile:team").unwrap().as_deref(),
            Some("corp-token-12345")
        );
        assert_eq!(store.get_secret("profile:other").unwrap(), None);
        assert_eq!(redactor.redact("key=corp-token-12345"), "key=[REDACTED]");

        store.delete_secret("profile:team").unwrap();
        store.delete_secret("profile:team").unwrap();
        assert_eq!(store.get_secret("profile:team").unwrap(), None);
    }
}
