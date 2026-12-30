//! Replacing a version that is already published: the emergency path.
//!
//! The order keeps the harm of a failure in between small. The packages go first: that is the
//! step a server refuses most often, and refused, nothing has changed yet. The tag is deleted and
//! made again right after each other, so that it is gone for a moment only. Each step is sent
//! once. If no answer comes, the server is asked what is there, and nothing is sent again. What
//! was done is written down before the next step, so that the rest can be done later.

use crate::client::{Client, Project, STEADY};
use crate::error::{optional, ForgeError};
use crate::field::{flag, list, number, text};
use crate::pipelines::{PipelineRun, RunState};
use crate::refs::{covers, who};
use codevello_core::UtcTime;
use regex::Regex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io;
use std::sync::LazyLock;
use std::time::Duration;

const MAX_PACKAGES: usize = 100;
const MAX_FILES: usize = 200;
const MAX_TAGS: usize = 500;
const MAX_NOTES_CHARS: usize = 50_000;
/// GitLab starts the pipeline of a tag a moment after the tag is there.
const PIPELINE_LOOKS: u32 = 10;

const DEVELOPER: u64 = 30;
const MAINTAINER: u64 = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub tag: String,
    pub commit: String,
    /// Ids or names of the packages to delete; `None` for those that belong to the tag.
    pub packages: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub id: u64,
    pub name: String,
    pub version: String,
    pub kind: String,
    #[serde(default)]
    pub gone: bool,
    #[serde(skip)]
    pub files: Vec<String>,
    #[serde(skip)]
    pub last_download: Option<String>,
}

impl Package {
    pub fn label(&self) -> String {
        format!("{} {} ({})", self.name, self.version, self.kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldTag {
    pub commit: String,
    pub message: Option<String>,
    pub created: Option<String>,
    /// The notes of its release, which GitLab deletes along with the tag.
    pub release: Option<String>,
}

/// Who may create and delete a protected tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protection {
    /// `None` if GitLab does not show the rules.
    pub who: Option<String>,
    /// Whether the user is among them; `None` if that cannot be told.
    pub allowed: Option<bool>,
}

/// What was found out, before anything is done.
#[derive(Debug, Clone)]
pub struct Plan {
    pub tag: String,
    pub old: Option<OldTag>,
    pub commit: String,
    pub commit_title: String,
    pub packages: Vec<Package>,
    /// Packages of the same version that seem to belong to another tag, and stay.
    pub others: Vec<Package>,
    pub protection: Option<Protection>,
    /// The version to publish instead, if the tag is a version.
    pub next_version: Option<String>,
    /// The replacement that was begun and not ended.
    pub begun: Option<Record>,
    /// Why it cannot be done.
    pub blocked: Option<String>,
    last_pipeline: u64,
}

/// What is written down while a version is replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub server: String,
    pub project: String,
    pub tag: String,
    pub started: String,
    pub old_commit: String,
    pub new_commit: String,
    #[serde(default)]
    pub message: Option<String>,
    /// The notes of the release that went with the tag.
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub packages: Vec<Package>,
    #[serde(default)]
    pub tag_gone: bool,
    #[serde(default)]
    pub finished: bool,
}

/// What came of it.
#[derive(Debug, Clone)]
pub struct Replaced {
    pub done: Vec<String>,
    /// What was not done, in order. Empty if everything was.
    pub left: Vec<String>,
    pub failure: Option<String>,
    /// The pipeline the new tag started.
    pub pipeline: Option<PipelineRun>,
}

impl Plan {
    /// Whether this is still what `shown` said, in everything a decision hangs on.
    pub fn is_as(&self, shown: &Self) -> bool {
        let facts = |plan: &Self| {
            let old = plan.old.as_ref();
            let packages = plan.packages.iter();
            let packages: Vec<_> = packages.map(|one| (one.id, one.files.len())).collect();
            (
                old.map(|old| (old.commit.clone(), old.release.is_some())),
                plan.commit.clone(),
                packages,
                plan.protection.clone(),
                plan.blocked.clone(),
                plan.last_pipeline,
            )
        };
        facts(self) == facts(shown)
    }

    /// The record to begin or go on with.
    pub fn record(&self, server: &str, project: &str) -> Record {
        if let Some(begun) = &self.begun {
            return Record {
                new_commit: self.commit.clone(),
                ..begun.clone()
            };
        }
        let old = self.old.as_ref();
        Record {
            server: server.to_owned(),
            project: project.to_owned(),
            tag: self.tag.clone(),
            started: UtcTime::in_seconds(0).to_string(),
            old_commit: old.map(|old| old.commit.clone()).unwrap_or_default(),
            new_commit: self.commit.clone(),
            message: old.and_then(|old| old.message.clone()),
            release: old.and_then(|old| old.release.clone()),
            packages: self.packages.clone(),
            tag_gone: false,
            finished: false,
        }
    }
}

/// `1.4.0-rc.1`, `1.4.0rc1` and `v1.4.0rc1` are the same version to a package index.
fn plain_version(version: &str) -> String {
    static JOINTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[-_.]?(a|b|rc|dev|post)[-_.]?(\d)").expect("the pattern is valid")
    });
    let version = version.to_ascii_lowercase();
    let version = version.strip_prefix('v').unwrap_or(&version);
    let version = version.replace("alpha", "a").replace("beta", "b");
    JOINTS.replace_all(&version, "$1$2").into_owned()
}

/// The version in the name of a tag: `sdk-v1.4.0-rc.1` holds `1.4.0-rc.1`.
fn version_in(tag: &str) -> Option<&str> {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d+\.\d+(?:\.\d+)*(?:[-_.+a-zA-Z0-9]*)$").expect("valid"));
    VERSION.find(tag).map(|version| version.as_str())
}

/// The first patch version after all there are: `v1.4.2` where `v1.4.0` and `v1.4.1` exist.
fn next_patch<'a>(tag: &str, tags: impl Iterator<Item = &'a str>) -> Option<String> {
    static PARTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(.*?)(\d+)\.(\d+)\.(\d+)(?:[-+._a-zA-Z].*)?$").expect("the pattern is valid")
    });
    let parts = |tag: &str| {
        let found = PARTS.captures(tag)?;
        let line = format!("{}{}.{}", &found[1], &found[2], &found[3]);
        Some((line, found[4].parse::<u64>().ok()?))
    };
    let (line, patch) = parts(tag)?;
    let known = tags.filter_map(parts).filter(|(of, _)| *of == line);
    let highest = known.map(|(_, patch)| patch).max().unwrap_or(patch);
    Some(format!("{line}.{}", highest.max(patch).checked_add(1)?))
}

fn package(value: &Value) -> Option<Package> {
    Some(Package {
        id: number(value, "/id")?,
        name: text(value, "/name")?,
        version: text(value, "/version").unwrap_or_default(),
        kind: text(value, "/package_type").unwrap_or_else(|| "package".into()),
        gone: false,
        files: Vec::new(),
        last_download: None,
    })
}

pub(crate) fn protection(
    rules: Option<&[Value]>,
    tag: &str,
    project: &Project,
    user: Option<u64>,
) -> Option<Protection> {
    let Some(rules) = rules else {
        return Some(Protection {
            who: None,
            allowed: None,
        });
    };
    let covering = rules.iter();
    let covering = covering.filter(|rule| rule["name"].as_str().is_some_and(|p| covers(p, tag)));
    let covering: Vec<&Value> = covering.collect();
    if covering.is_empty() {
        return None;
    }
    let levels = covering
        .iter()
        .flat_map(|rule| list(rule, "/create_access_levels"));
    let mut allowed = Some(false);
    for level in levels {
        if number(level, "/deploy_key_id").is_some() {
            continue;
        }
        let one = if let Some(id) = number(level, "/user_id") {
            Some(user == Some(id))
        } else if number(level, "/group_id").is_some() {
            None
        } else {
            match (number(level, "/access_level"), project.level) {
                (Some(0), _) => Some(false),
                (Some(needed), Some(own)) => Some(own >= needed),
                _ => None,
            }
        };
        allowed = match (allowed, one) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (None, _) | (_, None) => None,
            _ => Some(false),
        };
    }
    Some(Protection {
        who: Some(who(&covering, "/create_access_levels")),
        allowed,
    })
}

fn blocked_by(plan: &Plan, project: &Project, running: Option<&PipelineRun>) -> Option<String> {
    if project.archived {
        return Some("The project is archived, so nothing in it can be changed.".into());
    }
    if let Some(running) = running {
        return Some(format!(
            "Pipeline {} of this tag is still at work and could publish the old version again. \
             Cancel it or wait for its end.",
            running.id
        ));
    }
    if let Some(protection) = &plan.protection {
        let who = protection.who.as_deref();
        match (protection.allowed, who) {
            (Some(true), _) => {}
            (Some(false), Some(who)) => {
                return Some(format!(
                    "The tag is protected. Only these may replace it: {who}. Ask one of them; the \
                     protection is there for this."
                ));
            }
            (_, Some(who)) => {
                return Some(format!(
                    "The tag is protected, and GitLab does not say whether you are one of those \
                     who may replace it: {who}. Do it on the page of the project, or ask them."
                ));
            }
            (_, None) => {
                return Some(
                    "The tag is protected, and GitLab does not show you who may replace it. Ask a \
                     maintainer of the project."
                        .into(),
                );
            }
        }
    }
    let level = project.level?;
    if level < DEVELOPER {
        return Some(
            "Moving a tag needs the role Developer in this project. Ask a maintainer.".into(),
        );
    }
    if level < MAINTAINER && !plan.packages.is_empty() {
        return Some(
            "Deleting a package needs the role Maintainer in this project. Ask one of them.".into(),
        );
    }
    None
}

impl Client {
    /// Looks at everything a replacement would touch. `begun` is the record of an earlier one.
    pub async fn plan_replacement(
        &self,
        project: &Project,
        user: Option<u64>,
        wanted: &Wanted,
        begun: Option<Record>,
    ) -> Result<Plan, ForgeError> {
        let id = project.id;
        let tag = wanted.tag.as_str();
        let old = self.tag_now(id, tag).await?;
        // A tag that is there again after it was deleted ends the earlier replacement.
        let begun = begun.filter(|begun| !(begun.finished || begun.tag_gone && old.is_some()));
        let commit = self.at(id, &["repository", "commits", &wanted.commit], &[]);
        let commit = self.get_now(commit).await.map_err(|error| match error {
            ForgeError::NotFound(_) => ForgeError::NotFound(format!(
                "GitLab does not have the commit {}. Push it first.",
                wanted.commit
            )),
            error => error,
        })?;
        let rules = self.at(id, &["protected_tags"], &[]);
        let tags = self.at(id, &["repository", "tags"], &[]);
        let runs = self.at(id, &["pipelines"], &[("ref", tag), ("per_page", "100")]);
        let (rules, tags, runs) = tokio::join!(
            self.pages(rules, MAX_TAGS, Duration::ZERO),
            self.pages(tags, MAX_TAGS, STEADY),
            self.get_now(runs)
        );
        let rules = optional(rules)?.map(|(rules, _)| rules);
        let names = optional(tags)?.map(|(tags, _)| tags).unwrap_or_default();
        let runs = runs?;
        let is_protected = match &old {
            Some((_, protected)) => *protected,
            // Gone in between: the rules are all there is to judge by.
            None => rules.is_some(),
        };
        let protection = is_protected
            .then(|| protection(rules.as_deref(), tag, project, user))
            .flatten();
        let (packages, others, missing) = match &begun {
            // Whatever else has this version by now is new.
            Some(begun) => (self.still_there(id, begun).await?, Vec::new(), None),
            None => self.packages_of(id, wanted).await?,
        };
        let next_version = next_patch(tag, names.iter().filter_map(|tag| tag["name"].as_str()));
        let mut plan = Plan {
            tag: tag.to_owned(),
            old: old.map(|(old, _)| old),
            commit: text(&commit, "/id").unwrap_or_else(|| wanted.commit.clone()),
            commit_title: text(&commit, "/title").unwrap_or_default(),
            packages,
            others,
            protection,
            next_version,
            begun,
            blocked: None,
            last_pipeline: list(&runs, "")
                .filter_map(|run| number(run, "/id"))
                .max()
                .unwrap_or(0),
        };
        let running = list(&runs, "").find(|run| {
            let state = RunState::of(run);
            !state.is_over() && state != RunState::Manual
        });
        let running = running.and_then(crate::pipelines::run);
        plan.blocked = if plan.old.is_none() && plan.begun.is_none() {
            Some(format!(
                "There is no tag {tag} on the server, so there is nothing to replace."
            ))
        } else {
            missing.or_else(|| blocked_by(&plan, project, running.as_ref()))
        };
        Ok(plan)
    }

    /// The tag as it is, and whether it is protected.
    async fn tag_now(&self, project: u64, tag: &str) -> Result<Option<(OldTag, bool)>, ForgeError> {
        let url = self.at(project, &["repository", "tags", tag], &[]);
        let found = match self.get_now(url).await {
            Ok(found) => found,
            Err(ForgeError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let release = found["release"].is_object().then(|| {
            let notes = text(&found, "/release/description").unwrap_or_default();
            notes.chars().take(MAX_NOTES_CHARS).collect()
        });
        let old = OldTag {
            commit: text(&found, "/commit/id")
                .or_else(|| text(&found, "/target"))
                .unwrap_or_default(),
            message: text(&found, "/message"),
            created: text(&found, "/created_at"),
            release,
        };
        Ok(Some((old, flag(&found, "/protected"))))
    }

    /// Of the packages in a record those that are left.
    async fn still_there(&self, project: u64, begun: &Record) -> Result<Vec<Package>, ForgeError> {
        let mut left = Vec::new();
        for package in begun.packages.iter().filter(|package| !package.gone) {
            if self.has_package(project, package.id).await? {
                left.push(self.with_files(project, package.clone()).await?);
            }
        }
        Ok(left)
    }

    async fn has_package(&self, project: u64, id: u64) -> Result<bool, ForgeError> {
        let url = self.at(project, &["packages", &id.to_string()], &[]);
        match self.get_now(url).await {
            Ok(_) => Ok(true),
            Err(ForgeError::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Adds the files and the last download, as far as GitLab shows them.
    async fn with_files(&self, project: u64, mut package: Package) -> Result<Package, ForgeError> {
        let id = package.id.to_string();
        let files = self.at(project, &["packages", &id, "package_files"], &[]);
        let about = self.at(project, &["packages", &id], &[]);
        let (files, about) = tokio::join!(
            self.pages(files, MAX_FILES, Duration::ZERO),
            self.get_now(about)
        );
        let files = optional(files)?.map(|(files, _)| files).unwrap_or_default();
        package.files = files
            .iter()
            .filter_map(|file| text(file, "/file_name"))
            .collect();
        package.last_download =
            optional(about)?.and_then(|about| text(&about, "/last_downloaded_at"));
        Ok(package)
    }

    /// The packages to delete, those of the same version that stay, and why it cannot go on.
    async fn packages_of(
        &self,
        project: u64,
        wanted: &Wanted,
    ) -> Result<(Vec<Package>, Vec<Package>, Option<String>), ForgeError> {
        let version = version_in(&wanted.tag).unwrap_or(&wanted.tag);
        let plain = plain_version(version);
        let newest = [("order_by", "created_at"), ("sort", "desc")];
        let mut queries = vec![newest.to_vec()];
        for version in [version, plain.as_str()] {
            queries.push(vec![("package_version", version)]);
        }
        let mut found: Vec<Value> = Vec::new();
        for query in &queries {
            let url = self.at(project, &["packages"], query);
            let page = self.pages(url, MAX_PACKAGES, Duration::ZERO).await;
            // Without a registry there is no package. Any other doubt must not pass for that.
            let page = match page {
                Err(ForgeError::NotFound(_)) => break,
                page => page?.0,
            };
            for one in page {
                if !found.iter().any(|known| known["id"] == one["id"]) {
                    found.push(one);
                }
            }
        }
        let (mut taken, mut others) = (Vec::new(), Vec::new());
        for value in &found {
            let Some(package) = package(value) else {
                continue;
            };
            let from = text(value, "/pipeline/ref");
            let of_tag = from.as_deref() == Some(wanted.tag.as_str());
            let of_version = plain_version(&package.version) == plain;
            if let Some(chosen) = &wanted.packages {
                let id = package.id.to_string();
                let named = of_version && chosen.contains(&package.name);
                if chosen.contains(&id) && (of_version || of_tag) || named {
                    taken.push(package);
                } else if of_version || of_tag {
                    others.push(package);
                }
            } else if of_tag || of_version && from.is_none() {
                taken.push(package);
            } else if of_version {
                others.push(package);
            }
        }
        let missing = wanted.packages.iter().flatten().find(|chosen| {
            let is_it = |one: &Package| one.name == **chosen || one.id.to_string() == **chosen;
            !taken.iter().any(is_it)
        });
        let missing = missing.map(|name| {
            format!("There is no package {name} of the version {version} in this project.")
        });
        let mut packages = Vec::new();
        for package in taken {
            packages.push(self.with_files(project, package).await?);
        }
        Ok((packages, others, missing))
    }

    /// Does what `plan` says, step by step, and stops at the first that fails. `save` writes the
    /// record down; if it cannot even at the start, nothing is done.
    pub async fn replace(
        &self,
        project: &Project,
        plan: &Plan,
        record: &mut Record,
        save: &mut (dyn FnMut(&Record) -> io::Result<()> + Send),
        pause: Duration,
    ) -> Replaced {
        let mut replaced = Replaced {
            done: Vec::new(),
            left: Vec::new(),
            failure: None,
            pipeline: None,
        };
        let outcome = self
            .steps(project.id, plan, record, save, &mut replaced.done)
            .await;
        if let Err(why) = outcome {
            replaced.failure = Some(why);
            let packages = record.packages.iter();
            let packages =
                packages.filter(|one| !one.gone && plan.packages.iter().any(|p| p.id == one.id));
            replaced.left = packages
                .map(|one| format!("Delete the package {}", one.label()))
                .collect();
            if !record.tag_gone {
                replaced.left.push(format!("Delete the tag {}", plan.tag));
            }
            let short = short(&plan.commit);
            replaced
                .left
                .push(format!("Create the tag {} at {short}", plan.tag));
            return replaced;
        }
        replaced.pipeline = self.new_pipeline(project.id, plan, pause).await;
        replaced
    }

    async fn steps(
        &self,
        project: u64,
        plan: &Plan,
        record: &mut Record,
        save: &mut (dyn FnMut(&Record) -> io::Result<()> + Send),
        done: &mut Vec<String>,
    ) -> Result<(), String> {
        save(record).map_err(|error| {
            format!("What is done could not be written down, so nothing was begun: {error}")
        })?;
        // After the first step the server itself shows what is left if this cannot be saved.
        let mut note = |record: &Record| {
            if let Err(error) = save(record) {
                tracing::warn!("cannot save the state of a replacement: {error}");
            }
        };
        for package in &plan.packages {
            let url = self.at(project, &["packages", &package.id.to_string()], &[]);
            match self.change(Method::DELETE, url, None).await {
                Ok(_) | Err(ForgeError::NotFound(_)) => {}
                Err(ForgeError::Unanswered(why)) => {
                    if self.has_package(project, package.id).await != Ok(false) {
                        return Err(format!("Deleting {}: {why}", package.label()));
                    }
                }
                Err(error) => return Err(format!("Deleting {}: {error}", package.label())),
            }
            for one in &mut record.packages {
                one.gone |= one.id == package.id;
            }
            note(record);
            done.push(format!("Deleted the package {}", package.label()));
        }
        if let Some(old) = &plan.old {
            self.delete_tag(project, &plan.tag, old).await?;
            record.tag_gone = true;
            note(record);
            done.push(format!(
                "Deleted the tag {} at {}",
                plan.tag,
                short(&old.commit)
            ));
        }
        self.make_tag(project, plan, record.message.as_deref())
            .await?;
        record.finished = true;
        note(record);
        done.push(format!(
            "Created the tag {} at {}",
            plan.tag,
            short(&plan.commit)
        ));
        Ok(())
    }

    async fn delete_tag(&self, project: u64, tag: &str, old: &OldTag) -> Result<(), String> {
        let failed = |why: &dyn std::fmt::Display| format!("Deleting the tag {tag}: {why}");
        // Deleting packages took a while, in which somebody may have moved it.
        match self.tag_now(project, tag).await {
            Ok(Some((now, _))) if now.commit == old.commit => {}
            Ok(None) => return Ok(()),
            Ok(Some(_)) => return Err(failed(&"somebody has moved it meanwhile.")),
            Err(error) => return Err(failed(&error)),
        }
        let url = self.at(project, &["repository", "tags", tag], &[]);
        match self.change(Method::DELETE, url, None).await {
            Ok(_) | Err(ForgeError::NotFound(_)) => Ok(()),
            Err(ForgeError::Unanswered(why)) => match self.tag_now(project, tag).await {
                Ok(None) => Ok(()),
                _ => Err(failed(&why)),
            },
            Err(error) => Err(failed(&error)),
        }
    }

    async fn make_tag(
        &self,
        project: u64,
        plan: &Plan,
        message: Option<&str>,
    ) -> Result<(), String> {
        let tag = plan.tag.as_str();
        let mut body = json!({ "tag_name": tag, "ref": plan.commit });
        if let Some(message) = message {
            body["message"] = json!(message);
        }
        let url = self.at(project, &["repository", "tags"], &[]);
        let failed = |why: &dyn std::fmt::Display| {
            format!("Creating the tag {tag}: {why} The tag does not exist at the moment.")
        };
        match self.change(Method::POST, url, Some(&body)).await {
            Ok(_) => Ok(()),
            Err(ForgeError::Unanswered(why)) => match self.tag_now(project, tag).await {
                Ok(Some((now, _))) if now.commit == plan.commit => Ok(()),
                Ok(Some(_)) => Err(format!("Creating the tag {tag}: somebody else made it.")),
                Ok(None) => Err(failed(&why)),
                Err(_) => Err(format!("Creating the tag {tag}: {why}")),
            },
            Err(error) => Err(failed(&error)),
        }
    }

    async fn new_pipeline(
        &self,
        project: u64,
        plan: &Plan,
        pause: Duration,
    ) -> Option<PipelineRun> {
        let query = [("ref", plan.tag.as_str()), ("sha", plan.commit.as_str())];
        let url = self.at(project, &["pipelines"], &query);
        for look in 0..PIPELINE_LOOKS {
            if look > 0 {
                tokio::time::sleep(pause).await;
            }
            let runs = self.get_now(url.clone()).await.ok()?;
            let runs = list(&runs, "").filter_map(crate::pipelines::run);
            let new = runs.filter(|run| run.id > plan.last_pipeline);
            if let Some(mut run) = new.max_by_key(|run| run.id) {
                run.tag = true;
                return Some(run);
            }
        }
        None
    }
}

/// The first characters of a commit, as people write it.
pub fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_found_in_tags_and_compared_as_an_index_does() {
        assert_eq!(version_in("v1.4.0"), Some("1.4.0"));
        assert_eq!(version_in("sdk/python-1.4.0-rc.1"), Some("1.4.0-rc.1"));
        assert_eq!(version_in("nightly"), None);
        for same in ["1.4.0-rc.1", "1.4.0rc1", "v1.4.0.rc1"] {
            assert_eq!(plain_version(same), "1.4.0rc1");
        }
        assert_ne!(plain_version("1.4.0"), plain_version("1.4.01"));
    }

    #[test]
    fn the_next_patch_comes_after_all_there_are() {
        let tags = ["v1.4.0", "v1.4.1", "v1.5.0", "1.4.9", "v1.4.2-rc.1"];
        let next = |tag| next_patch(tag, tags.into_iter());
        assert_eq!(next("v1.4.0").as_deref(), Some("v1.4.3"));
        assert_eq!(next("v1.5.0").as_deref(), Some("v1.5.1"));
        assert_eq!(next("latest"), None);
    }

    #[test]
    fn protection_says_who_and_whether_the_user_is_one_of_them() {
        let project = |level| Project {
            id: 1,
            path: "platform/sdk".into(),
            default_branch: None,
            url: String::new(),
            level,
            archived: false,
        };
        let rule = |levels: Value| vec![json!({ "name": "v*", "create_access_levels": levels })];
        let maintainers = json!({ "access_level": 40, "access_level_description": "Maintainers" });
        let allowed = |levels: Value, level| {
            let rules = rule(levels);
            protection(Some(&rules), "v1.0.0", &project(level), Some(7))
                .unwrap()
                .allowed
        };
        assert_eq!(allowed(json!([maintainers]), Some(30)), Some(false));
        assert_eq!(allowed(json!([maintainers]), Some(40)), Some(true));
        assert_eq!(allowed(json!([maintainers]), None), None);
        assert_eq!(
            allowed(json!([maintainers, { "user_id": 7 }]), Some(30)),
            Some(true)
        );
        assert_eq!(
            allowed(json!([{ "access_level": 0 }]), Some(50)),
            Some(false)
        );
        let key = json!([{ "access_level": 40, "deploy_key_id": 3 }]);
        assert_eq!(allowed(key, Some(50)), Some(false));
        let rules = rule(json!([maintainers]));
        assert_eq!(
            protection(Some(&rules), "1.0.0", &project(None), None),
            None
        );
        assert_eq!(
            protection(None, "1.0.0", &project(None), None).unwrap().who,
            None
        );
    }
}
