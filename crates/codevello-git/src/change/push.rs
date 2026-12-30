//! Sending commits to the server, alone or with the wish for a merge request.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::{from_server, said, GitError};
use crate::names::is_ref_name;
use crate::process::Finished;
use crate::repo::PUSH_LIMIT;
use crate::status::NextStep;
use crate::web::{printed, Draft, Web};
use crate::words::{command, count, lines};
use serde::Deserialize;
use serde_json::json;
use std::fmt::Write as _;

/// Git sends an option as one line of its protocol, which holds just under 64 KiB.
const MAX_DESCRIPTION: usize = 20_000;
const MAX_TITLE: usize = 255;

/// What pushing the current branch means.
#[derive(Clone)]
pub(super) struct Outgoing {
    branch: String,
    head: String,
    remote: String,
    /// Its name on the server.
    there: String,
    /// The commit the server had when it was last asked. `None`: the branch is new there.
    known: Option<String>,
    ahead: usize,
    behind: usize,
    follows: bool,
}

impl Outgoing {
    async fn of(desk: &Desk) -> Result<Self, GitError> {
        let Some(branch) = desk.stand.branch.clone() else {
            return Err(GitError::Blocked(
                "No branch is checked out. Create one here first.".into(),
            ));
        };
        let head = desk.head()?.to_owned();
        Self::of_branch(desk, branch, head).await
    }

    /// The same for any branch of this machine, which is at `head`.
    async fn of_branch(desk: &Desk, branch: String, head: String) -> Result<Self, GitError> {
        let Some((remote, there, follows)) = desk.destination(&branch) else {
            return Err(GitError::Blocked(
                "This repository has no server yet. Add one with `git remote add origin <address>`.".into(),
            ));
        };
        let known = desk
            .refs
            .tracking(&remote, &there)
            .map(|one| one.commit.clone());
        let (ahead, behind) = if let Some(known) = &known {
            desk.apart(&head, known).await?
        } else {
            let all = format!("--remotes={remote}");
            (desk.repo.count(&[&head, "--not", &all]).await?, 0)
        };
        Ok(Self {
            branch,
            head,
            remote,
            there,
            known,
            ahead,
            behind,
            follows,
        })
    }

    fn arguments(&self, force: bool, options: &[String]) -> Vec<String> {
        let mut all: Vec<String> = ["push", "--porcelain", "--no-follow-tags"]
            .map(String::from)
            .into();
        if !self.follows {
            all.push("--set-upstream".into());
        }
        // A new branch must not meet one that somebody made under this name in the meantime,
        // so the server is told that there is none.
        if force || self.known.is_none() {
            let known = self.known.as_deref().unwrap_or_default();
            all.push(format!(
                "--force-with-lease=refs/heads/{}:{known}",
                self.there
            ));
        }
        for option in options {
            all.push("-o".into());
            all.push(option.clone());
        }
        all.push(self.remote.clone());
        all.push(format!(
            "refs/heads/{}:refs/heads/{}",
            self.branch, self.there
        ));
        all
    }

    async fn push(
        &self,
        desk: &Desk,
        force: bool,
        options: &[String],
    ) -> Result<Finished, GitError> {
        let arguments = self.arguments(force, options);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let done = desk.repo.act(&arguments, PUSH_LIMIT).await?;
        if done.ok() {
            Ok(done)
        } else {
            Err(refused(desk, &done))
        }
    }

    fn describe(&self, preview: &mut Preview, desk: &Desk, detail: Option<String>) {
        let Self { there, remote, .. } = self;
        preview.step(
            match (&self.known, self.ahead) {
                (None, 0) => {
                    format!("Create `{there}` on `{remote}`. It has no commits of its own yet.")
                }
                (None, ahead) => format!(
                    "Create `{there}` on `{remote}` with {}.",
                    count(ahead, "commit")
                ),
                (Some(_), ahead) => format!(
                    "Send {} to `{there}` on `{remote}`.",
                    count(ahead, "commit")
                ),
            },
            detail,
        );
        if !self.follows {
            preview.step(
                format!("From now on `{}` follows `{remote}/{there}`.", self.branch),
                None,
            );
        }
        desk.mention_hook(preview, "pre-push");
        let is_current = desk.stand.branch.as_ref() == Some(&self.branch);
        if is_current && !desk.stand.entries.is_empty() {
            preview.warn("Your uncommitted changes are not part of it.");
        }
    }

    fn facts(&self) -> super::Facts {
        vec![
            ("the branch to push", self.branch.clone()),
            ("your last commit", self.head.clone()),
            (
                "the place on the server",
                format!("{} {}", self.remote, self.there),
            ),
            (
                "the branch on the server",
                self.known.clone().unwrap_or_default(),
            ),
        ]
    }
}

/// Why a push failed. With `--porcelain` Git says so for each branch, on lines with `!`.
pub(super) fn refused(desk: &Desk, done: &Finished) -> GitError {
    let text = done.text();
    let line = text
        .lines()
        .find(|line| line.starts_with('!'))
        .unwrap_or_default();
    if line.contains("stale info") || line.contains("already exists") {
        return GitError::Changed(
            "Nothing was pushed: the server has something newer than what was shown. Fetch and look again.".into(),
        );
    }
    if line.contains("fetch first") || line.contains("non-fast-forward") {
        return GitError::Changed(
            "Nothing was pushed: the server has commits you do not have. Fetch, update your branch, then push again.".into(),
        );
    }
    if line.contains("remote rejected") {
        return GitError::Forbidden(format!("The server refused it.\n{}", said(&done.err)));
    }
    match from_server(&done.err) {
        // Without a word about a branch it never got to the server.
        GitError::Failed(_) if line.is_empty() && desk.repo.has_hook("pre-push") => {
            GitError::Failed(format!(
                "Nothing was pushed. The `pre-push` hook may have stopped it.\n{}",
                said(&done.err)
            ))
        }
        other => other,
    }
}

#[derive(Deserialize)]
pub(super) struct Push {
    #[serde(default)]
    force: bool,
}

impl Change for Push {
    type Found = Outgoing;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Outgoing>, GitError> {
        let out = Outgoing::of(desk).await?;
        let force = self.force && out.known.is_some();
        let mut preview = Preview::new(format!("Push `{}`", out.branch), Care::Shared, "Push");
        desk.needs_calm(&mut preview);
        let arguments = out.arguments(force, &[]);
        let detail = command(&arguments.iter().map(String::as_str).collect::<Vec<_>>());
        let is_long_lived = desk.is_long_lived(&out.there);
        if let (true, Some(known)) = (force, &out.known) {
            preview.title = format!("Replace `{}` on the server", out.there);
            preview.care = Care::Danger;
            preview.confirm = Some(out.there.clone());
            preview.button = "Replace".into();
            if is_long_lived {
                preview.block(format!(
                    "Others build on `{}`, so it is never replaced.",
                    out.there
                ));
            }
            if out.behind > 0 {
                let not = format!("^{}", out.head);
                let list = desk.repo.log(&[known, &not], 9).await?;
                preview.warn(format!(
                    "{} will no longer be in the branch on the server. Check that nobody else made them:\n{}",
                    count(out.behind, "commit"),
                    lines(&list)
                ));
            } else {
                preview.warn("Nothing needs to be replaced. A normal push does it too.");
            }
            preview.step(
                "Keep the last commit of the server under a name of its own.",
                None,
            );
            preview.step(
                format!(
                    "Replace `{}` with your version, but only if it is still at {}.",
                    out.there,
                    &known[..10]
                ),
                Some(detail),
            );
            desk.mention_hook(&mut preview, "pre-push");
            preview.undo = Some(format!(
                "Push the old commit back: git push --force-with-lease {} {}:refs/heads/{}",
                out.remote,
                &known[..10],
                out.there
            ));
        } else {
            out.describe(&mut preview, desk, Some(detail));
            if out.behind > 0 {
                preview.block(format!(
                    "The server has {} you do not have. Update your branch first.",
                    count(out.behind, "commit")
                ));
            } else if out.ahead == 0 && out.known.is_some() {
                preview.block("The server has all your commits already.");
            }
            if is_long_lived {
                preview.warn(format!(
                    "This goes straight into `{}`, past any review. Others get it with their next update.",
                    out.there
                ));
            }
        }
        Ok(Look {
            preview,
            facts: out.facts(),
            found: out,
        })
    }

    async fn act(&self, desk: Desk, out: Outgoing) -> Result<Done, GitError> {
        let force = self.force && out.known.is_some();
        let mut kept = String::new();
        if let (true, Some(known)) = (force, &out.known) {
            let name = desk.repo.keep(&out.there, known).await?;
            kept = format!(" What was there is kept as `{name}`.");
        }
        let done = out.push(&desk, force, &[]).await?;
        let mut answer = Done::new(format!("`{}` is on the server.{kept}", out.there));
        answer.url = printed(&done.err, false);
        let next = desk.strategy.next_stage(&out.branch);
        if let Some(to) = next.filter(|_| !desk.is_long_lived(&out.branch)) {
            answer.next = Some(NextStep::new(
                format!("Open a merge request into `{to}`"),
                "Then others can look at it, and the pipeline runs.",
                "Merge request",
                json!({ "kind": "git.openMergeRequest", "to": to }),
            ));
        }
        Ok(answer)
    }
}

/// Sends a branch that is not the checked out one. Never replaces anything on the server.
#[derive(Deserialize)]
pub(super) struct PushBranch {
    name: String,
    /// What protects the branch on the server, as whoever asked the server was told.
    protection: Option<String>,
}

impl Change for PushBranch {
    type Found = Outgoing;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Outgoing>, GitError> {
        let name = &self.name;
        if !is_ref_name(name) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a branch",
                name.escape_debug()
            )));
        }
        let Some(branch) = desk.refs.heads.get(name) else {
            return Err(GitError::Blocked(format!(
                "There is no branch `{name}` on this machine."
            )));
        };
        let out = Outgoing::of_branch(desk, name.clone(), branch.commit.clone()).await?;
        let mut preview = Preview::new(format!("Push `{name}`"), Care::Shared, "Push");
        let arguments = out.arguments(false, &[]);
        let detail = command(&arguments.iter().map(String::as_str).collect::<Vec<_>>());
        out.describe(&mut preview, desk, Some(detail));
        if out.behind > 0 {
            preview.block(format!(
                "The server has {} this branch does not have, {}. Bring it up to date first.",
                count(out.behind, "commit"),
                desk.as_fetched()
            ));
        } else if out.ahead == 0 && out.known.is_some() {
            preview.block("The server has all its commits already.");
        }
        if desk.is_long_lived(&out.there) {
            preview.warn(format!(
                "This goes straight into `{}`, past any review. Others get it with their next update.",
                out.there
            ));
        }
        if let Some(protection) = &self.protection {
            preview.warn(format!(
                "{protection} If that leaves you out, the server refuses the push and nothing changes."
            ));
        }
        if desk.has_pipeline(&out.head).await? {
            preview.warn("The pipeline of this repository may start for it on the server.");
        }
        Ok(Look {
            preview,
            facts: out.facts(),
            found: out,
        })
    }

    async fn act(&self, desk: Desk, out: Outgoing) -> Result<Done, GitError> {
        let done = out.push(&desk, false, &[]).await?;
        let mut answer = Done::new(format!("`{}` is on the server.", out.there));
        answer.url = printed(&done.err, false);
        Ok(answer)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OpenMergeRequest {
    /// Absent: the next stage.
    to: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    draft: Option<bool>,
    remove_branch: Option<bool>,
    squash: Option<bool>,
}

/// How the merge request comes about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// GitLab makes it during the push.
    Push,
    /// The branch is pushed as usual, the user finishes on the page.
    PushAndPage,
    /// There is nothing to push, and without a push there are no options.
    Page,
}

struct Wishes {
    to: String,
    title: String,
    description: String,
    draft: bool,
    remove_branch: bool,
    squash: Option<bool>,
}

pub(super) struct Found {
    out: Outgoing,
    way: Way,
    page: Option<String>,
    options: Vec<String>,
    to: String,
}

impl OpenMergeRequest {
    /// Fills in what was left open from the strategy and the commits.
    async fn wishes(&self, desk: &Desk, out: &Outgoing) -> Result<Wishes, GitError> {
        let usual = &desk.strategy.merge_request;
        let to = match &self.to {
            Some(to) => to.clone(),
            None => desk
                .strategy
                .next_stage(&out.branch)
                .ok_or_else(|| {
                    GitError::Blocked(format!(
                        "`{}` is the last stage. Say where it should go.",
                        out.branch
                    ))
                })?
                .to_owned(),
        };
        if !is_ref_name(&to) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a branch",
                to.escape_debug()
            )));
        }
        let given = |own: &str, usual: Option<&String>| {
            if own.trim().is_empty() {
                usual.map(|text| text.trim().to_owned()).unwrap_or_default()
            } else {
                own.trim().to_owned()
            }
        };
        let mut title = given(&self.title, usual.title.as_ref());
        if title.is_empty() {
            let subject = desk
                .repo
                .ask(&["log", "-1", "--format=%s", &out.head])
                .await?;
            subject.trim().clone_into(&mut title);
        }
        let is_stage = desk.is_long_lived(&out.branch);
        Ok(Wishes {
            title: title.split_whitespace().collect::<Vec<_>>().join(" "),
            description: given(&self.description, usual.description.as_ref()),
            draft: self.draft.or(usual.draft).unwrap_or_default(),
            // What is usual for a feature must not remove a stage that is merged onwards.
            remove_branch: self
                .remove_branch
                .unwrap_or(!is_stage && usual.remove_branch.unwrap_or_default()),
            squash: self.squash.or(usual.squash.filter(|_| !is_stage)),
            to,
        })
    }
}

/// The push options of GitLab, each one line.
fn options(wishes: &Wishes) -> Vec<String> {
    let mut all = vec![
        "merge_request.create".to_owned(),
        format!("merge_request.target={}", wishes.to),
        format!("merge_request.title={}", wishes.title),
    ];
    if !wishes.description.is_empty() {
        // GitLab turns the two characters back into a new line.
        let line = wishes
            .description
            .replace("\r\n", "\n")
            .replace(['\n', '\r'], "\\n");
        all.push(format!("merge_request.description={line}"));
    }
    if wishes.draft {
        all.push("merge_request.draft".to_owned());
    }
    if wishes.remove_branch {
        all.push("merge_request.remove_source_branch".to_owned());
    }
    match wishes.squash {
        Some(true) => all.push("merge_request.squash".to_owned()),
        Some(false) => all.push("merge_request.squash=false".to_owned()),
        None => {}
    }
    all
}

impl Change for OpenMergeRequest {
    type Found = Found;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let out = Outgoing::of(desk).await?;
        let wishes = self.wishes(desk, &out).await?;
        let to = &wishes.to;
        let mut preview = Preview::new(
            format!("Open a merge request from `{}` into `{to}`", out.there),
            Care::Shared,
            "Open merge request",
        );
        desk.needs_calm(&mut preview);
        self.check(desk, &out, &wishes, &mut preview).await?;

        let web = desk.repo.address(&out.remote).and_then(Web::of);
        let page_title = if wishes.draft {
            format!("Draft: {}", wishes.title)
        } else {
            wishes.title.clone()
        };
        let page = web.as_ref().map(|web| {
            web.new_merge_request(&Draft {
                from: &out.there,
                to,
                title: &page_title,
                description: &wishes.description,
                remove_branch: wishes.remove_branch,
                squash: wishes.squash == Some(true),
            })
        });
        let way = if out.known.is_some() && out.ahead == 0 {
            Way::Page
        } else if web.as_ref().is_some_and(Web::is_github) {
            Way::PushAndPage
        } else {
            Way::Push
        };
        let options = if way == Way::Push {
            options(&wishes)
        } else {
            Vec::new()
        };
        if way != Way::Page {
            let arguments = out.arguments(false, &options);
            let detail = command(&arguments.iter().map(String::as_str).collect::<Vec<_>>());
            out.describe(&mut preview, desk, Some(detail));
        }
        if way == Way::Push {
            preview.step(
                format!("Ask the server to open \"{}\" into `{to}`.", wishes.title),
                None,
            );
            preview.undo =
                Some("Close the merge request on its page. The branch stays on the server.".into());
        } else {
            preview.step(
                "Give you the page with everything filled in. You finish there.",
                page.clone(),
            );
            preview.button = "Go to the page".into();
            preview.undo = Some("Nothing is opened until you finish on the page.".into());
            if page.is_none() {
                preview.block("The page of the server cannot be worked out from its address, and the branch is pushed already. Open the merge request on the server.");
            }
        }
        let mut facts = out.facts();
        facts.push(("the way to the merge request", (way as u8).to_string()));
        Ok(Look {
            preview,
            facts,
            found: Found {
                out,
                way,
                page,
                options,
                to: wishes.to,
            },
        })
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let Found {
            out,
            way,
            page,
            options,
            to,
        } = found;
        let on_page = |text: String, page: Option<String>| Done {
            text,
            url: page,
            next: None,
        };
        if way == Way::Page {
            return Ok(on_page(
                "Everything is filled in. Finish on the page.".into(),
                page,
            ));
        }
        let mut pushed = out.push(&desk, false, &options).await;
        let mut takes_options = way == Way::Push;
        if matches!(&pushed, Err(error) if error.to_string().contains("does not support push options"))
        {
            // It was refused as a whole, so nothing is there yet.
            takes_options = false;
            pushed = out.push(&desk, false, &[]).await;
        }
        let pushed = pushed?;
        if let Some(made) = printed(&pushed.err, true).filter(|_| takes_options) {
            return Ok(on_page(
                format!("The merge request into `{to}` is open."),
                Some(made),
            ));
        }
        let remarks: Vec<&str> = pushed
            .err
            .lines()
            .filter_map(|line| line.strip_prefix("remote:"))
            .map(str::trim)
            .filter(|line| !line.is_empty() && takes_options)
            .collect();
        let mut text =
            "The branch is on the server. Finish the merge request on the page.".to_owned();
        if !remarks.is_empty() {
            let _ = write!(text, "\nThe server said:\n{}", said(&remarks.join("\n")));
        }
        Ok(on_page(text, page.or_else(|| printed(&pushed.err, false))))
    }
}

impl OpenMergeRequest {
    async fn check(
        &self,
        desk: &Desk,
        out: &Outgoing,
        wishes: &Wishes,
        preview: &mut Preview,
    ) -> Result<(), GitError> {
        let to = &wishes.to;
        if *to == out.there {
            preview.block("A branch cannot be merged into itself.");
        }
        if out.behind > 0 {
            preview.block(format!(
                "The server has {} of this branch you do not have. Update your branch first.",
                count(out.behind, "commit")
            ));
        }
        if wishes.title.chars().count() > MAX_TITLE {
            preview.block(format!("The title is longer than {MAX_TITLE} characters."));
        }
        if wishes.description.len() > MAX_DESCRIPTION {
            preview.block("The description is too long to be sent along. Shorten it, and add the rest on the page.");
        }
        let odd = |text: &str| text.contains(|c: char| c.is_control() && !"\n\r\t".contains(c));
        if odd(&wishes.title) || odd(&wishes.description) {
            preview.block("Title or description contain control characters.");
        }
        if wishes.remove_branch && desk.is_long_lived(&out.branch) {
            preview.block(format!(
                "`{}` is a long-lived branch. It must not be removed after the merge.",
                out.branch
            ));
        }
        let Some(target) = desk.tip(to) else {
            preview.block(format!(
                "There is no branch `{to}` on the server, {}.",
                desk.as_fetched()
            ));
            return Ok(());
        };
        if desk.repo.contains(target, &out.head).await? {
            preview.block(format!("`{to}` has all of these commits already."));
        }
        let skipped = skipped(&desk.strategy.stages, &out.branch, to);
        if !skipped.is_empty() {
            preview.warn(format!(
                "This skips {}. \"{}\" goes there first.",
                crate::words::names(&skipped),
                desk.strategy.name
            ));
        }
        Ok(())
    }
}

/// The stages between a branch and its goal.
fn skipped(stages: &[String], from: &str, to: &str) -> Vec<String> {
    let at = |name: &str| stages.iter().position(|stage| stage == name);
    let first = at(from).map_or(0, |from| from + 1);
    match at(to) {
        Some(to) if to > first => stages[first..to].to_vec(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_single_lines() {
        let wishes = Wishes {
            to: "dev".into(),
            title: "Add a button".into(),
            description: "One\r\n\ntwo".into(),
            draft: true,
            remove_branch: true,
            squash: Some(false),
        };
        assert_eq!(
            options(&wishes),
            [
                "merge_request.create",
                "merge_request.target=dev",
                "merge_request.title=Add a button",
                "merge_request.description=One\\n\\ntwo",
                "merge_request.draft",
                "merge_request.remove_source_branch",
                "merge_request.squash=false",
            ]
        );
    }

    #[test]
    fn skipped_stages_are_named() {
        let stages = ["dev", "test", "main"].map(String::from);
        let none: [String; 0] = [];
        assert_eq!(skipped(&stages, "x", "main"), ["dev", "test"]);
        assert_eq!(skipped(&stages, "dev", "main"), ["test"]);
        assert_eq!(skipped(&stages, "x", "dev"), none);
        assert_eq!(skipped(&stages, "dev", "test"), none);
        assert_eq!(skipped(&stages, "x", "release/1"), none);
    }
}
