//! `workbench.json` in the user's configuration directory: what the user said about folders.
//!
//! ```json
//! { "version": 1, "folders": { "/home/me/work": { "environment": { "internet": "no" } } } }
//! ```
//!
//! Several windows write it, and other parts of the workbench keep their own fields in it. So a
//! save reads the file again under a lock, changes one entry and leaves the rest as it is.

use crate::Error;
use codevello_core::fsutil::{self, private_dir, write_private};
use codevello_gitlab::source::read_text;
use serde_json::{json, Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PRIVATE_FILE: &str = "workbench.json";
/// The form of the file this program writes. A larger number was written by a newer one.
pub(crate) const FORM: u64 = 1;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

/// Why the file does not count, or cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Not the JSON it should be. Kept beside the new file when something is saved.
    Broken,
    /// Written by a newer program: read as far as it is understood, never written.
    Newer,
    /// It is there but cannot be read.
    Unreadable,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Private {
    pub path: PathBuf,
    pub(crate) document: Map<String, Value>,
    pub trouble: Option<Trouble>,
}

impl Private {
    pub fn read(config_dir: &Path) -> Self {
        let path = config_dir.join(PRIVATE_FILE);
        let (document, trouble) = match read_text(&path, MAX_BYTES) {
            None if fs::symlink_metadata(&path).is_ok() => (Map::new(), Some(Trouble::Unreadable)),
            None => (Map::new(), None),
            Some(text) => parse(&text),
        };
        Self {
            path,
            document,
            trouble,
        }
    }

    /// What is written for each folder.
    pub(crate) fn folders(&self) -> impl Iterator<Item = (&String, &Value)> {
        let folders = self.document.get("folders").and_then(Value::as_object);
        folders.into_iter().flatten()
    }

    pub(crate) fn folder(&self, key: &str) -> Option<&Value> {
        self.document.get("folders")?.get(key)
    }

    /// The folder as it really is, and the key it has in the file or will get.
    pub(crate) fn entry_of(&self, folder: &Path) -> Result<(PathBuf, String), Error> {
        if !folder.is_absolute() {
            return Err(Error::Invalid(
                "`folder` must be an absolute path.".to_owned(),
            ));
        }
        let real = dunce::canonicalize(folder)
            .ok()
            .filter(|real| real.is_dir());
        let Some(folder) = real else {
            let folder = folder.display();
            return Err(Error::Invalid(format!("There is no folder {folder}.")));
        };
        // An entry somebody wrote by hand may name the same folder in another way.
        let same = |key: &&String| dunce::canonicalize(key).is_ok_and(|known| known == folder);
        let known = self.folders().map(|(key, _)| key).find(same).cloned();
        let key = known.unwrap_or_else(|| folder.to_string_lossy().into_owned());
        Ok((folder, key))
    }

    /// What a save will do to a file that is damaged.
    pub(crate) fn broken_warning(&self) -> Option<String> {
        let path = self.path.display();
        (self.trouble == Some(Trouble::Broken)).then(|| format!("{path} is damaged. A new file is started, and the damaged one is kept beside it with `.broken` in its name."))
    }

    /// Why nothing can be saved, in words.
    pub fn blocked(&self) -> Option<String> {
        let path = self.path.display();
        match self.trouble? {
            Trouble::Broken => None,
            Trouble::Newer => Some(format!(
                "{path} was written by a newer version of Codevello. Update this one to change it."
            )),
            Trouble::Unreadable => Some(format!(
                "{path} cannot be read. Check its size and access rights."
            )),
        }
    }
}

/// Reads one of the two files of the workbench, which both carry `version`.
pub(crate) fn parse(text: &str) -> (Map<String, Value>, Option<Trouble>) {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return (Map::new(), None);
    }
    let Ok(Value::Object(document)) = serde_json::from_str(text) else {
        return (Map::new(), Some(Trouble::Broken));
    };
    let form = document.get("version");
    let folders = document.get("folders");
    if form.is_some_and(|form| !form.is_u64()) || folders.is_some_and(|all| !all.is_object()) {
        return (Map::new(), Some(Trouble::Broken));
    }
    let is_newer = form.and_then(Value::as_u64).is_some_and(|form| form > FORM);
    (document, is_newer.then_some(Trouble::Newer))
}

pub(crate) fn text_of(mut document: Map<String, Value>) -> String {
    document.insert("version".to_owned(), json!(FORM));
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_default();
    text.push('\n');
    text
}

/// Changes the entry of one folder, as it is in the file at that moment. Returns where a broken
/// file was kept.
pub(crate) fn update(
    config_dir: &Path,
    folder: &str,
    change: impl FnOnce(&mut Map<String, Value>) -> Result<(), Error>,
) -> Result<Option<PathBuf>, Error> {
    let path = config_dir.join(PRIVATE_FILE);
    let failed = |doing| {
        let path = path.clone();
        move |error| Error::File { doing, path, error }
    };
    private_dir(config_dir).map_err(failed("write"))?;
    let _lock = fsutil::lock(
        &path.with_file_name(format!("{PRIVATE_FILE}.lock")),
        LOCK_PATIENCE,
    )
    .map_err(failed("lock"))?;
    let private = Private::read(config_dir);
    if let Some(why) = private.blocked() {
        return Err(Error::Blocked(why));
    }
    let kept = match private.trouble {
        Some(Trouble::Broken) => Some(keep(&path).map_err(failed("copy"))?),
        _ => None,
    };
    let mut document = private.document;
    let folders = document.entry("folders").or_insert_with(|| json!({}));
    if let Some(folders) = folders.as_object_mut() {
        let mut entry = match folders.remove(folder) {
            Some(Value::Object(entry)) => entry,
            _ => Map::new(),
        };
        change(&mut entry)?;
        if !entry.is_empty() {
            folders.insert(folder.to_owned(), Value::Object(entry));
        }
    }
    // Some keep their configuration elsewhere and link to it.
    let target = dunce::canonicalize(&path).unwrap_or_else(|_| path.clone());
    write_private(&target, text_of(document).as_bytes()).map_err(failed("write"))?;
    Ok(kept)
}

/// Copies a broken file to a name that is still free.
fn keep(path: &Path) -> io::Result<PathBuf> {
    let content = fs::read(path)?;
    for number in 1..1000 {
        let copy = path.with_file_name(format!("{PRIVATE_FILE}.broken-{number}"));
        if copy.symlink_metadata().is_ok() {
            if fs::read(&copy).is_ok_and(|known| known == content) {
                return Ok(copy);
            }
            continue;
        }
        write_private(&copy, &content)?;
        return Ok(copy);
    }
    Err(io::Error::other("there are too many broken copies already"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(dir: &Path, folder: &str, key: &str) -> Result<Option<PathBuf>, Error> {
        update(dir, folder, |entry| {
            entry.insert(key.to_owned(), json!(true));
            Ok(())
        })
    }

    #[test]
    fn a_save_keeps_what_others_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PRIVATE_FILE);
        let text = r#"{"version":1,"later":[1],"folders":{"/a":{"strategy":{"kind":"trunk"}}}}"#;
        fs::write(&path, text).unwrap();
        assert_eq!(set(dir.path(), "/a", "environment").unwrap(), None);
        let private = Private::read(dir.path());
        assert_eq!(private.document["later"], json!([1]));
        assert_eq!(private.folder("/a").unwrap()["strategy"]["kind"], "trunk");
        assert_eq!(private.folder("/a").unwrap()["environment"], true);
    }

    #[test]
    fn a_broken_file_is_kept_and_a_newer_one_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PRIVATE_FILE);
        for broken in ["{ \"folders\": {", "[]", r#"{"folders": []}"#] {
            fs::write(&path, broken).unwrap();
            assert_eq!(Private::read(dir.path()).trouble, Some(Trouble::Broken));
            let kept = set(dir.path(), "/a", "x").unwrap().unwrap();
            assert_eq!(fs::read_to_string(kept).unwrap(), broken);
            assert!(Private::read(dir.path()).folder("/a").is_some());
        }
        let newer = r#"{"version": 2, "folders": {}}"#;
        fs::write(&path, newer).unwrap();
        assert!(matches!(set(dir.path(), "/a", "x"), Err(Error::Blocked(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    }

    #[test]
    fn many_writers_lose_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let dir = dir.path();
                scope.spawn(move || {
                    for turn in 0..5 {
                        set(dir, &format!("/{writer}/{turn}"), "x").unwrap();
                    }
                });
            }
        });
        assert_eq!(Private::read(dir.path()).folders().count(), 40);
    }
}
