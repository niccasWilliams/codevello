//! All branches at a glance.

use crate::arrival::{arrival, State};
use crate::desk::Desk;
use crate::error::GitError;
use serde::Serialize;
use std::collections::BTreeMap;

/// The newest ones. Nobody looks further down a list.
const MAX_BRANCHES: usize = 300;
/// Finding out whether a branch was squashed takes several looks, so only the newest get it.
const MAX_SEARCHED: usize = 12;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::struct_excessive_bools, reason = "the shape of the answer")]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub local: bool,
    pub remote: bool,
    /// Against the branch new work starts from.
    pub ahead: usize,
    pub behind: usize,
    /// All of it is in a stage of the strategy.
    pub merged: bool,
    pub last_commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The branch `ahead` and `behind` are counted against, if it could be found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
}

struct Found {
    name: String,
    commit: String,
    local: bool,
    remote: bool,
    date: String,
    author: String,
}

impl Desk {
    /// The answer to `git/branches`, the last changed first.
    pub async fn branches(&self) -> Result<Vec<Branch>, GitError> {
        let found = self.found().await?;
        let start = self.tip(&self.strategy.start_from).map(str::to_owned);
        let distances = match &start {
            Some(start) => self.distances(start).await?,
            None => BTreeMap::new(),
        };
        let mut branches = Vec::new();
        let mut searched = 0;
        for one in found {
            let (ahead, behind) = match (distances.get(&one.commit), &start) {
                (Some(&distance), _) => distance,
                (None, Some(start)) => self.apart(&one.commit, start).await?,
                (None, None) => (0, 0),
            };
            let is_stage = self.is_long_lived(&one.name);
            let mut merged = ahead == 0 && start.is_some();
            if !merged && !is_stage && one.local && searched < MAX_SEARCHED {
                searched += 1;
                for stage in &self.strategy.stages {
                    if let Some(tip) = self.tip(stage) {
                        merged |=
                            arrival(&self.repo, &one.commit, tip).await?.state == State::Arrived;
                    }
                    if merged {
                        break;
                    }
                }
            }
            branches.push(Branch {
                current: one.local && Some(&one.name) == self.stand.branch.as_ref(),
                name: one.name,
                local: one.local,
                remote: one.remote,
                ahead,
                behind,
                merged,
                last_commit: one.date,
                author: (!one.author.is_empty()).then_some(one.author),
                against: start.is_some().then(|| self.strategy.start_from.clone()),
            });
        }
        Ok(branches)
    }

    async fn found(&self) -> Result<Vec<Found>, GitError> {
        let remote = self.repo.main_remote();
        let on_server = remote.map(|remote| format!("refs/remotes/{remote}/"));
        let mut arguments = vec![
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%00%(objectname)%00%(committerdate:iso-strict)%00%(authorname)",
            "refs/heads/",
        ];
        arguments.extend(on_server.as_deref());
        let text = self.repo.ask(&arguments).await?;
        let mut found: Vec<Found> = Vec::new();
        let mut places: BTreeMap<String, usize> = BTreeMap::new();
        for line in text.lines() {
            let mut fields = line.split('\0');
            let mut next = || fields.next().unwrap_or_default().to_owned();
            let (full, commit, date, author) = (next(), next(), next(), next());
            let (name, local) = match full.strip_prefix("refs/heads/") {
                Some(name) => (name, true),
                None => match on_server
                    .as_deref()
                    .and_then(|base| full.strip_prefix(base))
                {
                    Some(name) if name != "HEAD" => (name, false),
                    _ => continue,
                },
            };
            if let Some(&at) = places.get(name) {
                let known = &mut found[at];
                known.remote |= !local;
                if local {
                    // The one here is the one that can be worked with.
                    known.local = true;
                    known.commit = commit;
                }
            } else {
                places.insert(name.to_owned(), found.len());
                found.push(Found {
                    name: name.to_owned(),
                    commit,
                    local,
                    remote: !local,
                    date,
                    author,
                });
            }
        }
        // The current branch is shown however old it is.
        let current = found
            .iter()
            .position(|one| one.local && Some(&one.name) == self.stand.branch.as_ref());
        if let Some(at) = current.filter(|&at| at >= MAX_BRANCHES) {
            found.swap(at, MAX_BRANCHES - 1);
        }
        found.truncate(MAX_BRANCHES);
        Ok(found)
    }

    /// Commits ahead and behind for all branches in one go, by commit. Empty before Git 2.41,
    /// which has no word for it.
    async fn distances(&self, start: &str) -> Result<BTreeMap<String, (usize, usize)>, GitError> {
        let format = format!("--format=%(objectname) %(ahead-behind:{start})");
        let most = format!("--count={}", 2 * MAX_BRANCHES);
        let done = self
            .repo
            .read(&[
                "for-each-ref",
                "--sort=-committerdate",
                &most,
                &format,
                "refs/heads",
                "refs/remotes",
            ])
            .await?;
        let one = |line: &str| {
            let mut words = line.split(' ');
            let commit = words.next()?.to_owned();
            Some((
                commit,
                (words.next()?.parse().ok()?, words.next()?.parse().ok()?),
            ))
        };
        Ok(done.text().lines().filter_map(one).collect())
    }
}
