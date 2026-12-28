//! Starting a branch, and going to another one.

use super::{complaint, Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::names::{collision, fill, is_ref_name};
use crate::repo::LOCAL_LIMIT;
use crate::status::NextStep;
use crate::words::{command, count};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;

/// `from` for where one stands now, without asking the server.
const HERE: &str = "HEAD";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewBranch {
    /// Such as `feature/{text}`; absent, the first one of the strategy.
    template: Option<String>,
    #[serde(default)]
    text: String,
    /// A branch, or `HEAD`; absent, where the strategy starts new branches.
    from: Option<String>,
    /// Uncommitted work comes along unless this is `false`, which puts it into the stash.
    #[serde(default = "yes")]
    take_changes: bool,
    /// For fields of the template other than `text` and `user`.
    #[serde(default)]
    values: BTreeMap<String, String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, PartialEq, Eq)]
enum Start {
    Here,
    /// The branch as the server has it when the change runs.
    Server {
        remote: String,
        branch: String,
    },
    /// A branch that is only on this machine.
    Local(String),
}

pub(super) struct Found {
    name: String,
    start: Start,
    commit: String,
}

const CHOICES: &str = "You can commit them first, start from where you are now, or leave them \
                       behind in the stash.";

impl NewBranch {
    fn start(&self, desk: &Desk) -> Result<(Start, String), GitError> {
        let wanted = self.from.as_deref().unwrap_or(&desk.strategy.start_from);
        if wanted == HERE {
            return Ok((Start::Here, desk.head()?.to_owned()));
        }
        if !is_ref_name(wanted) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a branch",
                wanted.escape_debug()
            )));
        }
        if let Some(remote) = desk.repo.main_remote() {
            if let Some(tip) = desk.refs.tracking(remote, wanted) {
                let start = Start::Server {
                    remote: remote.to_owned(),
                    branch: wanted.to_owned(),
                };
                return Ok((start, tip.commit.clone()));
            }
        }
        match desk.refs.heads.get(wanted) {
            Some(tip) => Ok((Start::Local(wanted.to_owned()), tip.commit.clone())),
            None => Err(GitError::Blocked(format!(
                "There is no branch `{wanted}` to start from. Fetch, or choose another one."
            ))),
        }
    }
}

impl Change for NewBranch {
    type Found = Found;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let mut preview = Preview::new("Create a branch", Care::Safe, "Create branch");
        desk.needs_calm(&mut preview);
        let head = desk.head()?;
        let (start, commit) = self.start(desk)?;

        let name = self.choose_name(desk, &mut preview);
        let has_work = !desk.stand.entries.is_empty();
        self.describe_start(desk, &start, &commit, &mut preview)
            .await?;
        if has_work && !self.take_changes {
            preview.step(
                "Put your uncommitted changes, new files included, into the stash.",
                Some(command(&["stash", "push", "--include-untracked"])),
            );
        }
        preview.step(
            format!("Create `{name}` and switch to it."),
            Some(command(&["switch", "--create", &name, "--no-track"])),
        );
        if has_work && self.take_changes {
            preview.step("Your uncommitted changes come along.", None);
        }
        if commit != head {
            if let Some(why) = desk
                .obstacle(&commit, has_work && !self.take_changes)
                .await?
            {
                let choices = if has_work && self.take_changes {
                    CHOICES
                } else {
                    ""
                };
                preview.block(format!("{why} {choices}").trim_end());
            }
        }
        desk.mention_hook(&mut preview, "post-checkout");
        let back = match &desk.stand.branch {
            Some(branch) => command(&["switch", branch]),
            None => command(&["switch", "--detach", &head[..10]]),
        };
        let mut undo = format!("{back}, then {}", command(&["branch", "-d", &name]));
        if has_work && !self.take_changes {
            undo.push_str(", then git stash pop --index");
        }
        preview.undo = Some(undo);

        let mut facts = vec![
            (
                "the checked out branch",
                desk.stand.branch.clone().unwrap_or_default(),
            ),
            ("the name", name.clone()),
            (
                "the start",
                match &start {
                    Start::Here => format!("commit {commit}"),
                    Start::Server { remote, branch } => format!("{remote} {branch}"),
                    Start::Local(branch) => format!("{branch} {commit}"),
                },
            ),
        ];
        if !self.take_changes {
            facts.push(("your uncommitted work", desk.stand.digest()));
        }
        Ok(Look {
            preview,
            facts,
            found: Found {
                name,
                start,
                commit,
            },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Found) -> Result<bool, GitError> {
        let Start::Server { remote, branch } = &found.start else {
            return Ok(false);
        };
        let offline = |error| match error {
            GitError::Offline(why) => GitError::Offline(format!(
                "{why}\nWithout the server you can start from the commit you are on."
            )),
            other => other,
        };
        desk.repo
            .fetch_branches(remote, &[branch])
            .await
            .map_err(offline)?;
        let there = desk.repo.on_server(remote, &["refs/heads/*"]).await?;
        let there = there
            .keys()
            .filter_map(|name| name.strip_prefix("refs/heads/"));
        if let Some(other) = collision(&found.name, there) {
            return Err(GitError::Changed(format!(
                "Nothing was done. Somebody has created `{other}` on the server. Choose other words."
            )));
        }
        Ok(true)
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let Found { name, commit, .. } = found;
        let stored = if self.take_changes || desk.stand.entries.is_empty() {
            None
        } else {
            desk.set_aside(true, &format!("Before {name}")).await?
        };
        // Git refuses to replace a changed or untracked file, and with the option an ignored one.
        let arguments = [
            "switch",
            "--no-overwrite-ignore",
            "--no-track",
            "--create",
            &name,
            &commit,
        ];
        let done = desk.repo.act(&arguments, LOCAL_LIMIT).await;
        let failed = match done {
            Ok(done) if done.ok() => None,
            Ok(done) => Some(GitError::Failed(format!(
                "The branch was not created.\n{}",
                complaint(&done)
            ))),
            Err(error) => Some(error),
        };
        // A `post-checkout` hook that fails comes after the switch.
        let is_there = desk
            .repo
            .stand()
            .await
            .is_ok_and(|now| now.branch.as_ref() == Some(&name));
        if let (Some(error), false) = (failed, is_there) {
            return Err(desk.put_back(stored.as_deref(), error).await);
        }
        let mut text = format!("You are on `{name}`.");
        if stored.is_some() {
            text.push_str(" Your earlier changes are in the stash: git stash pop --index");
        }
        Ok(Done::new(text))
    }
}

impl NewBranch {
    /// Empty if no name can be made, which blocks the preview.
    fn choose_name(&self, desk: &Desk, preview: &mut Preview) -> String {
        let first = desk.strategy.names.first().map(|one| one.template.as_str());
        let template = self.template.as_deref().or(first).unwrap_or("{text}");
        let name = match fill(template, &self.text, &desk.repo.user(), &self.values) {
            Ok(name) => name,
            Err(why) => {
                preview.block(why);
                String::new()
            }
        };
        if !name.is_empty() {
            preview.title = format!("Create `{name}`");
            let taken = desk.refs.heads.keys().map(String::as_str);
            let remote = desk.repo.main_remote().unwrap_or_default();
            if let Some(other) = collision(&name, taken.chain(desk.refs.of_remote(remote))) {
                preview.block(if other == name {
                    format!("There already is a branch `{name}`. Choose other words.")
                } else {
                    format!(
                        "`{name}` cannot exist beside the branch `{other}`. Choose other words."
                    )
                });
            }
        }
        name
    }

    async fn describe_start(
        &self,
        desk: &Desk,
        start: &Start,
        commit: &str,
        preview: &mut Preview,
    ) -> Result<(), GitError> {
        match start {
            Start::Here => preview.step("Start from the commit you are on.", None),
            Start::Server { remote, branch } => {
                preview.step(
                    format!("Fetch the newest `{branch}` and start from it, without touching your own `{branch}`."),
                    Some(command(&["fetch", remote, branch])),
                );
                self.warn_of_own(desk, branch, commit, preview).await?;
            }
            Start::Local(branch) => {
                preview.step(format!("Start from your `{branch}`."), None);
                if desk.repo.main_remote().is_some() {
                    preview.warn(format!(
                        "The server has no `{branch}`, as far as is known here."
                    ));
                }
            }
        }
        Ok(())
    }

    /// Commits made on the own copy of the start branch would silently not be in the new one.
    async fn warn_of_own(
        &self,
        desk: &Desk,
        branch: &str,
        there: &str,
        preview: &mut Preview,
    ) -> Result<(), GitError> {
        if desk.stand.branch.as_deref() != Some(branch) {
            return Ok(());
        }
        let not = format!("^{there}");
        let own = desk.repo.count(&[desk.head()?, &not]).await?;
        if own > 0 {
            preview.warn(format!(
                "{} on your `{branch}` that the server does not have will not be in the new \
                 branch. To take them along, start from where you are.",
                count(own, "commit")
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct SwitchBranch {
    name: String,
}

impl Change for SwitchBranch {
    /// The remote to follow, for a branch that is not here yet.
    type Found = Option<String>;

    async fn look(&self, desk: &Desk) -> Result<Look<Self::Found>, GitError> {
        let name = &self.name;
        if !is_ref_name(name) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a branch",
                name.escape_debug()
            )));
        }
        let mut preview = Preview::new(format!("Switch to `{name}`"), Care::Safe, "Switch");
        desk.needs_calm(&mut preview);
        let head = desk.head()?;
        let remote = desk.repo.main_remote();
        let (commit, follow) = if let Some(here) = desk.refs.heads.get(name) {
            if desk.stand.branch.as_ref() == Some(name) {
                preview.block(format!("You are on `{name}` already."));
            } else if let Some(folder) = &here.worktree {
                preview.block(format!(
                    "`{name}` is checked out in {folder}. Open that folder instead."
                ));
            }
            preview.step("Switch to it.", Some(command(&["switch", name])));
            (here.commit.clone(), None)
        } else if let Some((remote, there)) =
            remote.and_then(|remote| Some((remote, desk.refs.tracking(remote, name)?)))
        {
            let full = format!("{remote}/{name}");
            preview.step(
                format!(
                    "Create `{name}` here as the server has it, {}, and switch to it.",
                    desk.as_fetched()
                ),
                Some(command(&["switch", "--create", name, "--track", &full])),
            );
            (there.commit.clone(), Some(remote.to_owned()))
        } else {
            return Err(GitError::Blocked(format!(
                "There is no branch `{name}`. If it is new on the server, fetch first."
            )));
        };
        if !desk.stand.entries.is_empty() {
            preview.step("Your uncommitted changes come along.", None);
        }
        if let Some(why) = desk.obstacle(&commit, false).await? {
            preview.block(format!(
                "{why} Commit them first, or put them into the stash."
            ));
        }
        if desk.stand.branch.is_none() {
            let loose = desk
                .repo
                .count(&[head, "--not", "--branches", "--remotes", "--tags"])
                .await?;
            if loose > 0 {
                preview.block(format!(
                    "You have {} that belong to no branch and would be hard to find again. \
                     Create a branch here first.",
                    count(loose, "commit")
                ));
            }
        }
        desk.mention_hook(&mut preview, "post-checkout");
        preview.undo = Some(match &desk.stand.branch {
            Some(branch) => command(&["switch", branch]),
            None => command(&["switch", "--detach", &head[..10]]),
        });
        Ok(Look {
            preview,
            facts: vec![
                (
                    "the checked out branch",
                    desk.stand.branch.clone().unwrap_or_default(),
                ),
                ("the checked out commit", head.to_owned()),
                ("the other branch", commit),
            ],
            found: follow,
        })
    }

    async fn act(&self, desk: Desk, follow: Self::Found) -> Result<Done, GitError> {
        let name = self.name.as_str();
        let full = follow.map(|remote| format!("{remote}/{name}"));
        let mut arguments = vec!["switch", "--no-overwrite-ignore", "--no-guess"];
        match &full {
            Some(full) => arguments.extend(["--create", name, "--track", full]),
            None => arguments.push(name),
        }
        let done = desk.repo.act(&arguments, LOCAL_LIMIT).await?;
        let now = desk.again().await?;
        if now.stand.branch.as_deref() != Some(name) {
            return Err(GitError::Failed(format!(
                "The branch is still the same.\n{}",
                complaint(&done)
            )));
        }
        let mut answer = Done::new(format!("You are on `{name}`."));
        let behind = now
            .status()
            .await?
            .upstream
            .map_or(0, |upstream| upstream.behind);
        if behind > 0 {
            answer.next = Some(NextStep::new(
                format!("Bring `{name}` up to date"),
                format!("The server has {} more.", count(behind, "commit")),
                "Update",
                json!({ "kind": "git.updateBranch", "how": "merge", "from": "upstream" }),
            ));
        }
        Ok(answer)
    }
}
