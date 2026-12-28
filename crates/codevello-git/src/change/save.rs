//! Keeping the user's own word on how a repository works.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::strategy::{Origin, Strategy};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct SaveStrategy {
    /// `null` forgets the user's choice, so that the file or the past of the repository count.
    strategy: Option<Strategy>,
    origin: Origin,
}

impl Change for SaveStrategy {
    type Found = ();

    async fn look(&self, desk: &Desk) -> Result<Look<()>, GitError> {
        match self.origin {
            Origin::Private => {}
            Origin::Shared => {
                return Err(GitError::Blocked(
                    "This saves for you alone. To share it with your team, use the action that \
                     writes `.codevello/repository.json`."
                        .into(),
                ))
            }
            Origin::Guessed => {
                return Err(GitError::Invalid(
                    "a choice is private or shared, never guessed".into(),
                ))
            }
        }
        // A saved strategy that cannot be read must not be replaced unseen.
        let before = desk.store.load(&desk.repo);
        let mut preview = Preview::new("Remember how this repository works", Care::Safe, "Save");
        if let Some(strategy) = &self.strategy {
            if let Err(why) = strategy.check() {
                preview.block(why);
            }
            preview.step(
                format!(
                    "Save \"{}\" for this repository, in your own settings.",
                    strategy.name
                ),
                None,
            );
            for stage in &strategy.stages {
                if desk.tip(stage).is_none() {
                    preview.warn(format!("There is no branch `{stage}` yet."));
                }
            }
        } else {
            preview = Preview::new("Forget your choice", Care::Safe, "Forget");
            preview.step(
                "Go by what the repository says about itself, or by its past, again.",
                None,
            );
        }
        preview.undo = Some(match &before {
            Ok(Some(before)) => format!("Choose \"{}\" again.", before.name),
            _ => "Forget the choice again.".to_owned(),
        });
        let before = match before {
            Ok(before) => serde_json::to_string(&before).unwrap_or_default(),
            Err(error) => {
                preview.warn(format!("{error} It will be replaced."));
                String::new()
            }
        };
        Ok(Look {
            preview,
            facts: vec![("your saved choice", before)],
            found: (),
        })
    }

    async fn act(&self, desk: Desk, (): ()) -> Result<Done, GitError> {
        desk.store.save(&desk.repo, self.strategy.as_ref())?;
        Ok(Done::new(match &self.strategy {
            Some(strategy) => format!("Saved \"{}\" for you.", strategy.name),
            None => "Your choice is forgotten.".to_owned(),
        }))
    }
}
