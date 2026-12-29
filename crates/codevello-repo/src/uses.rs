//! Every place where a repository names a version of something else, and what is known of it.

use crate::facts::Facts;
use crate::index::Snapshot;
use crate::model::Place;
use crate::packages::Ecosystem;
use crate::version::{admits, offered, versions_in, Version};
use codevello_gitlab::git::RefKind;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const MAX_AVAILABLE: usize = 40;
const MAX_USERS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UseKind {
    Component,
    Include,
    Package,
    Image,
    /// Of Terraform, like the next one.
    Module,
    Provider,
    /// Starts a pipeline there. On the map only: it names a branch, not a version.
    Trigger,
}

impl UseKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Component => "component",
            Self::Include => "include",
            Self::Package => "package",
            Self::Image => "image",
            Self::Module => "module",
            Self::Provider => "provider",
            Self::Trigger => "trigger",
        }
    }
}

/// What a use leads to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Component {
        host: String,
        project: String,
        name: String,
    },
    Project {
        host: Option<String>,
        path: String,
    },
    Package {
        ecosystem: Ecosystem,
        key: String,
    },
    Image {
        address: String,
    },
    /// A module of Terraform in a registry.
    Module {
        host: String,
        namespace: String,
        name: String,
        system: String,
    },
    /// A provider of Terraform: `hashicorp/azurerm`.
    Provider {
        source: String,
    },
}

impl Target {
    /// The project it is in, if it names one.
    pub fn project(&self) -> Option<(Option<&str>, &str)> {
        match self {
            Self::Component { host, project, .. } => Some((Some(host), project)),
            Self::Project { host, path } => Some((host.as_deref(), path)),
            _ => None,
        }
    }
}

/// The bytes to replace for another version, and what goes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edit {
    pub range: Range<usize>,
    pub before: String,
    pub after: String,
    /// The version stands alone without quotes, where `1.10` would be read as a number.
    pub quote: bool,
}

impl Edit {
    pub fn replace(range: Range<usize>) -> Self {
        Self {
            range,
            before: String::new(),
            after: String::new(),
            quote: false,
        }
    }
}

/// The lock file of the folder a provider is used in.
#[derive(Debug, Clone)]
pub(crate) struct Lock {
    pub is_there: bool,
    /// The version it holds.
    pub held: Option<String>,
}

/// A use as it is written.
#[derive(Debug, Clone)]
pub(crate) struct Raw {
    pub kind: UseKind,
    pub name: String,
    pub target: Target,
    pub written: Option<String>,
    /// Inside the repository.
    pub path: String,
    pub line: usize,
    /// Known to come from a source of one's own. Other packages count only if a local
    /// repository publishes them.
    pub is_internal: bool,
    /// `None` where it has to be changed by hand.
    pub edit: Option<Edit>,
    /// Images only: where all of the address stands.
    pub whole: Option<Range<usize>>,
    /// Providers only, where Terraform is run. A module others call has no lock file.
    pub lock: Option<Lock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pin {
    Tag,
    Commit,
    Branch,
    Latest,
    Range,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Current,
    Outdated,
    Moving,
    Missing,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionUse {
    pub id: String,
    pub kind: UseKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub written: Option<String>,
    pub pin: Pin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    pub state: State,
    pub available: Vec<String>,
    pub place: Place,
}

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub project: String,
    pub folder: String,
    #[serde(rename = "use")]
    pub usage: VersionUse,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Versions {
    pub uses: Vec<VersionUse>,
    pub users: Vec<User>,
    pub users_are_local_only: bool,
}

/// What is known about the version a use names.
#[derive(Debug, Clone)]
pub(crate) struct Judged {
    pub pin: Pin,
    pub state: State,
    pub newest: Option<String>,
    pub available: Vec<String>,
}

impl Judged {
    fn new(pin: Pin, state: State) -> Self {
        Self {
            pin,
            state,
            newest: None,
            available: Vec::new(),
        }
    }

    /// Whether the same thing is taken tomorrow. `None` if a variable decides.
    pub fn is_pinned(&self, written: Option<&str>) -> Option<bool> {
        if written.is_some_and(|text| text.contains('$')) {
            return None;
        }
        Some(matches!(self.pin, Pin::Tag | Pin::Commit) && self.state != State::Moving)
    }
}

fn is_commit(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `1` or `1.2`: for a component the newest release that starts with it.
fn partial(text: &str) -> Option<Vec<u64>> {
    let numbers: Option<Vec<u64>> = text.split('.').map(|part| part.parse().ok()).collect();
    numbers.filter(|numbers| numbers.len() < 3)
}

/// Compares `written` with what the tags of its repository offer.
fn compare(written: &str, versions: &[Version]) -> Judged {
    let used = Version::of_tag(written).map(|(_, version)| version);
    let offered = offered(versions, used.as_ref());
    let newest = offered.first();
    let state = match (&used, newest) {
        (Some(used), Some(newest)) if used < *newest && !same_release(used, newest) => {
            State::Outdated
        }
        (Some(_), Some(_)) => State::Current,
        _ => State::Unknown,
    };
    Judged {
        pin: Pin::Tag,
        state,
        newest: newest.map(|version| version.tag.clone()),
        available: tags(&offered),
    }
}

/// `v1.2` and `1.2.0` are one release under two names.
fn same_release(one: &Version, two: &Version) -> bool {
    let length = one.numbers.len().max(two.numbers.len());
    let number = |version: &Version, at: usize| version.numbers.get(at).copied().unwrap_or(0);
    one.pre == two.pre && (0..length).all(|at| number(one, at) == number(two, at))
}

fn tags(versions: &[&Version]) -> Vec<String> {
    let tags = versions.iter().take(MAX_AVAILABLE);
    tags.map(|version| version.tag.clone()).collect()
}

/// A tag, branch or commit of another repository; `target` is its checkout on this machine.
/// `component` is the name of the one that is used, if it is one.
fn judge_reference(
    written: Option<&str>,
    target: Option<&Facts>,
    component: Option<&str>,
) -> Judged {
    let is_component = component.is_some();
    let versions = target.map(|target| target.versions_of(component, written));
    let versions = versions.unwrap_or_default();
    let compared = compare(written.unwrap_or(""), versions);
    let judged = |pin, state| Judged {
        pin,
        state,
        ..compared.clone()
    };
    let Some(written) = written else {
        return judged(Pin::None, State::Moving);
    };
    if written.contains('$') {
        return judged(Pin::None, State::Unknown);
    }
    if is_component && written == "~latest" {
        return judged(Pin::Latest, State::Moving);
    }
    let repo = target.and_then(|target| target.repo.as_ref());
    if is_commit(written) {
        let named = versions.iter().take(MAX_AVAILABLE).find(|version| {
            repo.and_then(|repo| repo.git.resolve(&version.tag))
                .is_some_and(|found| found.commit.eq_ignore_ascii_case(written))
        });
        let state = named.map_or(State::Unknown, |version| {
            compare(&version.tag, versions).state
        });
        return judged(Pin::Commit, state);
    }
    let kind = repo.map(|repo| repo.git.resolve(written).map(|found| found.kind));
    let range = partial(written).filter(|_| is_component);
    match (kind, range) {
        (Some(Some(RefKind::Tag)), _) => judged(Pin::Tag, compared.state),
        (Some(Some(_)), _) => judged(Pin::Branch, State::Moving),
        (Some(None), Some(range)) => {
            let releases = || versions.iter().filter(|version| version.pre.is_none());
            let state = match releases().next() {
                Some(newest) if newest.starts_with(&range) => State::Moving,
                Some(_) if releases().any(|version| version.starts_with(&range)) => State::Outdated,
                _ => State::Missing,
            };
            judged(Pin::Range, state)
        }
        (None, Some(_)) => judged(Pin::Range, State::Unknown),
        (missing, None) => {
            let pin = if Version::of_tag(written).is_some() {
                Pin::Tag
            } else {
                Pin::Branch
            };
            let state = match (missing, pin) {
                (Some(_), _) => State::Missing,
                // Nobody has a tag with such a name.
                _ if ["main", "master", "develop", "HEAD"].contains(&written) => State::Moving,
                _ => State::Unknown,
            };
            judged(pin, state)
        }
    }
}

fn judge_package(name: &str, written: Option<&str>, target: Option<&Facts>) -> Judged {
    let versions = target.map(|target| target.versions_of(Some(name), None));
    let versions = versions.unwrap_or_default();
    let spec = written.unwrap_or("");
    let exact = spec.trim_start_matches('=').trim();
    let used = Version::parse(exact).filter(|_| !exact.contains([',', ' ', '*']));
    // A range such as `^2.0.0-rc.1` asks for pre-releases as well.
    let named = spec.trim_start_matches(|c: char| !c.is_ascii_digit());
    let offered = offered(versions, Version::parse(named).as_ref());
    let newest = offered.first();
    let (pin, state) = match (&used, newest) {
        (Some(_), _) if exact.ends_with(['x', 'X']) => (Pin::Range, State::Unknown),
        (Some(_), _) => (Pin::Tag, compare(exact, versions).state),
        (None, _) if spec == "latest" => (Pin::Latest, State::Moving),
        (None, _) if written.is_none() => (Pin::None, State::Moving),
        (None, newest) => {
            let admitted = newest.and_then(|newest| admits(spec, newest));
            let state = match admitted {
                Some(true) => State::Current,
                Some(false) => State::Outdated,
                None => State::Unknown,
            };
            (Pin::Range, state)
        }
    };
    let bare = |version: &&Version| version.bare().to_owned();
    Judged {
        pin,
        state,
        newest: newest.map(bare),
        available: offered.iter().take(MAX_AVAILABLE).map(bare).collect(),
    }
}

/// No registry is asked, so nobody can say which tag is the newest. The choice is what other
/// pipelines on this machine use.
fn judge_image(written: Option<&str>, elsewhere: &[String]) -> Judged {
    let (pin, state) = match written {
        None => (Pin::None, State::Moving),
        Some("latest") => (Pin::Latest, State::Moving),
        Some(text) if text.contains("sha256:") => (Pin::Commit, State::Unknown),
        Some(text) if text.contains('$') => (Pin::None, State::Unknown),
        Some(_) => (Pin::Tag, State::Unknown),
    };
    let mut available: Vec<_> = versions_in(elsewhere)
        .into_iter()
        .map(|version| version.tag)
        .collect();
    let rest = elsewhere.iter().filter(|tag| !available.contains(tag));
    let rest: Vec<_> = rest.cloned().collect();
    available.extend(rest);
    available.truncate(MAX_AVAILABLE);
    Judged {
        available,
        ..Judged::new(pin, state)
    }
}

/// Whether `written` is one version and no range.
fn exact(written: &str) -> Option<Version> {
    let text = written.trim_start_matches('=').trim();
    let is_plain = text.starts_with(|c: char| c.is_ascii_digit() || c == 'v');
    Version::parse(text).filter(|_| is_plain && !text.contains([',', ' ']))
}

/// A module from a registry. No lock file holds its version, so a range is taken anew each time.
fn judge_module(written: Option<&str>, target: Option<&Facts>) -> Judged {
    let versions = target.map(|target| target.versions_of(None, None));
    let versions = versions.unwrap_or_default();
    let used = written.and_then(exact);
    let offered = offered(versions, used.as_ref());
    let newest = offered.first();
    let (pin, state) = match (written, &used) {
        (None, _) => (Pin::Latest, State::Moving),
        (_, Some(used)) if versions.iter().any(|one| same_release(one, used)) => {
            (Pin::Tag, compare(&used.tag, versions).state)
        }
        (_, Some(_)) if versions.is_empty() => (Pin::Tag, State::Unknown),
        (_, Some(_)) => (Pin::Tag, State::Missing),
        (Some(range), None) => {
            let admitted = newest.and_then(|newest| admits(range, newest));
            let state = if admitted == Some(false) {
                State::Outdated
            } else {
                State::Moving
            };
            (Pin::Range, state)
        }
    };
    let bare = |version: &&Version| version.bare().to_owned();
    Judged {
        pin,
        state,
        newest: newest.map(bare),
        available: offered.iter().take(MAX_AVAILABLE).map(bare).collect(),
    }
}

/// A provider. No registry is asked: `elsewhere` are the versions that repositories on this
/// machine have.
fn judge_provider(written: Option<&str>, lock: Option<&Lock>, elsewhere: &[String]) -> Judged {
    let versions = versions_in(elsewhere);
    let used = written.and_then(exact);
    let pin = match (written, &used) {
        (None, _) => Pin::None,
        (_, Some(_)) => Pin::Tag,
        _ => Pin::Range,
    };
    let held = lock.and_then(|lock| lock.held.as_deref());
    let admitted =
        |version: &Version| written.is_none_or(|spec| admits(spec, version) != Some(false));
    let state = match (lock, held) {
        (Some(_), Some(held)) => match Version::parse(held) {
            Some(version) if admitted(&version) => compare(held, &versions).state,
            Some(_) => State::Missing,
            None => State::Unknown,
        },
        (Some(Lock { is_there: true, .. }), None) => State::Missing,
        (Some(_), None) if used.is_none() => State::Moving,
        _ if written.is_none() => State::Unknown,
        _ => match (&used, offered(&versions, None).first()) {
            (Some(used), _) => compare(&used.tag, &versions).state,
            (None, Some(newest)) if !admitted(newest) => State::Outdated,
            (None, Some(_)) => State::Current,
            _ => State::Unknown,
        },
    };
    let offered = offered(&versions, held.and_then(Version::parse).as_ref());
    Judged {
        pin,
        state,
        newest: offered.first().map(|version| version.tag.clone()),
        available: tags(&offered),
    }
}

pub(crate) fn judge(snapshot: &Snapshot, from: &Facts, raw: &Raw) -> Judged {
    let written = raw.written.as_deref();
    match &raw.target {
        Target::Image { address } => judge_image(written, snapshot.image_tags(address)),
        Target::Package { .. } => judge_package(&raw.name, written, snapshot.target(from, raw)),
        Target::Component { name, .. } => {
            judge_reference(written, snapshot.target(from, raw), Some(name))
        }
        Target::Project { .. } => judge_reference(written, snapshot.target(from, raw), None),
        Target::Module { .. } => judge_module(written, snapshot.target(from, raw)),
        Target::Provider { source } => judge_provider(
            written,
            raw.lock.as_ref(),
            snapshot.provider_versions(source),
        ),
    }
}

/// The uses of a repository worth showing, with an id that lasts as long as nothing about them
/// changes: lines that move do not matter.
pub(crate) fn listed<'a>(snapshot: &Snapshot, facts: &'a Facts) -> Vec<(String, &'a Raw)> {
    let mut seen = HashSet::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut listed = Vec::new();
    for raw in &facts.uses {
        let place = raw
            .whole
            .as_ref()
            .or(raw.edit.as_ref().map(|edit| &edit.range));
        // Jobs that share an image through an anchor name it in one place.
        let is_new = place.is_none_or(|place| seen.insert((&raw.path, raw.kind, place.start)));
        let counts = raw.is_internal || snapshot.target(facts, raw).is_some();
        if !is_new || !counts {
            continue;
        }
        let kind = raw.kind.word();
        let written = raw.written.as_deref().unwrap_or("");
        let id = format!("{kind}|{}|{}|{written}", raw.path, raw.name);
        let number = count.entry(id.clone()).or_default();
        *number += 1;
        listed.push((format!("{id}|{number}"), raw));
    }
    listed
}

pub(crate) fn describe(snapshot: &Snapshot, facts: &Facts, id: String, raw: &Raw) -> VersionUse {
    let judged = judge(snapshot, facts, raw);
    VersionUse {
        id,
        kind: raw.kind,
        name: raw.name.clone(),
        written: raw.written.clone(),
        pin: judged.pin,
        locked: raw.lock.as_ref().and_then(|lock| lock.held.clone()),
        newest: judged.newest,
        state: judged.state,
        available: judged.available,
        place: Place::inside(&facts.root, &raw.path, raw.line),
    }
}

pub(crate) fn own_uses(snapshot: &Snapshot) -> Vec<VersionUse> {
    let own = &snapshot.own;
    let listed = listed(snapshot, own).into_iter();
    let mut uses: Vec<_> = listed
        .filter(|(_, raw)| raw.kind != UseKind::Trigger)
        .map(|(id, raw)| describe(snapshot, own, id, raw))
        .collect();
    let urgency = |state| match state {
        State::Missing => 0,
        State::Outdated => 1,
        State::Moving => 2,
        State::Current | State::Unknown => 3,
    };
    uses.sort_by_key(|usage| (urgency(usage.state), usage.kind));
    uses
}

pub(crate) fn users(snapshot: &Snapshot) -> Vec<User> {
    let own = snapshot.own.id();
    let mut users = Vec::new();
    for facts in snapshot.all.iter().filter(|facts| facts.id() != own) {
        for (id, raw) in listed(snapshot, facts) {
            let leads_here = raw.kind != UseKind::Trigger
                && raw.kind != UseKind::Image
                && (snapshot.target(facts, raw)).is_some_and(|target| target.id() == own);
            if leads_here && users.len() < MAX_USERS {
                users.push(User {
                    project: facts.label(),
                    folder: facts.root.to_string_lossy().into_owned(),
                    usage: describe(snapshot, facts, id, raw),
                });
            }
        }
    }
    users
}

/// What somebody gets from what they use, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Takes {
    /// Every commit on this branch, at once.
    Branch(String),
    /// The same of the default branch, whichever that is.
    DefaultBranch,
    /// New versions by themselves.
    Releases,
    /// The same until somebody changes it.
    Fixed,
    /// A variable decides, or it leads nowhere as far as is known here.
    Unknown,
}

impl Takes {
    fn of(usage: &VersionUse) -> Self {
        let written = usage.written.as_deref();
        if usage.state == State::Missing || written.is_some_and(|text| text.contains('$')) {
            return Self::Unknown;
        }
        match (usage.pin, written) {
            (Pin::Tag | Pin::Commit, _) => Self::Fixed,
            (Pin::Latest | Pin::Range, _) => Self::Releases,
            // A package comes from a registry, which holds versions and no branches.
            (Pin::None, _) if usage.kind == UseKind::Package => Self::Releases,
            (Pin::Branch, Some(branch)) if usage.state == State::Moving => {
                Self::Branch(branch.to_owned())
            }
            (Pin::None, None) => Self::DefaultBranch,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Consumer {
    pub user: User,
    pub takes: Takes,
}

/// The repositories on this machine that use this one, with what reaches them by itself.
pub fn consumers(snapshot: &Snapshot) -> Vec<Consumer> {
    let users = users(snapshot).into_iter();
    let one = |user: User| Consumer {
        takes: Takes::of(&user.usage),
        user,
    };
    users.map(one).collect()
}

pub fn versions(snapshot: &Snapshot) -> Versions {
    Versions {
        uses: own_uses(snapshot),
        users: users(snapshot),
        users_are_local_only: true,
    }
}
