//! How changes travel in a repository: over which branches, under which names, and what makes a
//! version. Three things can say so, the nearest first: the user, a file of the repository, and
//! the repository's own past.

use crate::error::GitError;
use crate::names::{fill, is_ref_name};
use crate::repo::Repo;
use codevello_core::fsutil::write_private;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const SHARED_FILE: &str = ".codevello/repository.json";
const MAX_FILE: u64 = 1024 * 1024;
const MAX_STAGES: usize = 8;
const MAX_NAMES: usize = 12;
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Stages,
    Trunk,
    ReleaseBranches,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub kind: Kind,
    pub name: String,
    /// Long-lived branches in order. What reached the last one counts as done.
    pub stages: Vec<String>,
    pub start_from: String,
    #[serde(default)]
    pub names: Vec<NameTemplate>,
    #[serde(default)]
    pub merge_request: MergeRequestDefaults,
    #[serde(default)]
    pub versions: Versions,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameTemplate {
    pub label: String,
    pub template: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequestDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_branch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub squash: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    pub from: VersionSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Such as `v{version}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VersionSource {
    #[default]
    None,
    Tags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Private,
    Shared,
    Guessed,
}

/// The answer to `git/strategy`.
#[derive(Debug, Clone, Serialize)]
pub struct StrategyAnswer {
    pub strategy: Strategy,
    pub origin: Origin,
    pub evidence: Vec<String>,
    pub detected: Strategy,
    pub presets: Vec<Strategy>,
}

impl Strategy {
    /// Refuses what no repository could mean. Both a form and a file of a repository end here.
    pub fn check(&self) -> Result<(), String> {
        let text = |what: &str, text: &str, most: usize| {
            if text.chars().count() > most {
                Err(format!("The {what} is longer than {most} characters."))
            } else if text.contains(|c: char| c.is_control() && c != '\n' && c != '\t') {
                Err(format!("The {what} contains control characters."))
            } else {
                Ok(())
            }
        };
        let branch = |name: &str| {
            if is_ref_name(name) {
                Ok(())
            } else {
                let name: String = name.chars().take(80).collect();
                Err(format!(
                    "`{}` is not a name a branch can have.",
                    name.escape_debug()
                ))
            }
        };
        if self.name.trim().is_empty() {
            return Err("The strategy needs a name.".into());
        }
        text("name", &self.name, 80)?;
        text("summary", &self.summary, 500)?;
        if self.stages.is_empty() || self.stages.len() > MAX_STAGES {
            return Err(format!(
                "Name between one and {MAX_STAGES} long-lived branches."
            ));
        }
        for (at, stage) in self.stages.iter().enumerate() {
            branch(stage)?;
            if self.stages[..at].contains(stage) {
                return Err(format!("`{stage}` is named twice."));
            }
        }
        branch(&self.start_from)?;
        if self.names.len() > MAX_NAMES {
            return Err(format!(
                "There can be at most {MAX_NAMES} templates for names."
            ));
        }
        for one in &self.names {
            text("label of a template", &one.label, 60)?;
            text("template", &one.template, 120)?;
            if !one.template.contains("{text}") {
                return Err(format!("The template `{}` lacks `{{text}}`.", one.template));
            }
            let mut values = BTreeMap::new();
            for part in one.template.split('{').skip(1) {
                let field = part.split('}').next().unwrap_or_default();
                values.insert(field.to_owned(), "x".to_owned());
            }
            fill(&one.template, "x", "x", &values)?;
        }
        let request = &self.merge_request;
        let title = request.title.as_deref().unwrap_or_default();
        text("title", title, 255)?;
        if title.contains('\n') {
            return Err("The title has to be one line.".into());
        }
        let description = request.description.as_deref().unwrap_or_default();
        text("description", description, 8_000)?;
        if let Some(name) = &self.versions.branch {
            branch(name)?;
        }
        if let Some(pattern) = &self.versions.pattern {
            let example = pattern.replacen("{version}", "1.2.3", 1);
            if !pattern.contains("{version}") || !is_ref_name(&example) {
                return Err(format!(
                    "The pattern `{}` has to contain `{{version}}` and give the name of a tag.",
                    pattern.chars().take(80).collect::<String>().escape_debug()
                ));
            }
        }
        Ok(())
    }

    /// The stage after `branch`; for any other branch the first one.
    pub(crate) fn next_stage(&self, branch: &str) -> Option<&str> {
        let next = match self.stages.iter().position(|stage| stage == branch) {
            Some(at) => self.stages.get(at + 1),
            None => self.stages.first(),
        };
        next.map(String::as_str)
    }

    pub(crate) fn last_stage(&self) -> &str {
        self.stages
            .last()
            .map_or(self.start_from.as_str(), String::as_str)
    }
}

/// Ways to work for a user to choose from, with the names this repository uses where it has any.
pub(crate) fn presets(main: &str, tags: Option<&str>) -> Vec<Strategy> {
    let versions = |branch: &str| match tags {
        Some(pattern) => Versions {
            from: VersionSource::Tags,
            branch: Some(branch.to_owned()),
            pattern: Some(pattern.to_owned()),
        },
        None => Versions::default(),
    };
    let base = |kind, name: &str, stages: &[&str], summary: String| Strategy {
        kind,
        name: name.to_owned(),
        stages: stages.iter().map(|&stage| stage.to_owned()).collect(),
        start_from: stages.first().copied().unwrap_or(main).to_owned(),
        names: usual_names(),
        merge_request: MergeRequestDefaults {
            remove_branch: Some(true),
            ..MergeRequestDefaults::default()
        },
        versions: versions(main),
        summary,
    };
    vec![
        base(
            Kind::Stages,
            "Three stages",
            &["dev", "test", main],
            format!("A change goes to dev, then test, then {main}, each by merge request."),
        ),
        base(
            Kind::Stages,
            "Two stages",
            &["dev", main],
            format!("A change goes to dev and from there to {main}, each by merge request."),
        ),
        base(
            Kind::Trunk,
            "Main branch only",
            &[main],
            format!("Short branches start from {main} and go back to it by merge request."),
        ),
        base(
            Kind::ReleaseBranches,
            "Release branches",
            &[main],
            format!(
                "Work goes to {main}. Each release has a branch of its own that only takes fixes."
            ),
        ),
    ]
}

pub(crate) fn usual_names() -> Vec<NameTemplate> {
    let name = |label: &str, template: &str| NameTemplate {
        label: label.to_owned(),
        template: template.to_owned(),
    };
    vec![name("Feature", "feature/{text}"), name("Fix", "fix/{text}")]
}

/// What the repository itself says. It is data of somebody else: anything odd is left out with
/// a sentence that says so.
pub(crate) fn shared(repo: &Repo) -> Result<Option<Strategy>, String> {
    let path = repo.top.join(SHARED_FILE);
    let refused = |why: &str| format!("The strategy in `{SHARED_FILE}` is not used: {why}");
    // A link could lead to any file of the user.
    let is_link = [Path::new(".codevello"), Path::new(SHARED_FILE)]
        .iter()
        .any(|part| {
            fs::symlink_metadata(repo.top.join(part)).is_ok_and(|about| about.is_symlink())
        });
    if is_link {
        return Err(refused("it is a link."));
    }
    let text = match read_small(&path) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(None),
        Err(error) => return Err(refused(&format!("{error}."))),
    };
    let file: Value = serde_json::from_str(&text).map_err(|error| refused(&format!("{error}.")))?;
    let Some(strategy) = file.get("strategy").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let strategy =
        Strategy::deserialize(strategy).map_err(|error| refused(&format!("{error}.")))?;
    strategy.check().map_err(|why| refused(&why))?;
    Ok(Some(strategy))
}

fn read_small(path: &Path) -> io::Result<Option<String>> {
    match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(about) if !about.is_file() => return Err(io::Error::other("it is not a file")),
        Ok(_) => {}
    }
    let mut text = String::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_FILE {
        return Err(io::Error::other("it is too large"));
    }
    Ok(Some(text))
}

/// The choices of the user, in a file of their own configuration directory, by repository.
#[derive(Debug, Clone)]
pub struct Store {
    file: PathBuf,
}

impl Store {
    pub fn new(user_dir: &Path) -> Self {
        Self {
            file: user_dir.join("strategies.json"),
        }
    }

    /// All worktrees of a repository share one choice.
    fn key(repo: &Repo) -> String {
        repo.common.to_string_lossy().into_owned()
    }

    fn all(&self) -> Result<Map<String, Value>, GitError> {
        let broken = |why: String| {
            let path = self.file.display();
            GitError::Failed(format!("Your strategies in {path} cannot be read: {why}"))
        };
        let text = read_small(&self.file).map_err(|error| broken(error.to_string()))?;
        let Some(text) = text else {
            return Ok(Map::new());
        };
        let file: Value = serde_json::from_str(&text).map_err(|error| broken(error.to_string()))?;
        match file {
            Value::Object(all) => Ok(all),
            _ => Err(broken("it is not an object".into())),
        }
    }

    pub(crate) fn load(&self, repo: &Repo) -> Result<Option<Strategy>, GitError> {
        let all = self.all()?;
        let Some(one) = all
            .get("repositories")
            .and_then(|all| all.get(Self::key(repo)))
        else {
            return Ok(None);
        };
        let broken = |why: String| {
            let path = self.file.display();
            GitError::Failed(format!(
                "Your strategy for this repository in {path} cannot be used: {why}"
            ))
        };
        let strategy = Strategy::deserialize(one).map_err(|error| broken(error.to_string()))?;
        strategy.check().map_err(broken)?;
        Ok(Some(strategy))
    }

    /// Replaces the choice for one repository, or forgets it, and leaves the others alone.
    pub(crate) fn save(&self, repo: &Repo, strategy: Option<&Strategy>) -> Result<(), GitError> {
        let failed = |error: io::Error| {
            let path = self.file.display();
            GitError::Failed(format!("{path} could not be written: {error}"))
        };
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir).map_err(failed)?;
        }
        let _lock = lock(&self.file.with_extension("json.lock")).map_err(failed)?;
        // Read again under the lock: another window may have saved in between. A file that
        // cannot be read is left as it is.
        let mut all = self.all()?;
        all.entry("version").or_insert(json!(1));
        let repositories = all.entry("repositories").or_insert_with(|| json!({}));
        let Value::Object(repositories) = repositories else {
            return Err(failed(io::Error::other("`repositories` is not an object")));
        };
        match strategy {
            Some(strategy) => {
                repositories.insert(Self::key(repo), json!(strategy));
            }
            None => {
                repositories.remove(&Self::key(repo));
            }
        }
        let text = format!("{:#}\n", Value::Object(all));
        write_private(&self.file, text.as_bytes()).map_err(failed)
    }
}

/// The strategy somebody wrote down for the repository at `folder`, if there is one that can be
/// used. Unlike [`crate::Desk::strategy`] it looks at no history, so it is quick.
pub async fn written(folder: &Path, store: &Store) -> Option<(Strategy, Origin)> {
    let repo = Repo::open(folder).await.ok()?;
    let own = store.load(&repo).ok().flatten();
    let own = own.map(|own| (own, Origin::Private));
    own.or_else(|| Some((shared(&repo).ok()??, Origin::Shared)))
}

/// Held until it is dropped. The lock is on a file of its own, because the file itself is
/// replaced with every save.
fn lock(path: &Path) -> io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    let file = options
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_PATIENCE => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "another program has been changing it for too long",
                ));
            }
            // Some network file systems have no locks. Saving there is still atomic.
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                return Ok(None);
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_no_repository_could_mean_is_refused() {
        let good = presets("main", Some("v{version}")).remove(0);
        assert_eq!(good.check(), Ok(()));
        let bad = |change: fn(&mut Strategy)| {
            let mut one = good.clone();
            change(&mut one);
            assert!(one.check().is_err(), "{one:?}");
        };
        bad(|one| one.stages = vec!["--force".into()]);
        bad(|one| one.stages.clear());
        bad(|one| one.stages = vec!["a".into(), "a".into()]);
        bad(|one| one.start_from = "a..b".into());
        bad(|one| one.names[0].template = "feature/fixed".into());
        bad(|one| one.names[0].template = "-{text}".into());
        bad(|one| one.versions.pattern = Some("-{version}".into()));
        bad(|one| one.merge_request.title = Some("a\nb".into()));
        bad(|one| one.name = "\u{1b}[2J".into());
    }
}
