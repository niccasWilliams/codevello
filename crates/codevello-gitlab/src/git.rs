//! What a local Git repository knows, read without changing it.
//!
//! Remotes, branches and tags are read from its files. Only the content of a commit comes from
//! the `git` program, through `cat-file` and `ls-tree`: two commands that run no hook, no filter
//! and nothing else a repository could name, here with every way to a network closed.

use crate::source::{read_text, MAX_FILE_BYTES};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// Configuration files of the user, with those they include.
const MAX_CONFIG_FILES: usize = 20;
const MAX_PACKED_REFS_BYTES: u64 = 32 * 1024 * 1024;
/// Local work on one object; a repository on a sleeping network drive must not block typing.
const GIT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_LISTING_BYTES: u64 = 8 * 1024 * 1024;
/// Loose branches and tags offered in a list.
const MAX_LOOSE_REFS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Tag,
    Branch,
    Commit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub commit: String,
    pub kind: RefKind,
}

type PackedRefs = Arc<HashMap<String, String>>;

#[derive(Debug)]
pub struct Git {
    root: PathBuf,
    /// The directory of this checkout: `.git`, or a part of another one's for a worktree.
    dir: PathBuf,
    /// Where branches, tags and the configuration are.
    common: PathBuf,
    packed: Mutex<Option<(SystemTime, PackedRefs)>>,
}

impl Git {
    /// The repository checked out at `root`, if there is one.
    pub fn open(root: &Path) -> Option<Self> {
        let marker = root.join(".git");
        let dir = if marker.is_dir() {
            marker
        } else {
            // A worktree or submodule: a file that names the directory.
            let text = read_text(&marker, MAX_CONFIG_BYTES)?;
            root.join(text.strip_prefix("gitdir:")?.trim())
        };
        let common = match read_text(&dir.join("commondir"), MAX_CONFIG_BYTES) {
            Some(path) => dir.join(path.trim()),
            None => dir.clone(),
        };
        common.join("config").is_file().then(|| Self {
            root: root.to_owned(),
            dir,
            common,
            packed: Mutex::new(None),
        })
    }

    /// Whether this is a second checkout of a repository that lives elsewhere.
    pub fn is_worktree(&self) -> bool {
        self.dir != self.common
    }

    /// The files and folders to look at to notice that a branch, tag or remote changed: Git
    /// replaces the file of a ref, which changes the folder it is in.
    pub fn state_files(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            self.dir.join("HEAD"),
            self.common.join("config"),
            self.common.join("packed-refs"),
        ];
        let mut folders = vec![
            self.common.join("refs/tags"),
            self.common.join("refs/remotes"),
        ];
        while let Some(folder) = folders.pop() {
            let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
            let inner = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
            folders.extend(inner.map(|entry| entry.path()));
            paths.push(folder);
            if paths.len() >= MAX_LOOSE_REFS {
                break;
            }
        }
        paths
    }

    /// The remotes of the repository, `origin` first, with the addresses Git makes of them.
    pub fn remotes(&self) -> Vec<Remote> {
        static OF_USER: LazyLock<Vec<Shorthand>> = LazyLock::new(shorthands_of_user);
        let config = read_text(&self.common.join("config"), MAX_CONFIG_BYTES).unwrap_or_default();
        let mut known = shorthands_in(&config);
        known.extend(OF_USER.iter().cloned());
        let mut remotes: Vec<_> = (remotes_in(&config).into_iter())
            .flat_map(|remote| {
                let Remote { name, url } = remote;
                let urls = written_out(url, &known).into_iter();
                urls.map(move |url| Remote {
                    name: name.clone(),
                    url,
                })
            })
            .collect();
        remotes.sort_by_key(|remote| remote.name != "origin");
        remotes
    }

    /// The branch that is checked out; `None` when a commit or tag is.
    pub fn branch(&self) -> Option<String> {
        let head = read_text(&self.dir.join("HEAD"), MAX_CONFIG_BYTES)?;
        let name = head.trim().strip_prefix("ref: refs/heads/")?;
        Some(name.to_owned())
    }

    /// The commit that is checked out.
    pub fn head(&self) -> Option<String> {
        if let Some(branch) = self.branch() {
            return self.read_ref(&format!("refs/heads/{branch}"));
        }
        let head = read_text(&self.dir.join("HEAD"), MAX_CONFIG_BYTES)?;
        Some(head.trim().to_owned()).filter(|id| is_commit_id(id))
    }

    /// The default branch as the remote named it when the repository was cloned.
    pub fn default_branch(&self) -> Option<String> {
        self.remotes().iter().find_map(|remote| {
            let base = format!("refs/remotes/{}/", remote.name);
            let head = read_text(&self.common.join(&base).join("HEAD"), MAX_CONFIG_BYTES)?;
            let target = head.trim().strip_prefix("ref: ")?;
            Some(target.strip_prefix(&base)?.to_owned())
        })
    }

    /// Finds what GitLab would find for `name`: a commit, then a tag, then a branch. A branch is
    /// taken as last fetched, because that is the one GitLab has.
    pub fn resolve(&self, name: &str) -> Option<Resolved> {
        let resolved = |commit: String, kind| Some(Resolved { commit, kind });
        if is_commit_id(name) {
            return resolved(name.to_owned(), RefKind::Commit);
        }
        if !is_ref_name(name) {
            return None;
        }
        if let Some(tag) = name.strip_prefix("refs/tags/") {
            return resolved(self.read_ref(&format!("refs/tags/{tag}"))?, RefKind::Tag);
        }
        let branch = name.strip_prefix("refs/heads/");
        if branch.is_none() {
            if let Some(commit) = self.read_ref(&format!("refs/tags/{name}")) {
                return resolved(commit, RefKind::Tag);
            }
        }
        let branch = branch.unwrap_or(name);
        let fetched = (self.remotes().iter())
            .find_map(|remote| self.read_ref(&format!("refs/remotes/{}/{branch}", remote.name)));
        let commit = fetched.or_else(|| self.read_ref(&format!("refs/heads/{branch}")))?;
        resolved(commit, RefKind::Branch)
    }

    fn read_ref(&self, name: &str) -> Option<String> {
        if let Some(text) = read_text(&self.common.join(name), MAX_CONFIG_BYTES) {
            let id = text.trim();
            if is_commit_id(id) {
                return Some(id.to_owned());
            }
        }
        self.packed_refs().get(name).cloned()
    }

    fn packed_refs(&self) -> PackedRefs {
        let path = self.common.join("packed-refs");
        let Ok(changed) = fs::metadata(&path).and_then(|about| about.modified()) else {
            return PackedRefs::default();
        };
        let mut kept = self.packed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((stamp, refs)) = kept.as_ref() {
            if *stamp == changed {
                return refs.clone();
            }
        }
        let text = read_text(&path, MAX_PACKED_REFS_BYTES).unwrap_or_default();
        let refs = text.lines().filter_map(|line| {
            let (id, name) = line.split_once(' ')?;
            is_commit_id(id).then(|| (name.trim().to_owned(), id.to_owned()))
        });
        let refs = Arc::new(refs.collect());
        *kept = Some((changed, Arc::clone(&refs)));
        refs
    }

    /// Names of tags and branches, to choose a `ref` from.
    pub fn ref_names(&self, kind: RefKind) -> Vec<String> {
        let bases = match kind {
            RefKind::Tag => vec!["refs/tags/".to_owned()],
            RefKind::Branch => (self.remotes().iter())
                .map(|remote| format!("refs/remotes/{}/", remote.name))
                .collect(),
            RefKind::Commit => Vec::new(),
        };
        let mut names = BTreeSet::new();
        for base in bases {
            let packed = self.packed_refs();
            names.extend(
                packed
                    .keys()
                    .filter_map(|name| name.strip_prefix(&base))
                    .map(str::to_owned),
            );
            loose_refs(&self.common.join(&base), "", &mut names);
        }
        names.remove("HEAD");
        names.into_iter().collect()
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            // `-C` and not `--git-dir`: Git then still refuses a repository of another user.
            .arg("-C")
            .arg(&self.root)
            .args(["--no-optional-locks", "--no-pager"])
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // A partial clone would otherwise fetch what it lacks.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0");
        for inherited in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
        ] {
            command.env_remove(inherited);
        }
        without_window(&mut command);
        command
    }

    /// The content of `path` in `commit`. `Ok(None)` if the commit has no such file.
    pub fn read(&self, commit: &str, path: &str) -> Result<Option<String>, GitError> {
        if !is_commit_id(commit) || path.contains(['\n', '\0']) {
            return Ok(None);
        }
        let mut child = self.command(&["cat-file", "--batch"]).spawn()?;
        // Tells the commit apart from the file: only a commit that is there can lack the file.
        let ask = format!("{commit}^{{commit}}\n{commit}:{path}\n");
        let mut input = child.stdin.take().ok_or(GitError)?;
        let output = child.stdout.take().ok_or(GitError)?;
        input.write_all(ask.as_bytes())?;
        drop(input);
        within_time(child, move || {
            let mut output = BufReader::new(output);
            skip_object(&mut output)?;
            read_object(&mut output)
        })
    }

    /// The paths of all files in `commit`.
    pub fn files(&self, commit: &str) -> Result<Vec<String>, GitError> {
        if !is_commit_id(commit) {
            return Err(GitError);
        }
        let mut child = self
            .command(&["ls-tree", "-r", "-z", "--name-only", commit])
            .spawn()?;
        let output = child.stdout.take().ok_or(GitError)?;
        let listing = within_time(child, move || {
            let mut bytes = Vec::new();
            output.take(MAX_LISTING_BYTES).read_to_end(&mut bytes)?;
            Ok(bytes)
        })?;
        let paths = listing
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty());
        let paths: Vec<_> = paths
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect();
        if paths.is_empty() {
            Err(GitError)
        } else {
            Ok(paths)
        }
    }
}

/// Git is not installed, too slow, or does not have the commit.
#[derive(Debug, PartialEq, Eq)]
pub struct GitError;

impl From<std::io::Error> for GitError {
    fn from(_: std::io::Error) -> Self {
        Self
    }
}

/// Runs `read` on the output of `child`, and ends the child when that takes too long.
fn within_time<T: Send + 'static>(
    mut child: Child,
    read: impl FnOnce() -> Result<T, GitError> + Send + 'static,
) -> Result<T, GitError> {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        // Nobody listens any more after the time is up.
        let _ = done.send(read());
    });
    let result = result.recv_timeout(GIT_TIMEOUT).unwrap_or(Err(GitError));
    // After a complete answer it has nothing left to do, so this ends no work.
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// The size of the next object of `cat-file --batch`; `None` where there is no such object.
fn object_header(output: &mut impl BufRead) -> Result<Option<(String, u64)>, GitError> {
    let mut header = String::new();
    output.read_line(&mut header)?;
    // `<id> <type> <size>`, or `<what was asked> missing`; what was asked may contain blanks.
    let mut words = header.trim_end().rsplitn(3, ' ');
    let (size, kind) = (words.next().ok_or(GitError)?, words.next().unwrap_or(""));
    if header.is_empty() {
        return Err(GitError);
    }
    Ok(size.parse().ok().map(|size| (kind.to_owned(), size)))
}

fn skip_object(output: &mut impl BufRead) -> Result<(), GitError> {
    let (_, size) = object_header(output)?.ok_or(GitError)?;
    std::io::copy(&mut output.by_ref().take(size + 1), &mut std::io::sink())?;
    Ok(())
}

fn read_object(output: &mut impl BufRead) -> Result<Option<String>, GitError> {
    match object_header(output)? {
        Some((kind, size)) if kind == "blob" => {
            if size > MAX_FILE_BYTES {
                return Err(GitError);
            }
            let mut bytes = Vec::new();
            output.take(size).read_to_end(&mut bytes)?;
            Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
        }
        _ => Ok(None),
    }
}

/// Keeps a console window from flashing up on Windows.
#[cfg(windows)]
fn without_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn without_window(_: &mut Command) {}

fn is_commit_id(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `name` can be a branch or tag. Keeps a path out of the repository from being built
/// of it, among other things.
fn is_ref_name(name: &str) -> bool {
    let bad = |c: char| c.is_control() || " ~^:?*[\\".contains(c);
    !name.is_empty()
        && !name.contains(bad)
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

fn loose_refs(dir: &Path, prefix: &str, names: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if names.len() >= MAX_LOOSE_REFS {
            return;
        }
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => loose_refs(&entry.path(), &format!("{name}/"), names),
            Ok(kind) if kind.is_file() => {
                names.insert(name);
            }
            _ => {}
        }
    }
}

/// The `[remote "name"]` sections of a Git configuration.
/// `url.<base>.insteadOf`: addresses that begin with `written` begin with `meant` for Git.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shorthand {
    written: String,
    meant: String,
}

fn shorthands_in(config: &str) -> Vec<Shorthand> {
    let mut found = Vec::new();
    let mut base: Option<&str> = None;
    for line in config.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let (section, rest) = header.split_once('"').unwrap_or((header, ""));
            let is_url = section.trim().eq_ignore_ascii_case("url");
            base = rest.split_once('"').map(|(name, _)| name);
            base = base.filter(|_| is_url);
        } else if let (Some(base), Some((key, value))) = (base, line.split_once('=')) {
            let written = value.trim().trim_matches('"');
            if key.trim().eq_ignore_ascii_case("insteadof") && !written.is_empty() {
                found.push(Shorthand {
                    written: written.to_owned(),
                    meant: base.to_owned(),
                });
            }
        }
    }
    found
}

/// The files Git reads for every repository of the user, and those they include. Files included
/// only under a condition are left out.
fn shorthands_of_user() -> Vec<Shorthand> {
    let home = std::env::home_dir().unwrap_or_default();
    let named = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let mut waiting = vec![PathBuf::from("/etc/gitconfig")];
    if let Some(global) = named("GIT_CONFIG_GLOBAL") {
        waiting.push(global.into());
    } else {
        let config = named("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        waiting.extend([config.join("git/config"), home.join(".gitconfig")]);
    }
    let mut found = Vec::new();
    let mut looked_at = 0;
    while let Some(path) = waiting.pop() {
        looked_at += 1;
        if looked_at > MAX_CONFIG_FILES {
            break;
        }
        let Some(config) = read_text(&path, MAX_CONFIG_BYTES) else {
            continue;
        };
        found.extend(shorthands_in(&config));
        let folder = path.parent().unwrap_or(&path);
        waiting.extend(included_in(&config).map(|path| {
            path.strip_prefix("~/")
                .map_or_else(|| folder.join(path), |path| home.join(path))
        }));
    }
    found
}

fn included_in(config: &str) -> impl Iterator<Item = &str> {
    let mut is_include = false;
    config.lines().map(str::trim).filter_map(move |line| {
        if line.starts_with('[') {
            is_include = line.to_ascii_lowercase().starts_with("[include]");
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let is_path = is_include && key.trim().eq_ignore_ascii_case("path");
        is_path.then(|| value.trim().trim_matches('"'))
    })
}

/// The address Git uses for `url`: the longest shorthand that fits counts. An address of the web
/// is kept beside the one for SSH, because it names the server the way GitLab does.
fn written_out(url: String, known: &[Shorthand]) -> Vec<String> {
    let fits = known.iter().filter(|one| url.starts_with(&one.written));
    let Some(best) = fits.max_by_key(|one| one.written.len()) else {
        return vec![url];
    };
    let meant = format!("{}{}", best.meant, &url[best.written.len()..]);
    let is_web = |url: &str| url.to_ascii_lowercase().starts_with("http");
    if is_web(&url) && !is_web(&meant) {
        vec![url, meant]
    } else {
        vec![meant]
    }
}

fn remotes_in(config: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    let mut section: Option<String> = None;
    for line in config.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let name = header.strip_prefix("remote \"");
            section = name.and_then(|name| Some(name.split_once('"')?.0.to_owned()));
        } else if let (Some(name), Some((key, value))) = (&section, line.split_once('=')) {
            let known = remotes.iter().any(|remote| remote.name == *name);
            if key.trim().eq_ignore_ascii_case("url") && !known {
                remotes.push(Remote {
                    name: name.clone(),
                    url: value.trim().trim_matches('"').to_owned(),
                });
            }
        }
    }
    remotes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_are_read_from_the_configuration() {
        let config = "[core]\n\turl = no\n[remote \"origin\"]\n\turl = git@git.example.com:a/b.git\n\tfetch = +refs/*\n[branch \"main\"]\n\tremote = origin\n[remote \"fork\"]\r\n  URL=\"https://git.example.com/c/b\"\r\n";
        let remotes = remotes_in(config);
        let read: Vec<_> = remotes
            .iter()
            .map(|r| (r.name.as_str(), r.url.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("origin", "git@git.example.com:a/b.git"),
                ("fork", "https://git.example.com/c/b")
            ]
        );
    }

    #[test]
    fn a_shorthand_is_written_out_as_git_does() {
        let config = "[url \"https://git.example.com/\"]\n\tinsteadOf = gl:\n\tinsteadOf = \"work:\"\n\
                      [url \"git@ssh.example.com:deep/\"]\n  insteadof = https://git.example.com/deep/\n\
                      [url \"https://wrong.example.com/\"]\n  pushInsteadOf = gl:\n\
                      [include]\n path = ~/more\n[includeIf \"gitdir:x\"]\n path = never\n";
        let known = shorthands_in(config);
        let written = |url: &str| written_out(url.to_owned(), &known);
        assert_eq!(written("gl:a/b"), ["https://git.example.com/a/b"]);
        assert_eq!(written("work:a/b"), ["https://git.example.com/a/b"]);
        assert_eq!(
            written("https://git.example.com/deep/b"),
            [
                "https://git.example.com/deep/b",
                "git@ssh.example.com:deep/b"
            ]
        );
        assert_eq!(written("git@else:a/b"), ["git@else:a/b"]);
        assert_eq!(included_in(config).collect::<Vec<_>>(), ["~/more"]);
    }

    #[test]
    fn a_ref_never_leads_out_of_the_repository() {
        for bad in [
            "../../etc/passwd",
            "a/../b",
            "/etc",
            "a//b",
            "",
            ".hidden",
            "a b",
            "a\nb",
            "C:\\x",
            "x:y",
        ] {
            assert!(!is_ref_name(bad), "{bad:?}");
        }
        for good in [
            "main",
            "feature/x-1",
            "v1.2.3",
            "refs/heads/main",
            "1.0.0-rc.1",
        ] {
            assert!(is_ref_name(good), "{good}");
        }
    }
}
