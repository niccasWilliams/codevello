//! The way back out of a merge, rebase or the like.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::repo::Underway;
use crate::words::command;
use std::fmt::Write as _;

pub(super) struct Abort;

fn arguments(underway: Underway) -> &'static [&'static str] {
    match underway {
        Underway::Merge => &["merge", "--abort"],
        Underway::Rebase => &["rebase", "--abort"],
        Underway::CherryPick => &["cherry-pick", "--abort"],
        Underway::Revert => &["revert", "--abort"],
        Underway::Bisect => &["bisect", "reset"],
    }
}

/// A conflict settled in a commit of its own is given up like one that is only in the files.
async fn has_work(desk: &Desk) -> Result<bool, GitError> {
    Ok(!desk.stand.entries.is_empty() || desk.loose().await? > 0)
}

impl Change for Abort {
    type Found = Option<Underway>;

    async fn look(&self, desk: &Desk) -> Result<Look<Self::Found>, GitError> {
        let underway = desk.repo.underway();
        let mut preview = Preview::new("Go back", Care::Safe, "Go back");
        if let Some(underway) = underway {
            let what = underway.words();
            preview.title = format!("Go back to before the {what}");
            if desk.stand.head.is_some() && has_work(desk).await? {
                preview.step("Keep a copy of all files as they are now.", None);
                preview.warn("Conflicts you already settled are undone. The copy still has them.");
            }
            preview.step(
                format!("Give up the {what}. Branch and files are as they were before it."),
                Some(command(arguments(underway))),
            );
            preview.undo = Some(format!(
                "Start the {what} again. The answer names the copy of your files."
            ));
        } else {
            preview.block("Nothing is underway.");
        }
        Ok(Look {
            preview,
            facts: vec![
                ("what is underway", format!("{underway:?}")),
                (
                    "the checked out commit",
                    desk.stand.head.clone().unwrap_or_default(),
                ),
            ],
            found: underway,
        })
    }

    async fn act(&self, desk: Desk, found: Self::Found) -> Result<Done, GitError> {
        let Some(underway) = found else {
            return Err(GitError::Blocked("Nothing is underway.".into()));
        };
        let mut text = format!("You are back to before the {}.", underway.words());
        if let (Some(head), true) = (&desk.stand.head, has_work(&desk).await?) {
            let copy = desk.repo.snapshot(head).await?;
            let name = desk.repo.keep("files", &copy).await?;
            let _ = write!(
                text,
                " Your files as they were are kept in `{name}`. To get one: git restore \
                 --source={name} -- <file>"
            );
        }
        desk.repo.change(arguments(underway)).await?;
        Ok(Done::new(text))
    }
}
