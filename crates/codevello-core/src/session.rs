//! Conversations persisted to the user's sessions directory, one file each.

use crate::clock::UtcTime;
use crate::fsutil;
use crate::image::Image;
use crate::policy::PermissionMode;
use crate::redact::SecretRedactor;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::{fs, io};
use uuid::Uuid;

mod changes;
mod images;

pub use changes::{ChangeTexts, MAX_CHANGE_BYTES};

/// Conversations kept across all projects. Saving another one removes those that were not
/// written to for the longest time.
pub const MAX_SESSIONS: usize = 200;

const MAX_TITLE_CHARS: usize = 60;
const RECORD_EXTENSION: &str = "json";
const LOCK_EXTENSION: &str = "lock";

pub const ROLE_USER: &str = "user";
pub const ROLE_ASSISTANT: &str = "assistant";

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("invalid session id")]
    InvalidId,
    #[error("there is no such saved conversation")]
    NotFound,
    #[error("this conversation belongs to another project: {0}")]
    OtherWorkspace(String),
    #[error("this conversation is open in another window")]
    InUse,
    #[error("the saved conversation {} is damaged and cannot be opened: {reason}", path.display())]
    Damaged { path: PathBuf, reason: String },
    #[error("cannot read {}: {error}", path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("cannot write {}: {error}", path.display())]
    Write { path: PathBuf, error: io::Error },
}

/// One entry of a conversation as the user saw it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedMessage {
    /// [`ROLE_USER`], [`ROLE_ASSISTANT`] or a name of the front end that wrote it. A reader
    /// skips a role it does not know.
    pub role: String,
    pub content: String,
    pub timestamp: UtcTime,
    /// The call this entry is about, for a tool call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<SavedToolCall>,
    /// Addresses of what the user attached to the message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// Images attached to the message, kept beside the conversation by
    /// [`SessionStore::keep_image`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
}

impl SavedMessage {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_owned(),
            content: content.into(),
            timestamp: UtcTime::now(),
            tool: None,
            attachments: Vec::new(),
            images: Vec::new(),
        }
    }
}

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedToolStatus {
    /// Not ended when the file was written. Read back, nothing runs any more: the call was
    /// cancelled with the program.
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// A tool call in a saved conversation: what it was and how it ended, never an approval.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedToolCall {
    pub name: String,
    pub title: String,
    pub status: SavedToolStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<SavedChange>,
    /// What a question to the user asked and what was answered. The title and the outcome
    /// of the call hold only the beginning of each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<SavedQuestion>,
}

/// A question the model put to the user, in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuestion {
    pub question: String,
    /// The user's answer. Missing where the question was declined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// The size of a file change. What the file held before and after is kept beside the
/// conversation, see [`SessionStore::keep_change`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedChange {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    /// Names the change in its conversation. Missing where its texts cannot be had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The user took it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<PermissionMode>,
    /// The conversation as the model is sent it, which differs from `messages` once it was
    /// compacted. Only the agent reads it; a file without it has the messages to go by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Value>,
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
            mode: None,
            history: None,
        }
    }
}

/// The first line of the first of the user's texts that says something, shortened.
fn title(mut texts: impl Iterator<Item = String>) -> Option<String> {
    // Characters that hide or reorder text have no place in a list to choose from.
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    let clean = |line: &str| {
        let line = line.replace(hidden, "").replace(char::is_control, " ");
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let line = texts.find_map(|text| text.lines().map(clean).find(|line| !line.is_empty()))?;
    if line.chars().count() <= MAX_TITLE_CHARS {
        return Some(line);
    }
    let kept: String = line.chars().take(MAX_TITLE_CHARS - 1).collect();
    let whole_words = kept.rsplit_once(' ').map(|(words, _)| words);
    // One endless word, such as an address, is cut where it stands.
    let kept = whole_words.filter(|words| words.chars().count() > MAX_TITLE_CHARS / 2);
    let kept = kept.map_or_else(
        || line.chars().take(MAX_TITLE_CHARS - 1).collect(),
        str::to_owned,
    );
    Some(format!("{kept}…"))
}

/// What a list of conversations shows of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub workspace: String,
    pub title: Option<String>,
    pub updated_at: UtcTime,
}

/// The part of a record a summary needs, so that listing does not build whole histories.
#[derive(Deserialize)]
struct RecordHead {
    id: String,
    workspace: String,
    updated_at: UtcTime,
    messages: Vec<MessageHead>,
}

#[derive(Deserialize)]
struct MessageHead {
    role: String,
    content: String,
}

/// The right to write one conversation, held by one process at a time and given back when
/// this is dropped or the process ends, however it ends.
#[derive(Debug)]
pub struct SessionClaim {
    /// Locked for as long as it is open.
    _lock: File,
}

/// Whether an id is safe as the name of a file.
fn is_plain_id(id: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !id.is_empty() && id.len() <= 100 && id.chars().all(is_plain)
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

    /// The file of a session. An id becomes a file name and may come from an editor or a file.
    fn path(&self, id: &str) -> Result<PathBuf, SessionError> {
        if !is_plain_id(id) {
            return Err(SessionError::InvalidId);
        }
        Ok(self.dir.join(format!("{id}.{RECORD_EXTENSION}")))
    }

    /// Reserves a session for this process. The lock is on a file of its own, because the
    /// record is replaced with every save. That file stays until the session is deleted:
    /// removed earlier, two processes could each lock a different one.
    pub fn claim(&self, id: &str) -> Result<SessionClaim, SessionError> {
        let path = self.path(id)?.with_extension(LOCK_EXTENSION);
        let failed = |error| SessionError::Write {
            path: path.clone(),
            error,
        };
        fsutil::private_dir(&self.dir).map_err(failed)?;
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let lock = options.open(&path).map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => Ok(SessionClaim { _lock: lock }),
            Err(TryLockError::WouldBlock) => Err(SessionError::InUse),
            Err(TryLockError::Error(error)) => Err(failed(error)),
        }
    }

    /// Writes the record with secrets redacted and returns the file it was saved to. Whoever
    /// loaded the record needs a [`SessionClaim`] on it, or it may overwrite another window.
    pub fn save(&self, record: &SessionRecord) -> Result<PathBuf, SessionError> {
        let path = self.path(&record.id)?;
        let mut sanitized = record.clone();
        sanitized.updated_at = UtcTime::now();
        self.redact(&mut sanitized);

        let is_new = !path.exists();
        match self.write(&path, &sanitized) {
            Ok(()) => {
                if is_new {
                    self.prune(MAX_SESSIONS);
                }
                Ok(path)
            }
            Err(error) => Err(SessionError::Write { path, error }),
        }
    }

    fn redact(&self, record: &mut SessionRecord) {
        let scrub = |text: &mut String| *text = self.redactor.redact(text);
        for message in &mut record.messages {
            scrub(&mut message.content);
            message.attachments.iter_mut().for_each(scrub);
            let names = message.images.iter_mut();
            names
                .filter_map(|image| image.name.as_mut())
                .for_each(scrub);
            if let Some(tool) = &mut message.tool {
                scrub(&mut tool.title);
                tool.change
                    .iter_mut()
                    .for_each(|change| scrub(&mut change.path));
                if let Some(asked) = &mut tool.asked {
                    scrub(&mut asked.question);
                    asked.answer.iter_mut().for_each(scrub);
                }
            }
        }
        if let Some(history) = &mut record.history {
            self.redactor.redact_json(history);
        }
    }

    /// The title a list shows for `record`: what the user wrote first. `None` while there is
    /// nothing. Redacted before it is shortened, so that no part of a secret is left.
    pub fn title(&self, record: &SessionRecord) -> Option<String> {
        let messages = record.messages.iter();
        let written = messages.filter(|message| message.role == ROLE_USER);
        title(written.map(|message| self.redactor.redact(&message.content)))
    }

    fn write(&self, path: &Path, record: &SessionRecord) -> io::Result<()> {
        fsutil::private_dir(&self.dir)?;
        fsutil::write_private(path, serde_json::to_string_pretty(record)?.as_bytes())
    }

    /// Whether a session was saved, readable or not.
    pub fn contains(&self, id: &str) -> Result<bool, SessionError> {
        Ok(self.path(id)?.exists())
    }

    /// The error for a session whose [`SessionRecord::history`] its owner cannot read.
    pub fn damaged(&self, id: &str, reason: &dyn std::fmt::Display) -> SessionError {
        self.path(id).map_or_else(
            |error| error,
            |path| SessionError::Damaged {
                path,
                reason: reason.to_string(),
            },
        )
    }

    /// Reads the session `id` of the project at `workspace`; one of another project is refused.
    pub fn load(&self, id: &str, workspace: &Path) -> Result<SessionRecord, SessionError> {
        let path = self.path(id)?;
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(SessionError::NotFound)
            }
            Err(error) => return Err(SessionError::Read { path, error }),
        };
        let record: SessionRecord =
            serde_json::from_slice(&raw).map_err(|error| self.damaged(id, &error))?;
        if record.id != id {
            return Err(self.damaged(id, &"it carries the id of another one"));
        }
        if record.workspace != workspace.display().to_string() {
            return Err(SessionError::OtherWorkspace(record.workspace));
        }
        Ok(record)
    }

    /// Removes a session for good. One that does not exist is what the caller wanted; one
    /// that is open elsewhere stays.
    pub fn delete(&self, id: &str) -> Result<(), SessionError> {
        let path = self.path(id)?;
        if !path.exists() {
            return Ok(());
        }
        // Held to the end, so that nobody else can write the session while it goes.
        let _claim = self.claim(id)?;
        // First, so that a failure leaves a conversation that can be deleted once more.
        self.delete_changes(id)?;
        self.delete_images(id)?;
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(SessionError::Write { path, error })
            }
            _ => {}
        }
        // Left behind it would only be an empty file.
        let _ = fs::remove_file(path.with_extension(LOCK_EXTENSION));
        Ok(())
    }

    /// The ids of all saved sessions with their files.
    fn files(&self) -> Vec<(String, PathBuf)> {
        let entries = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let records = entries.filter_map(|entry| {
            let path = entry.path();
            let is_record = path.extension().is_some_and(|ext| ext == RECORD_EXTENSION);
            let id = path.file_stem()?.to_str()?.to_owned();
            (is_record && self.path(&id).is_ok()).then_some((id, path))
        });
        records.collect()
    }

    /// The saved sessions of `workspace`, or of every project, most recently updated first.
    /// Files that cannot be read are left out.
    pub fn list(&self, workspace: Option<&Path>) -> Vec<SessionSummary> {
        let workspace = workspace.map(|path| path.display().to_string());
        let heads = self.files().into_iter().filter_map(|(id, path)| {
            let head: RecordHead = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            (head.id == id).then_some(head)
        });
        let mut sessions: Vec<SessionSummary> = heads
            .filter(|head| workspace.as_ref().is_none_or(|at| head.workspace == *at))
            .map(|head| {
                let messages = head.messages.into_iter();
                let written = messages.filter(|message| message.role == ROLE_USER);
                SessionSummary {
                    title: title(written.map(|message| message.content)),
                    id: head.id,
                    workspace: head.workspace,
                    updated_at: head.updated_at,
                }
            })
            .collect();
        sessions.sort_by(|a, b| (b.updated_at, &b.id).cmp(&(a.updated_at, &a.id)));
        sessions
    }

    /// Removes the sessions written longest ago until `keep` are left. One that is open
    /// somewhere stays, and a file that cannot be removed is no reason to fail a save.
    fn prune(&self, keep: usize) {
        let written = |(id, path): (String, PathBuf)| {
            let modified = fs::metadata(&path).and_then(|file| file.modified()).ok()?;
            Some(Reverse((modified, id, path)))
        };
        let newest_first: BTreeSet<_> = self.files().into_iter().filter_map(written).collect();
        for Reverse((_, id, _)) in newest_first.into_iter().skip(keep) {
            let _ = self.delete(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn record(text: &str) -> SessionRecord {
        let mut record = SessionRecord::new("/ws".into(), "demo".into(), "model".into());
        record.messages.push(SavedMessage::new(ROLE_USER, text));
        record
    }

    fn store(dir: &tempfile::TempDir) -> SessionStore {
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token-12345");
        SessionStore::new(dir.path().join("sessions"), redactor)
    }

    const WORKSPACE: &str = "/ws";

    #[test]
    fn saved_sessions_are_listed_newest_first_by_project_and_broken_files_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        assert_eq!(store.list(None), []);
        let (older, newer) = (record("first"), record("second"));
        let elsewhere = SessionRecord {
            workspace: "/other".into(),
            ..record("third")
        };
        for record in [&older, &newer, &elsewhere] {
            store.save(record).unwrap();
        }
        fs::write(dir.path().join("sessions/broken.json"), "{").unwrap();
        fs::write(dir.path().join("sessions/stale.tmp"), "{}").unwrap();

        let ids = |workspace: Option<&str>| -> Vec<String> {
            let listed = store.list(workspace.map(Path::new));
            listed.into_iter().map(|session| session.id).collect()
        };
        assert_eq!(ids(Some(WORKSPACE)), [&*newer.id, &*older.id]);
        assert_eq!(ids(None), [&*elsewhere.id, &*newer.id, &*older.id]);
        assert_eq!(ids(Some("/w")), [] as [&str; 0]);
        assert_eq!(store.list(None)[2].title.as_deref(), Some("first"));
    }

    #[test]
    fn no_part_of_a_saved_session_holds_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let secret = "corp-token-12345";
        let mut record = record(&format!("my key is {secret}"));
        let mut call = SavedMessage::new("tool", secret);
        call.attachments.push(format!("file:///{secret}"));
        call.tool = Some(SavedToolCall {
            name: "run_shell".into(),
            title: format!("$ curl -H {secret}"),
            status: SavedToolStatus::Completed,
            duration_ms: Some(3),
            change: None,
            asked: Some(SavedQuestion {
                question: format!("Is {secret} the key?"),
                answer: Some(format!("yes, {secret}")),
            }),
        });
        record.messages.push(call);
        record.history = Some(serde_json::json!({ "messages": [{ "content": secret }] }));

        let path = store.save(&record).unwrap();

        assert!(!fs::read_to_string(path).unwrap().contains("corp-token"));
        let loaded = store.load(&record.id, Path::new(WORKSPACE)).unwrap();
        assert_eq!(loaded.messages[0].content, "my key is [REDACTED]");
        assert_eq!(
            loaded.history.unwrap()["messages"][0]["content"],
            "[REDACTED]"
        );
    }

    /// As version 0.1.0 wrote it.
    #[test]
    fn a_file_of_the_first_release_is_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        fs::create_dir(dir.path().join("sessions")).unwrap();
        let id = "0b8b4bfa-8c0e-4d0c-9d0f-3a3c5a0e7f11";
        let old = format!(
            r#"{{
  "id": "{id}",
  "workspace": "/ws",
  "profile": "demo",
  "model": "demo-model",
  "created_at": "2026-12-25T09:08:07.123456789Z",
  "updated_at": "2026-12-25T09:10:00Z",
  "messages": [
    {{ "role": "user", "content": "hello", "timestamp": "2026-12-25T09:08:07Z" }}
  ]
}}"#
        );
        fs::write(dir.path().join(format!("sessions/{id}.json")), old).unwrap();

        let loaded = store.load(id, Path::new(WORKSPACE)).unwrap();

        assert_eq!(loaded.messages[0].content, "hello");
        assert!(loaded.history.is_none() && loaded.mode.is_none());
        assert_eq!(store.list(None)[0].title.as_deref(), Some("hello"));
    }

    /// As version 0.2.1 wrote it, in the mode that is gone since.
    #[test]
    fn a_file_with_the_retired_mode_is_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        fs::create_dir(dir.path().join("sessions")).unwrap();
        let id = "5d1f0c1e-6a53-4b0e-8a39-6d5a1a5f9c02";
        let old = serde_json::json!({
            "id": id, "workspace": "/ws", "profile": "demo", "model": "demo-model",
            "created_at": "2026-12-27T09:08:07Z", "updated_at": "2026-12-27T09:10:00Z",
            "mode": "auto_edit",
            "messages": [
                { "role": "user", "content": "fix it", "timestamp": "2026-12-27T09:08:07Z",
                  "attachments": ["file:///c%3A/ws/a.rs"] },
                { "role": "tool", "content": "Edited", "timestamp": "2026-12-27T09:08:09Z",
                  "tool": { "name": "edit_file", "title": "Edit a.rs", "status": "completed",
                            "duration_ms": 3,
                            "change": { "path": "a.rs", "additions": 1, "deletions": 0, "id": "x" } } },
            ],
            "history": { "messages": [{ "role": "user", "content": "fix it" }],
                         "used_tokens": 7, "counted_messages": 1 },
        });
        fs::write(
            dir.path().join(format!("sessions/{id}.json")),
            old.to_string(),
        )
        .unwrap();

        let loaded = store.load(id, Path::new(WORKSPACE)).unwrap();
        assert_eq!(loaded.mode, Some(PermissionMode::AskOnWrite));
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.history.unwrap(), old["history"]);
        assert_eq!(store.list(None).len(), 1);
    }

    #[test]
    fn ids_that_are_not_plain_file_names_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        fs::write(dir.path().join("escape.json"), "{}").unwrap();

        for id in ["../escape", "a/b", "..", "", "C:\\x", "a.b", "nul\0"] {
            let mut record = record("text");
            record.id = id.into();
            let outcomes = [
                store.save(&record).err(),
                store.load(id, Path::new(WORKSPACE)).err(),
                store.claim(id).err(),
                store.delete(id).err(),
            ];
            for outcome in outcomes {
                assert!(matches!(outcome, Some(SessionError::InvalidId)), "{id:?}");
            }
        }
        assert!(dir.path().join("escape.json").exists());
        assert!(!dir.path().join("sessions").exists());
    }

    #[test]
    fn what_cannot_be_loaded_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let saved = record("text");
        let path = store.save(&saved).unwrap();
        let load = |id: &str, at: &str| store.load(id, Path::new(at)).unwrap_err();

        assert!(matches!(load("missing", WORKSPACE), SessionError::NotFound));
        assert!(
            matches!(load(&saved.id, "/other"), SessionError::OtherWorkspace(at) if at == "/ws")
        );

        fs::copy(&path, path.with_file_name("copy.json")).unwrap();
        let copied = load("copy", WORKSPACE);
        assert!(matches!(copied, SessionError::Damaged { .. }), "{copied}");

        let whole = fs::read(&path).unwrap();
        for broken in [&whole[..whole.len() / 2], b"", b"\xff\xfe", b"[]"] {
            fs::write(&path, broken).unwrap();
            let error = load(&saved.id, WORKSPACE);
            assert!(matches!(error, SessionError::Damaged { .. }), "{error}");
            assert!(error.to_string().contains("is damaged"), "{error}");
        }
    }

    #[test]
    fn a_session_has_one_owner_at_a_time_and_is_only_deleted_by_it() {
        let dir = tempfile::tempdir().unwrap();
        let (here, there) = (store(&dir), store(&dir));
        let saved = record("text");
        here.save(&saved).unwrap();

        let claim = here.claim(&saved.id).unwrap();
        assert!(matches!(there.claim(&saved.id), Err(SessionError::InUse)));
        assert!(matches!(there.delete(&saved.id), Err(SessionError::InUse)));
        assert!(there.contains(&saved.id).unwrap());
        drop(claim);

        there.delete(&saved.id).unwrap();
        there.delete(&saved.id).unwrap();
        assert!(!here.contains(&saved.id).unwrap());
        let left = fs::read_dir(dir.path().join("sessions")).unwrap().count();
        assert_eq!(left, 0, "the lock file goes with the session");
    }

    #[test]
    fn the_oldest_sessions_make_room_unless_they_are_open() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let saved: Vec<SessionRecord> = (0..5).map(|n| record(&n.to_string())).collect();
        for (age, record) in (1..).zip(&saved) {
            let path = store.save(record).unwrap();
            let written = SystemTime::now() - Duration::from_secs(age * 60);
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(written).unwrap();
        }
        let _open = store.claim(&saved[4].id).unwrap();

        store.prune(2);

        let kept = |record: &SessionRecord| store.contains(&record.id).unwrap();
        let kept: Vec<bool> = saved.iter().map(kept).collect();
        assert_eq!(kept, [true, true, false, false, true]);
    }

    #[test]
    fn the_title_is_the_first_line_the_user_wrote() {
        let store = store(&tempfile::tempdir().unwrap());
        let long = "Please rename the function that reads the configuration file everywhere";
        // (first message, title)
        let cases = [
            ("Fix the build", Some("Fix the build")),
            ("\n  Fix\tthe   build \nand more", Some("Fix the build")),
            ("a\u{1b}[31m\u{202e}b", Some("a [31mb")),
            (
                long,
                Some("Please rename the function that reads the configuration…"),
            ),
            ("use corp-token-12345", Some("use [REDACTED]")),
            ("  \n ", None),
        ];
        for (text, expected) in cases {
            let title = store.title(&record(text));
            assert_eq!(title.as_deref(), expected, "{text:?}");
        }
        let endless = store.title(&record(&"x".repeat(200))).unwrap();
        assert_eq!(endless.chars().count(), MAX_TITLE_CHARS);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_look_into_the_directory() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        fs::create_dir(&sessions).unwrap();
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o755)).unwrap();
        let store = store(&dir);
        let saved = record("text");

        let path = store.save(&saved).unwrap();
        let _claim = store.claim(&saved.id).unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&sessions), 0o700);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&path.with_extension("lock")), 0o600);
    }
}
