//! Finds the files of a repository that say something about it, and notices when they change.

use crate::environment::SHARED_FILE;
use crate::model::join;
use codevello_gitlab::repos::Repo;
use codevello_gitlab::source::is_settled;
use codevello_terraform::tree::FileKind;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_DEPTH: usize = 6;
const MAX_FOLDERS: usize = 1_500;
const MAX_FILES: usize = 400;
/// Counted on their own: a repository of nothing but Terraform has many small files, and they
/// should not push out the others.
const MAX_TERRAFORM: usize = 1_500;
/// Folders with code of others or results of a build.
const SKIPPED: [&str; 8] = [
    "__pycache__",
    "dist",
    "node_modules",
    "site-packages",
    "target",
    "testdata",
    "vendor",
    "venv",
];

/// What a file is, judged by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Yaml,
    PackageJson,
    PyProject,
    Requirements,
    Dockerfile,
    NpmConfig,
    PipConfig,
    Terraform(FileKind),
    /// Lock files, charts and the like: that they are there says enough.
    Marker,
}

fn kind_of(name: &str) -> Option<Kind> {
    if let Some(kind) = FileKind::of(name) {
        return Some(Kind::Terraform(kind));
    }
    let lower = name.to_ascii_lowercase();
    let ends = |end: &str| lower.ends_with(end);
    let is_docker = ["dockerfile", "containerfile"].iter().any(|word| {
        lower == *word || lower.starts_with(&format!("{word}.")) || ends(&format!(".{word}"))
    });
    Some(match lower.as_str() {
        "package.json" => Kind::PackageJson,
        "pyproject.toml" => Kind::PyProject,
        ".npmrc" => Kind::NpmConfig,
        "pip.conf" | "pip.ini" => Kind::PipConfig,
        "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" | "uv.lock" | "poetry.lock"
        | "chart.yaml" | "kustomization.yaml" | "ansible.cfg" | "cargo.toml" | "pom.xml"
        | "go.mod" | "build.gradle" | "build.gradle.kts" | "readme.md" | "setup.py" => Kind::Marker,
        _ if ends(".yml") || ends(".yaml") => Kind::Yaml,
        _ if (lower.starts_with("requirements") || lower.starts_with("constraints"))
            && (ends(".txt") || ends(".in")) =>
        {
            Kind::Requirements
        }
        _ if is_docker => Kind::Dockerfile,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    length: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let about = fs::symlink_metadata(path).ok()?;
    Some(Stamp {
        modified: about.modified().ok(),
        // Of a folder it says nothing, and differs between file systems.
        length: if about.is_dir() { 0 } else { about.len() },
    })
}

/// Everything an answer about a repository depends on, as it was. A folder changes when
/// something in it comes, goes or is replaced, so looking at the folders finds new files too.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stamps {
    known: Vec<(PathBuf, Option<Stamp>)>,
    /// Something had only just changed, and a change right after it would not show.
    is_unsettled: bool,
}

impl Stamps {
    fn add(&mut self, path: PathBuf) {
        let stamp = stamp(&path);
        self.is_unsettled |= stamp.is_some_and(|stamp| !is_settled(stamp.modified));
        self.known.push((path, stamp));
    }

    pub fn still_hold(&self) -> bool {
        let mut all = self.known.iter();
        !self.is_unsettled && all.all(|(path, known)| stamp(path) == *known)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Found {
    /// Paths inside the repository with `/` between their parts, in order.
    pub files: Vec<(String, Kind)>,
    pub stamps: Stamps,
    pub cut_short: bool,
}

/// Looks through the folder. Links are not followed: they may lead anywhere.
pub(crate) fn find(root: &Path, repo: Option<&Repo>) -> Found {
    let mut found = Found::default();
    // Read before the files are: what changes meanwhile is then read once more.
    found.stamps.add(root.join(".codevello"));
    found.stamps.add(join(root, SHARED_FILE));
    if let Some(repo) = repo {
        for path in repo.git.state_files() {
            found.stamps.add(path);
        }
    }
    let mut waiting = VecDeque::from([(root.to_owned(), String::new(), 0)]);
    let (mut looked_at, mut terraform) = (0, 0);
    while let Some((folder, prefix, depth)) = waiting.pop_front() {
        looked_at += 1;
        if looked_at > MAX_FOLDERS {
            found.cut_short = true;
            break;
        }
        found.stamps.add(folder.clone());
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        // A checkout inside of this one is a repository of its own.
        if depth > 0 && entries.iter().any(|entry| entry.file_name() == ".git") {
            continue;
        }
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{prefix}{name}");
            let Ok(about) = entry.file_type() else {
                continue;
            };
            if about.is_dir() {
                let is_hidden =
                    name.starts_with('.') && ![".gitlab", ".gitlab-ci"].contains(&&*name);
                if !is_hidden && !SKIPPED.contains(&&*name) && depth < MAX_DEPTH {
                    waiting.push_back((entry.path(), format!("{path}/"), depth + 1));
                }
            } else if about.is_file() {
                let Some(kind) = kind_of(&name) else { continue };
                let is_terraform = matches!(kind, Kind::Terraform(_));
                let (count, limit) = if is_terraform {
                    (terraform, MAX_TERRAFORM)
                } else {
                    (found.files.len() - terraform, MAX_FILES)
                };
                if count >= limit {
                    found.cut_short = true;
                    continue;
                }
                terraform += usize::from(is_terraform);
                if kind != Kind::Marker || depth == 0 {
                    found.stamps.add(entry.path());
                }
                found.files.push((path, kind));
            }
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn what_has_only_just_changed_is_looked_at_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.tf");
        let holds = |modified: SystemTime| {
            let file = fs::File::create(&path).unwrap();
            file.set_modified(modified).unwrap();
            drop(file);
            let mut stamps = Stamps::default();
            stamps.add(path.clone());
            stamps.still_hold()
        };
        let (now, hour) = (SystemTime::now(), Duration::from_secs(3600));
        assert!(holds(now - hour));
        assert!(holds(now + hour), "the clock of a server may be ahead");
        // Set again until the look follows at once, however busy the machine is.
        assert!((0..100).any(|_| !holds(SystemTime::now())));
    }
}
