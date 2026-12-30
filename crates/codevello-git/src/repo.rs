//! A repository, as the installed `git` knows it.
//!
//! There are two ways to run Git. [`Repo::read`] is for looking: whatever the configuration *of
//! the repository* could start is switched off (hooks, filters, merge drivers, a file system
//! monitor, `ssh`), and the network is closed. The user's own configuration stays in force.
//! [`Repo::act`] is for what the user asked for: Git as they would run it, hooks included, but
//! without any way to stop and wait for somebody at a terminal.

use crate::error::{from_server, said, GitError};
use crate::names::{is_commit_id, is_ref_name};
use crate::process::{run, Finished};
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::process::Command;

/// Looking has to be quick; a repository on a sleeping network drive must not block an editor.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// A change on this machine, with the user's hooks and filters.
pub(crate) const LOCAL_LIMIT: Duration = Duration::from_secs(5 * 60);
pub(crate) const FETCH_LIMIT: Duration = Duration::from_secs(5 * 60);
/// A `pre-push` hook may run a whole test suite.
pub(crate) const PUSH_LIMIT: Duration = Duration::from_secs(20 * 60);

/// So many paths fit a command line on every system.
const ADDED_AT_ONCE: usize = 50;

/// Variables that would point Git at something else than the folder it is started for.
const FOREIGN: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_EXTERNAL_DIFF",
];

/// For looking only. `/dev/null/<hook>` exists on no system.
const NOTHING_RUNS: [&str; 7] = [
    "safe.bareRepository=explicit",
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.quotePath=false",
    "color.ui=false",
    "log.showSignature=false",
    "credential.helper=",
];

#[derive(Debug, Clone)]
struct Setting {
    /// Written in the repository and not by the user or the administrator.
    local: bool,
    /// Section and name in small letters, what is between them as written.
    key: String,
    value: String,
}

#[derive(Debug, Clone)]
pub struct Repo {
    /// The uppermost folder of this checkout.
    pub(crate) top: PathBuf,
    /// The part of this checkout alone, which for a worktree is not [`Self::common`].
    pub(crate) dir: PathBuf,
    pub(crate) common: PathBuf,
    settings: Vec<Setting>,
    /// `-c` arguments that take away what the repository's own configuration would start.
    guards: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ref {
    pub commit: String,
    /// The folder of the worktree it is checked out in.
    pub worktree: Option<String>,
}

/// All branches: `heads` by name, `remotes` by `<remote>/<name>`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Refs {
    pub heads: BTreeMap<String, Ref>,
    pub remotes: BTreeMap<String, Ref>,
    /// The default branch of each remote, as it was when it was cloned.
    pub defaults: BTreeMap<String, String>,
}

impl Refs {
    pub fn tracking(&self, remote: &str, branch: &str) -> Option<&Ref> {
        self.remotes.get(&format!("{remote}/{branch}"))
    }

    /// Names of the branches of `remote`.
    pub fn of_remote<'a>(&'a self, remote: &str) -> impl Iterator<Item = &'a str> {
        let prefix = format!("{remote}/");
        self.remotes
            .keys()
            .filter_map(move |name| name.strip_prefix(&prefix))
    }
}

/// The branch on a server that a local one follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Upstream {
    pub remote: String,
    pub branch: String,
}

impl Upstream {
    pub fn name(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub kind: EntryKind,
    /// The two letters Git describes the state with.
    pub code: String,
    /// From the top of the repository. An untracked folder ends with `/`.
    pub path: String,
    /// Where a renamed file was before.
    pub from: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Tracked { staged: bool, unstaged: bool },
    Untracked,
    Conflicted,
}

/// What is checked out, and what is not committed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Stand {
    /// `None` before the first commit.
    pub head: Option<String>,
    /// `None` where a commit is checked out and no branch.
    pub branch: Option<String>,
    pub entries: Vec<Entry>,
}

impl Stand {
    pub fn tracked(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.kind != EntryKind::Untracked)
    }

    pub fn is_staged(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.kind, EntryKind::Tracked { staged: true, .. }))
    }

    /// The uncommitted work as one text, to notice when it changes.
    pub fn digest(&self) -> String {
        digest(&self.entries)
    }

    /// Paths with uncommitted changes that are among `paths`.
    pub fn touched(&self, paths: &[String]) -> Vec<String> {
        let paths: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
        let is_hit = |entry: &&Entry| {
            paths.contains(entry.path.as_str())
                || entry
                    .from
                    .as_deref()
                    .is_some_and(|from| paths.contains(from))
        };
        let hits = self.tracked().filter(is_hit);
        hits.map(|entry| entry.path.clone()).collect()
    }

    /// Whether `path` is untracked here, by itself or as part of a folder.
    pub fn has_untracked(&self, path: &str) -> bool {
        self.entries.iter().any(|entry| {
            entry.kind == EntryKind::Untracked
                && (entry.path == path
                    || (entry.path.ends_with('/') && path.starts_with(&entry.path))
                    || entry.path.starts_with(&format!("{path}/")))
        })
    }
}

pub(crate) fn digest(entries: &[Entry]) -> String {
    let one = |entry: &Entry| format!("{} {}", entry.code, entry.path);
    entries.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// Something Git began and did not end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Underway {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
}

impl Underway {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
            Self::Bisect => "bisect",
        }
    }
}

/// What putting two commits together would give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Merged {
    /// The resulting tree.
    Clean(String),
    Conflicts(Vec<String>),
    /// The installed Git cannot tell, or not in time.
    Unknown,
}

impl Repo {
    /// The repository `folder` is in.
    pub async fn open(folder: &Path) -> Result<Self, GitError> {
        let plain = |arguments: &[&str]| {
            let mut command = base(folder);
            nothing_runs(&mut command);
            command.args(arguments);
            command
        };
        let places = plain(&[
            "rev-parse",
            "--show-toplevel",
            "--absolute-git-dir",
            "--git-common-dir",
        ]);
        let settings = plain(&["config", "--list", "--show-scope", "-z"]);
        let (places, settings) = tokio::join!(
            run(places, None, READ_LIMIT),
            run(settings, None, READ_LIMIT)
        );
        let places = places?;
        if !places.ok() {
            return Err(unopened(folder, &places.err));
        }
        let text = places.text();
        let mut lines = text.lines();
        let mut next = || lines.next().ok_or(GitError::NotARepository);
        let (top, dir, common) = (next()?, next()?, next()?);
        // Relative to the folder Git was started in, if at all.
        let common = folder.join(common);
        let settings = settings?;
        if settings.code == Some(129) {
            return Err(GitError::TooOld);
        }
        let settings = settings_in(&settings.out);
        Ok(Self {
            top: PathBuf::from(top),
            dir: PathBuf::from(dir),
            common: resolved(&common),
            guards: guards(&settings)?,
            settings,
        })
    }

    /// The value that counts, of a key in small letters.
    pub(crate) fn setting(&self, key: &str) -> Option<&str> {
        let found = self.settings.iter().rev().find(|one| one.key == key);
        found.map(|one| one.value.as_str())
    }

    /// Runs a command that only looks.
    pub(crate) async fn read(&self, arguments: &[&str]) -> Result<Finished, GitError> {
        self.read_with(arguments, &[], None).await
    }

    async fn read_with(
        &self,
        arguments: &[&str],
        variables: &[(&str, OsString)],
        input: Option<Vec<u8>>,
    ) -> Result<Finished, GitError> {
        let mut command = base(&self.top);
        nothing_runs(&mut command);
        for guard in &self.guards {
            command.args(["-c", guard]);
        }
        command
            .args(arguments)
            .envs(variables.iter().map(|(name, value)| (name, value)));
        run(command, input, READ_LIMIT).await
    }

    /// The output of a command that only looks and has to succeed.
    pub(crate) async fn ask(&self, arguments: &[&str]) -> Result<String, GitError> {
        let done = self.read(arguments).await?;
        if done.ok() {
            Ok(done.text())
        } else {
            let what = arguments.first().copied().unwrap_or_default();
            Err(GitError::Failed(format!(
                "`git {what}` failed.\n{}",
                said(&done.err)
            )))
        }
    }

    pub(crate) async fn count(&self, arguments: &[&str]) -> Result<usize, GitError> {
        let mut all = vec!["rev-list", "--count"];
        all.extend(arguments);
        let text = self.ask(&all).await?;
        text.trim()
            .parse()
            .map_err(|_| GitError::Failed("Git gave no number.".into()))
    }

    /// Runs what the user asked for, as they would have run it.
    pub(crate) async fn act(
        &self,
        arguments: &[&str],
        limit: Duration,
    ) -> Result<Finished, GitError> {
        self.act_with(arguments, &[], limit).await
    }

    pub(crate) async fn act_with(
        &self,
        arguments: &[&str],
        variables: &[(&str, OsString)],
        limit: Duration,
    ) -> Result<Finished, GitError> {
        let mut command = base(&self.top);
        command
            .args([
                // Each of these would do more than was shown, or put work at risk.
                "-c",
                "submodule.recurse=false",
                "-c",
                "merge.autoStash=false",
                "-c",
                "rebase.autoStash=false",
                "-c",
                "rebase.updateRefs=false",
                "-c",
                "rebase.autoSquash=false",
                "-c",
                "color.ui=false",
            ])
            .args(arguments)
            // Nobody is there to write a message or to answer a question.
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", ":")
            .env("GIT_MERGE_AUTOEDIT", "no");
        let own_ssh = ["GIT_SSH_COMMAND", "GIT_SSH"].map(env::var_os);
        let has_own = own_ssh.iter().flatten().any(|value| !value.is_empty())
            || ["core.sshcommand", "ssh.variant"]
                .iter()
                .any(|key| self.setting(key).is_some());
        if !has_own {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        command.envs(variables.iter().map(|(name, value)| (name, value)));
        run(command, None, limit).await
    }

    /// [`Self::act`] on this machine, for a command that has to succeed.
    pub(crate) async fn change(&self, arguments: &[&str]) -> Result<String, GitError> {
        let done = self.act(arguments, LOCAL_LIMIT).await?;
        if done.ok() {
            Ok(done.text())
        } else {
            let complaint = if done.err.trim().is_empty() {
                done.text()
            } else {
                done.err
            };
            Err(GitError::Failed(format!(
                "Git could not do it.\n{}",
                said(&complaint)
            )))
        }
    }

    /// Fetches these branches, whatever the configuration of the remote says, and no tags.
    pub(crate) async fn fetch_branches(
        &self,
        remote: &str,
        branches: &[&str],
    ) -> Result<(), GitError> {
        let specs = branches
            .iter()
            .map(|branch| format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}"));
        let specs: Vec<String> = specs.collect();
        let mut arguments = vec![
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            remote,
        ];
        arguments.extend(specs.iter().map(String::as_str));
        let done = self.act(&arguments, FETCH_LIMIT).await?;
        if done.ok() {
            return Ok(());
        }
        if done.err.contains("couldn't find remote ref") {
            return Err(GitError::Changed(format!(
                "`{}` is no longer on the server.",
                branches.join("`, `")
            )));
        }
        Err(from_server(&done.err))
    }

    /// What the server has under these names right now: name to commit or tag object.
    pub(crate) async fn on_server(
        &self,
        remote: &str,
        patterns: &[&str],
    ) -> Result<BTreeMap<String, String>, GitError> {
        let mut arguments = vec!["ls-remote", remote];
        arguments.extend(patterns);
        let done = self.act(&arguments, FETCH_LIMIT).await?;
        if !done.ok() {
            return Err(from_server(&done.err));
        }
        let text = done.text();
        let one = |line: &str| {
            let (id, name) = line.split_once('\t')?;
            Some((name.to_owned(), id.to_owned()))
        };
        Ok(text.lines().filter_map(one).collect())
    }

    /// The remotes, `origin` first.
    pub(crate) fn remotes(&self) -> Vec<&str> {
        let name = |one: &'_ Setting| {
            let name = one.key.strip_prefix("remote.")?.strip_suffix(".url")?;
            // The name ends up in arguments.
            is_ref_name(name).then_some(name.len())
        };
        let mut names: Vec<&str> = Vec::new();
        for one in &self.settings {
            if let Some(length) = name(one) {
                let name = &one.key["remote.".len()..][..length];
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names.sort_by_key(|name| *name != "origin");
        names
    }

    pub(crate) fn main_remote(&self) -> Option<&str> {
        self.remotes().first().copied()
    }

    pub(crate) fn address(&self, remote: &str) -> Option<&str> {
        // The first address is the one Git fetches from.
        let key = format!("remote.{remote}.url");
        let found = self.settings.iter().find(|one| one.key == key);
        found.map(|one| one.value.as_str())
    }

    /// What the remote is set to fetch, without the lines about tags. Empty if there are none, so
    /// that the settings count as they are.
    pub(crate) fn fetches_beside_tags(&self, remote: &str) -> Vec<&str> {
        let key = format!("remote.{remote}.fetch");
        let all = self.settings.iter().filter(|one| one.key == key);
        let (tags, others): (Vec<&str>, Vec<&str>) = all
            .map(|one| one.value.as_str())
            .partition(|spec| spec.contains(":refs/tags/"));
        if tags.is_empty() {
            Vec::new()
        } else {
            others
        }
    }

    pub(crate) fn upstream(&self, branch: &str) -> Option<Upstream> {
        let remote = self.setting(&format!("branch.{branch}.remote"))?;
        let merge = self.setting(&format!("branch.{branch}.merge"))?;
        let name = merge.strip_prefix("refs/heads/")?;
        (self.remotes().contains(&remote) && is_ref_name(name)).then(|| Upstream {
            remote: remote.to_owned(),
            branch: name.to_owned(),
        })
    }

    /// Where `git push` would send `branch`, which in a fork is not where it comes from.
    pub(crate) fn push_remote(&self, branch: &str) -> Option<&str> {
        let known = self.remotes();
        let wanted = [
            self.setting(&format!("branch.{branch}.pushremote")),
            self.setting("remote.pushdefault"),
            self.setting(&format!("branch.{branch}.remote")),
        ];
        let mut wanted = wanted.into_iter().flatten();
        wanted
            .find(|name| known.contains(name))
            .or_else(|| known.first().copied())
    }

    pub(crate) async fn refs(&self) -> Result<Refs, GitError> {
        let text = self
            .ask(&[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(symref)%00%(worktreepath)",
                "refs/heads",
                "refs/remotes",
            ])
            .await?;
        let mut refs = Refs::default();
        for line in text.lines() {
            let mut fields = line.split('\0');
            let mut next = || fields.next().unwrap_or_default();
            let (name, commit, points_to, worktree) = (next(), next(), next(), next());
            let one = Ref {
                commit: commit.to_owned(),
                worktree: (!worktree.is_empty()).then(|| worktree.to_owned()),
            };
            if let Some(name) = name.strip_prefix("refs/heads/") {
                if is_ref_name(name) {
                    refs.heads.insert(name.to_owned(), one);
                }
            } else if let Some(name) = name.strip_prefix("refs/remotes/") {
                if let Some(remote) = name.strip_suffix("/HEAD") {
                    let base = format!("refs/remotes/{remote}/");
                    if let Some(branch) = points_to.strip_prefix(&base) {
                        refs.defaults.insert(remote.to_owned(), branch.to_owned());
                    }
                } else if is_ref_name(name) {
                    refs.remotes.insert(name.to_owned(), one);
                }
            }
        }
        Ok(refs)
    }

    /// The branch new clones start with. As the server said when this one was made, otherwise a
    /// usual name that exists.
    pub(crate) fn default_branch(&self, refs: &Refs) -> Option<String> {
        let remote = self.main_remote();
        if let Some(name) = remote.and_then(|remote| refs.defaults.get(remote)) {
            return Some(name.clone());
        }
        let exists = |name: &&str| match remote {
            Some(remote) => refs.tracking(remote, name).is_some(),
            None => refs.heads.contains_key(*name),
        };
        let usual = ["main", "master", "trunk"].into_iter().find(exists);
        usual.map(str::to_owned)
    }

    /// Submodules count as changed only when another commit of theirs is checked out: looking
    /// into them would run what *their* configuration names.
    pub(crate) async fn stand(&self) -> Result<Stand, GitError> {
        let done = self
            .read(&[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=dirty",
            ])
            .await?;
        if !done.ok() {
            return Err(GitError::Failed(format!(
                "`git status` failed.\n{}",
                said(&done.err)
            )));
        }
        Ok(stand_in(&done.text()))
    }

    pub(crate) fn underway(&self) -> Option<Underway> {
        let has = |name: &str| self.dir.join(name).exists();
        if has("rebase-merge") || has("rebase-apply") {
            Some(Underway::Rebase)
        } else if has("MERGE_HEAD") {
            Some(Underway::Merge)
        } else if has("CHERRY_PICK_HEAD") {
            Some(Underway::CherryPick)
        } else if has("REVERT_HEAD") {
            Some(Underway::Revert)
        } else if has("BISECT_LOG") {
            Some(Underway::Bisect)
        } else {
            None
        }
    }

    /// Whether a rebase of `branch` is underway in any worktree. It is checked out nowhere then.
    pub(crate) fn is_rebased(&self, branch: &str) -> bool {
        let others = fs::read_dir(self.common.join("worktrees"));
        let others = others.into_iter().flatten().flatten().map(|one| one.path());
        let full = format!("refs/heads/{branch}");
        others.chain([self.common.clone()]).any(|dir| {
            ["rebase-merge", "rebase-apply"].iter().any(|part| {
                let name = fs::read_to_string(dir.join(part).join("head-name"));
                name.is_ok_and(|name| name.trim() == full)
            })
        })
    }

    pub(crate) fn last_fetch(&self) -> Option<SystemTime> {
        // Each worktree has its own, and they share what was fetched.
        let times = [&self.dir, &self.common].map(|dir| {
            let about = fs::metadata(dir.join("FETCH_HEAD")).ok()?;
            about.modified().ok()
        });
        times.into_iter().flatten().max()
    }

    pub(crate) async fn commit(&self, name: &str) -> Result<Option<String>, GitError> {
        let asked = format!("{name}^{{commit}}");
        let done = self
            .read(&["rev-parse", "--verify", "--quiet", &asked])
            .await?;
        let text = done.text();
        Ok(is_commit_id(text.trim()).then(|| text.trim().to_owned()))
    }

    pub(crate) async fn contains(&self, holder: &str, commit: &str) -> Result<bool, GitError> {
        let done = self
            .read(&["merge-base", "--is-ancestor", commit, holder])
            .await?;
        Ok(done.ok())
    }

    /// Which of these commits are in this repository. One that the server names may not have
    /// been fetched yet.
    pub(crate) async fn known(&self, commits: &[&str]) -> Result<HashSet<String>, GitError> {
        let ids = commits.iter().filter(|id| is_commit_id(id));
        let lines: Vec<String> = ids.map(|id| format!("{id}^{{commit}}\n")).collect();
        let asked = lines.concat();
        if asked.is_empty() {
            return Ok(HashSet::new());
        }
        let format = "--batch-check=%(objectname) %(objecttype)";
        let done = self
            .read_with(&["cat-file", format], &[], Some(asked.into_bytes()))
            .await?;
        let text = done.text();
        let found = text.lines().filter_map(|line| line.strip_suffix(" commit"));
        Ok(found.map(str::to_owned).collect())
    }

    /// The first line and the date of each of these commits, by commit. All of them have to
    /// be here.
    pub(crate) async fn described(
        &self,
        commits: &[&str],
    ) -> Result<BTreeMap<String, (String, String)>, GitError> {
        if commits.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut arguments = vec![
            "log",
            "--no-ext-diff",
            "--no-walk=unsorted",
            "--format=%H%x00%s%x00%cI",
        ];
        arguments.extend(commits);
        let text = self.ask(&arguments).await?;
        let one = |line: &str| {
            let mut fields = line.split('\0');
            let (id, subject, date) = (fields.next()?, fields.next()?, fields.next()?);
            Some((id.to_owned(), (subject.to_owned(), date.to_owned())))
        };
        Ok(text.lines().filter_map(one).collect())
    }

    /// Files that differ between two commits.
    pub(crate) async fn changed(&self, from: &str, to: &str) -> Result<Vec<String>, GitError> {
        let text = self
            .ask(&[
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                from,
                to,
            ])
            .await?;
        Ok(names_in(&text))
    }

    /// Puts two commits together without touching the checkout. Whatever objects that makes go
    /// to a folder that is removed again.
    pub(crate) async fn merged(&self, ours: &str, theirs: &str) -> Merged {
        let objects = self.common.join("objects");
        // Git reads several folders from the variable, and its way to quote differs by version.
        let is_plain = objects
            .to_str()
            .is_some_and(|path| !path.contains(['"', if cfg!(windows) { ';' } else { ':' }]));
        let Ok(scratch) = tempfile::tempdir() else {
            return Merged::Unknown;
        };
        if !is_plain {
            return Merged::Unknown;
        }
        let done = self
            .read_with(
                &[
                    "merge-tree",
                    "--write-tree",
                    "-z",
                    "--name-only",
                    "--no-messages",
                    ours,
                    theirs,
                ],
                &[
                    ("GIT_OBJECT_DIRECTORY", scratch.path().into()),
                    ("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects.into()),
                ],
                None,
            )
            .await;
        let Ok(done) = done else {
            return Merged::Unknown;
        };
        let names = names_in(&done.text());
        match (done.code, names.split_first()) {
            (Some(0), Some((tree, _))) if is_commit_id(tree) => Merged::Clean(tree.clone()),
            (Some(1), Some((tree, files))) if is_commit_id(tree) => {
                let mut files = files.to_vec();
                files.dedup();
                Merged::Conflicts(files)
            }
            _ => Merged::Unknown,
        }
    }

    pub(crate) async fn patch_ids(&self, diff: Vec<u8>) -> Result<Vec<String>, GitError> {
        let done = self
            .read_with(&["patch-id", "--stable"], &[], Some(diff))
            .await?;
        let text = done.text();
        let first = |line: &str| line.split(' ').next().map(str::to_owned);
        Ok(text.lines().filter_map(first).collect())
    }

    /// Untracked and ignored files that going from one commit to another would replace. Git
    /// itself protects the untracked ones and replaces ignored ones without a word.
    pub(crate) async fn in_the_way(&self, from: &str, to: &str) -> Result<Vec<String>, GitError> {
        let text = self
            .ask(&[
                "diff-tree",
                "-r",
                "-z",
                "--name-status",
                "--no-renames",
                from,
                to,
            ])
            .await?;
        let words = names_in(&text);
        let (mut added, mut gone) = (Vec::new(), std::collections::HashSet::new());
        for [state, path] in words.as_chunks().0 {
            match state.as_str() {
                "A" => added.push(path.clone()),
                "D" => drop(gone.insert(path.to_lowercase())),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for path in added {
            // Where capitals make no difference, a renamed file seems to be in its own way.
            if gone.contains(&path.to_lowercase()) {
                continue;
            }
            if let Some(blocker) = self.blocker(&path, &gone) {
                found.push(blocker);
            }
        }
        // A folder may be there only for tracked files that make way.
        let mut really = Vec::new();
        for path in found {
            if !self.top.join(&path).is_dir() || self.holds_untracked(&path).await? {
                really.push(path);
            }
        }
        // What is staged as new is not untracked, but would be in the way all the same.
        really.sort();
        really.dedup();
        Ok(really)
    }

    /// What is on the disk where `path` should go.
    fn blocker(&self, path: &str, gone: &std::collections::HashSet<String>) -> Option<String> {
        let mut upto = String::new();
        for part in path.split('/') {
            if !upto.is_empty() {
                upto.push('/');
            }
            upto.push_str(part);
            let about = fs::symlink_metadata(self.top.join(&upto)).ok()?;
            let is_whole = upto.len() == path.len();
            if (is_whole || !about.is_dir()) && !gone.contains(&upto.to_lowercase()) {
                return Some(upto);
            }
        }
        None
    }

    async fn holds_untracked(&self, folder: &str) -> Result<bool, GitError> {
        // Without an exclude option this lists ignored files too.
        let arguments = [
            "--literal-pathspecs",
            "ls-files",
            "--others",
            "-z",
            "--",
            folder,
        ];
        Ok(!self.ask(&arguments).await?.is_empty())
    }

    /// The hook of this name that Git would run, if there is one.
    pub(crate) fn has_hook(&self, name: &str) -> bool {
        // Since 2.54 hooks can also be written in the configuration.
        let configured = self.settings.iter().any(|one| {
            let rest = one.key.strip_prefix("hook.");
            rest.is_some_and(|rest| rest.rsplit('.').next() == Some("event")) && one.value == name
        });
        let dir = match self.setting("core.hookspath") {
            Some(path) => match (path.strip_prefix("~/"), home()) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => self.top.join(path),
            },
            None => self.common.join("hooks"),
        };
        configured || is_program(&dir.join(name))
    }

    /// Keeps `commit` from being tidied away, under a name no list of branches shows.
    pub(crate) async fn keep(&self, label: &str, commit: &str) -> Result<String, GitError> {
        let seconds = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let mut last = GitError::Failed("Git could not keep a copy.".into());
        // Two in one second must not share a name.
        for extra in 0..5 {
            let name = format!("refs/codevello/backup/{label}/{seconds}-{extra}");
            match self.change(&["update-ref", &name, commit, ""]).await {
                Ok(_) => return Ok(name),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Writes the files as they are now, untracked ones included, into a commit, without
    /// touching them or the index. Works in the middle of a conflict too.
    pub(crate) async fn snapshot(&self, head: &str) -> Result<String, GitError> {
        let scratch = tempfile::tempdir()
            .map_err(|error| GitError::Failed(format!("No room for a copy: {error}")))?;
        let mut variables: Vec<(&str, OsString)> =
            vec![("GIT_INDEX_FILE", scratch.path().join("index").into())];
        for name in ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"] {
            variables.push((name, "Codevello".into()));
        }
        for name in ["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"] {
            variables.push((name, "codevello@localhost".into()));
        }
        let step = |arguments: Vec<String>| {
            let variables = &variables;
            async move {
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                let done = self.act_with(&arguments, variables, LOCAL_LIMIT).await?;
                if done.ok() {
                    Ok(done.text().trim().to_owned())
                } else {
                    Err(GitError::Failed(format!(
                        "No copy of your files could be made, so nothing was changed.\n{}",
                        said(&done.err)
                    )))
                }
            }
        };
        let words = |text: &[&str]| text.iter().map(|&word| word.to_owned()).collect();
        step(words(&["read-tree", head])).await?;
        step(words(&["add", "--all", "--", "."])).await?;
        // Ignored files that were added all the same are left out by that.
        let ignored = [
            "ls-files",
            "--cached",
            "--ignored",
            "--exclude-standard",
            "-z",
        ];
        let ignored = names_in(&self.ask(&ignored).await?);
        let ignored = ignored.into_iter();
        let there: Vec<String> = ignored
            .filter(|path| fs::symlink_metadata(self.top.join(path)).is_ok())
            .collect();
        for some in there.chunks(ADDED_AT_ONCE) {
            let mut arguments = words(&["--literal-pathspecs", "add", "--force", "--"]);
            arguments.extend(some.iter().cloned());
            step(arguments).await?;
        }
        let tree = step(words(&["write-tree"])).await?;
        step(words(&[
            "commit-tree",
            "--no-gpg-sign",
            "-p",
            head,
            "-m",
            "Files as they were, kept by Codevello",
            &tree,
        ]))
        .await
    }

    /// Commits, newest first, as `<short id> <subject>`.
    pub(crate) async fn log(&self, range: &[&str], most: usize) -> Result<Vec<String>, GitError> {
        let most = format!("--max-count={most}");
        let mut arguments = vec!["log", "--no-ext-diff", &most, "--format=%h %s (%an)"];
        arguments.extend(range);
        Ok(self
            .ask(&arguments)
            .await?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// What Git knows the user as, for the names of branches.
    pub(crate) fn user(&self) -> String {
        let email = self.setting("user.email").unwrap_or_default();
        let local = email.split('@').next().unwrap_or_default();
        // Hosts hand out addresses such as `1234+name@`.
        let local = local.rsplit('+').next().unwrap_or_default();
        if local.is_empty() {
            self.setting("user.name").unwrap_or_default().to_owned()
        } else {
            local.to_owned()
        }
    }
}

fn base(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(folder).arg("--no-pager");
    for name in FOREIGN {
        command.env_remove(name);
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        // Answers are read by this program, and only the English ones are known.
        .env("LC_ALL", "C")
        .env_remove("LANGUAGE");
    command
}

fn nothing_runs(command: &mut Command) {
    command.arg("--no-optional-locks");
    for setting in NOTHING_RUNS {
        command.args(["-c", setting]);
    }
    command
        // A partial clone would otherwise fetch what it lacks.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "");
}

fn unopened(folder: &Path, complaint: &str) -> GitError {
    if complaint.contains("dubious ownership") {
        GitError::Untrusted(folder.display().to_string().replace('\\', "/"))
    } else if complaint.contains("not a git repository")
        || complaint.contains("must be run in a work tree")
        || complaint.contains("cannot use bare repository")
    {
        GitError::NotARepository
    } else {
        GitError::Failed(format!(
            "Git cannot read this repository.\n{}",
            said(complaint)
        ))
    }
}

/// `git config --list --show-scope -z`: the scope, then the key and value, each ended by a zero.
fn settings_in(listing: &[u8]) -> Vec<Setting> {
    let text = String::from_utf8_lossy(listing);
    let mut words = text.split('\0');
    let mut settings = Vec::new();
    while let (Some(scope), Some(entry)) = (words.next(), words.next()) {
        // A key alone means `true`.
        let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
        // Those given on the command line are this program's own.
        if scope != "command" {
            settings.push(Setting {
                local: !matches!(scope, "system" | "global"),
                key: key.to_owned(),
                value: value.to_owned(),
            });
        }
    }
    settings
}

/// Filters run on `git status`, merge drivers on a trial merge. What the user defined stays;
/// what only the repository defines is switched off, a merge driver so that it reports a
/// conflict.
fn guards(settings: &[Setting]) -> Result<Vec<String>, GitError> {
    let mut guards = Vec::new();
    for one in settings.iter().filter(|one| one.local) {
        let off = match (one.key.split('.').next(), one.key.rsplit('.').next()) {
            (Some("filter"), Some("clean" | "smudge" | "process")) => "",
            (Some("filter"), Some("required")) | (Some("merge"), Some("driver")) => "false",
            _ => continue,
        };
        let own = settings
            .iter()
            .rev()
            .find(|own| !own.local && own.key == one.key);
        let value = own.map_or(off, |own| own.value.as_str());
        // `-c` ends the key at the first `=`.
        if one.key.contains(['=', '\n']) {
            return Err(GitError::Failed(format!(
                "The configuration of this repository names a program under `{}`, which cannot \
                 be switched off. Remove it from `.git/config`.",
                one.key.escape_default()
            )));
        }
        guards.push(format!("{}={value}", one.key));
    }
    Ok(guards)
}

pub(crate) fn names_in(text: &str) -> Vec<String> {
    let names = text.split('\0').filter(|name| !name.is_empty());
    names.map(str::to_owned).collect()
}

fn stand_in(text: &str) -> Stand {
    let mut stand = Stand::default();
    let mut words = text.split('\0');
    while let Some(line) = words.next() {
        if let Some(id) = line.strip_prefix("# branch.oid ") {
            stand.head = is_commit_id(id).then(|| id.to_owned());
        } else if let Some(name) = line.strip_prefix("# branch.head ") {
            stand.branch = (name != "(detached)").then(|| name.to_owned());
        }
        // Before the path stand 8 words, 9 for a rename and 10 for a conflict.
        let (kind, before) = match line.as_bytes().first() {
            Some(b'1') => ('1', 8),
            Some(b'2') => ('2', 9),
            Some(b'u') => ('u', 10),
            Some(b'?') => ('?', 1),
            _ => continue,
        };
        let Some(path) = line.splitn(before + 1, ' ').nth(before) else {
            continue;
        };
        let code = line.split(' ').nth(1).unwrap_or_default();
        let code = if kind == '?' { "??" } else { code };
        let entry = Entry {
            kind: match kind {
                'u' => EntryKind::Conflicted,
                '?' => EntryKind::Untracked,
                _ => EntryKind::Tracked {
                    staged: !code.starts_with('.'),
                    unstaged: !code.ends_with('.'),
                },
            },
            code: code.to_owned(),
            path: path.to_owned(),
            from: (kind == '2').then(|| words.next().unwrap_or_default().to_owned()),
        };
        stand.entries.push(entry);
    }
    stand
}

fn home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os("HOME")
        .or_else(|| env::var_os(name))
        .map(PathBuf::from)
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(path: &Path) -> bool {
    path.is_file() || path.with_extension("exe").is_file()
}

/// Without `..` in it, where the system can say.
fn resolved(path: &Path) -> PathBuf {
    let Ok(real) = fs::canonicalize(path) else {
        return path.to_owned();
    };
    // Git does not take the long form Windows answers with.
    match real.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(short) if !short.starts_with("UNC") => PathBuf::from(short),
        Some(_) => path.to_owned(),
        None => real,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_only_the_repository_defines_is_switched_off() {
        let listing = b"global\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.lfs.clean\nevil\0local\0filter.x.process\nevil\0local\0merge.y.driver\nevil %A\0global\0merge.z.driver\ntrue\0";
        let guards = guards(&settings_in(listing)).unwrap();
        assert_eq!(
            guards,
            [
                "filter.lfs.clean=git-lfs clean -- %f",
                "filter.x.process=",
                "merge.y.driver=false"
            ]
        );
    }

    #[test]
    fn a_program_that_cannot_be_switched_off_is_an_error() {
        let listing = b"local\0filter.a=b.clean\nevil\0";
        assert!(guards(&settings_in(listing)).is_err());
    }

    #[test]
    fn the_state_of_files_is_read() {
        let zero = "0".repeat(40);
        let text = format!(
            "# branch.oid {zero}\0# branch.head (detached)\01 .M N... 100644 100644 100644 a b my file\02 R. N... 1 2 3 a b R100 new name\0old name\0u UU N... 1 2 3 4 a b c both\0? dir/\0"
        );
        let stand = stand_in(&text);
        assert_eq!(stand.branch, None);
        let paths: Vec<_> = stand.entries.iter().map(|one| one.path.as_str()).collect();
        assert_eq!(paths, ["my file", "new name", "both", "dir/"]);
        assert_eq!(stand.entries[1].from.as_deref(), Some("old name"));
        assert!(stand.is_staged());
        assert!(stand.has_untracked("dir/x") && !stand.has_untracked("di"));
    }
}
