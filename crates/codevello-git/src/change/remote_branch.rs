//! A branch that is on the server and not here, or further there than here: taking it over,
//! and moving the one here forward. Neither touches a commit of the user.

use super::{complaint, Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::names::{is_commit_id, is_ref_name};
use crate::repo::LOCAL_LIMIT;
use crate::status::NextStep;
use crate::words::{command, count};
use serde::Deserialize;
use serde_json::json;

fn checked(name: &str) -> Result<(), GitError> {
    if is_ref_name(name) {
        Ok(())
    } else {
        Err(GitError::Invalid(format!(
            "`{}` is not a branch",
            name.escape_debug()
        )))
    }
}

fn remote_of(desk: &Desk) -> Result<String, GitError> {
    let remote = desk.repo.main_remote().map(str::to_owned);
    remote.ok_or_else(|| GitError::Blocked("This repository has no server.".into()))
}

#[derive(Deserialize)]
pub(super) struct FetchBranch {
    name: String,
}

impl Change for FetchBranch {
    /// The remote.
    type Found = String;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<String>, GitError> {
        let name = &self.name;
        checked(name)?;
        let remote = remote_of(desk)?;
        let mut preview = Preview::new(format!("Fetch `{name}`"), Care::Safe, "Fetch branch");
        if desk.refs.heads.contains_key(name) {
            preview.block(format!(
                "There is a branch `{name}` on this machine already."
            ));
        }
        preview.step(
            format!("Fetch the newest `{name}` from `{remote}`."),
            Some(command(&["fetch", &remote, name])),
        );
        let follows = format!("{remote}/{name}");
        preview.step(
            format!(
                "Create the branch `{name}` here, following `{follows}`. Your files and the \
                 branch you are on stay as they are."
            ),
            Some(command(&["branch", "--track", name, &follows])),
        );
        preview.undo = Some(format!(
            "Delete it again: {}",
            command(&["branch", "-d", name])
        ));
        Ok(Look {
            preview,
            facts: vec![("the server", remote.clone())],
            found: remote,
        })
    }

    async fn refresh(&self, desk: &Desk, remote: &String) -> Result<bool, GitError> {
        desk.repo.fetch_branches(remote, &[&self.name]).await?;
        Ok(false)
    }

    async fn act(&self, desk: Desk, remote: String) -> Result<Done, GitError> {
        let name = &self.name;
        let fetched = format!("refs/remotes/{remote}/{name}");
        let Some(commit) = desk.repo.commit(&fetched).await? else {
            return Err(GitError::Changed(format!(
                "Nothing was done. `{name}` is no longer on the server."
            )));
        };
        desk.repo
            .change(&["branch", "--no-track", name, &commit])
            .await?;
        // Where the remote is set up to fetch one branch only, Git cannot say what follows
        // what. The branch is there all the same.
        let follows = format!("--set-upstream-to={remote}/{name}");
        let _ = desk.repo.change(&["branch", &follows, name]).await;
        let mut done = Done::new(format!(
            "`{name}` is on this machine now, at the commit the server has."
        ));
        done.next = Some(NextStep::new(
            format!("Switch to `{name}`"),
            "You are still on the branch you were on.",
            "Switch",
            json!({ "kind": "git.switchBranch", "name": name }),
        ));
        Ok(done)
    }
}

#[derive(Deserialize)]
pub(super) struct ForwardBranch {
    name: String,
    /// The commit the server has, as it was shown. Absent: what was fetched last.
    to: Option<String>,
}

pub(super) struct Forward {
    remote: String,
    /// Its name on the server.
    there: String,
    here: String,
    target: String,
    is_current: bool,
}

impl ForwardBranch {
    /// The commit to move to: the one the server was shown to have, if it is on this machine,
    /// else what was fetched last.
    async fn target(&self, desk: &Desk, remote: &str, there: &str) -> Result<String, GitError> {
        let name = &self.name;
        match &self.to {
            Some(to) if !is_commit_id(to) => Err(GitError::Invalid(format!(
                "`{}` is not a commit",
                to.escape_debug()
            ))),
            Some(to) if desk.repo.known(&[to]).await?.contains(to) => Ok(to.clone()),
            Some(_) => Err(GitError::Blocked(format!(
                "The server has commits of `{name}` that were not fetched yet. Fetch first."
            ))),
            None => {
                let fetched = desk.refs.tracking(remote, there);
                fetched.map(|one| one.commit.clone()).ok_or_else(|| {
                    GitError::Blocked(format!(
                        "`{name}` has no branch on the server, as far as this machine knows."
                    ))
                })
            }
        }
    }
}

impl Change for ForwardBranch {
    type Found = Forward;

    async fn look(&self, desk: &Desk) -> Result<Look<Forward>, GitError> {
        let name = &self.name;
        checked(name)?;
        let main = remote_of(desk)?;
        let Some(branch) = desk.refs.heads.get(name) else {
            return Err(GitError::Blocked(format!(
                "There is no branch `{name}` on this machine."
            )));
        };
        let here = branch.commit.clone();
        let (remote, there) = match desk.destination(name) {
            Some((remote, there, _)) if remote == main => (remote, there),
            _ => (main, name.clone()),
        };
        let target = self.target(desk, &remote, &there).await?;
        let is_current = desk.stand.branch.as_ref() == Some(name);
        let mut preview = Preview::new(format!("Catch up `{name}`"), Care::Safe, "Catch up");
        let behind = if target == here {
            preview.block(format!("`{name}` is where the server is already."));
            0
        } else if desk.repo.contains(&target, &here).await? {
            let not = format!("^{here}");
            desk.repo.count(&[&target, &not]).await?
        } else {
            preview.block(format!(
                "`{name}` has commits the server does not have, so it cannot simply move \
                 forward. Update it on the branch itself."
            ));
            0
        };
        preview.step(
            format!("Fetch the newest `{there}` from `{remote}`."),
            Some(command(&["fetch", &remote, &there])),
        );
        let (by, short) = (count(behind, "commit"), &target[..10]);
        if is_current {
            desk.needs_calm(&mut preview);
            if let Some(why) = desk.obstacle(&target, false).await? {
                preview.block(format!("{why} Commit them or put them aside first."));
            }
            preview.step(
                format!(
                    "Move `{name}` and its files forward by {by}, to {short}. Your uncommitted \
                     changes stay. If the server has moved on by then, nothing is done."
                ),
                Some(command(&["merge", "--ff-only", short])),
            );
            preview.undo = Some(command(&["reset", "--keep", &here[..10]]));
        } else {
            if let Some(folder) = &branch.worktree {
                preview.block(format!(
                    "`{name}` is checked out in {folder}. Catch up there."
                ));
            }
            if desk.repo.is_rebased(name) {
                preview.block(format!("`{name}` is being rebased. Finish that first."));
            }
            preview.step(
                format!(
                    "Move `{name}` forward by {by}, to {short}. Your files and the branch you \
                     are on stay as they are. If the server has moved on by then, nothing is \
                     done."
                ),
                Some(command(&["branch", "-f", name, short])),
            );
            preview.undo = Some(command(&["branch", "-f", name, &here[..10]]));
        }
        Ok(Look {
            preview,
            facts: vec![
                ("the branch", here.clone()),
                ("what the server has", target.clone()),
            ],
            found: Forward {
                remote,
                there,
                here,
                target,
                is_current,
            },
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Forward) -> Result<bool, GitError> {
        let Forward { remote, there, .. } = found;
        desk.repo.fetch_branches(remote, &[there]).await?;
        let fetched = format!("refs/remotes/{remote}/{there}");
        if desk.repo.commit(&fetched).await?.as_ref() == Some(&found.target) {
            Ok(false)
        } else {
            Err(GitError::Changed(format!(
                "Nothing was done. `{there}` on the server has moved on since it was shown. \
                 Look again."
            )))
        }
    }

    async fn act(&self, desk: Desk, found: Forward) -> Result<Done, GitError> {
        let name = &self.name;
        let Forward { here, target, .. } = &found;
        if found.is_current {
            // Git stops by itself where a file with uncommitted changes would be touched.
            let done = desk
                .repo
                .act(&["merge", "--ff-only", target], LOCAL_LIMIT)
                .await?;
            if !done.ok() {
                return Err(GitError::Failed(format!(
                    "`{name}` stays as it was.\n{}",
                    complaint(&done)
                )));
            }
        } else {
            // Names the commit it was at, so that one made this very moment is not skipped.
            let full = format!("refs/heads/{name}");
            let why = "codevello: caught up with the server";
            desk.repo
                .change(&["update-ref", "-m", why, &full, target, here])
                .await?;
        }
        Ok(Done::new(format!("`{name}` is where the server is.")))
    }
}
