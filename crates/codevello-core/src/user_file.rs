//! Changes to the user's configuration file that leave everything else in it alone.
//!
//! The file belongs to the user: it holds comments, an order somebody chose and perhaps
//! settings of a newer version. And it is shared: a terminal and several editor windows may
//! change it at the same time. So a save never writes the file anew. It works out what changed
//! since the configuration was read and applies that to the file as it is now.

use crate::config::ConfigError;
use crate::fsutil;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use toml_edit::{DocumentMut, Item, Table as Lines, TableLike};

/// Whoever holds the lock reads and writes one small file; more than this means it hangs.
const LOCK_PATIENCE: Duration = Duration::from_secs(5);
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// Keeps other processes from changing a file until it is dropped.
pub(crate) struct FileLock {
    _file: Option<File>,
}

impl FileLock {
    /// The lock is on a file of its own, because the file itself is replaced with every save.
    pub fn acquire(path: &Path) -> Result<Self, ConfigError> {
        let mut lock = path.as_os_str().to_owned();
        lock.push(".lock");
        let lock = PathBuf::from(lock);
        let failed = |error| ConfigError::Write {
            path: lock.clone(),
            error,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(failed)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&lock).map_err(failed)?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: Some(file) }),
                Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_PATIENCE => {
                    thread::sleep(LOCK_RETRY);
                }
                Err(TryLockError::WouldBlock) => {
                    let why = "another program has been changing it for too long";
                    return Err(failed(io::Error::new(io::ErrorKind::TimedOut, why)));
                }
                // Some network file systems have no locks. Saving there is still atomic.
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                    return Ok(Self { _file: None });
                }
                Err(TryLockError::Error(error)) => return Err(failed(error)),
            }
        }
    }
}

/// Applies the difference between `before` and `after` to the file. A setting that ends up as
/// `inherited` has it is removed, so that a later change of the organisation's file or of a
/// default still arrives. The caller holds the [`FileLock`].
pub(crate) fn apply(
    path: &Path,
    before: &toml::Table,
    after: &toml::Table,
    inherited: &toml::Table,
) -> Result<(), ConfigError> {
    let written = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            let path = path.to_owned();
            return Err(ConfigError::Read { path, error });
        }
    };
    // Written over, a file with a mistake in it would lose what the user is still typing.
    let mut document: DocumentMut = written.parse().map_err(|_| {
        let error = written.parse::<toml::Table>().err();
        error.map_or_else(
            || ConfigError::Unreadable(path.to_owned()),
            |error| ConfigError::Parse {
                path: path.to_owned(),
                error: Box::new(error),
            },
        )
    })?;
    change(document.as_table_mut(), before, after, inherited)?;
    let changed = document.to_string();
    if changed == written {
        return Ok(());
    }
    fsutil::write_private(&target(path), changed.as_bytes()).map_err(|error| ConfigError::Write {
        path: path.to_owned(),
        error,
    })
}

/// Where a link leads: users who keep their configuration in a repository link to it, and the
/// file has to change there.
fn target(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn change(
    lines: &mut dyn TableLike,
    before: &toml::Table,
    after: &toml::Table,
    inherited: &toml::Table,
) -> Result<(), ConfigError> {
    for key in before.keys().filter(|key| !after.contains_key(*key)) {
        lines.remove(key);
    }
    let empty = toml::Table::new();
    let table = |value: Option<&toml::Value>| value.and_then(toml::Value::as_table).cloned();
    for (key, value) in after {
        if before.get(key) == Some(value) {
            continue;
        }
        let Some(value) = value.as_table() else {
            if inherited.get(key) == Some(value) {
                lines.remove(key);
            } else {
                set(lines, key, value)?;
            }
            continue;
        };
        let before = table(before.get(key)).unwrap_or_else(|| empty.clone());
        let inherited = table(inherited.get(key)).unwrap_or_else(|| empty.clone());
        if !lines.get(key).is_some_and(Item::is_table_like) {
            let mut new = Lines::new();
            // Gets a heading of its own only if it holds a setting of its own.
            new.set_implicit(true);
            lines.insert(key, Item::Table(new));
        }
        let mut is_empty = false;
        if let Some(inner) = lines.get_mut(key).and_then(Item::as_table_like_mut) {
            change(inner, &before, value, &inherited)?;
            is_empty = inner.is_empty();
        }
        if is_empty {
            lines.remove(key);
        }
    }
    Ok(())
}

/// Sets one value and keeps what surrounds it, such as a comment at the end of the line.
fn set(lines: &mut dyn TableLike, key: &str, value: &toml::Value) -> Result<(), ConfigError> {
    let fragment = toml::Table::from_iter([("value".to_owned(), value.clone())]);
    let fragment = toml::to_string(&fragment)?;
    let item = fragment
        .parse::<DocumentMut>()
        .ok()
        .and_then(|mut fragment| fragment.remove("value"));
    let Some(mut item) = item else {
        return Ok(());
    };
    if let (Some(new), Some(old)) = (item.as_value_mut(), lines.get(key).and_then(Item::as_value)) {
        *new.decor_mut() = old.decor().clone();
    }
    match lines.get_mut(key) {
        Some(existing) => *existing = item,
        None => drop(lines.insert(key, item)),
    }
    Ok(())
}
