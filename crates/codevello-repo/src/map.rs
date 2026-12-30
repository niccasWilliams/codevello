//! Which repositories, components, packages, images and registries hang on each other.

use crate::built::own_suffix;
use crate::environment::{effective, Environment, PrivateRules};
use crate::facts::{component_name, project_id, Facts};
use crate::index::{Index, Snapshot};
use crate::model::{sort_findings, tidy, Certainty, Finding, Place, RepositoryKind, Severity};
use crate::packages::key;
use crate::pipeline::{blocked_images, whole_name};
use crate::terraform::{outside, stacks, unit_id, unit_name, writers};
use crate::uses::{judge, listed, Judged, Raw, State, Target, UseKind};
use crate::works::Works;
use codevello_gitlab::images::registry;
use codevello_terraform::state::Match;
use codevello_terraform::tree::{Role, Unit};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

const MAX_NODES: usize = 1_500;
const MAX_EDGES: usize = 6_000;
const MAX_PLACES: usize = 20;
const MAX_FINDINGS: usize = 100;
/// Stacks of one repository on the map of many.
const MAX_STACKS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Repository,
    Folder,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoMap {
    pub scope: Scope,
    pub nodes: Vec<MapNode>,
    pub edges: Vec<MapEdge>,
    pub findings: Vec<Finding>,
    pub truncated: bool,
    /// How the jobs of the repository take part in it. Of one repository only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub works: Option<Works>,
}

/// In the order that counts when there are too many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Repository,
    Stack,
    Component,
    Module,
    Package,
    Internet,
    Registry,
    Image,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapNode {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_kind: Option<RepositoryKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Stacks and modules only, like the two after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environments: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<usize>,
    pub certainty: Certainty,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    Includes,
    Component,
    Package,
    Image,
    Triggers,
    Publishes,
    Reaches,
    Stack,
    Module,
    State,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapEdge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<bool>,
    /// Whether the version that is named is the newest one, where that can be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    pub places: Vec<Place>,
    pub certainty: Certainty,
}

pub(crate) type EdgeKey = (String, String, EdgeKind, Option<String>);

pub(crate) struct Builder<'a> {
    pub(crate) snapshot: &'a Snapshot,
    pub(crate) nodes: BTreeMap<String, MapNode>,
    pub(crate) edges: BTreeMap<EdgeKey, MapEdge>,
    findings: Vec<Finding>,
    cut_short: bool,
    /// By repository: folders with modules that others in it call.
    inner: HashMap<String, HashSet<String>>,
}

pub(crate) fn node(id: String, kind: NodeKind, label: String, certainty: Certainty) -> MapNode {
    MapNode {
        id,
        kind,
        label,
        detail: None,
        folder: None,
        repository_kind: None,
        version: None,
        place: None,
        environments: None,
        resources: None,
        certainty,
        findings: Vec::new(),
    }
}

/// The map of the repository of `snapshot` and what touches it, or of all repositories, with
/// `below` only of those in that folder.
pub fn map(
    index: &Index,
    snapshot: &Snapshot,
    private: &PrivateRules,
    scope: Scope,
    below: Option<&Path>,
) -> RepoMap {
    let mut builder = Builder {
        snapshot,
        nodes: BTreeMap::new(),
        edges: BTreeMap::new(),
        findings: Vec::new(),
        cut_short: false,
        inner: HashMap::new(),
    };
    let rules = |facts: &Facts| effective(private, &facts.root, &facts.shared);
    let is_shown = |facts: &Facts| below.is_none_or(|folder| facts.root.starts_with(folder));
    if scope == Scope::Folder {
        for facts in snapshot.all.iter().filter(|facts| is_shown(facts)) {
            builder.repository(facts);
            builder.uses(facts, &rules(facts), None);
            builder.stacks(facts);
        }
        for facts in snapshot.all.iter().filter(|facts| is_shown(facts)) {
            builder.built(facts, false);
        }
        builder.mixed_versions();
        return builder.finish(scope, None);
    }
    let own = &snapshot.own;
    builder.repository(own);
    builder.uses(own, &rules(own), None);
    builder.whole_terraform(own);
    let works = builder.works(index, &rules(own));
    let id = own.id();
    for facts in snapshot.all.iter().filter(|facts| facts.id() != id) {
        builder.uses(facts, &rules(facts), Some(&id));
        builder.stacks_around(facts, &id);
        builder.built(facts, true);
    }
    builder.finish(scope, Some(works))
}

impl Builder<'_> {
    fn repository(&mut self, facts: &Facts) -> String {
        let id = facts.id();
        if self
            .nodes
            .get(&id)
            .is_some_and(|node| node.folder.is_some())
        {
            return id;
        }
        let shown = MapNode {
            detail: facts.description.clone(),
            folder: Some(facts.root.to_string_lossy().into_owned()),
            repository_kind: Some(facts.kind),
            version: facts.version().map(|version| version.tag.clone()),
            ..node(
                id.clone(),
                NodeKind::Repository,
                facts.label(),
                facts.certainty,
            )
        };
        self.nodes.insert(id.clone(), shown);
        // What it hands on belongs to it, whoever uses it.
        for name in &facts.components {
            if let (Some(host), Some(project)) = (facts.host(), facts.project()) {
                let to = self.component(host, project, name);
                self.edge(&id, &to, EdgeKind::Publishes, None, None, Certainty::Read);
            }
        }
        for one in facts.published.iter().filter(|one| one.is_evident) {
            let to = self.package(one.ecosystem, &one.name);
            let place = Place::inside(&facts.root, &one.path, one.line);
            self.edge(
                &id,
                &to,
                EdgeKind::Publishes,
                None,
                Some(place),
                facts.certainty,
            );
        }
        id
    }

    pub(crate) fn add(&mut self, new: MapNode) -> String {
        let id = new.id.clone();
        self.nodes.entry(id.clone()).or_insert(new);
        id
    }

    fn component(&mut self, host: &str, project: &str, name: &str) -> String {
        let project_key = project.to_ascii_lowercase();
        let id = format!("component:{host}/{project_key}/{name}");
        let mut new = node(id, NodeKind::Component, name.to_owned(), Certainty::Read);
        new.detail = Some(format!("{host}/{project}"));
        self.add(new)
    }

    fn package(&mut self, ecosystem: crate::packages::Ecosystem, name: &str) -> String {
        let id = format!("package:{}:{}", ecosystem.word(), key(ecosystem, name));
        let mut new = node(id, NodeKind::Package, name.to_owned(), Certainty::Read);
        new.detail = Some(ecosystem.word().to_owned());
        self.add(new)
    }

    pub(crate) fn edge(
        &mut self,
        from: &str,
        to: &str,
        kind: EdgeKind,
        label: Option<String>,
        place: Option<Place>,
        certainty: Certainty,
    ) -> &mut MapEdge {
        let key = (from.to_owned(), to.to_owned(), kind, label.clone());
        let edge = self.edges.entry(key).or_insert_with(|| MapEdge {
            from: from.to_owned(),
            to: to.to_owned(),
            kind,
            label,
            pin: None,
            blocked: None,
            state: None,
            newest: None,
            places: Vec::new(),
            certainty,
        });
        if let Some(place) = place {
            if edge.places.len() < MAX_PLACES && !edge.places.contains(&place) {
                edge.places.push(place);
            }
        }
        edge
    }

    /// The repository a use leads to, found on this machine or only known by name.
    fn target(&mut self, from: &Facts, raw: &Raw) -> Option<String> {
        let snapshot = self.snapshot;
        if let Some(facts) = snapshot.target(from, raw) {
            return Some(self.repository(facts));
        }
        let (host, path) = raw.target.project()?;
        let new = node(
            project_id(host, path),
            NodeKind::Repository,
            path.to_owned(),
            Certainty::Read,
        );
        Some(self.add(new))
    }

    /// Everything `facts` takes from others; with `only` just what it takes from there.
    fn uses(&mut self, facts: &Facts, environment: &Environment, only: Option<&str>) {
        let snapshot = self.snapshot;
        let from = facts.id();
        for (_, raw) in listed(snapshot, facts) {
            // On the map these belong to a stack and not to the repository.
            if matches!(raw.kind, UseKind::Module | UseKind::Provider) {
                continue;
            }
            if let Some(only) = only {
                let target = snapshot.target(facts, raw).map(Facts::id);
                if target.as_deref() != Some(only) {
                    continue;
                }
                self.repository(facts);
            }
            let judged = judge(snapshot, facts, raw);
            let place = Place::inside(&facts.root, &raw.path, raw.line);
            self.one_use(facts, environment, &from, raw, &judged, place);
        }
        if only.is_some() {
            return;
        }
        let blocked = blocked_images(facts, environment);
        if let Some(first) = blocked.first() {
            let count = blocked.len();
            let text = match count {
                1 => format!("Jobs cannot get the image `{}` here.", whole_name(first)),
                _ => format!(
                    "Jobs cannot get {count} images here, `{}` among them.",
                    whole_name(first)
                ),
            };
            let place = Place::inside(&facts.root, &first.path, first.line);
            let finding = Finding::new("image-not-reachable", Severity::Error, text).at(place);
            self.note(&from, finding);
        }
        for (host, path, line) in &facts.remote {
            // The server fetches these and not a job, so the rules for jobs say nothing here.
            let to = self.internet();
            let place = Place::inside(&facts.root, path, *line);
            let label = Some(host.clone());
            self.edge(
                &from,
                &to,
                EdgeKind::Reaches,
                label,
                Some(place),
                Certainty::Read,
            );
        }
        for host in &facts.traces.indexes {
            let is_blocked =
                crate::environment::is_public_index(host) && environment.rules.forbids_host(host);
            let to = self.registry(host);
            let edge = self.edge(&from, &to, EdgeKind::Reaches, None, None, Certainty::Read);
            edge.blocked = is_blocked.then_some(true);
        }
    }

    fn note(&mut self, id: &str, finding: Finding) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.findings.push(finding.clone());
        }
        self.findings.push(finding);
    }

    fn one_use(
        &mut self,
        facts: &Facts,
        environment: &Environment,
        from: &str,
        raw: &Raw,
        judged: &Judged,
        place: Place,
    ) {
        let label = raw.written.clone();
        let (to, kind) = match &raw.target {
            Target::Component {
                host,
                project,
                name,
            } => {
                let to = self.component(host, project, name);
                if let Some(owner) = self.target(facts, raw) {
                    self.edge(
                        &owner,
                        &to,
                        EdgeKind::Publishes,
                        None,
                        None,
                        Certainty::Read,
                    );
                }
                (to, EdgeKind::Component)
            }
            Target::Package { ecosystem, .. } => {
                let to = self.package(*ecosystem, &raw.name);
                if let Some(owner) = self.target(facts, raw) {
                    let kind = EdgeKind::Publishes;
                    // Kept as sure as it was where the repository itself shows it.
                    self.edge(&owner, &to, kind, None, None, Certainty::Guessed);
                }
                (to, EdgeKind::Package)
            }
            Target::Project { .. } => {
                let Some(to) = self.target(facts, raw) else {
                    return;
                };
                let kind = match raw.kind {
                    UseKind::Trigger => EdgeKind::Triggers,
                    UseKind::Package => EdgeKind::Package,
                    _ => EdgeKind::Includes,
                };
                (to, kind)
            }
            // Drawn with the stacks.
            Target::Module { .. } | Target::Provider { .. } => return,
            Target::Image { address } => {
                let (to, _) = self.image(facts, &raw.name, address);
                (to, EdgeKind::Image)
            }
        };
        let is_blocked =
            raw.kind == UseKind::Image && environment.rules.forbids_image(&whole_name(raw));
        let pin = judged.is_pinned(raw.written.as_deref());
        let missing = judged.state == State::Missing && raw.kind != UseKind::Trigger;
        if missing {
            let written = tidy(raw.written.as_deref().unwrap_or(""), 80);
            let text = format!(
                "`{}` has no `{written}` in your local copy. Fetch there, or correct the version.",
                raw.name
            );
            let finding = Finding::new("version-not-found", Severity::Warning, text);
            self.note(from, finding.at(place.clone()));
        }
        let edge = self.edge(from, &to, kind, label, Some(place), Certainty::Read);
        edge.pin = pin.map(|pinned| if pinned { "pinned" } else { "moving" });
        edge.judged(judged);
        if is_blocked {
            edge.blocked = Some(true);
        }
    }

    /// Where an image named `name` is on the map: its id, what to call it, its registry by id
    /// and name, and whether that is known and not concluded. One named by the variables for the
    /// registry of the project itself is that of `facts`; its address is the one somebody else
    /// names for the same path, if anybody does.
    fn image_place(&self, facts: &Facts, name: &str, address: &str) -> ImagePlace {
        let host = registry(name);
        let at_host = |host: &str| (format!("registry:{host}"), host.to_owned());
        let Some((suffix, project)) = own_suffix(name).zip(facts.project()) else {
            return ImagePlace {
                id: format!("image:{address}"),
                label: name.to_owned(),
                registry: host.map(at_host),
                is_sure: true,
            };
        };
        let path = format!("{project}{suffix}");
        match self.snapshot.image_at(&path) {
            Some(address) => ImagePlace {
                id: format!("image:{address}"),
                label: address.to_owned(),
                registry: registry(address).map(at_host),
                is_sure: false,
            },
            None => ImagePlace {
                id: format!("image:{}{suffix}", facts.id()),
                label: path,
                registry: Some((
                    format!("registry:{}", facts.id()),
                    format!("Registry of {}", facts.label()),
                )),
                is_sure: true,
            },
        }
    }

    /// The node of an image and of the registry it lies in. The second answer is whether its
    /// address is known and not concluded.
    pub(crate) fn image(&mut self, facts: &Facts, name: &str, address: &str) -> (String, bool) {
        let place = self.image_place(facts, name, address);
        let mut new = node(place.id, NodeKind::Image, place.label, Certainty::Read);
        new.detail = place.registry.as_ref().map(|(_, name)| name.clone());
        let to = self.add(new);
        if let Some((id, name)) = place.registry {
            let registry = self.add(node(id, NodeKind::Registry, name, Certainty::Read));
            self.edge(
                &to,
                &registry,
                EdgeKind::Reaches,
                None,
                None,
                Certainty::Read,
            );
        }
        (to, place.is_sure)
    }

    /// The images the jobs of `facts` build, as its own files say and those of the components
    /// it includes: with `known` only those that are on the map already. What a component
    /// brings is read from the copy on this machine, whatever version is named, so it is a guess.
    fn built(&mut self, facts: &Facts, known: bool) {
        let snapshot = self.snapshot;
        let own = facts.built.iter().filter(|built| !built.for_others);
        let mut all: Vec<(&Raw, bool)> = own.map(|built| (&built.image, true)).collect();
        for raw in &facts.uses {
            let Target::Component { name, .. } = &raw.target else {
                continue;
            };
            let Some(from) = snapshot.target(facts, raw) else {
                continue;
            };
            let brought = (from.built.iter())
                .filter(|built| component_name(&built.image.path) == Some(name.as_str()));
            all.extend(brought.map(|built| (&built.image, false)));
        }
        for (raw, is_own) in all {
            let Target::Image { address } = &raw.target else {
                continue;
            };
            let place = self.image_place(facts, &raw.name, address);
            if known && !self.nodes.contains_key(&place.id) {
                continue;
            }
            let from = self.repository(facts);
            let (to, is_sure) = self.image(facts, &raw.name, address);
            let certainty = if is_sure && is_own {
                Certainty::Read
            } else {
                Certainty::Guessed
            };
            let label = raw.written.as_deref().map(|tag| tidy(tag, 80));
            let at = is_own.then(|| Place::inside(&facts.root, &raw.path, raw.line));
            self.edge(&from, &to, EdgeKind::Publishes, label, at, certainty);
        }
    }

    /// A folder with Terraform. How many resources it has includes those of the modules beside it.
    fn unit(&mut self, facts: &Facts, unit: &Unit) -> String {
        let id = unit_id(facts, unit);
        if self.nodes.contains_key(&id) {
            return id;
        }
        let is_stack = unit.role == Role::Stack;
        let kind = if is_stack {
            NodeKind::Stack
        } else {
            NodeKind::Module
        };
        let certainty = if unit.role_is_read {
            Certainty::Read
        } else {
            Certainty::Guessed
        };
        let at = &unit.module.at;
        let reached = facts.terraform.reach(unit);
        let resources = reached.iter().flat_map(|one| &one.module.resources);
        let environments = unit.environments.iter();
        let environments = environments.map(|one| tidy(&one.name, 60)).collect();
        let shown = MapNode {
            detail: Some(facts.label()),
            place: Some(Place::inside(&facts.root, &at.path, at.line)),
            environments: is_stack.then_some(environments),
            resources: is_stack.then(|| resources.filter(|one| !one.is_data).count()),
            ..node(id.clone(), kind, unit_name(facts, unit), certainty)
        };
        self.nodes.insert(id.clone(), shown);
        let repository = self.repository(facts);
        let edge = if is_stack {
            EdgeKind::Stack
        } else {
            EdgeKind::Publishes
        };
        // A module that this repository calls itself hangs on whoever does.
        let is_inner = !is_stack
            && self
                .inner
                .entry(facts.id())
                .or_insert_with(|| {
                    let inner = facts.terraform.inner().into_iter();
                    inner.map(str::to_owned).collect()
                })
                .contains(&unit.module.folder);
        if is_stack || !is_inner {
            self.edge(&repository, &id, edge, None, None, certainty);
        }
        id
    }

    /// The stacks of a repository, without the modules it has only for itself.
    fn stacks(&mut self, facts: &Facts) {
        let all = stacks(facts).count();
        self.cut_short |= all > MAX_STACKS;
        for unit in stacks(facts).take(MAX_STACKS) {
            let id = self.unit(facts, unit);
            for one in facts.terraform.reach(unit) {
                self.outside_of(facts, &id, one, None);
                self.reads(facts, &id, one, None);
            }
        }
        let reached: HashSet<&str> = stacks(facts)
            .flat_map(|stack| facts.terraform.reach(stack))
            .map(|unit| unit.module.folder.as_str())
            .collect();
        let modules = facts.terraform.tree.units.iter();
        let modules = modules.filter(|unit| {
            unit.role == Role::Module && !reached.contains(unit.module.folder.as_str())
        });
        for unit in modules {
            // One made of modules of others is worth a look; the rest shows where it is called.
            let calls = &unit.module.calls;
            if calls
                .iter()
                .any(|call| outside(self.snapshot, facts, call).is_some())
            {
                let id = self.unit(facts, unit);
                self.outside_of(facts, &id, unit, None);
            }
        }
    }

    /// All folders of a repository, and how they hang together.
    fn whole_terraform(&mut self, facts: &Facts) {
        let units = facts.terraform.tree.units.iter();
        for unit in units.filter(|unit| unit.role != Role::Example) {
            let id = self.unit(facts, unit);
            for call in &unit.module.calls {
                if let Some(called) = facts.terraform.called(unit, call) {
                    let to = self.unit(facts, called);
                    let place = Place::inside(&facts.root, &call.at.path, call.at.line);
                    let kind = EdgeKind::Module;
                    self.edge(&id, &to, kind, None, Some(place), Certainty::Read);
                }
            }
            self.outside_of(facts, &id, unit, None);
            self.reads(facts, &id, unit, None);
        }
    }

    /// The stacks of another repository that have to do with the repository `own`.
    fn stacks_around(&mut self, facts: &Facts, own: &str) {
        for unit in stacks(facts) {
            let id = unit_id(facts, unit);
            for one in facts.terraform.reach(unit) {
                self.outside_of(facts, &id, one, Some((own, unit)));
                self.reads(facts, &id, one, Some((own, unit)));
            }
        }
    }

    /// The modules of other repositories that `unit` calls, drawn from the node `from`. With
    /// `only`, just those of that repository, and the node is of the unit beside it.
    fn outside_of(&mut self, facts: &Facts, from: &str, unit: &Unit, only: Option<(&str, &Unit)>) {
        let snapshot = self.snapshot;
        for call in &unit.module.calls {
            let Some(outside) = outside(snapshot, facts, call) else {
                continue;
            };
            let repository = outside.repository.as_ref().map(|(id, _)| id.as_str());
            if let Some((own, caller)) = only {
                if repository != Some(own) {
                    continue;
                }
                self.unit(facts, caller);
            }
            let to = if let Some((facts, Some(unit))) = outside.found {
                self.unit(facts, unit)
            } else {
                let label = tidy(&outside.name, 120);
                let kind = NodeKind::Module;
                self.add(node(outside.id.clone(), kind, label, Certainty::Read))
            };
            if let Some((id, name)) = &outside.repository {
                if let Some((facts, _)) = outside.found {
                    self.repository(facts);
                } else {
                    let kind = NodeKind::Repository;
                    self.add(node(id.clone(), kind, name.clone(), Certainty::Read));
                }
                let kind = EdgeKind::Publishes;
                self.edge(id, &to, kind, None, None, Certainty::Read);
            }
            let raw = &outside.usage;
            let judged = judge(snapshot, facts, raw);
            let place = Place::inside(&facts.root, &raw.path, raw.line);
            if judged.state == State::Missing {
                let written = tidy(raw.written.as_deref().unwrap_or(""), 80);
                let text = format!(
                    "`{}` has no `{written}` in your local copy. Fetch there, or correct the version.",
                    raw.name
                );
                let finding = Finding::new("version-not-found", Severity::Warning, text);
                self.note(from, finding.at(place.clone()));
            }
            let pinned = judged.is_pinned(raw.written.as_deref());
            let label = raw.written.as_deref().map(|text| tidy(text, 80));
            let kind = EdgeKind::Module;
            let edge = self.edge(from, &to, kind, label, Some(place), Certainty::Read);
            edge.pin = pinned.map(|pinned| if pinned { "pinned" } else { "moving" });
            edge.judged(&judged);
        }
    }

    /// The stacks whose state `unit` reads, drawn from the node `from`. `only` as above.
    fn reads(&mut self, facts: &Facts, from: &str, unit: &Unit, only: Option<(&str, &Unit)>) {
        for read in &unit.module.reads {
            for (written_in, writer, sure) in writers(self.snapshot, facts, unit, read) {
                if let Some((own, reader)) = only {
                    if written_in.id() != own {
                        continue;
                    }
                    self.unit(facts, reader);
                }
                let to = self.unit(written_in, writer);
                if to == from {
                    continue;
                }
                let place = Place::inside(&facts.root, &read.at.path, read.at.line);
                let label = read.keeps.name().map(|name| tidy(name, 80));
                let certainty = if sure == Match::Sure {
                    Certainty::Read
                } else {
                    Certainty::Guessed
                };
                self.edge(from, &to, EdgeKind::State, label, Some(place), certainty);
            }
        }
    }

    fn registry(&mut self, host: &str) -> String {
        let id = format!("registry:{host}");
        self.add(node(
            id,
            NodeKind::Registry,
            host.to_owned(),
            Certainty::Read,
        ))
    }

    /// A finding about `id`, once.
    pub(crate) fn remark(&mut self, id: &str, finding: Finding) {
        if let Some(node) = self.nodes.get_mut(id) {
            if !node.findings.contains(&finding) {
                node.findings.push(finding);
            }
        }
    }

    fn internet(&mut self) -> String {
        let label = "Internet".to_owned();
        self.add(node(
            "internet".to_owned(),
            NodeKind::Internet,
            label,
            Certainty::Read,
        ))
    }

    /// The same component or package in several versions: what an update has to go after.
    fn mixed_versions(&mut self) {
        let mut versions: HashMap<&str, (BTreeSet<&str>, BTreeSet<&str>)> = HashMap::new();
        for edge in self.edges.values() {
            let counts = [
                EdgeKind::Component,
                EdgeKind::Includes,
                EdgeKind::Package,
                EdgeKind::Module,
            ];
            if let (true, Some(label)) = (counts.contains(&edge.kind), &edge.label) {
                let entry = versions.entry(&edge.to).or_default();
                entry.0.insert(label);
                entry.1.insert(&edge.from);
            }
        }
        let mut mixed: Vec<_> = versions
            .into_iter()
            .filter(|(_, (versions, users))| versions.len() > 1 && users.len() > 1)
            .collect();
        mixed.sort_by_key(|(id, (versions, _))| (std::cmp::Reverse(versions.len()), *id));
        let found: Vec<_> = mixed
            .into_iter()
            .take(20)
            .map(|(id, (versions, users))| {
                let label = self.nodes.get(id).map_or(id, |node| &node.label);
                let is_module = id.starts_with("module:");
                let who = if is_module { "stacks" } else { "repositories" };
                let text = format!(
                    "`{label}` is used in {} versions by {} {who}.",
                    versions.len(),
                    users.len()
                );
                let finding = Finding::new("mixed-versions", Severity::Note, text);
                (id.to_owned(), finding)
            })
            .collect();
        for (id, finding) in found {
            self.note(&id, finding);
        }
    }

    fn finish(self, scope: Scope, works: Option<Works>) -> RepoMap {
        let mut truncated = self.snapshot.cut_short || self.cut_short;
        let mut nodes: Vec<_> = self.nodes.into_values().collect();
        // Not by name: what others hang on most would be as likely to go as anything.
        let mut weight: HashMap<&str, usize> = HashMap::new();
        for edge in self.edges.values() {
            *weight.entry(&edge.from).or_default() += 1;
            *weight.entry(&edge.to).or_default() += 1;
        }
        if nodes.len() > MAX_NODES {
            truncated = true;
            nodes.sort_by_cached_key(|node| {
                let edges = weight.get(node.id.as_str()).copied().unwrap_or(0);
                (node.kind, std::cmp::Reverse(edges), node.id.clone())
            });
            nodes.truncate(MAX_NODES);
        }
        nodes.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
        let known: std::collections::HashSet<_> = nodes.iter().map(|node| &node.id).collect();
        let mut edges: Vec<_> = self
            .edges
            .into_values()
            .filter(|edge| known.contains(&edge.from) && known.contains(&edge.to))
            .collect();
        if edges.len() > MAX_EDGES {
            truncated = true;
            edges.truncate(MAX_EDGES);
        }
        let mut findings = self.findings;
        sort_findings(&mut findings, MAX_FINDINGS);
        RepoMap {
            scope,
            nodes,
            edges,
            findings,
            truncated,
            works,
        }
    }
}

struct ImagePlace {
    id: String,
    label: String,
    /// Its id and its name.
    registry: Option<(String, String)>,
    is_sure: bool,
}

impl MapEdge {
    /// Takes over what is known about the version it names.
    fn judged(&mut self, judged: &Judged) {
        self.state = Some(judged.state).filter(|state| *state != State::Unknown);
        self.newest.clone_from(&judged.newest);
    }
}
