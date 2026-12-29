//! What `repo/terraform` answers.

use super::{findings, outside, place_of, unit_id, unit_name, writers};
use crate::facts::Facts;
use crate::index::Snapshot;
use crate::model::{sort_findings, tidy, Certainty, Finding, Place};
use crate::overview::of_version;
use crate::uses::{own_uses, UseKind};
use codevello_terraform::environment::By;
use codevello_terraform::module::{At, Call, Group, GroupKind, Resource};
use codevello_terraform::source::Source;
use codevello_terraform::state::Match;
use codevello_terraform::tree::{Role, Unit};
use codevello_terraform::types::{about, About};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

const MAX_UNITS: usize = 300;
const MAX_RESOURCES: usize = 5_000;
const MAX_VARIABLES: usize = 500;
const MAX_FINDINGS: usize = 100;
const MAX_TEXT: usize = 300;

#[derive(Debug, Serialize)]
pub struct Terraform {
    modules: Vec<Module>,
    findings: Vec<Finding>,
    unread: Vec<Unread>,
    truncated: bool,
}

#[derive(Debug, Serialize)]
struct Unread {
    what: &'static str,
    place: Place,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Module {
    id: String,
    role: Role,
    role_certainty: Certainty,
    name: String,
    folder: String,
    place: Place,
    environments: Vec<Environment>,
    uses_workspaces: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    requires: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<Backend>,
    providers: Vec<Provider>,
    calls: Vec<Called>,
    groups: Vec<ResourceGroup>,
    counts: Counts,
    variables: Vec<Variable>,
    outputs: Vec<Output>,
    reads: Vec<Reads>,
    incomplete: bool,
}

#[derive(Debug, Serialize)]
struct Environment {
    name: String,
    by: By,
    certainty: Certainty,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
}

#[derive(Debug, Serialize)]
struct Backend {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    place: Place,
}

#[derive(Debug, Serialize)]
struct Provider {
    name: String,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    written: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locked: Option<String>,
    place: Place,
}

#[derive(Debug, Serialize)]
struct Called {
    name: String,
    source: String,
    from: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<String>,
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    usage: Option<String>,
    place: Place,
}

#[derive(Debug, Serialize)]
struct ResourceGroup {
    id: String,
    kind: GroupKind,
    name: String,
    certainty: Certainty,
    count: usize,
    types: Vec<Type>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Type {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    provider: String,
    service: &'static str,
    holds_data: bool,
    resources: Vec<OneResource>,
}

#[derive(Debug, Serialize)]
struct OneResource {
    address: String,
    many: bool,
    uses: Vec<String>,
    place: Place,
}

#[derive(Debug, Serialize)]
struct Counts {
    resources: usize,
    data: usize,
    variables: usize,
    outputs: usize,
}

#[derive(Debug, Serialize)]
struct Variable {
    name: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<String>,
    sensitive: bool,
    place: Place,
}

#[derive(Debug, Serialize)]
struct Output {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    sensitive: bool,
    place: Place,
}

#[derive(Debug, Serialize)]
struct Reads {
    name: String,
    backend: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack: Option<String>,
    certainty: Certainty,
    place: Place,
}

fn certain(is_read: bool) -> Certainty {
    if is_read {
        Certainty::Read
    } else {
        Certainty::Guessed
    }
}

fn short(text: &str) -> String {
    tidy(text, MAX_TEXT)
}

/// The Terraform of the repository of `snapshot`.
pub fn terraform(snapshot: &Snapshot) -> Terraform {
    let own = &*snapshot.own;
    let uses = own_uses(snapshot);
    // By where the version stands, which is the same place for the call.
    let ids: HashMap<(&str, Option<usize>), &str> = uses
        .iter()
        .filter(|one| one.kind == UseKind::Module)
        .map(|one| ((one.place.path.as_str(), one.place.line), one.id.as_str()))
        .collect();
    let mut units: Vec<&Unit> = own.terraform.tree.units.iter().collect();
    units.sort_by_key(|unit| {
        let role = [Role::Stack, Role::Module, Role::Example];
        let role = role.iter().position(|one| *one == unit.role);
        (role, unit.module.folder.as_str())
    });
    let mut truncated = own.cut_short || units.len() > MAX_UNITS;
    units.truncate(MAX_UNITS);
    let mut left = MAX_RESOURCES;
    let modules = units
        .into_iter()
        .map(|unit| {
            let maker = Maker {
                snapshot,
                own,
                unit,
                ids: &ids,
            };
            maker.module(&mut left, &mut truncated)
        })
        .collect();
    let mut findings = findings(own);
    let versions = uses
        .iter()
        .filter(|one| [UseKind::Module, UseKind::Provider].contains(&one.kind));
    findings.extend(versions.filter_map(of_version));
    sort_findings(&mut findings, MAX_FINDINGS);
    let unread = own.terraform.tree.terragrunt.iter().map(|at| Unread {
        what: "Terragrunt",
        place: Place::inside(&own.root, &at.path, at.line),
    });
    Terraform {
        modules,
        findings,
        unread: unread.collect(),
        truncated,
    }
}

struct Maker<'a> {
    snapshot: &'a Snapshot,
    own: &'a Facts,
    unit: &'a Unit,
    ids: &'a HashMap<(&'a str, Option<usize>), &'a str>,
}

impl Maker<'_> {
    fn place(&self, at: &At) -> Place {
        Place::inside(&self.own.root, &at.path, at.line)
    }

    fn module(&self, left: &mut usize, truncated: &mut bool) -> Module {
        let unit = self.unit;
        let module = &unit.module;
        let is_data = |one: &&Resource| one.is_data;
        let data = module.resources.iter().filter(is_data).count();
        let count = module.resources.len() - data;
        *truncated |= count > *left
            || module.variables.len() > MAX_VARIABLES
            || module.outputs.len() > MAX_VARIABLES;
        let groups = self.groups(*left);
        *left -= count.min(*left);
        let environments = unit.environments.iter().map(|one| Environment {
            name: short(&one.name),
            by: one.by,
            certainty: certain(one.is_read),
            place: one.at.as_ref().map(|at| self.place(at)),
        });
        let backend = module.backend.as_ref().map(|one| Backend {
            kind: short(&one.keeps.kind),
            state: one.keeps.name().map(short),
            place: self.place(&one.at),
        });
        Module {
            id: unit_id(self.own, unit),
            role: unit.role,
            role_certainty: certain(unit.role_is_read),
            name: unit_name(self.own, unit),
            folder: module.folder.clone(),
            place: self.place(&module.at),
            environments: environments.collect(),
            uses_workspaces: module.uses_workspaces,
            requires: module.requires.as_deref().map(short),
            backend,
            providers: self.providers(),
            calls: module.calls.iter().map(|call| self.call(call)).collect(),
            groups,
            counts: Counts {
                resources: count,
                data,
                variables: module.variables.len(),
                outputs: module.outputs.len(),
            },
            variables: self.variables(),
            outputs: self.outputs(),
            reads: self.reads(),
            incomplete: module.is_incomplete,
        }
    }

    fn providers(&self) -> Vec<Provider> {
        let providers = self.unit.module.providers.iter();
        let one = |one: &codevello_terraform::module::Provider| Provider {
            name: short(&one.name),
            source: short(&one.source),
            written: one.written.as_ref().map(|written| short(&written.text)),
            locked: one.locked.as_deref().map(short),
            place: self.place(&one.at),
        };
        providers.map(one).collect()
    }

    fn call(&self, call: &Call) -> Called {
        let (from, module) = match &call.from {
            Source::Local(_) => {
                let called = self.own.terraform.called(self.unit, call);
                ("local", called.map(|unit| unit_id(self.own, unit)))
            }
            Source::Registry { .. } => ("registry", self.outside(call)),
            Source::Git { .. } => ("git", self.outside(call)),
            Source::Other => ("other", None),
        };
        let version = match &call.from {
            Source::Git { reference, .. } => reference.as_deref(),
            _ => call.version.as_ref().map(|one| one.text.as_str()),
        };
        let at = self.place(place_of(call));
        let usage = self.ids.get(&(at.path.as_str(), at.line));
        Called {
            name: short(&call.name),
            source: short(&call.source.text),
            from,
            version: version.map(short),
            module,
            usage: usage
                .filter(|_| ["registry", "git"].contains(&from))
                .map(|id| (*id).to_owned()),
            place: self.place(&call.at),
        }
    }

    fn outside(&self, call: &Call) -> Option<String> {
        outside(self.snapshot, self.own, call).map(|one| one.id)
    }

    fn groups(&self, limit: usize) -> Vec<ResourceGroup> {
        type Types<'a> = BTreeMap<&'a str, (About, Vec<&'a Resource>)>;
        let mut groups: BTreeMap<(GroupKind, String), (bool, Types)> = BTreeMap::new();
        let resources = self.unit.module.resources.iter();
        for one in resources.filter(|one| !one.is_data).take(limit) {
            let about = about(&one.kind, one.azure.as_deref());
            let group = one.group.clone().unwrap_or_else(|| Group {
                kind: GroupKind::Service,
                name: about.service.to_owned(),
                is_guess: false,
            });
            let (is_read, types) = groups.entry((group.kind, group.name)).or_default();
            *is_read |= !group.is_guess;
            let kind = one.azure.as_deref().unwrap_or(&one.kind);
            let known = types.entry(kind).or_insert_with(|| (about, Vec::new()));
            known.1.push(one);
        }
        let kind_name = |kind: GroupKind| match kind {
            GroupKind::ResourceGroup => "resourceGroup",
            GroupKind::Project => "project",
            GroupKind::Namespace => "namespace",
            GroupKind::Service => "service",
        };
        let mut groups: Vec<_> = groups
            .into_iter()
            .map(|((kind, name), (is_read, types))| {
                let name = short(&name);
                ResourceGroup {
                    id: format!("{}:{name}", kind_name(kind)),
                    kind,
                    name,
                    certainty: certain(is_read),
                    count: types.values().map(|(_, resources)| resources.len()).sum(),
                    types: types
                        .into_iter()
                        .map(|(kind, (about, resources))| self.of_type(kind, &about, &resources))
                        .collect(),
                }
            })
            .collect();
        groups.sort_by_key(|group| {
            let is_service = group.kind == GroupKind::Service;
            (is_service, std::cmp::Reverse(group.count))
        });
        groups
    }

    fn of_type(&self, kind: &str, about: &About, resources: &[&Resource]) -> Type {
        let resource = |one: &&Resource| OneResource {
            address: short(&one.address),
            many: one.many,
            uses: one.uses.iter().map(|one| short(one)).collect(),
            place: self.place(&one.at),
        };
        Type {
            kind: short(kind),
            name: short(&about.name),
            provider: short(&about.provider),
            service: about.service,
            holds_data: about.loses.is_some(),
            resources: resources.iter().map(resource).collect(),
        }
    }

    fn variables(&self) -> Vec<Variable> {
        let variables = self.unit.module.variables.iter().take(MAX_VARIABLES);
        let one = |one: &codevello_terraform::module::Variable| Variable {
            name: short(&one.name),
            kind: one.kind.as_deref().map(short),
            description: one.description.as_deref().map(short),
            required: one.is_required,
            default: one.default.as_deref().map(short),
            sensitive: one.is_sensitive,
            place: self.place(&one.at),
        };
        variables.map(one).collect()
    }

    fn outputs(&self) -> Vec<Output> {
        let outputs = self.unit.module.outputs.iter().take(MAX_VARIABLES);
        let one = |one: &codevello_terraform::module::Output| Output {
            name: short(&one.name),
            description: one.description.as_deref().map(short),
            sensitive: one.is_sensitive,
            place: self.place(&one.at),
        };
        outputs.map(one).collect()
    }

    fn reads(&self) -> Vec<Reads> {
        let reads = self.unit.module.reads.iter();
        let one = |read: &codevello_terraform::module::Read| {
            let writers = writers(self.snapshot, self.own, self.unit, read);
            let first = writers.first();
            Reads {
                name: short(&read.name),
                backend: short(&read.keeps.kind),
                state: read.keeps.name().map(short),
                stack: first.map(|(facts, unit, _)| unit_id(facts, unit)),
                certainty: certain(first.is_none_or(|(.., sure)| *sure == Match::Sure)),
                place: self.place(&read.at),
            }
        };
        reads.map(one).collect()
    }
}
