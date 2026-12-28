//! Whether the changes of a branch are in another one. After a squash or a rebase the commits
//! themselves are not, so their content is looked for.

use crate::error::GitError;
use crate::repo::{names_in, Merged, Repo};
use std::collections::HashSet;

/// Commits of the other branch that are searched for a squashed one.
const MAX_SEARCHED: &str = "--max-count=500";
/// More files than this fit no command line, and hardly a branch anybody squashes.
const MAX_FILES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Arrived,
    /// Some of it is there, or it cannot be told.
    Partly,
    Missing,
    NoBranch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub state: State,
    /// Commits that are not there, neither as they are nor under another id.
    pub missing: usize,
}

impl Arrival {
    const DONE: Self = Self {
        state: State::Arrived,
        missing: 0,
    };
}

/// Whether what `commit` brought is in `stage`, both given as commits.
pub(crate) async fn arrival(repo: &Repo, commit: &str, stage: &str) -> Result<Arrival, GitError> {
    let not = format!("^{stage}");
    let absent = repo.count(&[commit, &not]).await?;
    if absent == 0 {
        return Ok(Arrival::DONE);
    }
    let base = repo.read(&["merge-base", stage, commit]).await?.text();
    let base = base.trim();
    let files = if base.is_empty() {
        Vec::new()
    } else {
        repo.changed(base, commit).await?
    };
    let can_search = !files.is_empty() && files.len() <= MAX_FILES;
    if can_search && is_untouched(repo, base, stage, &files).await? {
        // The quick answer for most branches: nobody changed these files there.
        return Ok(Arrival {
            state: State::Missing,
            missing: absent,
        });
    }
    let tree = format!("{stage}^{{tree}}");
    let by_patch = ["cherry", stage, commit];
    let its_tree = ["rev-parse", "--verify", &tree];
    let (picked, merged, tree) = tokio::join!(
        repo.ask(&by_patch),
        repo.merged(stage, commit),
        repo.ask(&its_tree),
    );
    // Merging would change nothing: everything is there, however it came.
    if matches!((&merged, &tree), (Merged::Clean(merged), Ok(tree)) if merged == tree.trim()) {
        return Ok(Arrival::DONE);
    }
    let picked = picked.unwrap_or_default();
    let alike = picked.lines().filter(|line| line.starts_with('-')).count();
    let missing = picked.lines().filter(|line| line.starts_with('+')).count();
    if missing == 0 && alike > 0 {
        return Ok(Arrival::DONE);
    }
    let trace = if can_search {
        squashed(repo, base, commit, stage, &files).await
    } else {
        Ok(Trace::None)
    };
    let found = match trace {
        // Too much to search, or no common past: the commits alone have to tell.
        Err(_) | Ok(Trace::None) if alike == 0 => State::Missing,
        Ok(Trace::Whole) => return Ok(Arrival::DONE),
        _ => State::Partly,
    };
    let missing = if missing == 0 { absent } else { missing };
    Ok(Arrival {
        state: found,
        missing,
    })
}

async fn is_untouched(
    repo: &Repo,
    base: &str,
    stage: &str,
    files: &[String],
) -> Result<bool, GitError> {
    let mut arguments = vec!["--literal-pathspecs", "diff-tree", "-r", "--name-only"];
    arguments.extend([base, stage, "--"]);
    arguments.extend(files.iter().map(String::as_str));
    Ok(repo.ask(&arguments).await?.is_empty())
}

enum Trace {
    Whole,
    Some,
    None,
}

/// Looks for a commit in `stage` that did what the whole branch does, and for files that were
/// there once as the branch has them.
async fn squashed(
    repo: &Repo,
    base: &str,
    commit: &str,
    stage: &str,
    files: &[String],
) -> Result<Trace, GitError> {
    let range = format!("{base}..{stage}");
    let in_files = |arguments: &[&str]| {
        let mut all: Vec<String> = vec!["--literal-pathspecs".into()];
        all.extend(arguments.iter().map(|&one| one.to_owned()));
        all.push("--".into());
        all.extend(files.iter().cloned());
        all
    };
    let ask = |arguments: Vec<String>| async move {
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        repo.read(&arguments).await
    };
    let plain = [
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-color",
    ];
    let own = in_files(&[&["diff-tree", "-r", "-p"], &plain[..], &[base, commit]].concat());
    let theirs = in_files(&[&["log", "-p", MAX_SEARCHED], &plain[..], &[&range]].concat());
    let raw = ["--raw", "-r", "-z", "--no-abbrev"];
    let own_files = in_files(&[&["diff-tree"], &raw[..], &plain[..], &[base, commit]].concat());
    let their_files = in_files(
        &[
            &["log", "--format=", MAX_SEARCHED],
            &raw[..],
            &plain[..],
            &[&range],
        ]
        .concat(),
    );
    let (own, theirs, own_files, their_files) =
        tokio::join!(ask(own), ask(theirs), ask(own_files), ask(their_files));
    let (own, theirs) = tokio::join!(repo.patch_ids(own?.out), repo.patch_ids(theirs?.out));
    if let Some(own) = own?.first() {
        if theirs?.contains(own) {
            return Ok(Trace::Whole);
        }
    }
    let there = versions_in(&their_files?.text());
    let is_there = versions_in(&own_files?.text())
        .iter()
        .any(|file| there.contains(file));
    Ok(if is_there { Trace::Some } else { Trace::None })
}

/// Reads `--raw -z`: the content each file got, by path. Deleted files count too.
fn versions_in(raw: &str) -> HashSet<(String, String)> {
    let words = names_in(raw);
    let mut versions = HashSet::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let word = word.trim_start_matches('\n');
        if word.starts_with(':') {
            let content = word.split(' ').nth(3).unwrap_or_default();
            if let Some(path) = words.next() {
                versions.insert((content.to_owned(), path.clone()));
            }
        }
    }
    versions
}
