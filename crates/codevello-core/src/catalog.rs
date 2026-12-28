//! Which models each endpoint listed when it was last asked, and which of them are new.
//!
//! This is what the program found out, not what the user chose, so it is kept beside the
//! configuration and not in it. All windows share the file: whoever claims a connection asks
//! its endpoint, and the others read the answer.

use crate::config::{ConfigError, ConfigPaths, ModelProfile};
use crate::user_file::FileLock;
use crate::{fsutil, UtcTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use url::Url;

/// How long a list counts as current: an endpoint is asked again on its own only after this.
const CURRENT_SECS: i64 = 6 * 60 * 60;
/// How long the others wait for a window that said it would ask. It may have been closed.
const CLAIM_SECS: i64 = 2 * 60;
/// Gateways can list hundreds of models; more than this nobody can choose from.
const MAX_MODELS: usize = 1_000;
const MAX_ID_CHARS: usize = 256;
/// Ids remembered so that a model which comes and goes is new only once.
const MAX_KNOWN: usize = 10_000;

/// What came of the last question.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListStatus {
    /// Nobody has asked yet.
    #[default]
    Unchecked,
    Listed,
    /// The endpoint has no list, or an empty one.
    Unsupported,
    Failed,
}

/// The answer of an endpoint to the question for its models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Models(Vec<String>),
    NoList,
    Failed,
}

/// What is known about the models of one connection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelListing {
    /// What was asked. A connection that points elsewhere now has nothing to do with it.
    endpoint: String,
    claimed_at: Option<UtcTime>,
    pub checked_at: Option<UtcTime>,
    /// When the endpoint last answered with a list; `models` is from then.
    pub listed_at: Option<UtcTime>,
    pub status: ListStatus,
    pub models: Vec<String>,
    known: BTreeSet<String>,
    unseen: BTreeSet<String>,
}

impl ModelListing {
    fn is_due(&self) -> bool {
        // A time in the future is from a clock that has been set back since.
        let recent = |time: Option<UtcTime>, seconds: i64| {
            time.is_some_and(|t| t > UtcTime::in_seconds(-seconds) && t <= UtcTime::now())
        };
        !recent(self.checked_at, CURRENT_SECS) && !recent(self.claimed_at, CLAIM_SECS)
    }

    fn learn(&mut self, profile: &ModelProfile, answer: Answer) {
        self.checked_at = Some(UtcTime::now());
        self.claimed_at = None;
        let mut models = match answer {
            Answer::Models(models) => models,
            Answer::NoList => Vec::new(),
            Answer::Failed => {
                self.status = ListStatus::Failed;
                return;
            }
        };
        // An id is shown and goes back to the endpoint as it is.
        let usable = |id: &String| {
            !id.trim().is_empty()
                && id.len() <= MAX_ID_CHARS
                && !id.contains(|c: char| c.is_control())
        };
        models.retain(usable);
        models.truncate(MAX_MODELS);
        if models.is_empty() {
            // Says nothing about the models an earlier answer named.
            self.status = ListStatus::Unsupported;
            return;
        }
        let own = std::iter::once(&profile.model).chain(&profile.available_models);
        self.known.extend(own.cloned());
        // Of the first list every model would be new, which tells nobody anything.
        if self.listed_at.is_some() {
            let new = models.iter().filter(|model| !self.known.contains(*model));
            self.unseen.extend(new.cloned().collect::<Vec<_>>());
        }
        if self.known.len() > MAX_KNOWN {
            self.known.clear();
        }
        self.known.extend(models.iter().cloned());
        self.unseen.retain(|model| models.contains(model));
        self.models = models;
        self.listed_at = self.checked_at;
        self.status = ListStatus::Listed;
    }
}

/// The listings of all connections, by name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCatalog {
    connections: BTreeMap<String, ModelListing>,
}

impl ModelCatalog {
    /// What was written last. A file that cannot be read counts as empty: everything in it can
    /// be asked for again.
    pub fn load(paths: &ConfigPaths) -> Self {
        let raw = fs::read_to_string(&paths.models_file).unwrap_or_default();
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// What is known about the connection `name`, as long as it leads where it did.
    pub fn listing(&self, name: &str, profile: &ModelProfile) -> Option<&ModelListing> {
        let listing = self.connections.get(name);
        listing.filter(|listing| listing.endpoint == endpoint(profile))
    }

    /// Whether `model` appeared since the user last looked. The one in use is no news.
    pub fn is_new(&self, name: &str, profile: &ModelProfile, model: &str) -> bool {
        let listing = self.listing(name, profile);
        profile.model != model && listing.is_some_and(|listing| listing.unseen.contains(model))
    }

    /// Whether the endpoint ever listed `model`, even if it no longer does.
    pub fn has_listed(&self, name: &str, profile: &ModelProfile, model: &str) -> bool {
        let listing = self.listing(name, profile);
        listing.is_some_and(|listing| listing.known.contains(model))
    }

    /// Whether the caller should ask the endpoint now. If so, no other window will meanwhile,
    /// and [`Self::record`] is owed.
    pub fn claim(
        paths: &ConfigPaths,
        name: &str,
        profile: &ModelProfile,
    ) -> Result<(Self, bool), ConfigError> {
        let current = Self::load(paths);
        let due = |catalog: &Self| {
            let listing = catalog.listing(name, profile);
            listing.is_none_or(ModelListing::is_due)
        };
        // Asked before every message, and nearly always not due.
        if !due(&current) {
            return Ok((current, false));
        }
        Self::update(paths, |catalog| {
            let is_due = due(catalog);
            if is_due {
                catalog.entry(name, profile).claimed_at = Some(UtcTime::now());
            }
            is_due
        })
    }

    /// Writes down what the endpoint answered.
    pub fn record(
        paths: &ConfigPaths,
        name: &str,
        profile: &ModelProfile,
        answer: Answer,
    ) -> Result<Self, ConfigError> {
        let learnt = |catalog: &mut Self| catalog.entry(name, profile).learn(profile, answer);
        Self::update(paths, learnt).map(|(catalog, ())| catalog)
    }

    /// The user has seen these models, given as connection and model.
    pub fn mark_seen(paths: &ConfigPaths, seen: &[(String, String)]) -> Result<Self, ConfigError> {
        let marked = Self::update(paths, |catalog| {
            for (name, model) in seen {
                if let Some(listing) = catalog.connections.get_mut(name) {
                    listing.unseen.remove(model);
                }
            }
        });
        marked.map(|(catalog, ())| catalog)
    }

    /// Follows a renamed connection; without a new name, forgets it.
    pub fn moved(paths: &ConfigPaths, name: &str, to: Option<&str>) -> Result<Self, ConfigError> {
        let moved = Self::update(paths, |catalog| {
            let listing = catalog.connections.remove(name);
            if let (Some(listing), Some(to)) = (listing, to) {
                catalog.connections.insert(to.to_owned(), listing);
            }
        });
        moved.map(|(catalog, ())| catalog)
    }

    fn entry(&mut self, name: &str, profile: &ModelProfile) -> &mut ModelListing {
        let endpoint = endpoint(profile);
        let listing = self.connections.entry(name.to_owned()).or_default();
        if listing.endpoint != endpoint {
            *listing = ModelListing {
                endpoint,
                ..ModelListing::default()
            };
        }
        listing
    }

    fn update<T>(
        paths: &ConfigPaths,
        change: impl FnOnce(&mut Self) -> T,
    ) -> Result<(Self, T), ConfigError> {
        let path = &paths.models_file;
        let _lock = FileLock::acquire(path)?;
        let before = Self::load(paths);
        let mut catalog = before.clone();
        let changed = change(&mut catalog);
        if catalog != before {
            let failed = |error| ConfigError::Write {
                path: path.clone(),
                error,
            };
            let text = serde_json::to_vec(&catalog).map_err(|error| failed(error.into()))?;
            fsutil::write_private(path, &text).map_err(failed)?;
        }
        Ok((catalog, changed))
    }
}

/// Names what a connection asks, without anything in the address that could be a credential.
fn endpoint(profile: &ModelProfile) -> String {
    let address = Url::parse(profile.base_url.trim()).map(|mut url| {
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.set_query(None);
        url.to_string()
    });
    let provider = profile.provider.label();
    format!("{provider} {}", address.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    fn setup() -> (TempDir, ConfigPaths, ModelProfile) {
        let dir = tempdir().unwrap();
        let paths = ConfigPaths::new(dir.path().join("config"), None);
        let profile = ModelProfile {
            model: "mine".into(),
            base_url: "https://user:pass@ai.example/v1?key=hidden".into(),
            ..ModelProfile::default()
        };
        (dir, paths, profile)
    }

    fn listed(names: &[&str]) -> Answer {
        Answer::Models(names.iter().map(|name| (*name).to_owned()).collect())
    }

    #[test]
    fn one_window_asks_and_nobody_again_before_the_list_is_old() {
        let (_dir, paths, profile) = setup();
        let claim = || ModelCatalog::claim(&paths, "team", &profile).unwrap().1;
        assert!(claim());
        assert!(!claim(), "another window waits for the first");

        ModelCatalog::record(&paths, "team", &profile, Answer::Failed).unwrap();
        assert!(!claim(), "a failure is not repeated either");

        let age = |checked: i64, claimed: Option<i64>| {
            let aged = ModelCatalog::update(&paths, |catalog| {
                let listing = catalog.connections.get_mut("team").unwrap();
                listing.checked_at = Some(UtcTime::in_seconds(-checked));
                listing.claimed_at = claimed.map(|ago| UtcTime::in_seconds(-ago));
            });
            aged.unwrap();
        };
        age(CURRENT_SECS - 60, None);
        assert!(!claim());
        age(CURRENT_SECS + 60, Some(CLAIM_SECS - 30));
        assert!(!claim(), "somebody is asking");
        age(CURRENT_SECS + 60, Some(CLAIM_SECS + 30));
        assert!(claim(), "whoever wanted to ask was closed");
        age(-CURRENT_SECS, None);
        assert!(claim(), "the clock was set back");

        let elsewhere = ModelProfile {
            base_url: "https://other.example/v1".into(),
            ..profile.clone()
        };
        assert!(ModelCatalog::claim(&paths, "team", &elsewhere).unwrap().1);
        let written = fs::read_to_string(&paths.models_file).unwrap();
        assert!(!written.contains("pass") && !written.contains("hidden"));
    }

    #[test]
    fn a_model_is_new_once_and_until_it_was_seen() {
        let (_dir, paths, profile) = setup();
        let record =
            |answer: Answer| ModelCatalog::record(&paths, "team", &profile, answer).unwrap();
        let is_new = |catalog: &ModelCatalog, model: &str| catalog.is_new("team", &profile, model);

        let first = record(listed(&["a", "b"]));
        assert!(!is_new(&first, "a"), "the first list has no news");
        let second = record(listed(&["a", "b", "c", "mine"]));
        assert!(is_new(&second, "c") && !is_new(&second, "b"));
        assert!(!is_new(&second, "mine"), "the user knows it already");

        let seen = [("team".to_owned(), "c".to_owned())];
        let seen = ModelCatalog::mark_seen(&paths, &seen).unwrap();
        assert!(!is_new(&seen, "c"));
        record(listed(&["a"]));
        let back = record(listed(&["a", "c"]));
        assert!(!is_new(&back, "c"), "it only came back");
        assert!(back.has_listed("team", &profile, "b"), "gone, not unknown");
        assert_eq!(back.listing("team", &profile).unwrap().models, ["a", "c"]);
    }

    #[test]
    fn a_question_that_failed_keeps_the_last_list_and_a_damaged_file_is_empty() {
        let (_dir, paths, profile) = setup();
        ModelCatalog::record(&paths, "team", &profile, listed(&["a", "", "b\u{1b}"])).unwrap();
        for (answer, status) in [
            (Answer::Failed, ListStatus::Failed),
            (Answer::NoList, ListStatus::Unsupported),
            (listed(&[]), ListStatus::Unsupported),
        ] {
            let catalog = ModelCatalog::record(&paths, "team", &profile, answer).unwrap();
            let listing = catalog.listing("team", &profile).unwrap();
            assert_eq!(
                (listing.status, &listing.models[..]),
                (status, &["a".to_owned()][..])
            );
        }
        let renamed = ModelCatalog::moved(&paths, "team", Some("blue")).unwrap();
        assert!(renamed.listing("team", &profile).is_none());
        assert!(renamed.listing("blue", &profile).is_some());

        fs::write(&paths.models_file, "{ not json").unwrap();
        assert_eq!(ModelCatalog::load(&paths), ModelCatalog::default());
        ModelCatalog::record(&paths, "team", &profile, listed(&["a"])).unwrap();
        assert_ne!(ModelCatalog::load(&paths), ModelCatalog::default());
    }
}
