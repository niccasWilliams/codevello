//! Changes to a repository in two steps. A change is looked at, which says in words what would
//! happen, and then run, which first looks again: if what was shown no longer holds, nothing
//! is done.

#![allow(
    clippy::unused_async_trait_impl,
    reason = "some changes need no look at the disk, and all have one shape"
)]

mod abort;
mod branch;
mod delete;
mod fetch;
mod push;
mod remote_branch;
mod remote_version;
mod save;
mod tag;
mod tags;
mod update;

use crate::desk::Desk;
use crate::error::{said, GitError};
use crate::status::NextStep;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;

const PIPELINE: &str = ".gitlab-ci.yml";

/// How much care a change asks of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Care {
    /// Easily taken back and seen by nobody else.
    Safe,
    /// Others see it.
    Shared,
    /// Something is replaced or removed. The user types a name first.
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub text: String,
    pub detail: Option<String>,
}

/// What would happen, for the user to decide.
#[derive(Debug, Clone)]
pub struct Preview {
    pub title: String,
    pub care: Care,
    pub steps: Vec<Step>,
    pub warnings: Vec<String>,
    /// Why it cannot be done now, with the way out.
    pub blocked: Option<String>,
    pub undo: Option<String>,
    pub button: String,
    pub confirm: Option<String>,
}

impl Preview {
    fn new(title: impl Into<String>, care: Care, button: &str) -> Self {
        Self {
            title: title.into(),
            care,
            steps: Vec::new(),
            warnings: Vec::new(),
            blocked: None,
            undo: None,
            button: button.to_owned(),
            confirm: None,
        }
    }

    fn step(&mut self, text: impl Into<String>, detail: Option<String>) {
        self.steps.push(Step {
            text: text.into(),
            detail,
        });
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.warnings.push(text.into());
    }

    /// The first reason stays: it is the one to settle first.
    fn block(&mut self, why: impl Into<String>) {
        self.blocked.get_or_insert(why.into());
    }
}

/// What a change answers when it is done.
#[derive(Debug, Clone, Serialize)]
pub struct Done {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<NextStep>,
}

impl Done {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            url: None,
            next: None,
        }
    }
}

type Running = Pin<Box<dyn Future<Output = Result<Done, GitError>> + Send>>;

/// A change that was looked at.
pub struct Plan {
    pub preview: Preview,
    run: Box<dyn FnOnce() -> Running + Send>,
}

impl Plan {
    pub async fn run(self) -> Result<Done, GitError> {
        if let Some(why) = self.preview.blocked {
            return Err(GitError::Blocked(why));
        }
        (self.run)().await
    }

    /// The preview and what does it, to keep apart until the user has decided.
    pub fn split(self) -> (Preview, Box<dyn FnOnce() -> Running + Send>) {
        (self.preview, self.run)
    }
}

/// What a preview rests on, each with its name. If one differs at the second look, the change
/// is off.
type Facts = Vec<(&'static str, String)>;

struct Look<T> {
    preview: Preview,
    facts: Facts,
    /// What [`Change::act`] needs, as found by the last look.
    found: T,
}

trait Change: Send + Sync + 'static {
    type Found: Send + 'static;

    /// Whether it consists of steps on this machine that belong together. Such a change is
    /// ended properly even if nobody waits for it any more; any other is stopped then.
    const IN_ONE_PIECE: bool = true;

    /// Finds out what would happen. Changes nothing and asks no server.
    fn look(&self, desk: &Desk)
        -> impl Future<Output = Result<Look<Self::Found>, GitError>> + Send;

    /// Asks the server for what the second look needs. May be given up at any time.
    fn refresh(
        &self,
        _desk: &Desk,
        _found: &Self::Found,
    ) -> impl Future<Output = Result<bool, GitError>> + Send {
        async { Ok(false) }
    }

    fn act(
        &self,
        desk: Desk,
        found: Self::Found,
    ) -> impl Future<Output = Result<Done, GitError>> + Send;
}

async fn plan<C: Change>(desk: Desk, change: C) -> Result<Plan, GitError> {
    let shown = change.look(&desk).await?;
    let (preview, facts) = (shown.preview, shown.facts);
    let run = move || -> Running {
        Box::pin(async move {
            let mut desk = desk.again().await?;
            let mut now = change.look(&desk).await?;
            compare(&facts, &now)?;
            if change.refresh(&desk, &now.found).await? {
                desk = desk.again().await?;
                now = change.look(&desk).await?;
                compare(&facts, &now)?;
            }
            if !C::IN_ONE_PIECE {
                return change.act(desk, now.found).await;
            }
            let work = tokio::spawn(async move { change.act(desk, now.found).await });
            work.await
                .unwrap_or_else(|_| Err(GitError::Failed("The change was interrupted.".into())))
        })
    };
    Ok(Plan {
        preview,
        run: Box::new(run),
    })
}

fn compare<T>(shown: &Facts, now: &Look<T>) -> Result<(), GitError> {
    let differs = shown.iter().find(|fact| !now.facts.contains(fact));
    if let Some((what, _)) = differs {
        return Err(GitError::Changed(format!(
            "Nothing was done: {what} is no longer as it was shown. Look at it again."
        )));
    }
    match &now.preview.blocked {
        Some(why) => Err(GitError::Changed(format!("Nothing was done. {why}"))),
        None => Ok(()),
    }
}

fn wanted<T: for<'a> Deserialize<'a>>(request: Value) -> Result<T, GitError> {
    T::deserialize(request).map_err(|error| GitError::Invalid(error.to_string()))
}

impl Desk {
    /// Looks at the change `kind`, such as `newBranch`. `None` if there is none of that name.
    pub async fn prepare(self, kind: &str, request: Value) -> Result<Option<Plan>, GitError> {
        Ok(Some(match kind {
            "fetch" => plan(self, wanted::<fetch::Fetch>(request)?).await?,
            "newBranch" => plan(self, wanted::<branch::NewBranch>(request)?).await?,
            "switchBranch" => plan(self, wanted::<branch::SwitchBranch>(request)?).await?,
            "updateBranch" => plan(self, wanted::<update::UpdateBranch>(request)?).await?,
            "takeRemote" => plan(self, remote_version::TakeRemote).await?,
            "push" => plan(self, wanted::<push::Push>(request)?).await?,
            "openMergeRequest" => plan(self, wanted::<push::OpenMergeRequest>(request)?).await?,
            "deleteBranch" => plan(self, wanted::<delete::DeleteBranch>(request)?).await?,
            "newTag" => plan(self, wanted::<tag::NewTag>(request)?).await?,
            "pushBranch" => plan(self, wanted::<push::PushBranch>(request)?).await?,
            "fetchBranch" => plan(self, wanted::<remote_branch::FetchBranch>(request)?).await?,
            "forwardBranch" => plan(self, wanted::<remote_branch::ForwardBranch>(request)?).await?,
            "pushTag" => plan(self, wanted::<tags::PushTag>(request)?).await?,
            "fetchTag" => plan(self, wanted::<tags::FetchTag>(request)?).await?,
            "deleteTag" => plan(self, wanted::<tags::DeleteTag>(request)?).await?,
            "abort" => plan(self, abort::Abort).await?,
            "saveStrategy" => plan(self, wanted::<save::SaveStrategy>(request)?).await?,
            _ => return Ok(None),
        }))
    }

    /// Blocks what cannot be done in the middle of a merge or the like.
    fn needs_calm(&self, preview: &mut Preview) {
        if let Some(underway) = self.repo.underway() {
            let what = underway.words();
            preview.block(format!(
                "A {what} is underway. Finish it, or go back to before it."
            ));
        } else if self
            .stand
            .entries
            .iter()
            .any(|one| one.kind == crate::repo::EntryKind::Conflicted)
        {
            preview.block("Some files have conflicts. Settle them first.");
        }
    }

    /// Says that a hook of the user or the repository will run, as with plain Git.
    fn mention_hook(&self, preview: &mut Preview, name: &str) {
        if self.repo.has_hook(name) {
            preview.warn(format!(
                "This repository has a `{name}` hook. It runs, as it would with plain Git."
            ));
        }
    }

    /// Whether `commit` has a pipeline file, so that a push of it may start something.
    async fn has_pipeline(&self, commit: &str) -> Result<bool, GitError> {
        let file = format!("{commit}:{PIPELINE}");
        Ok(self.repo.read(&["cat-file", "-e", &file]).await?.ok())
    }

    fn head(&self) -> Result<&str, GitError> {
        self.stand
            .head
            .as_deref()
            .ok_or_else(|| GitError::Blocked("There is no commit yet.".into()))
    }

    /// How many commits up to the current one no branch or tag holds.
    async fn loose(&self) -> Result<usize, GitError> {
        match (&self.stand.branch, &self.stand.head) {
            (None, Some(head)) => {
                let others = [head, "--not", "--branches", "--remotes", "--tags"];
                self.repo.count(&others).await
            }
            _ => Ok(0),
        }
    }

    /// Blocks leaving commits that would be hard to find again.
    async fn needs_a_branch(&self, preview: &mut Preview) -> Result<(), GitError> {
        let loose = self.loose().await?;
        if loose > 0 {
            preview.block(format!(
                "You have {} that belong to no branch and would be hard to find again. Create a \
                 branch here first.",
                crate::words::count(loose, "commit")
            ));
        }
        Ok(())
    }

    /// Why going from the current commit to `to` with the files as they are would fail or lose
    /// something. `set_aside` are uncommitted changes stored away before.
    async fn obstacle(&self, to: &str, set_aside: bool) -> Result<Option<String>, GitError> {
        let head = self.head()?;
        let (changed, in_the_way) =
            tokio::join!(self.repo.changed(head, to), self.repo.in_the_way(head, to));
        let (touched, mut in_the_way) = (self.stand.touched(&changed?), in_the_way?);
        if set_aside {
            in_the_way.retain(|path| !self.stand.has_untracked(path));
        }
        if !in_the_way.is_empty() {
            return Ok(Some(format!(
                "Git does not track {} here, but the other side has files of that name. Rename \
                 or move yours first, so that they are not replaced.",
                crate::words::names(&in_the_way)
            )));
        }
        if !touched.is_empty() && !set_aside {
            return Ok(Some(format!(
                "You have uncommitted changes in {}, which differ on the other side too.",
                crate::words::names(&touched)
            )));
        }
        Ok(None)
    }

    /// Stores uncommitted work, untracked files included, in the stash. `None` if there was
    /// none.
    async fn set_aside(&self, untracked: bool, why: &str) -> Result<Option<String>, GitError> {
        let before = self.stash().await?;
        let mut arguments = vec!["stash", "push", "--message", why];
        if untracked {
            arguments.push("--include-untracked");
        }
        self.repo.change(&arguments).await?;
        let after = self.stash().await?;
        Ok(after.filter(|after| Some(after) != before.as_ref()))
    }

    async fn stash(&self) -> Result<Option<String>, GitError> {
        self.repo.commit("refs/stash").await
    }

    /// Puts back what [`Self::set_aside`] stored, after the step that needed it failed.
    async fn put_back(&self, stored: Option<&str>, error: GitError) -> GitError {
        let Some(stored) = stored else {
            return error;
        };
        // Another program may have stored something since.
        let is_newest = self.stash().await.ok().flatten().as_deref() == Some(stored);
        let back = if is_newest {
            self.repo.change(&["stash", "pop", "--index"]).await.is_ok()
        } else {
            false
        };
        if back {
            error
        } else {
            GitError::Failed(format!(
                "{error}\nYour uncommitted changes are safe in the stash. Bring them back with: \
                 git stash apply --index {stored}"
            ))
        }
    }
}

/// What a command complained about, or said if it did not complain.
fn complaint(done: &crate::process::Finished) -> String {
    let text = said(&done.err);
    if text.is_empty() {
        said(&done.text())
    } else {
        text
    }
}
