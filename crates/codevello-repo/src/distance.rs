//! How far a repository is from its template: what is there, missing, older, or another way.
//!
//! Compared is what things mean. What a repository has beyond its template is its own business and
//! never mentioned, and what somebody declared as intended is kept apart.

use crate::index::{may_be_same_host, Index, Snapshot};
use crate::model::{tidy, Certainty, Place};
use crate::parts::{parts, Aspect, Excerpt, Part, Parts, Way};
use crate::template::{NamedTemplate, PrivateTemplates, Standard, TemplateAnswer};
use crate::uses::{describe, listed};
use crate::version::Version;
use crate::{Error, Origin};
use serde::Serialize;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::BTreeSet;

const MAX_NAMED: usize = 3;
const MAX_VALUE: usize = 40;
const NOTHING: &str = "Nothing is written here.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    Missing,
    Older,
    Changed,
}

impl Standing {
    fn word(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Older => "older",
            Self::Changed => "changed",
        }
    }
}

/// How much one has from settling a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evidence {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Difference {
    pub id: String,
    pub aspect: Aspect,
    pub state: Standing,
    pub text: String,
    pub why: String,
    #[serde(rename = "use")]
    pub usefulness: Use,
    pub optional: bool,
    pub certainty: Certainty,
    pub there: Evidence,
    pub here: Evidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Value>,
    /// How it is written in the template.
    #[serde(skip)]
    pub(crate) excerpt: Option<Excerpt>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Alike {
    pub id: String,
    pub aspect: Aspect,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Kept {
    #[serde(flatten)]
    pub difference: Difference,
    pub origin: Origin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Distance {
    pub template: NamedTemplate,
    pub differences: Vec<Difference>,
    pub alike: Vec<Alike>,
    pub intended: Vec<Kept>,
    pub unseen: Vec<String>,
}

/// How changes travel on both sides, where it is known.
#[derive(Debug, Clone, Default)]
pub struct Ways {
    pub there: Option<Way>,
    pub here: Option<Way>,
}

/// Compares the repository of `snapshot` with the template in `answer`.
pub fn distance(
    index: &Index,
    snapshot: &Snapshot,
    private: &PrivateTemplates,
    answer: &TemplateAnswer,
    ways: &Ways,
) -> Result<Distance, Error> {
    let (template, facts) = answer.usable()?;
    let own = &snapshot.own;
    let there = parts(index, snapshot, facts, ways.there.as_ref());
    let here = parts(index, snapshot, own, ways.here.as_ref());
    let standard = facts.shared.standard.clone().unwrap_or_default();
    let sides = Sides {
        snapshot,
        there: &there,
        here: &here,
        missing: missing_projects(&there, &here, &standard, own.host()),
    };
    let mut away = BTreeSet::new();
    let mut all = Vec::new();
    let mut alike = Vec::new();
    for part in &there.list {
        let key = part.key();
        if !standard.counts(&key, part.is_unusual) {
            continue;
        }
        // GitLab takes these only from its own server. What they bring is compared by itself.
        let is_include = matches!(part.aspect, Aspect::Component | Aspect::Include);
        if is_include && !may_be_same_host(part.server.as_deref(), own.host()) {
            away.extend(part.server.as_deref().map(|server| tidy(server, 100)));
            continue;
        }
        match sides.compare(part) {
            Compared::Same(place) => alike.push(Alike {
                id: key,
                aspect: part.aspect,
                text: match here.find(part) {
                    Some(here) => here.said.clone(),
                    None => part.said.clone(),
                },
                place,
            }),
            Compared::Other(mut difference) => {
                difference.optional = standard.is_optional(&key);
                if difference.optional {
                    difference.usefulness = Use::Low;
                }
                all.push(*difference);
            }
            Compared::Silent => {}
        }
    }
    all.sort_by(|a, b| {
        let rank = |one: &Difference| (one.usefulness, one.optional, one.aspect);
        rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id))
    });
    let meant = private.intended(&own.root, &own.shared);
    let mut differences = Vec::new();
    let mut intended = Vec::new();
    for difference in all {
        match meant
            .iter()
            .find(|(one, _)| one.difference == difference.id)
        {
            Some((one, origin)) => intended.push(Kept {
                reason: one.reason.clone(),
                origin: *origin,
                difference,
            }),
            None => differences.push(difference),
        }
    }
    let mut unseen = there.unseen.clone();
    unseen.extend(here.unseen.iter().cloned());
    for server in away {
        unseen.push(format!(
            "The template takes shared parts from {server}. This repository is on another server and cannot include them, so they were not compared."
        ));
    }
    if ways.there.is_none() || ways.here.is_none() {
        unseen.push(
            "How changes travel is not known on both sides, so branches were not compared."
                .to_owned(),
        );
    }
    if facts.cut_short || own.cut_short {
        unseen.push("There are more files than are read.".to_owned());
    }
    Ok(Distance {
        template: template.clone(),
        differences,
        alike,
        intended,
        unseen,
    })
}

/// The projects the template includes something from and this repository does not.
fn missing_projects(
    there: &Parts,
    here: &Parts,
    standard: &Standard,
    host: Option<&str>,
) -> BTreeSet<String> {
    let is_include = |part: &&Part| {
        matches!(part.aspect, Aspect::Include | Aspect::Component)
            && may_be_same_host(part.server.as_deref(), host)
    };
    let missing =
        there.list.iter().filter(is_include).filter(|part| {
            here.find(part).is_none() && standard.counts(&part.key(), part.is_unusual)
        });
    missing.filter_map(|part| part.from.clone()).collect()
}

enum Compared {
    Same(Option<Place>),
    Other(Box<Difference>),
    /// Said elsewhere already, or nothing anybody would do something about.
    Silent,
}

struct Sides<'a> {
    snapshot: &'a Snapshot,
    there: &'a Parts,
    here: &'a Parts,
    missing: BTreeSet<String>,
}

fn quoted(text: &str) -> String {
    format!("`{}`", tidy(text, 120))
}

/// Which of two versions is the older one. `None` if they cannot be compared.
fn order(here: &str, there: &str) -> Option<Ordering> {
    let version = |text: &str| {
        let bare = text.trim_start_matches(['^', '~', '=', '>', ' ']);
        Version::of_tag(bare).map(|(_, version)| version)
    };
    let (here, there) = (version(here)?, version(there)?);
    let order = here.numbers_first(&there);
    Some(order)
}

impl Sides<'_> {
    fn compare(&self, there: &Part) -> Compared {
        let Some(here) = self.here.find(there) else {
            return self.missing(there);
        };
        let changed = match there.aspect {
            Aspect::Component
            | Aspect::Include
            | Aspect::Package
            | Aspect::Module
            | Aspect::Provider
            | Aspect::Image => Self::version(there, here),
            Aspect::Backend if there.list != here.list => Some((
                Standing::Changed,
                Use::Medium,
                format!(
                    "The state is kept in {}, in the template in {}.",
                    quoted(&here.list.join(", ")),
                    quoted(&there.list.join(", "))
                ),
            )),
            Aspect::Environments if there.list != here.list => Some((
                Standing::Changed,
                Use::Low,
                format!(
                    "Environments are told apart by {}, in the template by {}.",
                    here.list.join(" and "),
                    there.list.join(" and ")
                ),
            )),
            Aspect::Check => loosened(there, here),
            Aspect::Tool if there.version.is_some() => Self::version(there, here),
            Aspect::Tool => set_differently(there, here),
            Aspect::Stages => stages(there, here),
            Aspect::Versions if there.list != here.list => Some((
                Standing::Changed,
                Use::Low,
                format!(
                    "Version tags are written like {}, in the template like {}.",
                    quoted(&here.list.join(", ")),
                    quoted(&there.list.join(", "))
                ),
            )),
            Aspect::Branches if there.list != here.list => Some((
                Standing::Changed,
                Use::Low,
                format!(
                    "Changes travel over {}, in the template over {}.",
                    tidy(&here.list.join(", "), 120),
                    tidy(&there.list.join(", "), 120)
                ),
            )),
            _ => None,
        };
        match changed {
            Some((state, usefulness, text)) => Compared::Other(Box::new(self.difference(
                there,
                Some(here),
                state,
                usefulness,
                text,
            ))),
            None => Compared::Same(here.place.clone()),
        }
    }

    fn difference(
        &self,
        there: &Part,
        here: Option<&Part>,
        state: Standing,
        usefulness: Use,
        text: String,
    ) -> Difference {
        let mut certainty = there.certainty;
        let weaker = |a: Certainty, b: Certainty| {
            let rank = |one| match one {
                Certainty::Stated => 0,
                Certainty::Read => 1,
                Certainty::Guessed => 2,
            };
            if rank(a) >= rank(b) {
                a
            } else {
                b
            }
        };
        if let Some(here) = here {
            certainty = weaker(certainty, here.certainty);
        }
        let from_pipeline = matches!(there.aspect, Aspect::Check | Aspect::Release | Aspect::Job);
        if here.is_none() && from_pipeline && self.here.is_open {
            certainty = Certainty::Guessed;
        }
        let evidence = |part: &Part| Evidence {
            text: match &part.version {
                Some(version) if part.aspect != Aspect::Versions => tidy(version, 120),
                _ => part.said.clone(),
            },
            place: part.place.clone(),
        };
        Difference {
            id: format!("{}|{}", there.key(), state.word()),
            aspect: there.aspect,
            state,
            text,
            why: there.why.to_owned(),
            usefulness,
            optional: false,
            certainty,
            there: evidence(there),
            here: here.map_or_else(|| self.nothing(there), evidence),
            comment: here.and_then(|here| here.comment.clone()),
            fix: here.and_then(|here| self.fix(there, here)),
            excerpt: there.excerpt.clone(),
        }
    }

    /// Where somebody would look for what is missing.
    fn nothing(&self, there: &Part) -> Evidence {
        let is_pipeline = matches!(
            there.aspect,
            Aspect::Check | Aspect::Release | Aspect::Job | Aspect::Include | Aspect::Component
        );
        let jobs = self.here.jobs;
        let is_job = matches!(there.aspect, Aspect::Check | Aspect::Release | Aspect::Job);
        Evidence {
            text: match (&self.here.entry, jobs) {
                (None, _) if is_pipeline => "There is no pipeline file.".to_owned(),
                (_, 1) if is_job => "The one job does not.".to_owned(),
                (_, 2..) if is_job => format!("None of the {jobs} jobs does."),
                _ => NOTHING.to_owned(),
            },
            place: self.here.entry.clone().filter(|_| is_pipeline),
        }
    }

    fn missing(&self, there: &Part) -> Compared {
        let name = quoted(&there.name);
        let (usefulness, text) = match there.aspect {
            Aspect::Component | Aspect::Include => {
                // What it brings is said with it and not once more for every job.
                let from = there.from.as_deref();
                let brought = self.there.list.iter().filter(|part| {
                    matches!(part.aspect, Aspect::Check | Aspect::Release | Aspect::Job)
                        && part.from.is_some()
                        && part.from.as_deref() == from
                });
                let brought: Vec<_> = brought.collect();
                let absent = brought.iter().filter(|part| self.here.find(part).is_none());
                let absent: Vec<_> = absent.map(|part| part.name.replace('-', " ")).collect();
                let is_check = brought
                    .iter()
                    .any(|part| part.aspect == Aspect::Check && self.here.find(part).is_none());
                if !brought.is_empty() && absent.is_empty() {
                    let text = format!("{name} is not used. What it does is written by hand here.");
                    let one = self.difference(there, None, Standing::Missing, Use::Low, text);
                    return Compared::Other(Box::new(one));
                }
                let text = if absent.is_empty() {
                    format!("{name} is not used.")
                } else {
                    format!(
                        "{name} is not used. It brings what is missing here: {}.",
                        absent.join(", ")
                    )
                };
                (if is_check { Use::High } else { Use::Medium }, text)
            }
            Aspect::Check | Aspect::Release | Aspect::Job => {
                let is_said = there
                    .from
                    .as_ref()
                    .is_some_and(|from| self.missing.contains(from));
                if is_said {
                    return Compared::Silent;
                }
                let usefulness = match (there.aspect, there.name.as_str()) {
                    (Aspect::Check, "tests" | "security" | "lint") => Use::High,
                    (Aspect::Check | Aspect::Release, _) => Use::Medium,
                    _ => Use::Low,
                };
                let what = no_job(there);
                let text = if what.is_empty() {
                    format!("There is no job {name}.")
                } else {
                    what.to_owned()
                };
                (usefulness, text)
            }
            // A package of a language that is not used here helps nobody.
            Aspect::Package => {
                let is_used = |kind: &String| self.here.ecosystems.contains(kind.as_str());
                if !there.list.iter().any(is_used) {
                    return Compared::Silent;
                }
                let name = there.name.split_once('/').map_or("", |(_, name)| name);
                (
                    Use::Low,
                    format!("The package {} is not used.", quoted(name)),
                )
            }
            Aspect::Module | Aspect::Backend | Aspect::Environments => {
                // Where nothing runs Terraform, how it is run is no difference.
                if self.here.stacks == 0 {
                    return Compared::Silent;
                }
                missing_in_stacks(there)
            }
            Aspect::Image | Aspect::Branches | Aspect::Provider => return Compared::Silent,
            Aspect::Versions => (Use::Medium, "There are no version tags.".to_owned()),
            Aspect::Tool => {
                let name = there.said.split(" is set up").next().unwrap_or_default();
                (Use::Medium, format!("{name} is not set up."))
            }
            Aspect::Stages => (
                Use::Low,
                "The pipeline names no stages of its own.".to_owned(),
            ),
            Aspect::File => {
                let is_medium =
                    ["README", "CODEOWNERS", ".gitignore"].contains(&there.name.as_str());
                let usefulness = if is_medium { Use::Medium } else { Use::Low };
                (
                    usefulness,
                    format!("There is no {}.", tidy(&there.name, 120)),
                )
            }
            Aspect::Folder => (Use::Low, format!("There is no folder {name}.")),
        };
        if there.aspect == Aspect::Stages && self.here.entry.is_none() {
            return Compared::Silent;
        }
        Compared::Other(Box::new(self.difference(
            there,
            None,
            Standing::Missing,
            usefulness,
            text,
        )))
    }

    /// Whether what is used is older than in the template, or moves where that one does not.
    fn version(there: &Part, here: &Part) -> Option<(Standing, Use, String)> {
        let name = match there.aspect {
            Aspect::Package => quoted(there.name.split_once('/').map_or("", |(_, name)| name)),
            Aspect::Tool => there.said.split(" is set up").next()?.to_owned(),
            _ => quoted(&there.name),
        };
        let written = |part: &Part| part.version.clone().unwrap_or_default();
        let (now, wanted) = (written(here), written(there));
        if now.contains('$') || wanted.contains('$') {
            return None;
        }
        if here.moves && !there.moves {
            let now = if now.is_empty() {
                "names no version".to_owned()
            } else {
                format!("follows {}", quoted(&now))
            };
            let text = format!(
                "{name} {now}, the template holds on to {}. It can change here without anybody changing it.",
                quoted(&wanted)
            );
            return Some((Standing::Changed, Use::Medium, text));
        }
        if there.moves || order(&now, &wanted)? != Ordering::Less {
            return None;
        }
        let bare = |text: &str| Version::of_tag(text).map(|(_, version)| version);
        let is_major =
            matches!((bare(&now), bare(&wanted)), (Some(a), Some(b)) if a.is_major_jump(&b));
        let is_shared = matches!(
            there.aspect,
            Aspect::Component | Aspect::Include | Aspect::Module
        );
        let usefulness = if is_major && is_shared {
            Use::High
        } else {
            Use::Medium
        };
        let text = format!(
            "{name} is at {}, in the template at {}.",
            quoted(&now),
            quoted(&wanted)
        );
        Some((Standing::Older, usefulness, text))
    }

    /// The version of the template, where exactly that can be written in the place of the one here.
    fn fix(&self, there: &Part, here: &Part) -> Option<Value> {
        let usage = here.usage.as_ref()?;
        let wanted = there.version.as_ref()?;
        let snapshot = self.snapshot;
        let uses = listed(snapshot, &snapshot.own);
        let (id, raw) = uses.into_iter().find(|(id, _)| id == usage)?;
        let to = if there.aspect == Aspect::Package {
            // `^1.2.0` keeps its sign, only the version in it becomes another one.
            Version::parse(wanted.trim_start_matches(['^', '~', '=', '>', ' ']))?.tag
        } else {
            wanted.clone()
        };
        let known = describe(snapshot, &snapshot.own, id, raw);
        // Only what is known to exist is offered as a click.
        known.available.contains(&to).then(|| {
            json!({
                "kind": "repo.changeVersion",
                "use": usage,
                "to": to,
                "label": format!("Change to {}", tidy(&to, 40)),
            })
        })
    }
}

/// What the stacks of a repository lack.
fn missing_in_stacks(there: &Part) -> (Use, String) {
    match there.aspect {
        Aspect::Module => {
            let name = quoted(&there.name);
            (Use::Low, format!("The module {name} is not called."))
        }
        Aspect::Backend => (
            Use::High,
            "No stack says where its state is kept. It then stays on the machine that runs Terraform, and nobody else has it.".to_owned(),
        ),
        _ => {
            let ways = there.list.join(" and ");
            let text = format!("Nothing tells environments apart, the template does so by {ways}.");
            (Use::Low, text)
        }
    }
}

/// That no job does it, or nothing where only its name says what it is.
fn no_job(there: &Part) -> &'static str {
    match (there.aspect, there.name.as_str()) {
        (_, "tests") => "No job runs tests.",
        (_, "security") => "No job looks for known weaknesses.",
        (_, "lint") => "No job looks for mistakes in the code.",
        (_, "types") => "No job checks types.",
        (_, "format") => "No job checks the formatting.",
        (_, "validation") => "No job validates the configuration.",
        (_, "release") => "No job makes a release.",
        (_, "publish") => "No job publishes a version.",
        (_, "image") if !there.is_unusual => "No job builds an image.",
        (_, "deploy") if !there.is_unusual => "No job deploys.",
        _ => "",
    }
}

fn loosened(there: &Part, here: &Part) -> Option<(Standing, Use, String)> {
    (here.is_loose && !there.is_loose).then(|| {
        let text = format!(
            "{}, but nothing waits for it: it may fail, or is started by hand. In the template it has to pass.",
            here.said
        );
        (Standing::Changed, Use::High, text)
    })
}

fn stages(there: &Part, here: &Part) -> Option<(Standing, Use, String)> {
    let missing: Vec<_> = there
        .list
        .iter()
        .filter(|stage| !here.list.contains(stage))
        .collect();
    if !missing.is_empty() {
        let names: Vec<_> = missing.iter().map(|stage| quoted(stage)).collect();
        let text = format!("The template also has the stages {}.", names.join(", "));
        return Some((Standing::Changed, Use::Low, text));
    }
    let shared = |of: &Part, other: &Part| -> Vec<String> {
        let shared = of.list.iter().filter(|stage| other.list.contains(stage));
        shared.cloned().collect()
    };
    (shared(there, here) != shared(here, there)).then(|| {
        let text = "The stages are the same, in another order.".to_owned();
        (Standing::Changed, Use::Low, text)
    })
}

/// The settings of the template that are missing or have another value here. What is set here
/// beyond them is nobody's concern.
fn set_differently(there: &Part, here: &Part) -> Option<(Standing, Use, String)> {
    let (wanted, now) = (there.settings.as_ref()?, here.settings.as_ref()?);
    let other: Vec<_> = wanted
        .iter()
        .filter_map(|(name, (value, _))| {
            let now = now.get(name).map(|(value, _)| value);
            (now != Some(value)).then_some((name, value, now))
        })
        .collect();
    if other.is_empty() {
        return None;
    }
    let named = other.iter().take(MAX_NAMED).map(|(name, value, now)| {
        let (name, value) = (tidy(name, 60), tidy(value, MAX_VALUE));
        match now {
            Some(now) => format!(
                "{name} is {}, in the template {value}",
                tidy(now, MAX_VALUE)
            ),
            None => format!("{name} is not set, in the template {value}"),
        }
    });
    let mut text = named.collect::<Vec<_>>().join("; ");
    if let Some(more) = other.len().checked_sub(MAX_NAMED).filter(|&more| more > 0) {
        text = format!("{text}; and {more} more");
    }
    let tool = there.said.split(" is set up").next().unwrap_or_default();
    let text = format!("{tool} is set up differently: {text}.");
    Some((Standing::Changed, Use::Low, text))
}
