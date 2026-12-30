//! What may be read outside the project: other repositories, never changed from here.
//!
//! Only the user widens this: by the folders open in the editor, by those in the user's own
//! settings, and by answers to a question that names the place. Nothing a repository holds and
//! nothing a model says is asked. Commands do not come by here, see [`super::command`].

use super::{holds_everything, names_protected_file, plain_name, PolicyDecision, PolicyEngine};
use crate::knowledge;
use std::path::{Component, Path, PathBuf};

/// Where programs keep credentials, seen from the home directory. Unlike the names that are
/// protected everywhere, these are known by their place only.
const CLOSED_AT_HOME: &[&str] = &[
    ".aws",
    ".azure",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".claude",
    ".codex",
    ".config",
    ".docker",
    ".gradle/gradle.properties",
    ".kube",
    ".local/share/keyrings",
    ".m2/settings-security.xml",
    ".m2/settings.xml",
    ".mozilla",
    ".password-store",
    ".terraform.d",
    "appdata/local/google",
    "appdata/local/microsoft",
    "appdata/local/mozilla",
    "appdata/roaming",
    "library",
];

/// Outside the project, what the user is asked about as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The root of the repository, or the folder where there is none, with links followed.
    pub root: PathBuf,
    pub is_repository: bool,
}

impl Place {
    pub fn name(&self) -> String {
        let name = self.root.file_name().unwrap_or(self.root.as_os_str());
        name.to_string_lossy().into_owned()
    }
}

/// Who may read what outside the project.
#[derive(Debug, Clone)]
pub(super) struct Reading {
    allowed: bool,
    home: Option<PathBuf>,
    /// Open in the editor beside the project.
    open: Vec<PathBuf>,
    /// From the settings of the user.
    chosen: Vec<PathBuf>,
    /// Allowed in this chat, until it ends.
    granted: Vec<PathBuf>,
}

impl Reading {
    /// Off until [`PolicyEngine::set_allow_other_repositories`].
    pub(super) fn new(home: Option<PathBuf>) -> Self {
        Self {
            allowed: false,
            home: home.map(|home| dunce::canonicalize(&home).unwrap_or(home)),
            open: Vec::new(),
            chosen: Vec::new(),
            granted: Vec::new(),
        }
    }

    fn folders(&self) -> impl Iterator<Item = &PathBuf> {
        [&self.open, &self.chosen, &self.granted]
            .into_iter()
            .flatten()
    }

    /// The part of `path` below the home directory lies where programs keep credentials.
    fn is_closed_at_home(&self, path: &Path) -> bool {
        let below = self.home.as_ref().and_then(|home| {
            let below = path.strip_prefix(home).ok()?;
            Some(below.iter().map(plain_name).collect::<Vec<_>>())
        });
        below.is_some_and(|below| {
            let leads = |closed: &&&str| {
                let mut parts = below.iter().map(String::as_str);
                closed.split('/').all(|part| parts.next() == Some(part))
            };
            CLOSED_AT_HOME.iter().any(|closed| leads(&closed))
        })
    }

    /// Whether `dir` is more than one project or a folder of them: a disk, the home directory
    /// or what holds it. `deliberate` says that the user named it, or that it is a repository.
    fn holds_too_much(&self, dir: &Path, deliberate: bool) -> bool {
        holds_everything(dir, self.home.as_deref()) || is_a_top(&names(dir), deliberate)
    }

    /// `dirs` as the policy can use them: those that are there and do not hold too much.
    fn usable(&self, dirs: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let dirs = dirs
            .into_iter()
            .filter_map(|dir| dunce::canonicalize(dir).ok());
        dirs.filter(|dir| dir.is_dir() && !self.holds_too_much(dir, true))
            .collect()
    }

    /// The repository or folder `path` belongs to. `None` where that holds too much.
    fn place_of(&self, path: &Path) -> Option<Place> {
        let is_root = |dir: &&Path| dir.join(".git").exists();
        let repository = path.ancestors().find(is_root);
        if let Some(root) = repository.filter(|root| !self.holds_too_much(root, true)) {
            return Some(Place {
                root: root.to_path_buf(),
                is_repository: true,
            });
        }
        let dir = if path.is_dir() { path } else { path.parent()? };
        let fits = dir.is_dir() && !self.holds_too_much(dir, false);
        fits.then(|| Place {
            root: dir.to_path_buf(),
            is_repository: false,
        })
    }
}

/// The names a path is made of below its root, in lower case.
fn names(path: &Path) -> Vec<String> {
    let parts = path.components();
    let names = parts.filter_map(|part| match part {
        Component::Normal(name) => Some(plain_name(name)),
        _ => None,
    });
    names.collect()
}

/// Whether these names lead to a disk, to a folder right on one or to a home directory. A
/// folder right on a disk may be meant: `/workspace` is where containers have a repository.
fn is_a_top(names: &[String], deliberate: bool) -> bool {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let on_disk = match names.as_slice() {
        // A Windows disk as a Linux on the same machine sees it, and disks on macOS.
        ["mnt", drive, rest @ ..] if drive.chars().count() == 1 => rest,
        ["volumes", _, rest @ ..] => rest,
        names => names,
    };
    match on_disk {
        [] | ["home" | "users"] | ["home" | "users", _] => true,
        [_] => !deliberate,
        _ => false,
    }
}

/// Whether reaching for a path would ask another machine for it, which Windows does with the
/// name and a proof of the password of the user. Compared are the shares: a project may be on one.
fn is_on_another_share(path: &Path, root: &Path) -> bool {
    use std::path::Prefix;
    let prefix = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix.as_os_str().to_owned()),
        _ => None,
    };
    let Some(Component::Prefix(named)) = path.components().next() else {
        return false;
    };
    let is_disk = matches!(named.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_));
    !is_disk && prefix(path) != prefix(root)
}

impl PolicyEngine {
    /// Whether files outside the project may be read at all. Off, nothing below opens any.
    pub fn set_allow_other_repositories(&mut self, allow: bool) {
        self.reading.allowed = allow;
    }

    /// The folders open in the editor beside the project.
    pub fn set_open_folders(&mut self, folders: &[PathBuf]) {
        self.reading.open = self.reading.usable(folders.iter().cloned());
    }

    /// The folders the user's own settings open for reading, as they are written there.
    pub fn set_readable_folders(&mut self, folders: &[String]) {
        let absolute = folders.iter().filter(|raw| knowledge::is_absolute(raw));
        let folders = absolute.filter_map(|raw| knowledge::resolve(raw, Path::new("")));
        self.reading.chosen = self.reading.usable(folders);
    }

    /// The folder a user wants in the settings, or why it cannot be there.
    pub fn readable_folder(raw: &str) -> Result<PathBuf, String> {
        if !knowledge::is_absolute(raw) {
            return Err(format!("{raw} is not a full path."));
        }
        let Some(folder) = knowledge::resolve(raw, Path::new("")) else {
            return Err(format!("There is no folder {raw}."));
        };
        let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
        if Reading::new(home).holds_too_much(&folder, true) {
            return Err(format!(
                "{raw} holds a whole home directory or disk. Choose folders in it."
            ));
        }
        Ok(folder)
    }

    /// Opens a place the user was asked about, until the chat ends.
    pub fn allow_reading(&mut self, place: &Place) {
        self.reading.granted.push(place.root.clone());
    }

    /// Opens a place the user has just put into the settings, see [`Self::set_readable_folders`].
    pub fn note_readable(&mut self, place: &Place) {
        if !self.reading.chosen.contains(&place.root) {
            self.reading.chosen.push(place.root.clone());
        }
    }

    /// The folders outside the project that are read without a question, or `None` where
    /// nothing outside may be read.
    pub fn readable_elsewhere(&self) -> Option<Vec<String>> {
        let beside = |dir: &&PathBuf| !dir.starts_with(&self.workspace_root);
        let mut folders: Vec<String> = Vec::new();
        for folder in self.reading.folders().filter(beside) {
            let folder = with_slashes(folder);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        self.reading.allowed.then_some(folders)
    }

    /// Resolves a path for reading only: one [`Self::resolve_path`] takes, or one in a place
    /// outside the project that is open for reading.
    pub fn resolve_readable(&self, raw: &Path) -> Result<PathBuf, String> {
        match self.ask_to_read(raw)? {
            (path, None) => Ok(path),
            (_, Some(_)) => Err(blocked(raw)),
        }
    }

    /// The place the user has to be asked about before `raw` is read. `None` if no question is
    /// needed; as an error, why it is not read at all.
    pub fn place_to_ask(&self, raw: &Path) -> Result<Option<Place>, String> {
        Ok(self.ask_to_read(raw)?.1)
    }

    /// Whether a resolved path is outside the project and the knowledge folder.
    pub fn is_elsewhere(&self, resolved: &Path) -> bool {
        self.display_path(resolved).is_none()
    }

    /// Whether an editor may have unsaved changes to a resolved file: one of the project, of
    /// the knowledge folder or of a folder that is open there. Of others it is not asked.
    pub fn is_in_the_editor(&self, resolved: &Path) -> bool {
        let opened = |dir: &PathBuf| resolved.starts_with(dir);
        !self.is_elsewhere(resolved) || self.reading.open.iter().any(opened)
    }

    /// The name a resolved file goes by in tool output: that of [`Self::display_path`], and the
    /// whole path for one outside the project, so that nobody takes it for one of its files.
    pub fn shown_path(&self, resolved: &Path) -> String {
        let inside = self.display_path(resolved);
        inside.unwrap_or_else(|| with_slashes(resolved))
    }

    #[cfg(test)]
    fn set_home(&mut self, home: &Path) {
        self.reading.home = Some(dunce::canonicalize(home).unwrap());
    }

    /// Where `raw` leads, and what the user has to be asked about before it is read. Files with
    /// credentials in the project itself are for the caller to refuse, as everywhere.
    fn ask_to_read(&self, raw: &Path) -> Result<(PathBuf, Option<Place>), String> {
        let (path, root, _) = self.locate(raw)?;
        if path.starts_with(root) {
            return Ok((path, None));
        }
        if !self.reading.allowed {
            return Err(format!(
                "{}. Reading other repositories is turned off by the security configuration",
                blocked(raw)
            ));
        }
        let covering = self.reading.folders().find(|dir| path.starts_with(dir));
        // Whoever opened a folder in such a place meant it.
        let at_home = self.reading.is_closed_at_home(&path)
            && !covering.is_some_and(|dir| self.reading.is_closed_at_home(dir));
        // Of a folder of credentials, its name alone says so.
        if at_home || names_protected_file(&path) || names_protected_file(&path.join("file")) {
            return Err(format!(
                "protected file, the agent may not read it: {}",
                raw.display()
            ));
        }
        let is_document = |docs: &PathBuf| path.starts_with(docs);
        if covering.is_some() || self.docs_root.as_ref().is_some_and(is_document) {
            return Ok((path, None));
        }
        match self.reading.place_of(&path) {
            Some(place) => Ok((path, Some(place))),
            None => Err(format!(
                "{}. No repository is there, and the folder is missing or holds too much to be \
                 opened from a chat. Name a path in a repository, or have the user open the \
                 folder in the settings",
                blocked(raw)
            )),
        }
    }

    /// What the policy says to reading a path outside the project.
    pub(super) fn evaluate_reading(&self, raw: &Path) -> PolicyDecision {
        match self.ask_to_read(raw) {
            Ok((_, None)) => PolicyDecision::Allow,
            Ok((path, Some(_))) => PolicyDecision::ask(format!(
                "`{}` is outside this project. Allowed is reading only: nothing there is \
                 changed, and files that hold credentials stay closed.",
                with_slashes(&path)
            )),
            Err(reason) => PolicyDecision::deny(reason),
        }
    }

    /// Refuses a path on another machine before anything reaches for it.
    pub(super) fn stays_on_known_shares(&self, path: &Path, raw: &Path) -> Result<(), String> {
        let known = [Some(&self.workspace_root), self.docs_root.as_ref()];
        let mut known = known.into_iter().flatten().chain(self.reading.folders());
        if known.any(|root| !is_on_another_share(path, root)) {
            Ok(())
        } else {
            Err(blocked(raw))
        }
    }
}

fn blocked(raw: &Path) -> String {
    format!("access outside the workspace is blocked: {}", raw.display())
}

fn with_slashes(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

#[cfg(test)]
mod tests;
