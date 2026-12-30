//! A tag that is on one side only, or names another commit there: sending it, taking the one
//! of the server, deleting the one here. None of these replaces anything on the server.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::{from_server, GitError};
use crate::names::{is_commit_id, is_ref_name};
use crate::repo::{FETCH_LIMIT, PUSH_LIMIT};
use crate::version::{tags, Tag};
use crate::words::command;
use serde::Deserialize;

fn checked(name: &str) -> Result<(), GitError> {
    if is_ref_name(name) {
        Ok(())
    } else {
        Err(GitError::Invalid(format!(
            "`{}` is not a name a tag can have",
            name.escape_debug()
        )))
    }
}

fn remote_of(desk: &Desk) -> Result<String, GitError> {
    let remote = desk.repo.main_remote().map(str::to_owned);
    remote.ok_or_else(|| GitError::Blocked("This repository has no server.".into()))
}

async fn here(desk: &Desk, name: &str) -> Result<Option<Tag>, GitError> {
    let all = tags(&desk.repo).await?;
    Ok(all.into_iter().find(|tag| tag.name == name))
}

/// `a1b2c3d4e5 Fix the login (Jo Doe)`, or the id alone for a commit that is not here.
async fn line(desk: &Desk, commit: &str) -> Result<String, GitError> {
    let known = desk.repo.known(&[commit]).await?;
    if known.contains(commit) {
        Ok(desk.repo.log(&["--no-walk", commit], 1).await?.concat())
    } else {
        Ok(format!("{}, which was not fetched yet", &commit[..10]))
    }
}

/// How to make a tag again as it was, by hand. `over` says that a tag of that name will be in
/// the way by then. A tag with a message of its own is more than the commit it names, so the
/// way back names the tag itself and not its commit: Git then points the name at it as before.
fn again(tag: &Tag, over: bool) -> String {
    let what = &tag.object[..10];
    if over {
        command(&["tag", "--force", &tag.name, what])
    } else {
        command(&["tag", &tag.name, what])
    }
}

#[derive(Deserialize)]
pub(super) struct PushTag {
    name: String,
    /// What protects such a tag on the server, as whoever asked the server was told.
    protection: Option<String>,
}

pub(super) struct Out {
    remote: String,
}

impl Change for PushTag {
    type Found = Out;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Out>, GitError> {
        let name = &self.name;
        checked(name)?;
        let remote = remote_of(desk)?;
        let Some(tag) = here(desk, name).await? else {
            return Err(GitError::Blocked(format!(
                "There is no tag `{name}` on this machine."
            )));
        };
        let mut preview = Preview::new(format!("Push tag `{name}`"), Care::Shared, "Push tag");
        let full = format!("refs/tags/{name}");
        preview.step(
            format!(
                "Send the tag `{name}` to `{remote}`. It names {}. The server is asked first: if \
                 it has a tag of that name by then, nothing is sent. Nothing changes on this \
                 machine.",
                line(desk, &tag.commit).await?
            ),
            Some(command(&["push", &remote, &full])),
        );
        if desk.has_pipeline(&tag.commit).await? {
            preview.warn(
                "The pipeline for tags starts by itself. If it publishes something, such as a \
                 release or a package, others can use it at once.",
            );
        }
        if let Some(protection) = &self.protection {
            preview.warn(format!(
                "{protection} If that leaves you out, the server refuses the push and nothing changes."
            ));
        }
        desk.mention_hook(&mut preview, "pre-push");
        // What was used once is out in the world, so nothing is promised here.
        preview.undo = None;
        Ok(Look {
            preview,
            facts: vec![("the tag", tag.object), ("the server", remote.clone())],
            found: Out { remote },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Out) -> Result<bool, GitError> {
        let full = format!("refs/tags/{}", self.name);
        let there = desk.repo.on_server(&found.remote, &[&full]).await?;
        if there.is_empty() {
            Ok(false)
        } else {
            Err(GitError::Changed(format!(
                "Nothing was done. The server has a tag `{}` by now. Look again.",
                self.name
            )))
        }
    }

    async fn act(&self, desk: Desk, found: Out) -> Result<Done, GitError> {
        let name = &self.name;
        let full = format!("refs/tags/{name}");
        let spec = format!("{full}:{full}");
        // An empty lease: only if the server has no tag of that name.
        let lease = format!("--force-with-lease={full}:");
        let arguments = [
            "push",
            "--porcelain",
            "--no-follow-tags",
            &lease,
            &found.remote,
            &spec,
        ];
        match desk.repo.act(&arguments, PUSH_LIMIT).await {
            Ok(done) if done.ok() => Ok(Done::new(format!("`{name}` is on the server."))),
            Ok(done) => Err(super::push::refused(&desk, &done)),
            Err(error) => Err(GitError::Failed(format!(
                "{error}\nThe tag `{name}` may or may not have arrived. Look again to find out."
            ))),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct FetchTag {
    name: String,
    /// The commit the tag names on the server, as it was shown.
    commit: Option<String>,
    /// Takes the tag of the server also where one of that name is here.
    #[serde(default)]
    replace: bool,
}

pub(super) struct Incoming {
    remote: String,
    old: Option<Tag>,
}

impl FetchTag {
    /// What holds when it runs: the look itself does not ask the server.
    fn asked_again(&self) -> &'static str {
        if self.commit.is_some() {
            "If the server names another commit by then, nothing is done."
        } else {
            "If the server has no such tag by then, nothing is done."
        }
    }
}

impl Change for FetchTag {
    type Found = Incoming;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Incoming>, GitError> {
        let name = &self.name;
        checked(name)?;
        if let Some(commit) = self.commit.as_deref().filter(|id| !is_commit_id(id)) {
            return Err(GitError::Invalid(format!(
                "`{}` is not a commit",
                commit.escape_debug()
            )));
        }
        let remote = remote_of(desk)?;
        let old = here(desk, name).await?;
        let full = format!("refs/tags/{name}");
        let there = match &self.commit {
            Some(commit) => line(desk, commit).await?,
            None => "what the server has".to_owned(),
        };
        let mut preview = Preview::new(format!("Fetch tag `{name}`"), Care::Safe, "Fetch tag");
        match (&old, self.replace) {
            (Some(_), false) => preview.block(format!(
                "There is a tag `{name}` on this machine already. It is not replaced unless you \
                 choose the one of the server."
            )),
            (Some(old), true) => {
                preview.title = format!("Use the server's `{name}`");
                preview.button = "Replace Mine".into();
                preview.warn(format!(
                    "Here `{name}` names {}.\nOn the server it names {there}.",
                    line(desk, &old.commit).await?
                ));
                preview.step("Keep the tag as it is here under a name of its own.", None);
                let spec = format!("+{full}:{full}");
                preview.step(
                    format!(
                        "Make `{name}` on this machine what `{remote}` has. The server, your \
                         branches and your files stay as they are. {}",
                        self.asked_again()
                    ),
                    Some(command(&["fetch", &remote, &spec])),
                );
                preview.undo = Some(format!(
                    "Set it back: {}. The kept copy does not expire.",
                    again(old, true)
                ));
            }
            (None, _) => {
                let spec = format!("{full}:{full}");
                preview.step(
                    format!(
                        "Take the tag `{name}` from `{remote}`. It names {there}. Your branches \
                         and files stay as they are. {}",
                        self.asked_again()
                    ),
                    Some(command(&["fetch", &remote, &spec])),
                );
                preview.undo = Some(format!(
                    "Delete it again: {}",
                    command(&["tag", "-d", name])
                ));
            }
        }
        let known = old.as_ref().map(|old| old.object.clone());
        Ok(Look {
            preview,
            facts: vec![
                ("the tag here", known.unwrap_or_default()),
                ("the server", remote.clone()),
            ],
            found: Incoming { remote, old },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Incoming) -> Result<bool, GitError> {
        let name = &self.name;
        let full = format!("refs/tags/{name}");
        // A tag with a message of its own is listed twice: itself, and the commit as `^{}`.
        let peeled = format!("{full}^{{}}");
        let there = desk
            .repo
            .on_server(&found.remote, &[&full, &peeled])
            .await?;
        let commit = there.get(&peeled).or_else(|| there.get(&full));
        let Some(commit) = commit else {
            return Err(GitError::Changed(format!(
                "Nothing was done. `{name}` is no longer on the server."
            )));
        };
        match &self.commit {
            Some(shown) if shown != commit => Err(GitError::Changed(format!(
                "Nothing was done. The tag `{name}` on the server is no longer the one that was \
                 shown. Look again."
            ))),
            _ => Ok(false),
        }
    }

    async fn act(&self, desk: Desk, found: Incoming) -> Result<Done, GitError> {
        let name = &self.name;
        let full = format!("refs/tags/{name}");
        let mut text = format!("`{name}` is here now.");
        let spec = if let Some(old) = &found.old {
            let kept = desk.repo.keep(&format!("tags/{name}"), &old.object).await?;
            text =
                format!("`{name}` is what the server has. What it was here is kept as `{kept}`.");
            format!("+{full}:{full}")
        } else {
            format!("{full}:{full}")
        };
        let arguments = [
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            &found.remote,
            &spec,
        ];
        let done = desk.repo.act(&arguments, FETCH_LIMIT).await?;
        if done.ok() {
            Ok(Done::new(text))
        } else {
            Err(from_server(&done.err))
        }
    }
}

#[derive(Deserialize)]
pub(super) struct DeleteTag {
    name: String,
}

impl Change for DeleteTag {
    type Found = Tag;

    async fn look(&self, desk: &Desk) -> Result<Look<Tag>, GitError> {
        let name = &self.name;
        checked(name)?;
        let Some(tag) = here(desk, name).await? else {
            return Err(GitError::Blocked(format!(
                "There is no tag `{name}` on this machine."
            )));
        };
        let mut preview = Preview::new(
            format!("Delete tag `{name}` here"),
            Care::Safe,
            "Delete tag",
        );
        preview.step("Keep what it names under a name of its own.", None);
        preview.step(
            format!(
                "Delete the tag `{name}` on this machine. It names {}. The server is not asked \
                 and not changed.",
                line(desk, &tag.commit).await?
            ),
            Some(command(&["tag", "-d", name])),
        );
        preview.undo = Some(format!(
            "Create it again: {}. The kept copy does not expire.",
            again(&tag, false)
        ));
        Ok(Look {
            preview,
            facts: vec![("the tag", tag.object.clone())],
            found: tag,
        })
    }

    async fn act(&self, desk: Desk, tag: Tag) -> Result<Done, GitError> {
        let name = &self.name;
        let kept = desk.repo.keep(&format!("tags/{name}"), &tag.object).await?;
        // Names the object, so that a tag moved this very moment is not lost with it.
        let full = format!("refs/tags/{name}");
        desk.repo
            .change(&["update-ref", "-d", &full, &tag.object])
            .await?;
        Ok(Done::new(format!(
            "`{name}` is deleted on this machine. What it named is kept as `{kept}`."
        )))
    }
}
