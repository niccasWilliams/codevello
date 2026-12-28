//! Removing a branch that has done its work.

use super::{Care, Change, Done, Look, Preview};
use crate::arrival::{arrival, State};
use crate::desk::Desk;
use crate::error::GitError;
use crate::names::is_ref_name;
use crate::words::{command, count, lines};
use serde::Deserialize;
use std::fmt::Write as _;

#[derive(Deserialize)]
pub(super) struct DeleteBranch {
    name: String,
}

pub(super) struct Found {
    commit: String,
    keep: bool,
}

impl Change for DeleteBranch {
    type Found = Found;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let name = &self.name;
        if !is_ref_name(name) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a branch",
                name.escape_debug()
            )));
        }
        let mut preview = Preview::new(format!("Delete `{name}`"), Care::Safe, "Delete branch");
        let Some(branch) = desk.refs.heads.get(name) else {
            return Err(GitError::Blocked(format!(
                "There is no branch `{name}` on this machine."
            )));
        };
        if desk.stand.branch.as_ref() == Some(name) {
            preview.block(format!(
                "`{name}` is checked out. Switch to another branch first."
            ));
        } else if let Some(folder) = &branch.worktree {
            preview.block(format!("`{name}` is checked out in {folder}."));
        }
        if desk.repo.is_rebased(name) {
            preview.block(format!("`{name}` is being rebased. Finish that first."));
        }
        if desk.is_long_lived(name) {
            preview.block(format!(
                "`{name}` is a long-lived branch. It is not deleted here."
            ));
        }

        let mut arrived = None;
        for stage in desk.strategy.stages.iter().rev() {
            if let Some(tip) = desk.tip(stage) {
                if arrival(&desk.repo, &branch.commit, tip).await?.state == State::Arrived {
                    arrived = Some(stage);
                    break;
                }
            }
        }
        let short = &branch.commit[..10];
        let back = command(&["branch", name, short]);
        if let Some(stage) = arrived {
            preview.step(
                format!("Delete the branch on this machine. All of it is in `{stage}`."),
                Some(command(&["branch", "-D", name])),
            );
            preview.undo = Some(format!("Create it again: {back}"));
        } else {
            preview.care = Care::Danger;
            preview.confirm = Some(name.clone());
            let kept = [&branch.commit, "--not", "--remotes"].map(String::from);
            let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
            let only_here = desk.repo.count(&kept).await?;
            if only_here > 0 {
                let list = desk.repo.log(&kept, 9).await?;
                preview.warn(format!(
                    "{} only on this machine:\n{}",
                    if only_here == 1 {
                        "1 commit is".to_owned()
                    } else {
                        format!("{} are", count(only_here, "commit"))
                    },
                    lines(&list)
                ));
            } else {
                preview.warn("It has arrived in no stage yet. The server still has its commits.");
            }
            preview.step("Keep its last commit under a name of its own.", None);
            preview.step(
                "Delete the branch on this machine.",
                Some(command(&["branch", "-D", name])),
            );
            preview.undo = Some(format!(
                "Create it again: {back}. The kept commit does not expire."
            ));
        }
        if desk
            .repo
            .main_remote()
            .is_some_and(|remote| desk.refs.tracking(remote, name).is_some())
        {
            preview.step("The branch on the server stays.", None);
        }
        Ok(Look {
            facts: vec![
                ("the branch", branch.commit.clone()),
                ("whether it has arrived", arrived.is_some().to_string()),
            ],
            found: Found {
                commit: branch.commit.clone(),
                keep: arrived.is_none(),
            },
            preview,
        })
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let name = &self.name;
        let mut text = format!("`{name}` is deleted.");
        if found.keep {
            let kept = desk.repo.keep(name, &found.commit).await?;
            let _ = write!(text, " Its last commit is kept as `{kept}`.");
        }
        // Names the commit, so that one made this very moment is not lost with the branch.
        let full = format!("refs/heads/{name}");
        desk.repo
            .change(&["update-ref", "-d", &full, &found.commit])
            .await?;
        // The settings of the branch; often there are none.
        let section = format!("branch.{name}");
        let _ = desk
            .repo
            .change(&["config", "--local", "--remove-section", &section])
            .await;
        Ok(Done::new(text))
    }
}
