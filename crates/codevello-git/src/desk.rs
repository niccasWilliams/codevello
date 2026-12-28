//! A repository together with what is known about how it is used: what every answer and every
//! change begins with.

use crate::detect::{detect, offers, tip};
use crate::error::GitError;
use crate::guide::GitFacts;
use crate::repo::{Refs, Repo, Stand, Upstream};
use crate::strategy::{shared, Origin, Store, Strategy, StrategyAnswer};
use crate::version::{series, tags};
use codevello_core::UtcTime;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Protected whatever a strategy says, because so many repositories rely on them.
const ALWAYS_LONG_LIVED: [&str; 2] = ["main", "master"];

pub struct Desk {
    folder: PathBuf,
    pub(crate) store: Store,
    pub(crate) repo: Repo,
    pub(crate) refs: Refs,
    pub(crate) stand: Stand,
    pub(crate) strategy: Strategy,
    pub(crate) origin: Origin,
    /// Why a strategy that is written down is not used.
    problem: Option<String>,
}

impl Desk {
    pub async fn open(folder: &Path, store: &Store) -> Result<Self, GitError> {
        let repo = Repo::open(folder).await?;
        let (refs, stand) = tokio::join!(repo.refs(), repo.stand());
        let (refs, stand) = (refs?, stand?);
        let (own, mut problem) = match store.load(&repo) {
            Ok(own) => (own, None),
            Err(error) => (None, Some(error.to_string())),
        };
        let written = own.map(|own| (own, Origin::Private)).or_else(|| {
            let shared = shared(&repo).unwrap_or_else(|why| {
                problem.get_or_insert(why);
                None
            });
            shared.map(|shared| (shared, Origin::Shared))
        });
        let (strategy, origin) = match written {
            Some(written) => written,
            None => (detect(&repo, &refs).await?.strategy, Origin::Guessed),
        };
        Ok(Self {
            folder: folder.to_owned(),
            store: store.clone(),
            repo,
            refs,
            stand,
            strategy,
            origin,
            problem,
        })
    }

    pub(crate) async fn again(&self) -> Result<Self, GitError> {
        Self::open(&self.folder, &self.store).await
    }

    /// The answer to `git/strategy`.
    pub async fn strategy(&self) -> Result<StrategyAnswer, GitError> {
        let detected = detect(&self.repo, &self.refs).await?;
        let mut evidence = detected.evidence;
        if let Some(problem) = &self.problem {
            evidence.insert(0, problem.clone());
        }
        Ok(StrategyAnswer {
            strategy: self.strategy.clone(),
            origin: self.origin,
            evidence,
            presets: offers(&detected.strategy),
            detected: detected.strategy,
        })
    }

    /// What a plan for another way of working has to know. Asks no server.
    pub async fn facts(&self) -> Result<GitFacts, GitError> {
        let main = self.strategy.last_stage().to_owned();
        let usual = ["dev", "test"].map(str::to_owned);
        let mut branches = self.strategy.stages.clone();
        branches.extend(usual);
        branches.retain(|branch| self.tip(branch).is_some());
        branches.dedup();
        let tags = tags(&self.repo).await?;
        let newest = series(&tags).and_then(|(_, all)| {
            let mut finished = all.into_iter().filter(|(version, _)| version.is_final);
            finished.next().map(|(_, tag)| tag)
        });
        let unreleased = match (newest, self.tip(&main)) {
            (Some(tag), Some(tip)) => {
                let not = format!("^{}", tag.commit);
                self.repo.count(&[tip, &not]).await?
            }
            _ => 0,
        };
        Ok(GitFacts {
            newest: newest.map(|tag| tag.name.clone()),
            strategy: self.strategy.clone(),
            origin: self.origin,
            main,
            branches,
            unreleased,
        })
    }

    /// What tells this repository from others in the files of the user: the same for all its
    /// worktrees.
    pub fn key(&self) -> String {
        Store::key(&self.repo)
    }

    /// Whether others build on `branch`, so that its history is never replaced.
    pub(crate) fn is_long_lived(&self, branch: &str) -> bool {
        let default = self.repo.default_branch(&self.refs);
        ALWAYS_LONG_LIVED.contains(&branch)
            || self.strategy.stages.iter().any(|stage| stage == branch)
            || self.strategy.start_from == branch
            || default.as_deref() == Some(branch)
            // Another remote may name another one.
            || self.refs.defaults.values().any(|name| name == branch)
    }

    pub(crate) fn tip(&self, branch: &str) -> Option<&str> {
        tip(&self.repo, &self.refs, branch)
    }

    /// The branch on the server the current one follows, if it was ever fetched.
    pub(crate) fn upstream(&self) -> Option<(Upstream, Option<String>)> {
        let upstream = self.repo.upstream(self.stand.branch.as_deref()?)?;
        let commit = self.refs.tracking(&upstream.remote, &upstream.branch);
        let commit = commit.map(|one| one.commit.clone());
        Some((upstream, commit))
    }

    /// Commits on each side: only in `ours`, only in `theirs`.
    pub(crate) async fn apart(&self, ours: &str, theirs: &str) -> Result<(usize, usize), GitError> {
        let range = format!("{ours}...{theirs}");
        let text = self
            .repo
            .ask(&["rev-list", "--count", "--left-right", &range])
            .await?;
        let mut numbers = text.split_whitespace().map(str::parse);
        match (numbers.next(), numbers.next()) {
            (Some(Ok(ours)), Some(Ok(theirs))) => Ok((ours, theirs)),
            _ => Err(GitError::Failed("Git gave no numbers.".into())),
        }
    }

    pub(crate) fn last_fetch(&self) -> Option<UtcTime> {
        let since = SystemTime::now()
            .duration_since(self.repo.last_fetch()?)
            .unwrap_or_default();
        let seconds = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
        Some(UtcTime::in_seconds(-seconds))
    }

    /// `as fetched 3 hours ago`: what is said about a server is only as true as that.
    pub(crate) fn as_fetched(&self) -> String {
        let since = self.repo.last_fetch().map(|time| {
            let since = SystemTime::now().duration_since(time);
            since.unwrap_or_default().as_secs() / 60
        });
        match since {
            None => "as known here".to_owned(),
            Some(0..2) => "as fetched just now".to_owned(),
            Some(minutes @ 2..120) => format!("as fetched {minutes} minutes ago"),
            Some(minutes @ 120..2_880) => format!("as fetched {} hours ago", minutes / 60),
            Some(minutes) => format!("as fetched {} days ago", minutes / 1_440),
        }
    }
}
