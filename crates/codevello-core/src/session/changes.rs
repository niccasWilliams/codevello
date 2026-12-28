//! What files looked like before and after the changes of a conversation, one file per change
//! in a directory beside it.

use super::{is_plain_id, SessionError, SessionStore};
use crate::fsutil;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::SystemTime;
use std::{fs, io};

/// Both texts of one change together; a larger one is not kept.
pub const MAX_CHANGE_BYTES: usize = 2 * 1024 * 1024;
/// All changes of one conversation. Beyond it the oldest go.
const MAX_CHANGES_BYTES: u64 = 16 * 1024 * 1024;
const CHANGES_EXTENSION: &str = "changes";

/// A file before and after a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTexts {
    /// `None` for a file that did not exist.
    pub before: Option<String>,
    pub after: String,
}

impl ChangeTexts {
    pub fn bytes(&self) -> usize {
        self.before.as_deref().map_or(0, str::len) + self.after.len()
    }
}

impl SessionStore {
    fn changes_dir(&self, id: &str) -> Result<PathBuf, SessionError> {
        Ok(self.path(id)?.with_extension(CHANGES_EXTENSION))
    }

    fn change_path(&self, id: &str, change: &str) -> Result<PathBuf, SessionError> {
        if !is_plain_id(change) {
            return Err(SessionError::InvalidId);
        }
        Ok(self.changes_dir(id)?.join(format!("{change}.json")))
    }

    /// Keeps the texts of a change of the session `id`, for whoever holds a
    /// [`super::SessionClaim`] on it. Returns `false` for texts that are too large or hold what
    /// looks like a credential: shortened or redacted they would be wrong.
    pub fn keep_change(
        &self,
        id: &str,
        change: &str,
        texts: &ChangeTexts,
    ) -> Result<bool, SessionError> {
        let path = self.change_path(id, change)?;
        let dir = self.changes_dir(id)?;
        let mut kept = texts.before.iter().chain([&texts.after]);
        if texts.bytes() > MAX_CHANGE_BYTES || kept.any(|text| self.redactor.redact(text) != *text)
        {
            return Ok(false);
        }
        let write = || {
            fsutil::private_dir(&self.dir)?;
            fsutil::private_dir(&dir)?;
            fsutil::write_private(&path, &serde_json::to_vec(texts)?)
        };
        write().map_err(|error| SessionError::Write { path, error })?;
        self.drop_oldest_changes(id, MAX_CHANGES_BYTES);
        Ok(true)
    }

    /// The texts of a change, if they were kept and still are.
    pub fn change_texts(&self, id: &str, change: &str) -> Option<ChangeTexts> {
        serde_json::from_slice(&fs::read(self.change_path(id, change).ok()?).ok()?).ok()
    }

    /// The changes of the session `id` whose texts are kept.
    pub fn kept_changes(&self, id: &str) -> BTreeSet<String> {
        let files = self.change_files(id).into_iter();
        let names = files.filter_map(|(_, _, path)| Some(path.file_stem()?.to_str()?.to_owned()));
        names.collect()
    }

    /// The files of all changes with their time and size.
    fn change_files(&self, id: &str) -> Vec<(SystemTime, u64, PathBuf)> {
        let Ok(dir) = self.changes_dir(id) else {
            return Vec::new();
        };
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let files = entries.filter_map(|entry| {
            let (path, file) = (entry.path(), entry.metadata().ok()?);
            let is_change = path.extension().is_some_and(|ending| ending == "json");
            is_change.then(|| Some((file.modified().ok()?, file.len(), path)))?
        });
        files.collect()
    }

    fn drop_oldest_changes(&self, id: &str, limit: u64) {
        let mut files = self.change_files(id);
        files.sort_unstable();
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        for (_, size, path) in files {
            if total <= limit {
                break;
            }
            // One that cannot be removed is no reason to fail the change it was kept for.
            if fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
    }

    /// Removes everything kept of the changes of the session `id`.
    pub(super) fn delete_changes(&self, id: &str) -> Result<(), SessionError> {
        let path = self.changes_dir(id)?;
        match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SessionError::Write { path, error })
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SecretRedactor, SessionRecord, SessionStore};

    fn store(dir: &tempfile::TempDir) -> SessionStore {
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token-12345");
        SessionStore::new(dir.path().join("sessions"), redactor)
    }

    fn texts(before: Option<&str>, after: &str) -> ChangeTexts {
        ChangeTexts {
            before: before.map(str::to_owned),
            after: after.to_owned(),
        }
    }

    #[test]
    fn what_was_kept_is_read_back_and_goes_with_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let record = SessionRecord::new("/ws".into(), "demo".into(), "model".into());
        let id = record.id.as_str();
        store.save(&record).unwrap();
        let (new, edited) = (texts(None, "a\r\nb"), texts(Some(""), "\u{feff}c\n"));
        assert!(store.keep_change(id, "one", &new).unwrap());
        assert!(store.keep_change(id, "two", &edited).unwrap());

        assert_eq!(store.change_texts(id, "one"), Some(new));
        assert_eq!(store.change_texts(id, "two"), Some(edited));
        assert_eq!(store.change_texts(id, "three"), None);
        assert_eq!(store.change_texts(id, "../one"), None);
        assert_eq!(store.kept_changes(id).len(), 2);
        assert_eq!(store.list(None).len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(store.changes_dir(id).unwrap()), 0o700);
            assert_eq!(mode(store.change_path(id, "one").unwrap()), 0o600);
        }

        store.delete(id).unwrap();
        assert_eq!(
            fs::read_dir(dir.path().join("sessions")).unwrap().count(),
            0
        );
    }

    #[test]
    fn credentials_and_what_is_too_large_are_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let half = "x".repeat(MAX_CHANGE_BYTES / 2 + 1);
        for refused in [
            texts(Some("key: corp-token-12345"), "key: none"),
            texts(None, "key: corp-token-12345"),
            texts(Some(&half), &half),
        ] {
            assert!(!store.keep_change("chat", "one", &refused).unwrap());
        }
        assert!(store.kept_changes("chat").is_empty());
    }

    #[test]
    fn the_oldest_make_room() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let one = texts(None, &"x".repeat(1000));
        for (age, name) in [(3, "a"), (2, "b"), (1, "c")] {
            assert!(store.keep_change("chat", name, &one).unwrap());
            let path = store.change_path("chat", name).unwrap();
            let file = fs::File::options().write(true).open(path).unwrap();
            let age = std::time::Duration::from_secs(age * 60);
            file.set_modified(SystemTime::now() - age).unwrap();
        }
        store.drop_oldest_changes("chat", 2500);
        let kept: Vec<String> = store.kept_changes("chat").into_iter().collect();
        assert_eq!(kept, ["b", "c"]);
    }
}
