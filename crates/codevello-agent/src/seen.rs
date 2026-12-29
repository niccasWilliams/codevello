//! What the model has last seen of each file. Whoever replaces a whole file writes what he
//! remembers of it, so a change somebody else made meanwhile, such as another chat, would go
//! without a word.

use codevello_tools::FileChange;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(crate) struct SeenFiles(Mutex<HashMap<PathBuf, u64>>);

fn fingerprint(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl SeenFiles {
    fn all(&self) -> MutexGuard<'_, HashMap<PathBuf, u64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note(&self, path: &Path, text: &str) {
        self.all().insert(path.to_owned(), fingerprint(text));
    }

    pub(crate) fn clear(&self) {
        self.all().clear();
    }

    /// Whether the file held `text` when the model saw it last; `None` if it never did.
    fn is_known(&self, path: &Path, text: &str) -> Option<bool> {
        let seen = self.all().get(path).copied();
        seen.map(|seen| seen == fingerprint(text))
    }

    /// Why a file may not be replaced as a whole, for the model. `unasked` says that nobody is
    /// going to look at the difference first.
    pub(crate) fn objection(&self, change: &FileChange, unasked: bool) -> Option<&'static str> {
        let before = change.before.as_deref().filter(|text| !text.is_empty())?;
        match self.is_known(&change.absolute_path, before) {
            Some(true) => None,
            Some(false) => Some(
                "was changed by somebody else since you last saw it, so it was not replaced. Read \
                 it again and keep what is new in it.",
            ),
            None => unasked.then_some(
                "exists already and you have not read it in this chat, so it was not replaced. \
                 Read it first and keep what is to stay.",
            ),
        }
    }

    /// Notes a change that was made. Where the rest of the file was not known before, it still
    /// is not, unless the change replaced all of it.
    pub(crate) fn changed(&self, change: &FileChange, replaced: bool) {
        let before = change.before.as_deref();
        let is_known = before.is_none_or(|text| {
            replaced || self.is_known(&change.absolute_path, text) == Some(true)
        });
        if is_known {
            self.note(&change.absolute_path, &change.after);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(before: Option<&str>, after: &str) -> FileChange {
        FileChange {
            absolute_path: PathBuf::from("a.txt"),
            before: before.map(str::to_owned),
            after: after.to_owned(),
        }
    }

    #[test]
    fn a_file_is_replaced_only_as_it_was_seen() {
        let (seen, path) = (SeenFiles::default(), Path::new("a.txt"));
        assert!(seen.objection(&change(None, "x"), true).is_none());
        assert!(seen.objection(&change(Some(""), "x"), true).is_none());
        assert!(seen.objection(&change(Some("one"), "x"), true).is_some());
        assert!(seen.objection(&change(Some("one"), "x"), false).is_none());

        seen.note(path, "one");
        assert!(seen.objection(&change(Some("one"), "x"), true).is_none());
        for unasked in [true, false] {
            let other = change(Some("one, two"), "x");
            assert!(seen.objection(&other, unasked).is_some());
        }
        // A place in it was changed, and what somebody else wrote beside it was never seen.
        seen.changed(&change(Some("one, two"), "1, two"), false);
        assert!(seen.objection(&change(Some("1, two"), "x"), true).is_some());
        seen.changed(&change(Some("1, two"), "1"), true);
        seen.changed(&change(Some("1"), "2"), false);
        assert!(seen.objection(&change(Some("2"), "x"), true).is_none());
    }
}
