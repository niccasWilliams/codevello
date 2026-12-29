//! Taking the newest of another branch into the current one.

use super::{complaint, Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::repo::{Merged, LOCAL_LIMIT};
use crate::status::NextStep;
use crate::words::{command, count, names};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(super) struct UpdateBranch {
    #[serde(default)]
    how: How,
    /// Absent: the upstream for a long-lived branch, the base for any other.
    from: Option<From>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum How {
    #[default]
    Merge,
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum From {
    /// The branch new work starts from.
    Base,
    /// The same branch on the server.
    Upstream,
}

struct Source {
    /// `None` for a branch that is only on this machine.
    remote: Option<String>,
    branch: String,
    commit: String,
}

pub(super) struct Found {
    source: Source,
    head: String,
    branch: String,
    has_own: bool,
}

impl UpdateBranch {
    fn source(&self, desk: &Desk, current: &str) -> Result<Source, GitError> {
        let from = self.from.unwrap_or(if desk.is_long_lived(current) {
            From::Upstream
        } else {
            From::Base
        });
        if from == From::Upstream {
            let Some((upstream, commit)) = desk.upstream() else {
                return Err(GitError::Blocked(format!(
                    "`{current}` follows no branch on a server."
                )));
            };
            let commit = commit.ok_or_else(|| {
                GitError::Blocked(format!("`{}` is no longer on the server.", upstream.name()))
            })?;
            return Ok(Source {
                remote: Some(upstream.remote),
                branch: upstream.branch,
                commit,
            });
        }
        let branch = desk.strategy.start_from.clone();
        if branch == current {
            return Err(GitError::Blocked(format!(
                "`{current}` is where new work starts from."
            )));
        }
        let remote = desk.repo.main_remote();
        let there = remote.and_then(|remote| Some((remote, desk.refs.tracking(remote, &branch)?)));
        if let Some((remote, there)) = there {
            return Ok(Source {
                remote: Some(remote.to_owned()),
                commit: there.commit.clone(),
                branch,
            });
        }
        match desk.refs.heads.get(&branch) {
            Some(here) => Ok(Source {
                remote: None,
                commit: here.commit.clone(),
                branch,
            }),
            None => Err(GitError::Blocked(format!("There is no branch `{branch}`."))),
        }
    }
}

impl Change for UpdateBranch {
    type Found = Found;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let Some(branch) = desk.stand.branch.clone() else {
            return Err(GitError::Blocked(
                "No branch is checked out. Create or switch to one first.".into(),
            ));
        };
        let head = desk.head()?.to_owned();
        let source = self.source(desk, &branch)?;
        let from = &source.branch;
        let mut preview = Preview::new(
            format!("Update `{branch}` from `{from}`"),
            Care::Safe,
            "Update",
        );
        desk.needs_calm(&mut preview);

        let (own, new) = desk.apart(&head, &source.commit).await?;
        if let Some(remote) = &source.remote {
            preview.step(
                format!("Fetch the newest `{from}`."),
                Some(command(&["fetch", remote, from])),
            );
        }
        let how = self.describe(desk, &branch, from, (own, new), &mut preview);
        let merged = if own == 0 || new == 0 {
            None
        } else {
            Some(desk.repo.merged(&head, &source.commit).await)
        };
        let is_dirty = desk.stand.tracked().next().is_some();
        let conflicts = warn_of_conflicts(merged.as_ref(), is_dirty, &mut preview);
        if how == "rebase" {
            self.warn_of_rebase(desk, &branch, &head, &source, &mut preview)
                .await?;
            if is_dirty {
                preview.block("A rebase needs all changes committed or in the stash.");
            }
        }
        if desk.stand.is_staged() {
            preview.block("You have staged changes. Commit them or put them into the stash first.");
        }
        // What the merge brings into the files, not what the other branch is without yours.
        let base = desk
            .repo
            .read(&["merge-base", &head, &source.commit])
            .await?;
        let base = base.text().trim().to_owned();
        if base.is_empty() {
            preview.block(format!("`{branch}` and `{from}` have no commit in common here. If the history was cut off when it was cloned: git fetch --unshallow"));
        } else if let Some(why) = obstacle(desk, &base, &source.commit, how == "rebase").await? {
            preview.block(why);
        }
        for hook in match how {
            "rebase" => &["pre-rebase", "post-rewrite"][..],
            "merge" => &["pre-merge-commit", "commit-msg", "post-merge"][..],
            _ => &["post-merge"][..],
        } {
            desk.mention_hook(&mut preview, hook);
        }
        preview.undo = Some(format!(
            "{} puts `{branch}` back to exactly where it is now.",
            command(&["reset", "--keep", &head])
        ));
        Ok(Look {
            preview,
            facts: vec![
                ("the checked out branch", branch.clone()),
                ("your last commit", head.clone()),
                (
                    "the branch to update from",
                    format!("{:?} {from}", source.remote),
                ),
                ("the way to update", how.to_owned()),
                ("whether there are conflicts", conflicts.to_owned()),
            ],
            found: Found {
                source,
                head,
                branch,
                has_own: own > 0,
            },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Found) -> Result<bool, GitError> {
        match &found.source.remote {
            Some(remote) => {
                desk.repo
                    .fetch_branches(remote, &[&found.source.branch])
                    .await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let Found {
            source,
            head,
            branch,
            has_own,
        } = found;
        let from = &source.branch;
        if desk.repo.contains(&head, &source.commit).await? {
            return Ok(Done::new(format!(
                "`{branch}` already has everything of `{from}`."
            )));
        }
        let is_rebase = has_own && self.how == How::Rebase;
        let message = format!("Merge branch '{from}' into {branch}");
        let arguments: Vec<&str> = if !has_own {
            vec![
                "merge",
                "--ff-only",
                "--no-overwrite-ignore",
                &source.commit,
            ]
        } else if is_rebase {
            desk.repo.keep(&branch, &head).await?;
            vec!["rebase", "--no-fork-point", &source.commit]
        } else {
            // Said in full, because the settings of a branch may ask for something else.
            vec![
                "merge",
                "--ff",
                "--commit",
                "--no-squash",
                "--message",
                &message,
                &source.commit,
            ]
        };
        let done = desk.repo.act(&arguments, LOCAL_LIMIT).await?;
        let undo = command(&["reset", "--keep", &head]);
        if done.ok() {
            let shared = desk.upstream().is_some_and(|(_, commit)| commit.is_some());
            let mut answer = Done::new(format!(
                "`{branch}` has the newest `{from}`. To undo it: {undo}"
            ));
            if shared && has_own {
                answer.next = Some(push_next(is_rebase));
            }
            return Ok(answer);
        }
        let Some(underway) = desk.repo.underway() else {
            return Err(GitError::Failed(format!(
                "Nothing was changed.\n{}",
                complaint(&done)
            )));
        };
        let what = underway.words();
        let conflicts = desk.repo.stand().await?.entries;
        let conflicts: Vec<String> = conflicts
            .into_iter()
            .filter(|one| one.kind == crate::repo::EntryKind::Conflicted)
            .map(|one| one.path)
            .collect();
        let mut answer = Done::new(if conflicts.is_empty() {
            format!("The {what} stopped before its end.\n{}", complaint(&done))
        } else {
            format!(
                "The {what} waits for you: settle the conflicts in {}, stage the files, then run \
                 git {what} --continue",
                names(&conflicts)
            )
        });
        answer.next = Some(NextStep::new(
            format!("Go back to before the {what}"),
            "Nothing of it stays, and you can try again later.",
            "Go back",
            json!({ "kind": "git.abort" }),
        ));
        Ok(answer)
    }
}

fn push_next(is_rebase: bool) -> NextStep {
    if is_rebase {
        NextStep::new(
            "Replace the branch on the server",
            "It still has your commits as they were before the rebase.",
            "Push",
            json!({ "kind": "git.push", "force": true }),
        )
    } else {
        NextStep::new(
            "Push the updated branch",
            "The server does not have the merge yet.",
            "Push",
            json!({ "kind": "git.push" }),
        )
    }
}

impl UpdateBranch {
    /// Says what will be done, and answers how it is.
    fn describe(
        &self,
        desk: &Desk,
        branch: &str,
        from: &str,
        (own, new): (usize, usize),
        preview: &mut Preview,
    ) -> &'static str {
        let has = format!("{} more, {}", count(new, "commit"), desk.as_fetched());
        if own == 0 {
            preview.step(
                format!("Move `{branch}` forward to it. It has {has}."),
                Some(command(&["merge", "--ff-only", from])),
            );
            "forward"
        } else if self.how == How::Rebase {
            preview.step(
                "Keep the last commit of the branch under a name of its own.",
                None,
            );
            preview.step(
                format!(
                    "Put your {} on top of `{from}`, which has {has}.",
                    count(own, "commit")
                ),
                Some(command(&["rebase", from])),
            );
            "rebase"
        } else {
            preview.step(
                format!("Merge `{from}`, which has {has}, into `{branch}`."),
                Some(command(&["merge", from])),
            );
            "merge"
        }
    }

    async fn warn_of_rebase(
        &self,
        desk: &Desk,
        branch: &str,
        head: &str,
        source: &Source,
        preview: &mut Preview,
    ) -> Result<(), GitError> {
        if desk.is_long_lived(branch) {
            preview.block(format!(
                "Others build on `{branch}`, so its commits are not replaced. Merge instead."
            ));
        }
        let is_shared = source.branch != branch
            && desk
                .upstream()
                .is_some_and(|(upstream, commit)| upstream.branch == branch && commit.is_some());
        if is_shared {
            preview.warn("This branch is on the server. After a rebase it has to be replaced there, and everybody who works on it has to follow. A merge avoids that.");
        }
        let not = format!("^{}", source.commit);
        let merges = desk.repo.count(&["--merges", head, &not]).await?;
        if merges > 0 {
            preview.warn("The branch contains merges. A rebase takes them apart, and conflicts settled in them may come back. Merging is safer.");
        }
        Ok(())
    }
}

/// Like [`Desk::obstacle`], for what a merge brings.
async fn obstacle(
    desk: &Desk,
    base: &str,
    to: &str,
    is_rebase: bool,
) -> Result<Option<String>, GitError> {
    let (changed, in_the_way) = tokio::join!(
        desk.repo.changed(base, to),
        desk.repo.in_the_way(desk.head()?, to)
    );
    let changed = changed?;
    let touched = desk.stand.touched(&changed);
    // Files of the other side that were deleted here are not brought back by a merge. A rebase
    // checks them out before it deletes them again, and an ignored one of that name is gone then.
    let in_the_way: Vec<String> = in_the_way?
        .into_iter()
        .filter(|path| {
            is_rebase
                || changed
                    .iter()
                    .any(|one| one == path || one.starts_with(&format!("{path}/")))
        })
        .collect();
    if !in_the_way.is_empty() {
        return Ok(Some(format!(
            "Git does not track {} here, but the other side has files of that name. Rename or \
             move yours first, so that they are not replaced.",
            names(&in_the_way)
        )));
    }
    if !touched.is_empty() {
        return Ok(Some(format!(
            "You have uncommitted changes in {}, which changed on the other side too. Commit \
             them or put them into the stash first.",
            names(&touched)
        )));
    }
    Ok(None)
}

/// Answers whether there will be conflicts, in a word.
fn warn_of_conflicts(
    merged: Option<&Merged>,
    is_dirty: bool,
    preview: &mut Preview,
) -> &'static str {
    match merged {
        Some(Merged::Conflicts(files)) => {
            preview.warn(format!(
                "Conflicts are likely in {}. You then settle them file by file, or go back \
                     to before with one click.",
                names(files)
            ));
            if is_dirty {
                preview.block("Commit your changes or put them into the stash first, so that they do not mix with conflicts.");
            }
            "likely"
        }
        Some(Merged::Unknown) => {
            preview.warn("Whether there will be conflicts cannot be told beforehand.");
            "unknown"
        }
        Some(Merged::Clean(_)) | None => "none",
    }
}
