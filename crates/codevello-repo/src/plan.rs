//! A change that was looked at and not made yet.

use crate::Error;
use codevello_core::fsutil::put_in_place;
use codevello_gitlab::source::read_text;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Larger files are none a person keeps versions in.
pub(crate) const MAX_EDITED_BYTES: u64 = 4 * 1024 * 1024;

pub struct Step {
    pub text: String,
    /// The lines or the file it comes down to.
    pub detail: Option<String>,
}

type Work = Box<dyn FnOnce() -> Result<String, Error> + Send>;

pub struct Plan {
    pub title: String,
    pub steps: Vec<Step>,
    pub warnings: Vec<String>,
    /// Why it cannot be done now.
    pub blocked: Option<String>,
    pub undo: Option<String>,
    pub button: String,
    /// Looks again, acts, and says what was done.
    pub run: Work,
}

/// The content of a file of the repository at `root` that may be written. Refuses what is not a
/// plain file in there: a link could lead anywhere.
pub(crate) fn editable(root: &Path, path: &Path) -> Result<String, Error> {
    let failed = |error| Error::File {
        doing: "read",
        path: path.to_owned(),
        error,
    };
    if !fs::symlink_metadata(path).map_err(failed)?.is_file() || !is_inside(root, path) {
        let shown = path.display();
        return Err(Error::Blocked(format!(
            "{shown} is a link or lies outside the repository. Change it by hand."
        )));
    }
    let bytes = fs::read(path).map_err(failed)?;
    if u64::try_from(bytes.len()).is_ok_and(|length| length > MAX_EDITED_BYTES) {
        let shown = path.display();
        return Err(Error::Blocked(format!("{shown} is too large to change.")));
    }
    String::from_utf8(bytes).map_err(|_| {
        let shown = path.display();
        Error::Blocked(format!("{shown} is not in UTF-8. Change it by hand."))
    })
}

/// Whether `path`, or the folder it will be in, lies in `root` once every link is followed.
pub(crate) fn is_inside(root: &Path, path: &Path) -> bool {
    let root = dunce::canonicalize(root);
    let real = dunce::canonicalize(path).or_else(|_| {
        let folder = path.parent().unwrap_or(path);
        dunce::canonicalize(folder)
    });
    matches!((root, real), (Ok(root), Ok(real)) if real.starts_with(&root))
}

/// Puts `text` in the place of the file in one step. It keeps the access rights it had.
pub(crate) fn replace(path: &Path, text: &str) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other("the path has no folder"))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".codevello-");
    // A new file gets the rights any program would give it, not those of a temporary one.
    #[cfg(unix)]
    let shared = std::os::unix::fs::PermissionsExt::from_mode(0o666);
    #[cfg(unix)]
    builder.permissions(shared);
    let mut new = builder.tempfile_in(folder)?;
    new.write_all(text.as_bytes())?;
    if let Ok(about) = fs::metadata(path) {
        new.as_file().set_permissions(about.permissions())?;
    }
    new.as_file().sync_all()?;
    put_in_place(new, path)
}

/// Refuses if the file is not what it was when the change was shown.
pub(crate) fn unchanged(path: &Path, shown: Option<&str>) -> Result<(), Error> {
    if read_text(path, MAX_EDITED_BYTES).as_deref() == shown {
        return Ok(());
    }
    let path = path.display();
    Err(Error::Changed(format!(
        "{path} was changed since you looked. Look at the change again."
    )))
}
