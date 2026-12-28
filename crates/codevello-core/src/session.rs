//! Conversation transcripts persisted to the user's sessions directory.

use crate::clock::UtcTime;
use crate::fsutil;
use crate::redact::SecretRedactor;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{fs, io};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("invalid session id")]
    InvalidId,
    #[error("cannot write {}: {error}", path.display())]
    Write { path: PathBuf, error: io::Error },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedMessage {
    pub role: String,
    pub content: String,
    pub timestamp: UtcTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecord {
    pub id: String,
    pub workspace: String,
    pub profile: String,
    pub model: String,
    pub created_at: UtcTime,
    pub updated_at: UtcTime,
    pub messages: Vec<SavedMessage>,
}

impl SessionRecord {
    pub fn new(workspace: String, profile: String, model: String) -> Self {
        let now = UtcTime::now();
        Self {
            id: Uuid::new_v4().to_string(),
            workspace,
            profile,
            model,
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    dir: PathBuf,
    redactor: SecretRedactor,
}

impl SessionStore {
    pub fn new(dir: PathBuf, redactor: SecretRedactor) -> Self {
        Self { dir, redactor }
    }

    /// Writes the record with secrets redacted and returns the file it was saved to.
    pub fn save(&self, record: &SessionRecord) -> Result<PathBuf, SessionError> {
        // The id becomes a file name and may come from a file loaded earlier.
        let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if record.id.is_empty() || !record.id.chars().all(is_plain) {
            return Err(SessionError::InvalidId);
        }

        let mut sanitized = record.clone();
        sanitized.updated_at = UtcTime::now();
        for message in &mut sanitized.messages {
            message.content = self.redactor.redact(&message.content);
        }

        let path = self.dir.join(format!("{}.json", sanitized.id));
        match self.write(&path, &sanitized) {
            Ok(()) => Ok(path),
            Err(error) => Err(SessionError::Write { path, error }),
        }
    }

    fn write(&self, path: &Path, record: &SessionRecord) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        fsutil::write_private(path, serde_json::to_string_pretty(record)?.as_bytes())
    }

    /// Most recently updated sessions first; unreadable files are skipped.
    pub fn list_recent(&self, limit: usize) -> Vec<SessionRecord> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut sessions: Vec<SessionRecord> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| fs::read_to_string(path).ok())
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect();
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        sessions.truncate(limit);
        sessions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(text: &str) -> SessionRecord {
        let mut record = SessionRecord::new("ws".into(), "demo".into(), "model".into());
        record.messages.push(SavedMessage {
            role: "user".into(),
            content: text.into(),
            timestamp: UtcTime::now(),
        });
        record
    }

    #[test]
    fn saved_sessions_are_redacted_and_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token-12345");
        let store = SessionStore::new(dir.path().join("sessions"), redactor);

        let older = record("my key is corp-token-12345");
        let newer = record("second");
        let path = store.save(&older).unwrap();
        store.save(&newer).unwrap();
        fs::write(dir.path().join("sessions/broken.json"), "{").unwrap();
        fs::write(dir.path().join("sessions/stale.tmp"), "{}").unwrap();

        assert!(!fs::read_to_string(path).unwrap().contains("corp-token"));
        let listed = store.list_recent(10);
        assert_eq!(
            listed.iter().map(|s| &s.id).collect::<Vec<_>>(),
            [&newer.id, &older.id]
        );
        assert_eq!(listed[1].messages[0].content, "my key is [REDACTED]");
        assert_eq!(store.list_recent(1).len(), 1);
    }

    #[test]
    fn ids_that_are_not_plain_file_names_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("sessions"), SecretRedactor::new());

        for id in ["../escape", "a/b", "..", "", "C:\\x"] {
            let mut record = record("text");
            record.id = id.into();
            assert!(store.save(&record).is_err(), "{id:?}");
        }
        assert!(!dir.path().join("escape.json").exists());
    }
}
