//! A new version: one tag, made and pushed.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::{said, GitError};
use crate::names::{is_commit_id, is_ref_name};
use crate::repo::{LOCAL_LIMIT, PUSH_LIMIT};
use crate::strategy::VersionSource;
use crate::version::{next, parse, part_of, series, tags, Tag};
use crate::words::command;
use serde::Deserialize;

const PIPELINE: &str = ".gitlab-ci.yml";

#[derive(Deserialize)]
pub(super) struct NewTag {
    /// Absent or empty: the next version is suggested.
    name: Option<String>,
    /// A branch or a full commit id. Absent: the branch versions are made on.
    on: Option<String>,
    #[serde(default)]
    message: String,
    /// The part to suggest the next version of, such as `sdk` where tags are `sdk/1.2.0`.
    part: Option<String>,
}

pub(super) struct Found {
    name: String,
    commit: String,
    remote: String,
    /// The branch on the server that must contain the commit.
    branch: String,
}

impl Change for NewTag {
    type Found = Found;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let Some(remote) = desk.repo.main_remote().map(str::to_owned) else {
            return Err(GitError::Blocked(
                "This repository has no server to publish a version on.".into(),
            ));
        };
        let wanted = &desk.strategy.versions;
        let branch = wanted
            .branch
            .clone()
            .unwrap_or_else(|| desk.strategy.last_stage().to_owned());
        let Some(tip) = desk
            .refs
            .tracking(&remote, &branch)
            .map(|one| one.commit.clone())
        else {
            return Err(GitError::Blocked(format!(
                "There is no branch `{branch}` on the server to make a version of."
            )));
        };
        let on = self
            .on
            .as_deref()
            .filter(|on| !on.is_empty())
            .unwrap_or(&branch);
        let commit = if is_commit_id(on) {
            desk.repo.commit(on).await?
        } else if is_ref_name(on) {
            desk.tip(on).map(str::to_owned)
        } else {
            return Err(GitError::Invalid(format!(
                "`{}` is no branch or commit",
                on.escape_debug()
            )));
        };
        let commit = commit
            .ok_or_else(|| GitError::Blocked(format!("There is no branch or commit `{on}`.")))?;

        let tags = tags(&desk.repo).await?;
        let mut preview = Preview::new("Publish a version", Care::Shared, "Publish version");
        let name = self.choose_name(desk, &tags, &commit, &mut preview).await?;
        preview.title = format!("Publish version `{name}`");
        if let Some(tag) = tags.iter().find(|tag| tag.commit == commit) {
            preview.warn(format!("The same commit is `{}` already.", tag.name));
        }
        compare_with_series(&name, &tags, wanted.pattern.as_deref(), &mut preview);
        if !desk.repo.contains(&tip, &commit).await? {
            preview.block(format!(
                "The commit is not on `{branch}` on the server, {}, and versions are made there.",
                desk.as_fetched()
            ));
        }
        if wanted.from == VersionSource::None && !tags.is_empty() {
            preview.warn("The strategy says that this repository has no versions.");
        }

        let subject = desk.repo.log(&["--no-walk", &commit], 1).await?.concat();
        preview.step(
            format!("Name this commit `{name}`: {subject}"),
            Some(command(&self.arguments(&name, &commit))),
        );
        let full = format!("refs/tags/{name}");
        preview.step(
            format!("Push this one tag to `{remote}`."),
            Some(command(&["push", &remote, &full])),
        );
        let pipeline = format!("{commit}:{PIPELINE}");
        if desk.repo.read(&["cat-file", "-e", &pipeline]).await?.ok() {
            preview.warn("The pipeline for tags starts by itself. If it publishes something, others can use it at once.");
        }
        desk.mention_hook(&mut preview, "pre-push");
        // What was used once is out in the world, so nothing is promised here.
        preview.undo = None;
        Ok(Look {
            preview,
            facts: vec![
                ("the name", name.clone()),
                ("the commit", commit.clone()),
                ("the branch for versions", branch.clone()),
            ],
            found: Found {
                name,
                commit,
                remote,
                branch,
            },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Found) -> Result<bool, GitError> {
        let Found {
            name,
            commit,
            remote,
            branch,
        } = found;
        let full = format!("refs/tags/{name}");
        if !desk.repo.on_server(remote, &[&full]).await?.is_empty() {
            return Err(GitError::Changed(format!(
                "Nothing was done. The server has a tag `{name}` already, which is not here yet. Fetch and choose the next one."
            )));
        }
        desk.repo.fetch_branches(remote, &[branch]).await?;
        // Compared here and not by looking again: a branch that only moved on is no reason to
        // stop, as long as the shown commit is on it.
        let now = desk
            .repo
            .commit(&format!("refs/remotes/{remote}/{branch}"))
            .await?;
        let is_there = match now {
            Some(tip) => desk.repo.contains(&tip, commit).await?,
            None => false,
        };
        if is_there {
            Ok(false)
        } else {
            Err(GitError::Changed(format!(
                "Nothing was done. The commit is no longer on `{branch}`."
            )))
        }
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let Found {
            name,
            commit,
            remote,
            ..
        } = found;
        let made = desk
            .repo
            .act(&self.arguments(&name, &commit), LOCAL_LIMIT)
            .await?;
        if !made.ok() {
            return Err(GitError::Failed(format!(
                "The tag was not made.\n{}",
                said(&made.err)
            )));
        }
        let full = format!("refs/tags/{name}");
        let object = desk.repo.ask(&["rev-parse", "--verify", &full]).await?;
        let spec = format!("{full}:{full}");
        // An empty lease: only if the server has no tag of that name.
        let lease = format!("--force-with-lease={full}:");
        let arguments = [
            "push",
            "--porcelain",
            "--no-follow-tags",
            &lease,
            &remote,
            &spec,
        ];
        let error = match desk.repo.act(&arguments, PUSH_LIMIT).await {
            Ok(done) if done.ok() => {
                return Ok(Done::new(format!("`{name}` is published.")));
            }
            Ok(done) => super::push::refused(&desk, &done),
            // It may have arrived all the same, so the tag stays here.
            Err(error) => {
                return Err(GitError::Failed(format!(
                    "{error}\nThe tag `{name}` is here, but maybe not on the server. Fetch to find out."
                )))
            }
        };
        // A tag that is only here would look like a version nobody can get.
        let _ = desk
            .repo
            .change(&["update-ref", "-d", &full, object.trim()])
            .await;
        Err(error)
    }
}

impl NewTag {
    fn arguments<'a>(&'a self, name: &'a str, commit: &'a str) -> Vec<&'a str> {
        let message = self.message.trim();
        if message.is_empty() {
            vec!["tag", name, commit]
        } else {
            // A line that starts with `#` is part of the message and no comment.
            vec![
                "tag",
                "--annotate",
                "--cleanup=whitespace",
                "--message",
                message,
                name,
                commit,
            ]
        }
    }

    /// The tags of the part that was asked for, otherwise all.
    fn of_part(&self, tags: &[Tag]) -> Vec<Tag> {
        let Some(part) = &self.part else {
            return tags.to_vec();
        };
        let is_of =
            |tag: &&Tag| parse(&tag.name).is_some_and(|(before, _)| part_of(before) == part);
        tags.iter().filter(is_of).cloned().collect()
    }

    /// The name given, or the next version. Empty if there is none, which blocks the preview.
    async fn choose_name(
        &self,
        desk: &Desk,
        tags: &[Tag],
        commit: &str,
        preview: &mut Preview,
    ) -> Result<String, GitError> {
        let given = self.name.as_deref().map(str::trim).unwrap_or_default();
        let name = if !given.is_empty() {
            given.to_owned()
        } else if let Some((name, why)) = next(&desk.repo, &self.of_part(tags), commit).await? {
            preview.warn(format!("`{name}` is a suggestion. {why}"));
            name
        } else {
            preview.block(match self.part.as_deref() {
                Some(part) => format!(
                    "There is no version of `{}` yet to go on from. Choose a name, such as `sdk/1.0.0`.",
                    part.escape_debug()
                ),
                None => "There is no version yet to go on from. Choose a name, such as `1.0.0`.".into(),
            });
            return Ok(String::new());
        };
        if !is_ref_name(&name) {
            preview.block(format!(
                "`{}` is not a name a tag can have.",
                name.escape_debug()
            ));
        }
        if let Some(other) = tags.iter().find(|tag| tag.name.eq_ignore_ascii_case(&name)) {
            preview.block(format!(
                "There already is a tag `{}`. Versions are not made twice; choose the next one.",
                other.name
            ));
        }
        let fetched = desk
            .refs
            .remotes
            .keys()
            .filter_map(|one| one.split_once('/'));
        let mut branches = fetched
            .map(|(_, one)| one)
            .chain(desk.refs.heads.keys().map(String::as_str));
        if branches.any(|one| one == name) {
            preview.block(format!(
                "There is a branch named `{name}`. A tag of that name would be mixed up with it."
            ));
        }
        Ok(name)
    }
}

fn compare_with_series(name: &str, tags: &[Tag], pattern: Option<&str>, preview: &mut Preview) {
    // Each part has its own row of versions.
    let own = parse(name).map(|(prefix, _)| prefix.to_owned());
    let own = own.filter(|prefix| !part_of(prefix).is_empty());
    let mine = tags.iter().filter(|tag| {
        let prefix = parse(&tag.name).map(|(prefix, _)| prefix);
        prefix.is_some() && prefix == own.as_deref()
    });
    let mine: Vec<Tag> = mine.cloned().collect();
    let tags = if mine.is_empty() { tags } else { &mine };
    let pattern = pattern.filter(|_| mine.is_empty());
    let known = series(tags);
    let prefix = pattern
        .and_then(|pattern| pattern.split_once("{version}"))
        .map(|(before, _)| before.to_owned())
        .or_else(|| known.as_ref().map(|(prefix, _)| prefix.clone()));
    let Some(prefix) = prefix.filter(|_| !name.is_empty()) else {
        return;
    };
    match (parse(name), known) {
            (Some((own, version)), known) if own == prefix => {
                let newest = known.and_then(|(_, all)| all.into_iter().next());
                if let Some((_, tag)) = newest.filter(|(newest, _)| *newest > version) {
                    preview.warn(format!("`{}` is newer than this. Fine for a fix of an old version, otherwise a slip.", tag.name));
                }
            }
            _ => preview.warn(format!("Versions here look like `{prefix}1.2.3`. This one is different, so pipelines and users may not find it.")),
        }
}
