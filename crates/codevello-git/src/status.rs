//! Where one stands: the branch, its way to the main branch, and what to do next.

use crate::arrival::{arrival, Arrival, State};
use crate::desk::Desk;
use crate::error::GitError;
use crate::repo::{EntryKind, Merged, Underway};
use crate::words::count;
use codevello_core::UtcTime;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

/// More than three hints are a list to read and no help.
const MAX_NEXT: usize = 3;
/// After this long, what is known about the server is worth a look.
const OLD: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<UpstreamState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Base>,
    pub changes: Changes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underway: Option<Underway>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_fetch: Option<UtcTime>,
    pub stages: Vec<Stage>,
    pub next: Vec<NextStep>,
}

#[derive(Debug, Serialize)]
pub struct UpstreamState {
    pub name: String,
    pub ahead: usize,
    pub behind: usize,
    pub gone: bool,
}

#[derive(Debug, Serialize)]
pub struct Base {
    pub name: String,
    pub ahead: usize,
    pub behind: usize,
    pub conflicts: Conflicts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Conflicts {
    None,
    Likely,
    Unknown,
}

impl From<&Merged> for Conflicts {
    fn from(merged: &Merged) -> Self {
        match merged {
            Merged::Clean(_) => Self::None,
            Merged::Conflicts(_) => Self::Likely,
            Merged::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub conflicted: usize,
}

#[derive(Debug, Serialize)]
pub struct Stage {
    pub branch: String,
    pub state: State,
    pub missing: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct NextStep {
    pub text: String,
    pub why: String,
    /// What to ask `actions/preview`.
    pub action: Value,
    pub label: String,
}

impl NextStep {
    pub(crate) fn new(
        text: impl Into<String>,
        why: impl Into<String>,
        label: &str,
        action: Value,
    ) -> Self {
        Self {
            text: text.into(),
            why: why.into(),
            action,
            label: label.to_owned(),
        }
    }
}

impl Desk {
    /// The answer to `git/status`. Asks no server.
    pub async fn status(&self) -> Result<Status, GitError> {
        let (upstream, base, stages) =
            tokio::join!(self.upstream_state(), self.base(), self.stages());
        let mut status = Status {
            branch: self.stand.branch.clone(),
            head: self.stand.head.clone(),
            default_branch: self.repo.default_branch(&self.refs),
            upstream: upstream?,
            base: base?,
            changes: self.changes(),
            underway: self.repo.underway(),
            last_fetch: self.last_fetch(),
            stages: stages?,
            next: Vec::new(),
        };
        status.next = self.next(&status).await?;
        Ok(status)
    }

    fn changes(&self) -> Changes {
        let mut changes = Changes::default();
        for entry in &self.stand.entries {
            match entry.kind {
                EntryKind::Tracked { staged, unstaged } => {
                    changes.staged += usize::from(staged);
                    changes.unstaged += usize::from(unstaged);
                }
                EntryKind::Untracked => changes.untracked += 1,
                EntryKind::Conflicted => changes.conflicted += 1,
            }
        }
        changes
    }

    async fn upstream_state(&self) -> Result<Option<UpstreamState>, GitError> {
        let (Some((upstream, commit)), Some(head)) = (self.upstream(), &self.stand.head) else {
            return Ok(None);
        };
        let (ahead, behind) = match &commit {
            Some(commit) => self.apart(head, commit).await?,
            None => (0, 0),
        };
        Ok(Some(UpstreamState {
            name: upstream.name(),
            ahead,
            behind,
            gone: commit.is_none(),
        }))
    }

    async fn base(&self) -> Result<Option<Base>, GitError> {
        let name = match &self.stand.branch {
            Some(branch) => self.strategy.next_stage(branch),
            None => self.strategy.stages.first().map(String::as_str),
        };
        let (Some(name), Some(head)) = (name, &self.stand.head) else {
            return Ok(None);
        };
        let Some(tip) = self.tip(name) else {
            return Ok(None);
        };
        let (ahead, behind) = self.apart(head, tip).await?;
        let conflicts = if ahead == 0 || behind == 0 {
            Conflicts::None
        } else {
            Conflicts::from(&self.repo.merged(tip, head).await)
        };
        Ok(Some(Base {
            name: name.to_owned(),
            ahead,
            behind,
            conflicts,
        }))
    }

    async fn stages(&self) -> Result<Vec<Stage>, GitError> {
        let Some(head) = &self.stand.head else {
            return Ok(Vec::new());
        };
        let all = &self.strategy.stages;
        // A stage itself only has those after it to go to.
        let position = all
            .iter()
            .position(|stage| Some(stage) == self.stand.branch.as_ref());
        let mut stages = Vec::new();
        for stage in &all[position.map_or(0, |at| at + 1)..] {
            let Arrival { state, missing } = match self.tip(stage) {
                Some(tip) => arrival(&self.repo, head, tip).await?,
                None => Arrival {
                    state: State::NoBranch,
                    missing: 0,
                },
            };
            stages.push(Stage {
                branch: stage.clone(),
                state,
                missing,
            });
        }
        Ok(stages)
    }

    async fn next(&self, status: &Status) -> Result<Vec<NextStep>, GitError> {
        if let Some(underway) = status.underway {
            let what = underway.words();
            return Ok(vec![NextStep::new(
                format!("Finish the {what}, or go back to before it"),
                format!("A {what} was begun and not ended. Most other things have to wait for it."),
                "Go back",
                json!({ "kind": "git.abort" }),
            )]);
        }
        let mut next = Vec::new();
        if let Some(head) = &status.head {
            match &status.branch {
                Some(branch) if self.is_long_lived(branch) => self.on_stage(status, branch, &mut next),
                Some(branch) => self.on_branch(status, branch, head, &mut next).await?,
                None => next.push(NextStep::new(
                    "Create a branch here",
                    "No branch is checked out. Commits made now would belong to none and are \
                     easily lost.",
                    "Create branch",
                    json!({ "kind": "git.newBranch", "text": "", "from": "HEAD", "takeChanges": true }),
                )),
            }
        }
        let is_old = self
            .repo
            .last_fetch()
            .is_none_or(|time| SystemTime::now().duration_since(time).unwrap_or_default() > OLD);
        if is_old && self.repo.main_remote().is_some() {
            next.push(NextStep::new(
                "Ask the server what is new",
                format!("What is known about it is {}.", self.as_fetched()),
                "Fetch",
                json!({ "kind": "git.fetch" }),
            ));
        }
        next.truncate(MAX_NEXT);
        Ok(next)
    }

    fn on_stage(&self, status: &Status, branch: &str, next: &mut Vec<NextStep>) {
        let ahead = status
            .upstream
            .as_ref()
            .map_or(0, |upstream| upstream.ahead);
        let behind = status
            .upstream
            .as_ref()
            .map_or(0, |upstream| upstream.behind);
        let has_work = status.changes != Changes::default();
        let create = |why: String, from: &str| {
            NextStep::new(
                "Give this work a branch of its own",
                why,
                "Create branch",
                json!({ "kind": "git.newBranch", "text": "", "from": from, "takeChanges": true }),
            )
        };
        if ahead > 0 {
            let what = count(ahead, "commit");
            next.push(create(
                format!("You have {what} on `{branch}` that the server does not have. Changes get there by merge request."),
                "HEAD",
            ));
        } else if has_work {
            next.push(create(
                format!("You have uncommitted changes on `{branch}`. They come along."),
                &self.strategy.start_from,
            ));
        }
        if behind > 0 {
            next.push(NextStep::new(
                format!("Bring `{branch}` up to date"),
                format!("The server has {} more.", count(behind, "commit")),
                "Update",
                json!({ "kind": "git.updateBranch", "how": "merge", "from": "upstream" }),
            ));
        }
        if !has_work && ahead == 0 {
            next.push(NextStep::new(
                "Start something new",
                format!(
                    "A branch of its own starts from the newest `{}`.",
                    self.strategy.start_from
                ),
                "Create branch",
                json!({ "kind": "git.newBranch", "text": "", "takeChanges": true }),
            ));
        }
    }

    async fn on_branch(
        &self,
        status: &Status,
        branch: &str,
        head: &str,
        next: &mut Vec<NextStep>,
    ) -> Result<(), GitError> {
        let has_work = status.changes != Changes::default();
        let is_done = status
            .stages
            .last()
            .is_some_and(|last| last.state == State::Arrived);
        let left_server = status
            .upstream
            .as_ref()
            .is_some_and(|upstream| upstream.gone);
        // A branch without a commit of its own is in every stage too, and only just begun.
        let start = self.tip(&self.strategy.start_from);
        let is_new = start == Some(head) && status.upstream.is_none();
        if is_done && !is_new && (left_server || status.upstream.is_some()) && !has_work {
            let last = self.strategy.last_stage();
            next.push(NextStep::new(
                format!(
                    "`{branch}` is done; go on from `{}`",
                    self.strategy.start_from
                ),
                format!("All of it has arrived in `{last}`."),
                "Switch",
                json!({ "kind": "git.switchBranch", "name": self.strategy.start_from }),
            ));
            return Ok(());
        }
        let follows_own = self
            .upstream()
            .filter(|(upstream, _)| upstream.branch == branch);
        let (ahead, behind) = match (&status.upstream, &follows_own) {
            (Some(state), Some(_)) if !state.gone => (Some(state.ahead), state.behind),
            _ => (None, 0),
        };
        if behind > 0 {
            next.push(NextStep::new(
                "Take in what the server has for this branch",
                format!("It has {} you do not have here.", count(behind, "commit")),
                "Update",
                json!({ "kind": "git.updateBranch", "how": "merge", "from": "upstream" }),
            ));
        }
        if let Some(start) = start {
            let (_, missed) = self.apart(head, start).await?;
            if missed > 0 && !is_done {
                // Once others may have the commits, replacing them makes work for everybody.
                let how = if ahead.is_some() { "merge" } else { "rebase" };
                let start = &self.strategy.start_from;
                let likely = status
                    .base
                    .as_ref()
                    .is_some_and(|base| base.name == *start && base.conflicts == Conflicts::Likely);
                let why = if likely {
                    format!("`{start}` has {} more, and some touch the same lines. It only gets harder later.", count(missed, "commit"))
                } else {
                    format!("`{start}` has {} more.", count(missed, "commit"))
                };
                next.push(NextStep::new(
                    format!("Take in the newest `{start}`"),
                    why,
                    "Update",
                    json!({ "kind": "git.updateBranch", "how": how, "from": "base" }),
                ));
            }
        }
        let own = status.base.as_ref().map_or(0, |base| base.ahead);
        if behind == 0 && own > 0 && ahead != Some(0) && self.repo.main_remote().is_some() {
            next.push(NextStep::new(
                "Push your commits",
                match ahead {
                    Some(ahead) => format!("{} only on this machine.", is_or_are(ahead)),
                    None => "The server does not know this branch yet.".to_owned(),
                },
                "Push",
                json!({ "kind": "git.push" }),
            ));
        }
        // The first stage it has not reached: the ones before are behind it.
        let open = status
            .stages
            .iter()
            .find(|stage| matches!(stage.state, State::Missing | State::Partly));
        if let (Some(open), Some(0)) = (open, ahead) {
            if own > 0 || open.missing > 0 {
                next.push(NextStep::new(
                    format!("Open a merge request into `{}`", open.branch),
                    match open.state {
                        State::Partly => {
                            format!("Only a part of it seems to be in `{}`.", open.branch)
                        }
                        _ => format!("It is not in `{}` yet.", open.branch),
                    },
                    "Merge request",
                    json!({ "kind": "git.openMergeRequest", "to": open.branch }),
                ));
            }
        }
        Ok(())
    }
}

fn is_or_are(commits: usize) -> String {
    let verb = if commits == 1 { "is" } else { "are" };
    format!("{} {verb}", count(commits, "commit"))
}
