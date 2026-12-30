//! A checkout against its server: which branches and tags are the same on both sides, and what
//! would put right those that are not.
//!
//! Git is not let near a network to look, so somebody else asks the server and hands over what
//! it said. Without that, branches are compared with what this machine fetched last, which is
//! said and never called the same. Tags have no such copy and are then not compared at all.
//! Nothing in the repository changes by looking, not even what it remembers of the server.

use crate::desk::Desk;
use crate::error::GitError;
use crate::version::{parse, tags};
use codevello_core::UtcTime;
use serde::Serialize;
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

/// Rows of one group that are handed on. The sentence above them counts all.
const MAX_ROWS: usize = 100;
/// Branches whose commits are counted on both sides, which takes a look each.
const MAX_COUNTED: usize = 100;
/// Commits whose first line is looked up.
const MAX_DESCRIBED: usize = 200;

/// What protects a name on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    /// Who may push or create it, in words. `None` if the server does not say.
    pub who: Option<String>,
    /// Whether the user is among them; `None` if that cannot be told.
    pub allowed: Option<bool>,
}

/// A branch or a tag as the server has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct There {
    pub name: String,
    /// The commit, also for a tag with a message of its own.
    pub commit: String,
    pub subject: Option<String>,
    pub date: Option<String>,
    pub guard: Option<Guard>,
}

/// What a name the server does not have yet would meet there. `true` asks for a tag.
pub type Guards = Box<dyn Fn(bool, &str) -> Option<Guard> + Send + Sync>;

/// What the server has right now.
pub struct Server {
    pub branches: Vec<There>,
    pub tags: Vec<There>,
    /// The server has more than is listed. A name missing from such a list is unknown.
    pub more_branches: bool,
    pub more_tags: bool,
    pub guards: Guards,
    /// Whether whoever asked can replace a tag on the server, with all that goes with it.
    pub replaces_tags: bool,
}

/// What somebody learned by asking the server.
pub enum Seen {
    Now(Server),
    /// The server was not asked or did not answer. `reason` tells the cases apart, as an error
    /// of the same kind would: `signed_out`, `offline`, `forbidden`.
    Not {
        reason: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Same,
    OnlyHere,
    OnlyThere,
    /// A tag of this name is on both sides and names another commit.
    Differs,
    Ahead,
    Behind,
    Diverged,
    /// The server has another commit, which was not fetched: how far apart is not known.
    Unfetched,
    /// It was on the server and is no longer.
    Gone,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Basis {
    /// The server was asked just now.
    Server,
    /// Only what this machine fetched last.
    LastFetch,
    /// There is nothing to compare with.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Side {
    pub commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

impl Side {
    fn of(commit: &str) -> Self {
        Self {
            commit: commit.to_owned(),
            subject: None,
            date: None,
        }
    }
}

/// Something to do about a difference.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Way {
    pub label: String,
    /// The same with the name in it, for whoever does not see the row.
    pub about: String,
    /// What to ask `actions/preview`.
    pub action: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub here: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub there: Option<Side>,
    /// Commits only here and only on the server, for a branch.
    pub ahead: usize,
    pub behind: usize,
    pub current: bool,
    /// What protects it on the server, in a sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protected: Option<String>,
    /// Why no way is offered, or what to know before taking one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub ways: Vec<Way>,
}

/// All names in one state, with the sentence that says so.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub state: State,
    /// `1 tag is only here`
    pub text: String,
    /// The state in a word or two, for a row of a list: `Only here`.
    pub label: String,
    /// Nothing to put right: the same on both sides, or a branch of somebody else.
    pub quiet: bool,
    /// For all of them at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub way: Option<Way>,
    pub entries: Vec<Entry>,
    /// How many more there are than `entries` lists.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unseen {
    pub reason: String,
    pub message: String,
}

/// The answer to `git/sync`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub basis: Basis,
    /// Why the server was not asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unseen: Option<Unseen>,
    /// When this machine last fetched: how old `lastFetch` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_fetch: Option<UtcTime>,
    pub tags: Vec<Group>,
    pub branches: Vec<Group>,
    /// Names that are not as on the server. Zero unless the server was asked.
    pub differences: usize,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tag,
    Branch,
}

const TAG_ORDER: [State; 5] = [
    State::Differs,
    State::OnlyHere,
    State::OnlyThere,
    State::Unknown,
    State::Same,
];
const BRANCH_ORDER: [State; 9] = [
    State::Diverged,
    State::Ahead,
    State::Behind,
    State::Unfetched,
    State::OnlyHere,
    State::Gone,
    State::Unknown,
    State::OnlyThere,
    State::Same,
];

/// A branch that is only on the server belongs to somebody else and is no difference to settle.
fn is_quiet(kind: Kind, state: State) -> bool {
    matches!(
        (kind, state),
        (_, State::Same | State::Unknown) | (Kind::Branch, State::OnlyThere)
    )
}

/// A state in the words of somebody who does not know Git's: what it means for the name,
/// not how Git counts it. Whether that holds now or held at the last fetch is said once for
/// the whole answer, in `basis`, and in every sentence of [`said`].
fn label(state: State) -> &'static str {
    match state {
        State::Same => "The same",
        State::OnlyHere => "Only here",
        State::OnlyThere => "Only on the server",
        State::Differs => "Another commit",
        State::Ahead => "Not pushed yet",
        State::Behind => "Server is newer",
        State::Diverged => "Both sides changed",
        State::Unfetched => "Newer, not fetched",
        State::Gone => "Deleted on server",
        State::Unknown => "Not compared",
    }
}

fn said(kind: Kind, state: State, number: usize, asked: bool) -> String {
    let what = match (kind, number) {
        (Kind::Tag, 1) => "1 tag".to_owned(),
        (Kind::Tag, _) => format!("{number} tags"),
        (Kind::Branch, 1) => "1 branch".to_owned(),
        (Kind::Branch, _) => format!("{number} branches"),
    };
    let one = number == 1;
    let (is, has, names) = match (one, asked) {
        (true, true) => ("is", "has", "names"),
        (false, true) => ("are", "have", "name"),
        // Never said as if it held now without having asked.
        (true, false) => ("was", "had", "named"),
        (false, false) => ("were", "had", "named"),
    };
    let was = if one { "was" } else { "were" };
    let said = match state {
        State::Same if asked => return format!("{what} {is} the same here and on the server"),
        State::Same => format!("{what} {is} the same"),
        State::OnlyHere => format!("{what} {is} only here"),
        State::OnlyThere => format!("{what} {is} only on the server"),
        State::Differs => format!("{what} {names} another commit on the server"),
        State::Ahead => format!("{what} {is} ahead of the server"),
        State::Behind => format!("{what} {is} behind the server"),
        State::Diverged => format!("{what} {has} new commits here and on the server"),
        State::Unfetched => format!("{what} {is} newer on the server and not fetched yet"),
        State::Gone => return format!("{what} {was} deleted on the server"),
        State::Unknown => return format!("{what} could not be compared"),
    };
    if asked {
        said
    } else {
        format!("{said} when last fetched")
    }
}

fn way(label: &str, about: String, action: Value) -> Way {
    Way {
        label: label.to_owned(),
        about,
        action,
    }
}

/// What protects a name, in a sentence. `does` is what somebody wants to do there.
fn guard_words(guard: &Guard, does: &str) -> String {
    match &guard.who {
        Some(who) => format!("Protected on the server. Who may {does}: {who}."),
        None => "Protected on the server.".to_owned(),
    }
}

fn entry(name: &str, here: Option<&str>, there: Option<&There>) -> Entry {
    Entry {
        name: name.to_owned(),
        here: here.map(Side::of),
        there: there.map(|there| Side {
            commit: there.commit.clone(),
            subject: there.subject.clone(),
            date: there.date.clone(),
        }),
        ahead: 0,
        behind: 0,
        current: false,
        protected: None,
        note: None,
        ways: Vec::new(),
    }
}

/// Puts the rows into groups, in `order`.
fn grouped(kind: Kind, order: &[State], rows: Vec<(State, Entry)>, asked: bool) -> Vec<Group> {
    let mut by_state: BTreeMap<usize, Vec<Entry>> = BTreeMap::new();
    for (state, row) in rows {
        let at = order.iter().position(|one| *one == state);
        by_state
            .entry(at.unwrap_or(order.len()))
            .or_default()
            .push(row);
    }
    let group = |(at, mut entries): (usize, Vec<Entry>)| {
        let state = order.get(at).copied().unwrap_or(State::Unknown);
        let number = entries.len();
        let more = number.saturating_sub(MAX_ROWS);
        entries.truncate(MAX_ROWS);
        let all_at_once = asked
            && number > 1
            && matches!(
                (kind, state),
                (Kind::Tag, State::OnlyThere) | (Kind::Branch, State::Unfetched)
            );
        Group {
            state,
            text: said(kind, state, number, asked),
            label: label(state).to_owned(),
            quiet: is_quiet(kind, state),
            way: all_at_once.then(|| {
                let about = "Fetch everything that is new on the server".to_owned();
                way("Fetch all", about, json!({ "kind": "git.fetch" }))
            }),
            entries,
            more,
        }
    };
    by_state.into_iter().map(group).collect()
}

/// A version before an older one, names without a version last.
fn tag_rank(name: &str) -> impl Ord {
    let version = parse(name).map(|(_, version)| version);
    (Reverse(version), name.to_owned())
}

struct Comparison<'a> {
    desk: &'a Desk,
    remote: &'a str,
    server: &'a Server,
    /// Whether the server was asked. Without that nothing is offered: what is shown is old.
    asked: bool,
}

impl Comparison<'_> {
    fn guard_of(&self, tag: bool, name: &str, there: Option<&There>) -> Option<Guard> {
        match there {
            Some(there) => there.guard.clone(),
            None => (self.server.guards)(tag, name),
        }
    }

    async fn tags(&self) -> Result<Vec<(State, Entry)>, GitError> {
        let here = tags(&self.desk.repo).await?;
        let there: BTreeMap<&str, &There> = (self.server.tags.iter())
            .map(|one| (one.name.as_str(), one))
            .collect();
        let mut rows = Vec::new();
        let mut met = HashSet::new();
        for tag in &here {
            let found = there.get(tag.name.as_str()).copied();
            met.insert(tag.name.as_str());
            let state = match found {
                Some(found) if found.commit == tag.commit => State::Same,
                Some(_) => State::Differs,
                None if self.server.more_tags => State::Unknown,
                None => State::OnlyHere,
            };
            let mut row = entry(&tag.name, Some(&tag.commit), found);
            self.tag_ways(&mut row, state, found);
            rows.push((state, row));
        }
        for found in &self.server.tags {
            if !met.contains(found.name.as_str()) {
                let mut row = entry(&found.name, None, Some(found));
                self.tag_ways(&mut row, State::OnlyThere, Some(found));
                rows.push((State::OnlyThere, row));
            }
        }
        rows.sort_by_cached_key(|(_, row)| tag_rank(&row.name));
        Ok(rows)
    }

    fn tag_ways(&self, row: &mut Entry, state: State, there: Option<&There>) {
        let name = row.name.clone();
        let guard = self.guard_of(true, &name, there);
        row.protected = guard.as_ref().map(|guard| guard_words(guard, "create it"));
        let refused = guard
            .as_ref()
            .is_some_and(|guard| guard.allowed == Some(false));
        match state {
            State::OnlyHere => {
                if refused {
                    row.note =
                        Some("You are not among them, so the server would refuse it.".into());
                } else {
                    let mut action = json!({ "kind": "git.pushTag", "name": name });
                    if let Some(words) = &row.protected {
                        action["protection"] = json!(words);
                    }
                    let about = format!("Push the tag {name} to the server");
                    row.ways.push(way("Push", about, action));
                }
                let action = json!({ "kind": "git.deleteTag", "name": name });
                let about = format!("Delete the tag {name} on this machine");
                row.ways.push(way("Delete Here", about, action));
            }
            State::OnlyThere => {
                let commit = there.map(|there| there.commit.as_str());
                let action = json!({ "kind": "git.fetchTag", "name": name, "commit": commit });
                let about = format!("Fetch the tag {name} from the server");
                row.ways.push(way("Fetch", about, action));
            }
            State::Differs => {
                let commit = there.map(|there| there.commit.as_str());
                let action = json!({
                    "kind": "git.fetchTag", "name": name, "commit": commit, "replace": true,
                });
                let about = format!("Make the tag {name} here what the server has");
                row.ways.push(way("Use the Server's", about, action));
                let mine = row.here.as_ref().map(|here| here.commit.as_str());
                if refused {
                    row.note =
                        Some("You are not among them, so only the tag here can be changed.".into());
                } else if self.server.replaces_tags {
                    let action =
                        json!({ "kind": "gitlab.replaceVersion", "tag": name, "commit": mine });
                    let about = format!("Replace the tag {name} on the server with the one here");
                    row.ways
                        .push(way("Replace on the Server\u{2026}", about, action));
                }
            }
            _ => {}
        }
        if !self.asked {
            row.ways.clear();
            row.note = None;
        }
    }

    async fn branches(&self) -> Result<Vec<(State, Entry)>, GitError> {
        let desk = self.desk;
        let there: BTreeMap<&str, &There> = (self.server.branches.iter())
            .map(|one| (one.name.as_str(), one))
            .collect();
        // Where each local branch belongs on the server, and whether a push of it goes there.
        let places: Vec<(&String, String, bool)> = (desk.refs.heads.keys())
            .map(|name| match desk.destination(name) {
                Some((remote, there, _)) if remote == self.remote => (name, there, true),
                _ => (name, name.clone(), false),
            })
            .collect();
        let differing = places.iter().filter_map(|(name, at, _)| {
            let found = there.get(at.as_str())?;
            (found.commit != desk.refs.heads[*name].commit).then_some(found.commit.as_str())
        });
        let differing: Vec<&str> = differing.collect();
        let known = desk.repo.known(&differing).await?;

        let mut rows = Vec::new();
        let mut met = HashSet::new();
        let mut counted = 0;
        for (name, at, pushes_here) in &places {
            let commit = desk.refs.heads[*name].commit.as_str();
            let found = there.get(at.as_str()).copied();
            met.insert(at.as_str());
            let mut row = entry(name, Some(commit), found);
            row.current = desk.stand.branch.as_ref() == Some(*name);
            let state = match found {
                Some(found) if found.commit == commit => State::Same,
                Some(found) if !known.contains(&found.commit) => State::Unfetched,
                Some(_) if counted >= MAX_COUNTED => State::Unknown,
                Some(found) => {
                    counted += 1;
                    (row.ahead, row.behind) = desk.apart(commit, &found.commit).await?;
                    match (row.ahead, row.behind) {
                        (_, 0) => State::Ahead,
                        (0, _) => State::Behind,
                        _ => State::Diverged,
                    }
                }
                None if self.server.more_branches => State::Unknown,
                None if self.was_there(name, at) => State::Gone,
                None => State::OnlyHere,
            };
            self.branch_ways(&mut row, state, at, *pushes_here, found);
            rows.push((state, row));
        }
        for found in &self.server.branches {
            if !met.contains(found.name.as_str()) {
                let mut row = entry(&found.name, None, Some(found));
                self.branch_ways(&mut row, State::OnlyThere, &found.name, true, Some(found));
                rows.push((State::OnlyThere, row));
            }
        }
        rows.sort_by_cached_key(|(_, row)| (!row.current, row.name.clone()));
        Ok(rows)
    }

    /// Whether this machine ever knew the branch `at` on the server for the local `name`.
    fn was_there(&self, name: &str, at: &str) -> bool {
        let desk = self.desk;
        let follows = desk.repo.upstream(name);
        desk.refs.tracking(self.remote, at).is_some()
            || follows.is_some_and(|one| one.remote == self.remote && one.branch == at)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm for each state, which reads best in one piece"
    )]
    fn branch_ways(
        &self,
        row: &mut Entry,
        state: State,
        at: &str,
        pushes_here: bool,
        there: Option<&There>,
    ) {
        let desk = self.desk;
        let name = row.name.clone();
        let guard = self.guard_of(false, at, there);
        row.protected = guard.as_ref().map(|guard| guard_words(guard, "push"));
        let refused = guard
            .as_ref()
            .is_some_and(|guard| guard.allowed == Some(false));
        let elsewhere = desk.refs.heads.get(&name).and_then(|one| {
            let folder = one.worktree.as_deref()?;
            (!row.current).then(|| folder.to_owned())
        });
        let push = |row: &mut Entry| {
            if refused {
                row.note = Some(
                    "You are not among them. A merge request is the way onto this branch.".into(),
                );
            } else if !pushes_here {
                row.note = Some(format!(
                    "A push of this branch goes to another server than `{}`.",
                    self.remote
                ));
            } else if row.current {
                let about = format!("Push {name} to the server");
                row.ways
                    .push(way("Push", about, json!({ "kind": "git.push" })));
            } else {
                let mut action = json!({ "kind": "git.pushBranch", "name": name });
                if let Some(words) = &row.protected {
                    action["protection"] = json!(words);
                }
                let about = format!("Push {name} to the server");
                row.ways.push(way("Push", about, action));
            }
        };
        match state {
            State::Ahead | State::OnlyHere => push(row),
            State::Behind => {
                if let Some(folder) = elsewhere {
                    row.note = Some(format!(
                        "It is checked out in {folder}. Bring it up to date there."
                    ));
                } else {
                    let to = there.map(|there| there.commit.as_str());
                    let action = json!({ "kind": "git.forwardBranch", "name": name, "to": to });
                    let about = format!("Move {name} forward to what the server has");
                    row.ways.push(way("Catch Up", about, action));
                }
            }
            State::Diverged => {
                if row.current {
                    let action = json!({ "kind": "git.updateBranch", "from": "upstream" });
                    let about = format!("Take what the server has into {name}");
                    row.ways.push(way("Update\u{2026}", about, action));
                } else {
                    row.note = Some(
                        "Both sides have to be put together on the branch itself: switch to it, \
                         then update it."
                            .into(),
                    );
                    let action = json!({ "kind": "git.switchBranch", "name": name });
                    row.ways
                        .push(way("Switch", format!("Switch to {name}"), action));
                }
            }
            State::Unfetched => {
                let about = "Fetch what is new on the server".to_owned();
                row.ways
                    .push(way("Fetch", about, json!({ "kind": "git.fetch" })));
            }
            State::Gone => {
                if row.current {
                    row.note =
                        Some("You are on it. Switch to another branch to delete it here.".into());
                } else if desk.is_long_lived(&name) {
                    row.note = Some("It is a long-lived branch and is not deleted here.".into());
                } else {
                    let action = json!({ "kind": "git.deleteBranch", "name": name });
                    let about = format!("Delete {name} on this machine");
                    row.ways.push(way("Delete Here", about, action));
                }
            }
            State::OnlyThere => {
                let action = json!({ "kind": "git.fetchBranch", "name": name });
                let about = format!("Fetch the branch {name} from the server");
                row.ways.push(way("Fetch", about, action));
            }
            State::Same | State::Differs | State::Unknown => {}
        }
        if !self.asked {
            row.ways.clear();
            row.note = None;
        }
    }
}

impl Desk {
    /// The remote a checkout is compared with, and its address. The address may carry
    /// credentials and is never shown.
    pub fn server(&self) -> Option<(&str, &str)> {
        let remote = self.repo.main_remote()?;
        Some((remote, self.repo.address(remote)?))
    }

    /// Where a push of `branch` goes: the remote, the name there, and whether the branch
    /// follows that one already.
    pub(crate) fn destination(&self, branch: &str) -> Option<(String, String, bool)> {
        let upstream = self.repo.upstream(branch);
        // A branch made from `origin/main` may still follow that one. A push of it must not
        // end up there.
        let own = upstream.filter(|one| one.branch == branch || !self.is_long_lived(&one.branch));
        let pushes_to = self.repo.push_remote(branch)?.to_owned();
        Some(match own {
            // In a fork the branch comes from one server and goes to another.
            Some(own) if own.remote == pushes_to => (own.remote, own.branch, true),
            _ => (pushes_to, branch.to_owned(), false),
        })
    }

    /// What this machine fetched last, in the shape of an answer of the server.
    fn as_last_fetched(&self, remote: &str) -> Server {
        let branch = |name: &str| {
            let found = self.refs.tracking(remote, name)?;
            Some(There {
                name: name.to_owned(),
                commit: found.commit.clone(),
                subject: None,
                date: None,
                guard: None,
            })
        };
        Server {
            branches: self.refs.of_remote(remote).filter_map(branch).collect(),
            tags: Vec::new(),
            more_branches: false,
            more_tags: false,
            guards: Box::new(|_, _| None),
            replaces_tags: false,
        }
    }

    /// The answer to `git/sync`: every branch and tag here against the server.
    pub async fn sync(&self, seen: Seen) -> Result<SyncAnswer, GitError> {
        let Some(remote) = self.repo.main_remote().map(str::to_owned) else {
            return Ok(SyncAnswer {
                remote: None,
                basis: Basis::None,
                unseen: Some(Unseen {
                    reason: "no_remote".into(),
                    message: "This repository has no server, so there is nothing to compare with."
                        .into(),
                }),
                last_fetch: None,
                tags: Vec::new(),
                branches: Vec::new(),
                differences: 0,
                notes: Vec::new(),
            });
        };
        let (server, unseen) = match seen {
            Seen::Now(server) => (Some(server), None),
            Seen::Not { reason, message } => (None, Some(Unseen { reason, message })),
        };
        let asked = server.is_some();
        let server = server.unwrap_or_else(|| self.as_last_fetched(&remote));
        let comparison = Comparison {
            desk: self,
            remote: &remote,
            server: &server,
            asked,
        };
        let branches = comparison.branches().await?;
        // Tags have no copy of what the server had: without asking there is nothing to say.
        let tags = if asked {
            comparison.tags().await?
        } else {
            Vec::new()
        };
        let mut branches = grouped(Kind::Branch, &BRANCH_ORDER, branches, asked);
        let mut tags = grouped(Kind::Tag, &TAG_ORDER, tags, asked);
        self.describe(&mut branches, &mut tags).await?;

        let mut notes = Vec::new();
        if !asked {
            notes.push("Tags are compared only once the server was asked.".to_owned());
        }
        if server.more_branches || server.more_tags {
            notes.push(
                "The server has more branches or tags than were read. Those are not compared."
                    .to_owned(),
            );
        }
        let count = |groups: &[Group]| -> usize {
            let loud = groups.iter().filter(|group| !group.quiet);
            loud.map(|group| group.entries.len() + group.more).sum()
        };
        Ok(SyncAnswer {
            remote: Some(remote),
            basis: if asked {
                Basis::Server
            } else {
                Basis::LastFetch
            },
            unseen,
            last_fetch: self.last_fetch(),
            differences: if asked {
                count(&branches) + count(&tags)
            } else {
                0
            },
            tags,
            branches,
            notes,
        })
    }

    /// Adds the first line and the date of the commits that are here, where a row is not
    /// simply the same.
    async fn describe(&self, branches: &mut [Group], tags: &mut [Group]) -> Result<(), GitError> {
        fn sides(group: &mut Group) -> Vec<&mut Side> {
            let rows = group.entries.iter_mut();
            rows.flat_map(|row| [row.here.as_mut(), row.there.as_mut()])
                .flatten()
                .filter(|side| side.subject.is_none())
                .collect()
        }
        let loud = branches.iter_mut().chain(tags.iter_mut());
        let mut open: Vec<&mut Side> = loud
            .filter(|group| group.state != State::Same)
            .flat_map(sides)
            .collect();
        open.truncate(MAX_DESCRIBED);
        let asked: Vec<&str> = open.iter().map(|side| side.commit.as_str()).collect();
        let here = self.repo.known(&asked).await?;
        let mut wanted: Vec<&str> = asked.into_iter().filter(|id| here.contains(*id)).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let described = self.repo.described(&wanted).await?;
        for side in open {
            if let Some((subject, date)) = described.get(&side.commit) {
                side.subject = Some(subject.clone());
                side.date.get_or_insert_with(|| date.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_counts_and_never_calls_old_knowledge_the_same() {
        let cases = [
            (Kind::Tag, State::OnlyHere, 1, "1 tag is only here"),
            (
                Kind::Tag,
                State::OnlyThere,
                3,
                "3 tags are only on the server",
            ),
            (
                Kind::Tag,
                State::Differs,
                1,
                "1 tag names another commit on the server",
            ),
            (
                Kind::Branch,
                State::Behind,
                2,
                "2 branches are behind the server",
            ),
            (
                Kind::Branch,
                State::Gone,
                1,
                "1 branch was deleted on the server",
            ),
        ];
        for (kind, state, number, text) in cases {
            assert_eq!(said(kind, state, number, true), text);
        }
        assert_eq!(
            said(Kind::Branch, State::Same, 2, true),
            "2 branches are the same here and on the server"
        );
        // Without having asked, everything is said as what it was.
        let old = [
            (State::Same, 2, "2 branches were the same when last fetched"),
            (
                State::Ahead,
                1,
                "1 branch was ahead of the server when last fetched",
            ),
            (
                State::Diverged,
                2,
                "2 branches had new commits here and on the server when last fetched",
            ),
            (State::Gone, 1, "1 branch was deleted on the server"),
        ];
        for (state, number, text) in old {
            assert_eq!(said(Kind::Branch, state, number, false), text);
        }
    }

    #[test]
    fn versions_are_listed_newest_first() {
        let mut names = vec!["0.2.0", "notes", "1.0.0", "0.10.0", "1.0.0-rc.1"];
        names.sort_by_cached_key(|name| tag_rank(name));
        assert_eq!(names, ["1.0.0", "1.0.0-rc.1", "0.10.0", "0.2.0", "notes"]);
    }
}
