//! "Just give me what the server has": the current branch as it is there, with everything that
//! was here kept first.

use super::{complaint, Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::GitError;
use crate::repo::{digest, Entry, EntryKind, LOCAL_LIMIT};
use crate::words::{command, count, lines, names};
use std::fmt::Write as _;

pub(super) struct TakeRemote;

pub(super) struct Found {
    branch: String,
    head: String,
    remote: String,
    /// Its name on the server.
    there: String,
    commit: String,
    has_own: bool,
    has_changes: bool,
    /// New files lie where the server has some.
    with_untracked: bool,
}

impl Change for TakeRemote {
    type Found = Found;

    async fn look(&self, desk: &Desk) -> Result<Look<Found>, GitError> {
        let Some(branch) = desk.stand.branch.clone() else {
            return Err(GitError::Blocked(
                "No branch is checked out, so there is no version of it on the server.".into(),
            ));
        };
        let head = desk.head()?.to_owned();
        let (upstream, commit) = match desk.upstream() {
            Some((upstream, Some(commit))) => (upstream, commit),
            Some((upstream, None)) => {
                return Err(GitError::Blocked(format!(
                    "`{}` is no longer on the server.",
                    upstream.name()
                )))
            }
            None => {
                return Err(GitError::Blocked(format!(
                    "`{branch}` follows no branch on a server."
                )))
            }
        };
        let name = upstream.name();
        let mut preview = Preview::new(
            format!("Make `{branch}` what the server has"),
            Care::Danger,
            "Replace mine",
        );
        preview.confirm = Some(branch.clone());
        desk.needs_calm(&mut preview);
        preview.step(
            format!("Fetch the newest `{}`.", upstream.branch),
            Some(command(&["fetch", &upstream.remote, &upstream.branch])),
        );

        let not = format!("^{commit}");
        let range = [head.as_str(), &not];
        let own = desk.repo.count(&range).await?;
        // The list decides whether anything changed since it was shown, so it is complete.
        let own_ids = desk.repo.ask(&["rev-list", &head, &not]).await?;
        if own > 0 {
            let list = desk.repo.log(&range, 9).await?;
            preview.warn(format!(
                "{} of yours will no longer be in the branch:\n{}",
                count(own, "commit"),
                lines(&list)
            ));
            preview.step("Keep your last commit under a name of its own.", None);
        }

        let (with_untracked, going) = going(desk, &head, &commit, &mut preview).await?;
        preview.step(
            format!("Set `{branch}` to `{name}`, {}.", desk.as_fetched()),
            Some(command(&["reset", "--keep", &name])),
        );
        if own == 0 && going.is_empty() {
            // Nothing is lost by moving forward.
            preview.care = Care::Safe;
            preview.confirm = None;
        }
        let mut undo = command(&["reset", "--keep", &head]);
        if !going.is_empty() {
            undo.push_str(", then git stash pop --index");
        }
        preview.undo = Some(undo);
        let has_changes = !going.is_empty();
        Ok(Look {
            facts: vec![
                ("the checked out branch", branch.clone()),
                ("your last commit", head.clone()),
                ("the list of commits that go", own_ids),
                ("your uncommitted work", digest(&going)),
            ],
            found: Found {
                branch,
                head,
                remote: upstream.remote,
                there: upstream.branch,
                commit,
                has_own: own > 0,
                has_changes,
                with_untracked,
            },
            preview,
        })
    }

    async fn refresh(&self, desk: &Desk, found: &Found) -> Result<bool, GitError> {
        desk.repo
            .fetch_branches(&found.remote, &[&found.there])
            .await?;
        Ok(true)
    }

    async fn act(&self, desk: Desk, found: Found) -> Result<Done, GitError> {
        let Found {
            branch,
            head,
            commit,
            ..
        } = &found;
        let mut text = format!("`{branch}` is what the server has.");
        if found.has_own {
            let kept = desk.repo.keep(branch, head).await?;
            let _ = write!(text, " Your commits are kept as `{kept}`.");
        }
        let stored = if found.has_changes {
            let why = format!("Before {branch} was set to what the server has");
            let stored = desk.set_aside(found.with_untracked, &why).await?;
            if stored.is_none() {
                return Err(GitError::Changed(
                    "Nothing was done: your uncommitted changes could not be stored.".into(),
                ));
            }
            text.push_str(" Your uncommitted changes are in the stash: git stash pop --index");
            stored
        } else {
            None
        };
        // `--keep` and not `--hard`: a file saved this very moment makes it stop.
        let done = desk
            .repo
            .act(&["reset", "--keep", commit], LOCAL_LIMIT)
            .await;
        let error = match done {
            Ok(done) if done.ok() => return Ok(Done::new(text)),
            Ok(done) => {
                GitError::Failed(format!("`{branch}` stays as it was.\n{}", complaint(&done)))
            }
            Err(error) => error,
        };
        Err(desk.put_back(stored.as_deref(), error).await)
    }
}

/// New, but already staged: the stash takes it without being told.
fn is_tracked(desk: &Desk, path: &str) -> bool {
    let below = format!("{path}/");
    desk.stand
        .tracked()
        .any(|one| one.path == path || one.path.starts_with(&below))
}

/// The uncommitted changes that have to go into the stash, and whether that takes untracked
/// files too.
async fn going(
    desk: &Desk,
    head: &str,
    commit: &str,
    preview: &mut Preview,
) -> Result<(bool, Vec<Entry>), GitError> {
    let in_the_way = desk.repo.in_the_way(head, commit).await?;
    let (new, ignored): (Vec<String>, Vec<String>) = in_the_way
        .into_iter()
        .partition(|path| desk.stand.has_untracked(path) || is_tracked(desk, path));
    if !ignored.is_empty() {
        preview.block(format!(
            "Git ignores {} here, but the server has files of that name. Rename or move \
                 yours first, so that they are not replaced.",
            names(&ignored)
        ));
    }
    let with_untracked = new.iter().any(|path| desk.stand.has_untracked(path));
    let going: Vec<Entry> = (desk.stand.entries.iter())
        .filter(|one| with_untracked || one.kind != EntryKind::Untracked)
        .cloned()
        .collect();
    if !going.is_empty() {
        let list: Vec<String> = going.iter().map(|one| one.path.clone()).collect();
        preview.warn(format!(
            "Uncommitted changes in {} will go into the stash:\n{}",
            count(list.len(), "file"),
            lines(&list)
        ));
        preview.step(
            "Put your uncommitted changes into the stash.",
            Some(command(if with_untracked {
                &["stash", "push", "--include-untracked"]
            } else {
                &["stash", "push"]
            })),
        );
    }
    Ok((with_untracked, going))
}
