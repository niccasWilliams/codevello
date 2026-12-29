//! The Terraform of a repository, and how it hangs together with that of others.

mod answer;
mod module;

use crate::facts::{project_id, Facts};
use crate::index::Snapshot;
use crate::model::{Finding, Place, Severity};
use crate::uses::{Edit, Lock, Raw, Target, UseKind};
use codevello_gitlab::repos::Project;
use codevello_gitlab::source::{read_text, MAX_FILE_BYTES};
use codevello_terraform::environment::mentions;
use codevello_terraform::module::{At, Call, File, Provider, Read, Written as Quoted};
use codevello_terraform::source::{resolve, Source};
use codevello_terraform::state::Match;
use codevello_terraform::tree::{self, FileKind, Named, Role, Tree, Unit};
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

pub use answer::{terraform, Terraform, TerraformUnit};
pub(crate) use module::{module, Named as NamedModule};

/// Read of one repository, all files together.
const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_NAMED: usize = 1_000;
/// Stacks one state can belong to, if a variable is part of its name.
const MAX_WRITERS: usize = 10;

/// What a search through the files brings together.
#[derive(Default)]
pub(crate) struct Gathered {
    files: Vec<File>,
    named: Vec<Named>,
    bytes: usize,
    cut_short: bool,
}

#[derive(Debug)]
pub(crate) struct Written {
    pub tree: Tree,
    pub cut_short: bool,
}

impl Gathered {
    pub fn add(&mut self, full: &Path, path: &str, kind: FileKind) {
        // What is in a file of variables can be secret, and its name is all that is needed.
        let text = match kind {
            FileKind::Variables | FileKind::Terragrunt => String::new(),
            _ if self.bytes >= MAX_BYTES => {
                self.cut_short = true;
                return;
            }
            _ => {
                let Some(text) = read_text(full, MAX_FILE_BYTES) else {
                    self.cut_short = true;
                    return;
                };
                text
            }
        };
        self.bytes += text.len();
        self.files.push(File {
            path: path.to_owned(),
            text,
        });
    }

    /// Notes what the pipeline file at `path` names for Terraform.
    pub fn named(&mut self, path: &str, text: &str) {
        for (place, line) in text.lines().enumerate() {
            if line.trim_start().starts_with('#') || self.named.len() >= MAX_NAMED {
                continue;
            }
            let at = At {
                path: path.into(),
                line: place + 1,
            };
            let found = mentions(line).into_iter();
            self.named.extend(found.map(|one| (one, at.clone())));
        }
    }

    pub fn read(&self) -> Written {
        let has_code = !self.files.is_empty();
        Written {
            tree: if has_code {
                tree::read(&self.files, &self.named)
            } else {
                Tree::default()
            },
            cut_short: self.cut_short,
        }
    }
}

/// What a module from elsewhere is called for people.
fn module_name(source: &Source) -> Option<String> {
    match source {
        Source::Registry {
            namespace,
            name,
            system,
            ..
        } => Some(format!("{namespace}/{name}/{system}")),
        Source::Git {
            address, folder, ..
        } => {
            let path = Project::from_address(address)?.path;
            Some(if folder.is_empty() {
                path
            } else {
                format!("{path}//{folder}")
            })
        }
        _ => None,
    }
}

/// Where the version of a module stands, or where there is none, its source.
fn place_of(call: &Call) -> &At {
    call.version.as_ref().map_or(&call.source.at, |one| &one.at)
}

/// The number in a constraint of one clause. One with several has to be changed by hand.
fn number_in(written: &Quoted) -> Option<Range<usize>> {
    let inside = written.inside.clone()?;
    if written.text.contains(',') {
        return None;
    }
    let before = written.text.find(|c: char| c.is_ascii_digit())?;
    let number = &written.text[before..];
    let end = number.trim_end().len();
    Some(inside.start + before..inside.start + before + end)
}

fn module_use(call: &Call) -> Option<Raw> {
    let at = place_of(call);
    let (target, written, edit) = match &call.from {
        Source::Registry {
            host,
            namespace,
            name,
            system,
        } => {
            let target = Target::Module {
                host: host.clone(),
                namespace: namespace.clone(),
                name: name.clone(),
                system: system.clone(),
            };
            let version = call.version.as_ref();
            let edit = match version {
                Some(version) => number_in(version).map(Edit::replace),
                None => new_version(call, "\""),
            };
            (target, version.map(|one| one.text.clone()), edit)
        }
        Source::Git {
            address, reference, ..
        } => {
            let Project { host, path } = Project::from_address(address)?;
            let target = Target::Project {
                host: Some(host),
                path,
            };
            let edit = match reference {
                Some(reference) => {
                    let at = call.source.text.rfind(&format!("ref={reference}"));
                    let start = call.source.inside.as_ref().zip(at);
                    start.map(|(inside, at)| {
                        let start = inside.start + at + "ref=".len();
                        Edit::replace(start..start + reference.len())
                    })
                }
                None => new_version(call, ""),
            };
            (target, reference.clone(), edit)
        }
        _ => return None,
    };
    Some(Raw {
        kind: UseKind::Module,
        name: module_name(&call.from)?,
        target,
        written,
        path: at.path.to_string(),
        line: at.line,
        is_internal: true,
        edit,
        whole: None,
        lock: None,
    })
}

fn new_version(call: &Call, after: &str) -> Option<Edit> {
    let (at, before) = call.new_version.clone()?;
    Some(Edit {
        before,
        after: after.to_owned(),
        ..Edit::replace(at..at)
    })
}

fn provider_use(unit: &Unit, provider: &Provider) -> Option<Raw> {
    let is_stack = unit.role == Role::Stack;
    // It has no version of its own to speak of.
    if provider.source.starts_with("terraform.io/builtin/")
        || !is_stack && provider.written.is_none()
    {
        return None;
    }
    let written = provider.written.as_ref();
    Some(Raw {
        kind: UseKind::Provider,
        name: provider.source.clone(),
        target: Target::Provider {
            source: provider.source.clone(),
        },
        written: written.map(|one| one.text.clone()),
        path: provider.at.path.to_string(),
        line: provider.at.line,
        is_internal: true,
        edit: written.and_then(number_in).map(Edit::replace),
        whole: None,
        lock: is_stack.then(|| Lock {
            is_there: unit.module.locked.is_some(),
            held: provider.locked.clone(),
        }),
    })
}

impl Written {
    /// Every version it takes from elsewhere. Examples are left out: nobody runs them.
    pub fn uses(&self) -> Vec<Raw> {
        let units = self.tree.units.iter();
        let units = units.filter(|unit| unit.role != Role::Example);
        units
            .flat_map(|unit| {
                let calls = unit.module.calls.iter().filter_map(module_use);
                let providers = &unit.module.providers;
                calls.chain(providers.iter().filter_map(|one| provider_use(unit, one)))
            })
            .collect()
    }

    /// Whether there are only modules in it, so that others can call them.
    pub fn is_shared(&self) -> bool {
        let has = |role| self.tree.units.iter().any(|unit| unit.role == role);
        has(Role::Module) && !has(Role::Stack)
    }

    /// `unit` and the modules of this repository it calls, directly or not.
    pub fn reach<'a>(&'a self, unit: &'a Unit) -> Vec<&'a Unit> {
        let mut seen = HashSet::from([unit.module.folder.as_str()]);
        let mut reached = vec![unit];
        let mut next = 0;
        while let Some(&one) = reached.get(next) {
            next += 1;
            for call in &one.module.calls {
                let called = self.called(one, call);
                reached.extend(called.filter(|one| seen.insert(one.module.folder.as_str())));
            }
        }
        reached
    }

    /// The folders others of the repository call. Those of examples do not count.
    pub fn inner(&self) -> HashSet<&str> {
        let units = self.tree.units.iter();
        let units = units.filter(|unit| unit.role != Role::Example);
        units
            .flat_map(|unit| {
                let calls = unit.module.calls.iter();
                calls.filter_map(|call| self.called(unit, call))
            })
            .map(|unit| unit.module.folder.as_str())
            .collect()
    }

    /// The folder of this repository that `call` in `unit` leads to.
    pub fn called(&self, unit: &Unit, call: &Call) -> Option<&Unit> {
        let Source::Local(path) = &call.from else {
            return None;
        };
        self.tree.unit(&resolve(&unit.module.folder, path)?)
    }
}

/// The id of a folder on the map, and everywhere else.
pub(crate) fn unit_id(facts: &Facts, unit: &Unit) -> String {
    let kind = if unit.role == Role::Stack {
        "stack"
    } else {
        "module"
    };
    folder_id(kind, &facts.id(), &unit.module.folder)
}

fn folder_id(kind: &str, repository: &str, folder: &str) -> String {
    let repository = repository.strip_prefix("repository:").unwrap_or(repository);
    if folder.is_empty() {
        format!("{kind}:{repository}")
    } else {
        format!("{kind}:{repository}//{folder}")
    }
}

/// What to call a folder: its path, or the name of the repository if it is all of it.
pub(crate) fn unit_name(facts: &Facts, unit: &Unit) -> String {
    if unit.module.folder.is_empty() {
        let label = facts.label();
        return label.rsplit('/').next().unwrap_or(&label).to_owned();
    }
    unit.module.folder.clone()
}

/// A module that is not in the repository it is called from.
pub(crate) struct Outside<'a> {
    pub id: String,
    pub name: String,
    /// Where it is on this machine.
    pub found: Option<(&'a Facts, Option<&'a Unit>)>,
    /// The id of the repository it is in, as far as that is known.
    pub repository: Option<(String, String)>,
    pub usage: Raw,
}

/// What a call leads to, if that is outside of the repository.
pub(crate) fn outside<'a>(
    snapshot: &'a Snapshot,
    from: &Facts,
    call: &Call,
) -> Option<Outside<'a>> {
    let usage = module_use(call)?;
    let found = snapshot.target(from, &usage);
    let folder = match &call.from {
        Source::Git { folder, .. } => folder.as_str(),
        _ => "",
    };
    let named = match &usage.target {
        Target::Project { host, path } => Some((project_id(host.as_deref(), path), path.clone())),
        _ => None,
    };
    let repository = found.map(|facts| (facts.id(), facts.label())).or(named);
    let unit = found.map(|facts| (facts, facts.terraform.tree.unit(folder)));
    let id = match (&unit, &repository, &usage.target) {
        (Some((facts, Some(unit))), ..) => unit_id(facts, unit),
        (_, Some((id, _)), _) => folder_id("module", id, folder),
        (_, None, Target::Module { host, .. }) => format!("module:{host}/{}", usage.name),
        _ => format!("module:{}", usage.name),
    };
    Some(Outside {
        id,
        name: usage.name.clone(),
        found: unit,
        repository,
        usage,
    })
}

/// The stacks that write the state `read` names, and how sure that is.
pub(crate) fn writers<'a>(
    snapshot: &'a Snapshot,
    from: &Facts,
    reader: &Unit,
    read: &Read,
) -> Vec<(&'a Facts, &'a Unit, Match)> {
    let mut found: Vec<(&Facts, &Unit, Match)> = Vec::new();
    for facts in &snapshot.all {
        for unit in stacks(facts) {
            let is_reader = facts.root == from.root && unit.module.folder == reader.module.folder;
            let states = unit.states.iter().filter(|_| !is_reader);
            let best = states.filter_map(|state| read.keeps.matches(state)).max();
            found.extend(best.map(|sure| (&**facts, unit, sure)));
        }
    }
    if found.iter().any(|(.., sure)| *sure == Match::Sure) {
        found.retain(|(.., sure)| *sure == Match::Sure);
    }
    if found.is_empty() {
        found.extend(
            writer_on_gitlab(snapshot, read).map(|(facts, unit)| (facts, unit, Match::Maybe)),
        );
    }
    found.truncate(MAX_WRITERS);
    found
}

pub(crate) fn stacks(facts: &Facts) -> impl Iterator<Item = &Unit> {
    let units = facts.terraform.tree.units.iter();
    units.filter(|unit| unit.role == Role::Stack)
}

/// The address of a state on GitLab names the project. Its stacks mostly get theirs from the
/// pipeline, so which one it is follows from there being only one, or from the name.
fn writer_on_gitlab<'a>(snapshot: &'a Snapshot, read: &Read) -> Option<(&'a Facts, &'a Unit)> {
    let (host, path) = read.keeps.gitlab_project()?;
    let facts = snapshot.project_on(&host, &path)?;
    let mut stacks: Vec<&Unit> = stacks(facts).collect();
    if stacks.len() > 1 {
        let name = read.keeps.name()?;
        stacks.retain(|unit| {
            let last = unit.module.folder.rsplit('/').next();
            last.is_some_and(|last| {
                !last.is_empty() && name.split(['-', '_', '.']).any(|part| part == last)
            }) || last == Some(name)
        });
    }
    match stacks.as_slice() {
        [only] => Some((facts, only)),
        _ => None,
    }
}

/// What the files alone show to be wrong. Versions are judged elsewhere.
pub(crate) fn findings(facts: &Facts) -> Vec<Finding> {
    let mut findings = Vec::new();
    let place = |at: &At| Place::inside(&facts.root, &at.path, at.line);
    for one in &facts.terraform.tree.missing {
        let text = format!(
            "The module `{}` is looked for in `{}`, and there is no Terraform in that folder.",
            crate::model::tidy(&one.call, 80),
            crate::model::tidy(&one.path, 120)
        );
        let finding = Finding::new("module-not-found", Severity::Warning, text);
        findings.push(finding.at(place(&one.at)));
    }
    for unit in &facts.terraform.tree.units {
        let hidden = unit.module.variables.iter().filter(|one| one.hides_default);
        for variable in hidden {
            let text = format!(
                "The variable `{}` has a default that seems to be a secret, readable for everybody who can see the repository. If it is one, take it out and replace it with a new one.",
                crate::model::tidy(&variable.name, 80)
            );
            let finding = Finding::new("secret-in-default", Severity::Warning, text);
            findings.push(finding.at(place(&variable.at)));
        }
    }
    for unit in stacks(facts).filter(|unit| unit.module.locked.is_none()) {
        // Without any there is nothing to lock.
        let Some(provider) = unit.module.providers.first() else {
            continue;
        };
        let text = format!(
            "`{}` has no lock file, so every `terraform init` may take other versions of its providers. Commit `.terraform.lock.hcl`.",
            unit_name(facts, unit)
        );
        let finding = Finding::new("no-lock-file", Severity::Note, text);
        findings.push(finding.at(place(&provider.at)));
    }
    findings
}
