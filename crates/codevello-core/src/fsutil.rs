//! Filesystem helpers shared by everything that writes into the user's configuration directory.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;

const LOCK_RETRY: Duration = Duration::from_millis(20);
/// How long a file that somebody has open is waited for before it is replaced.
const HELD_PATIENCE: Duration = Duration::from_secs(2);

/// Writes through a sibling temp file and renames it into place, so a crash
/// never leaves a truncated file behind. The file is readable by its owner only.
///
/// The temp file gets a random name and is created exclusively: a leftover or planted
/// file of a fixed name would keep its own permissions, and a link there its own target.
pub fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(contents)?;
    tmp.as_file().sync_all()?;
    put_in_place(tmp, path)
}

/// Gives the finished `new` file the name `path`, in place of the file there.
///
/// Windows refuses that for as long as somebody has the old file open, even only to read it:
/// another chat, a virus scanner, an indexer. That is over in a moment, so it is waited for, but
/// not while the old file changes: what somebody else writes there was not meant to be replaced.
pub fn put_in_place(mut new: NamedTempFile, path: &Path) -> io::Result<()> {
    let state = || {
        fs::metadata(path)
            .ok()
            .map(|it| (it.modified().ok(), it.len()))
    };
    let before = state();
    let started = Instant::now();
    loop {
        let Err(refused) = new.persist(path) else {
            return Ok(());
        };
        let is_over = started.elapsed() >= HELD_PATIENCE || state() != before;
        if is_over || !is_held(&refused.error, path) {
            return Err(refused.error);
        }
        new = refused.file;
        thread::sleep(LOCK_RETRY);
    }
}

/// Whether a file could not be replaced because somebody has it open right now.
#[cfg(windows)]
fn is_held(error: &io::Error, path: &Path) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    // A file that is write-protected or a folder stays what it is, however long one waits.
    let may_be_replaced =
        fs::metadata(path).is_ok_and(|it| it.is_file() && !it.permissions().readonly());
    let code = error.raw_os_error();
    may_be_replaced
        && matches!(
            code,
            Some(ACCESS_DENIED | SHARING_VIOLATION | LOCK_VIOLATION)
        )
}

/// Elsewhere an open file can be replaced at any time.
#[cfg(not(windows))]
fn is_held(_: &io::Error, _: &Path) -> bool {
    false
}

/// Creates `dir` where it is missing and closes it to everyone but its owner. On Windows it
/// inherits the access rules of the user's profile, which say the same.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Holds other processes off until the answer is dropped; the system lets go of it too when the
/// program ends in any other way. `path` is a file for the lock alone, because a file that is
/// replaced with every save cannot hold one. [`io::ErrorKind::TimedOut`] if somebody else has it
/// for longer than `patience`.
pub fn lock(path: &Path, patience: Duration) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if started.elapsed() < patience => {
                thread::sleep(LOCK_RETRY);
            }
            Err(TryLockError::WouldBlock) => {
                let why = "another program has been changing it for too long";
                return Err(io::Error::new(io::ErrorKind::TimedOut, why));
            }
            // Some network file systems have no locks. Saving there is still atomic.
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                return Ok(file);
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_the_target_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");

        write_private(&path, b"first").unwrap();
        write_private(&path, b"second").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_temp_file_is_neither_followed_nor_reused() {
        let dir = tempfile::tempdir().unwrap();
        let (path, victim) = (dir.path().join("state.json"), dir.path().join("victim"));
        fs::write(&victim, "untouched").unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join("state.tmp")).unwrap();

        write_private(&path, b"secret").unwrap();

        assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
        assert_eq!(fs::read_to_string(&path).unwrap(), "secret");
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");

        write_private(&path, b"secret").unwrap();

        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// On Windows this is refused until the reader is done; elsewhere it always worked.
    #[test]
    fn a_file_somebody_is_reading_is_replaced_once_they_are_done() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "first").unwrap();
        let reader = File::open(&path).unwrap();
        let done = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(reader);
        });
        write_private(&path, b"second").unwrap();
        done.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn what_can_never_be_replaced_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a-folder");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inside"), "kept").unwrap();
        let started = Instant::now();
        write_private(&path, b"text").unwrap_err();
        assert!(started.elapsed() < HELD_PATIENCE);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_lock_is_held_until_it_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let held = lock(&path, Duration::ZERO).unwrap();
        let refused = lock(&path, Duration::ZERO).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::TimedOut);
        drop(held);
        lock(&path, Duration::ZERO).unwrap();
    }
}
