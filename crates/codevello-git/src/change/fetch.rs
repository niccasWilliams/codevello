//! Asking the server what is new.

use super::{Care, Change, Done, Look, Preview};
use crate::desk::Desk;
use crate::error::{from_server, GitError};
use crate::names::is_ref_name;
use crate::repo::{Refs, FETCH_LIMIT};
use crate::version::tags;
use crate::words::{command, count, names};
use serde::Deserialize;
use std::collections::BTreeMap;

/// So many fit a command line on every system.
const TAGS_AT_ONCE: usize = 100;
use std::fmt::Write as _;

#[derive(Deserialize)]
pub(super) struct Fetch {
    #[serde(default)]
    prune: bool,
}

impl Change for Fetch {
    type Found = Option<String>;

    const IN_ONE_PIECE: bool = false;

    async fn look(&self, desk: &Desk) -> Result<Look<Self::Found>, GitError> {
        let mut preview = Preview::new("Fetch from the server", Care::Safe, "Fetch");
        let remote = desk.repo.main_remote().map(str::to_owned);
        if let Some(remote) = &remote {
            let detail = command(&[
                "fetch",
                if self.prune { "--prune" } else { "--no-prune" },
                remote,
            ]);
            preview.step(
                format!("Take over what is new on `{remote}`. Your branches and files stay as they are."),
                Some(detail),
            );
            if self.prune {
                preview.step(
                    "Forget branches that were deleted on the server. Your own branches stay.",
                    None,
                );
            }
        } else {
            preview.block("This repository has no server yet. Add one with `git remote add origin <address>`.");
        }
        Ok(Look {
            preview,
            facts: vec![("the server", remote.clone().unwrap_or_default())],
            found: remote,
        })
    }

    async fn act(&self, desk: Desk, found: Self::Found) -> Result<Done, GitError> {
        let remote = found.unwrap_or_default();
        // Tags come by themselves below. Left to the settings of the remote, they could be
        // replaced or removed here.
        let mut arguments = vec!["fetch", "--no-tags", "--no-prune-tags"];
        arguments.push(if self.prune { "--prune" } else { "--no-prune" });
        arguments.extend(["--no-recurse-submodules", &remote]);
        arguments.extend(desk.repo.fetches_beside_tags(&remote));
        let done = desk.repo.act(&arguments, FETCH_LIMIT).await?;
        if !done.ok() {
            return Err(from_server(&done.err));
        }
        let mut text = news(&desk.refs, &desk.repo.refs().await?);
        text.push_str(&take_new_tags(&desk, &remote).await?);
        Ok(Done::new(text))
    }
}

fn news(before: &Refs, after: &Refs) -> String {
    let new = after
        .remotes
        .keys()
        .filter(|name| !before.remotes.contains_key(*name));
    let gone = before
        .remotes
        .keys()
        .filter(|name| !after.remotes.contains_key(*name));
    let moved = after.remotes.iter().filter(|(name, one)| {
        let old = before.remotes.get(*name);
        old.is_some_and(|old| old.commit != one.commit)
    });
    let mut parts = Vec::new();
    for (number, words) in [
        (moved.count(), "moved on"),
        (new.count(), "new"),
        (gone.count(), "gone"),
    ] {
        if number > 0 {
            let what = if number == 1 {
                "1 branch".to_owned()
            } else {
                format!("{number} branches")
            };
            parts.push(format!("{what} {words}"));
        }
    }
    if parts.is_empty() {
        "Nothing new on the server.".to_owned()
    } else {
        format!("Fetched: {}.", parts.join(", "))
    }
}

/// Takes the tags that are not here yet, and reports those that differ.
async fn take_new_tags(desk: &Desk, remote: &str) -> Result<String, GitError> {
    let there = desk.repo.on_server(remote, &["refs/tags/*"]).await?;
    let here: BTreeMap<String, String> = tags(&desk.repo)
        .await?
        .into_iter()
        .map(|tag| (tag.name, tag.object))
        .collect();
    let (mut new, mut moved) = (Vec::new(), Vec::new());
    for (full, object) in &there {
        let name = full.strip_prefix("refs/tags/").unwrap_or_default();
        // Leaves out the commits behind tags too, which are listed as `<name>^{}`.
        if !is_ref_name(name) {
            continue;
        }
        match here.get(name) {
            None => new.push(format!("{full}:{full}")),
            Some(own) if own != object => moved.push(name.to_owned()),
            Some(_) => {}
        }
    }
    for some in new.chunks(TAGS_AT_ONCE) {
        let mut arguments = vec![
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            remote,
        ];
        arguments.extend(some.iter().map(String::as_str));
        let done = desk.repo.act(&arguments, FETCH_LIMIT).await?;
        if !done.ok() {
            return Err(from_server(&done.err));
        }
    }
    let mut text = String::new();
    if !new.is_empty() {
        let _ = write!(text, " {}.", count(new.len(), "new tag"));
    }
    if !moved.is_empty() {
        let what = if moved.len() == 1 {
            "One tag is different"
        } else {
            "Some tags are different"
        };
        let _ = write!(
            text,
            "\n{what} on the server: {}. Yours stayed as they are. To take over one: git fetch \
             {remote} +refs/tags/<name>:refs/tags/<name>",
            names(&moved)
        );
    }
    Ok(text)
}
