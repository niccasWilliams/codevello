//! What it takes to call a module of Terraform from another repository.
//!
//! No value a stack elsewhere gives it is told: at most which variable or resource it comes from.

use super::{outside, stacks, unit_id, unit_name, Outside};
use crate::environment::{Environment, Internet, Rules};
use crate::facts::Facts;
use crate::index::{is_same_host, Snapshot};
use crate::model::{tidy, Place};
use crate::module::{
    overall, sort_users, versions, Installed, Known, Lacking, ModuleAnswer, ModuleInput,
    ModuleKind, ModuleUser, Reach, Reached, Reason, Wanted, MAX_NAMED, MAX_USERS,
};
use crate::parts::Excerpt;
use crate::uses::Target;
use crate::version::{admits, Version};
use crate::Error;
use codevello_terraform::module::{Call, File, Module};
use codevello_terraform::source::{Source, PUBLIC_REGISTRY};
use codevello_terraform::tree::{self, FileKind, Role, Unit};
use std::fmt::Write as _;

/// Files of one folder that are read out of Git.
const MAX_FILES: usize = 60;
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// The place a module has on the map.
pub(crate) struct Named<'a> {
    pub host: Option<&'a str>,
    /// A project, or `namespace/name/system` of one that is only known from a registry.
    pub path: &'a str,
    pub folder: &'a str,
}

/// A call of it, with where that is.
struct Caller<'a> {
    facts: &'a Facts,
    unit: &'a Unit,
    call: &'a Call,
    to: Outside<'a>,
}

impl Caller<'_> {
    fn version(&self) -> Option<&str> {
        self.to.usage.written.as_deref()
    }

    fn place(&self) -> Place {
        let at = &self.call.at;
        Place::inside(&self.facts.root, &at.path, at.line)
    }

    fn user(&self) -> ModuleUser {
        let given = self.call.gives.iter();
        let given =
            given.filter_map(|(name, from)| Some((tidy(name, 100), tidy(from.as_ref()?, 200))));
        ModuleUser {
            project: self.facts.label(),
            folder: self.facts.root.to_string_lossy().into_owned(),
            version: self.version().map(|version| tidy(version, 100)),
            inputs: given.collect(),
            place: self.place(),
            excerpt: Excerpt {
                path: self.call.at.path.to_string(),
                line: self.call.at.line,
                text: self.shape(),
            },
        }
    }

    /// The call without its values, which are the business of whoever wrote it.
    fn shape(&self) -> String {
        let mut text = format!("module \"{}\" {{\n", tidy(&self.call.name, 100));
        for (name, from) in &self.call.gives {
            let from = from.as_deref().unwrap_or("…");
            let _ = writeln!(text, "  {} = {}", tidy(name, 100), tidy(from, 200));
        }
        text + "}"
    }
}

fn callers<'a>(snapshot: &'a Snapshot, id: &str) -> Vec<Caller<'a>> {
    let mut found = Vec::new();
    for facts in &snapshot.all {
        let units = facts.terraform.tree.units.iter();
        for unit in units.filter(|unit| unit.role != Role::Example) {
            for call in &unit.module.calls {
                if let Some(to) =
                    outside(snapshot, facts, call).filter(|to| to.id.eq_ignore_ascii_case(id))
                {
                    found.push(Caller {
                        facts,
                        unit,
                        call,
                        to,
                    });
                }
            }
        }
    }
    found
}

/// How a call names it. Others show whether that goes over a registry or over Git, and how.
fn source(named: &Named, callers: &[Caller]) -> Option<String> {
    let mut by_registry = callers.iter().filter_map(|one| match &one.call.from {
        Source::Registry {
            host,
            namespace,
            name,
            system,
        } => Some((host, format!("{namespace}/{name}/{system}"))),
        _ => None,
    });
    if let Some((host, name)) = by_registry.next() {
        let is_public = host == PUBLIC_REGISTRY;
        return Some(if is_public {
            name
        } else {
            format!("{host}/{name}")
        });
    }
    let by_ssh = callers.iter().filter(|one| {
        matches!(&one.call.from, Source::Git { address, .. } if address.starts_with("git@") || address.starts_with("ssh://"))
    });
    let (host, path) = (named.host?, named.path);
    let address = if by_ssh.count() * 2 > callers.len() {
        format!("git::ssh://git@{host}/{path}.git")
    } else {
        format!("git::https://{host}/{path}.git")
    };
    Some(if named.folder.is_empty() {
        address
    } else {
        format!("{address}//{}", named.folder)
    })
}

/// The tag of `version`, which a registry knows without what stands in front of its number.
fn tag_of(facts: &Facts, version: &str) -> Option<String> {
    let tags = facts.versions_of(None, None);
    let found = tags
        .iter()
        .find(|one| one.tag == version)
        .or_else(|| tags.iter().find(|one| one.bare() == version));
    found.map(|one| one.tag.clone())
}

/// The module as it was at `tag`, whatever is checked out.
fn module_at(facts: &Facts, folder: &str, tag: &str) -> Option<Module> {
    let git = &facts.repo.as_ref()?.git;
    let commit = git.resolve(tag)?.commit;
    let paths = git.files(&commit).ok()?;
    let inside = paths.iter().filter(|path| {
        let (around, name) = path.rsplit_once('/').unwrap_or(("", path));
        around == folder && FileKind::of(name) == Some(FileKind::Code)
    });
    let mut files = Vec::new();
    let mut left = MAX_BYTES;
    let mut is_cut = false;
    for path in inside {
        let text = git.read(&commit, path).ok().flatten();
        let text = text.filter(|text| files.len() < MAX_FILES && text.len() <= left);
        let Some(text) = text else {
            is_cut = true;
            continue;
        };
        left -= text.len();
        files.push(File {
            path: path.clone(),
            text,
        });
    }
    let mut tree = tree::read(&files, &[]);
    let place = tree
        .units
        .iter()
        .position(|unit| unit.module.folder == folder)?;
    let mut module = tree.units.swap_remove(place).module;
    module.is_incomplete |= is_cut;
    Some(module)
}

fn inputs(module: &Module) -> Vec<ModuleInput> {
    let inputs = module.variables.iter().map(|one| ModuleInput {
        name: tidy(&one.name, 100),
        kind: one
            .kind
            .as_deref()
            .map_or_else(|| "any".to_owned(), |kind| tidy(kind, 200)),
        required: one.is_required,
        description: one.description.as_ref().map(|text| tidy(text, 300)),
        default: one.default.as_ref().map(|text| tidy(text, 200)),
        options: Vec::new(),
        usual: None,
        sensitive: one.is_sensitive,
    });
    inputs.collect()
}

fn reach(own: &Facts, host: Option<&str>, is_read: bool, rules: &Rules) -> Reach {
    let mut reasons = Vec::new();
    let mut say = |state, text: String| reasons.push(Reason { state, text });
    match host {
        Some(host) => {
            let shown = tidy(host, 100);
            if own
                .host()
                .is_some_and(|own| is_same_host(Some(own), Some(host)))
            {
                say(Reached::Yes, format!("It is on the same server, {shown}."));
            } else if rules.reaches(host) || rules.internet == Some(Internet::Yes) {
                let text = format!("Jobs here get to `{shown}`, as your rules have it.");
                say(Reached::Yes, text);
            } else if rules.internet == Some(Internet::No) {
                let text = format!("Jobs here do not get to `{shown}`, as your rules have it.");
                say(Reached::No, text);
            } else {
                let text = format!("Nobody said whether jobs here get to `{shown}`.");
                say(Reached::Unknown, text);
            }
        }
        None => say(
            Reached::Unknown,
            "It is not known which server it is on.".to_owned(),
        ),
    }
    if !is_read {
        let text = "Its files could not be read on this machine, so what it needs is not known.";
        say(Reached::Unknown, text.to_owned());
    }
    overall(reasons)
}

/// What the stacks of `own` lack for `module`.
fn lacking(own: &Facts, module: Option<&Module>, has_version: bool) -> Vec<Lacking> {
    let mut missing = Vec::new();
    let mut say = |id, text, place| missing.push(Lacking { id, text, place });
    if !has_version {
        let text =
            "It has no version to hold on to. Somebody has to publish one, or it follows a branch.";
        say("version", text.to_owned(), None);
    }
    let own_stacks: Vec<&Unit> = stacks(own).collect();
    if own_stacks.is_empty() {
        let text = "No folder here runs Terraform yet, so there is nowhere to call it from.";
        say("stack", text.to_owned(), None);
    }
    let Some(module) = module else {
        return missing;
    };
    for input in module.variables.iter().filter(|one| one.is_required) {
        let text = format!("The input `{}` needs a value.", tidy(&input.name, 100));
        say("input", text, None);
    }
    if own_stacks.is_empty() {
        return missing;
    }
    let requires = module.requires.as_deref();
    let is_new = |text: &&str| {
        own_stacks
            .iter()
            .all(|one| one.module.requires.as_deref() != Some(*text))
    };
    if let Some(requires) = requires.filter(is_new) {
        let text = format!(
            "It asks for Terraform `{}`. Look which version runs here.",
            tidy(requires, 60)
        );
        say("terraform", text, None);
    }
    for wanted in &module.providers {
        let name = tidy(&wanted.source, 100);
        let mut is_here = false;
        for stack in &own_stacks {
            let known = stack
                .module
                .providers
                .iter()
                .find(|one| one.source == wanted.source);
            let Some(known) = known else { continue };
            is_here = true;
            let held = known.locked.as_deref().and_then(Version::parse);
            let asked = wanted.written.as_ref().map(|one| one.text.as_str());
            if let (Some(held), Some(asked)) = (held, asked) {
                if admits(asked, &held) == Some(false) {
                    let text = format!(
                        "It needs the provider `{name}` in `{}`, and the lock file of `{}` holds {}.",
                        tidy(asked, 60),
                        tidy(&unit_name(own, stack), 100),
                        tidy(&held.tag, 60)
                    );
                    let place = Place::inside(&own.root, &known.at.path, known.at.line);
                    say("provider", text, Some(place));
                }
            }
        }
        if !is_here && !wanted.source.starts_with("terraform.io/builtin/") {
            say(
                "provider",
                format!("It needs the provider `{name}`, which no stack here has yet."),
                None,
            );
        }
    }
    missing
}

/// A module in the version that is asked for.
struct Looked {
    known: Known,
    version: Option<String>,
    module: Option<Module>,
    /// It was read as it is in that version, and not as it is checked out.
    is_exact: bool,
}

fn look(
    source_of: Option<&Facts>,
    callers: &[Caller],
    named: &Named,
    wanted: &Wanted,
) -> Result<Looked, Error> {
    let by_registry = callers
        .iter()
        .any(|one| matches!(one.to.usage.target, Target::Module { .. }));
    let used: Vec<String> = callers
        .iter()
        .filter_map(|one| one.version().map(str::to_owned))
        .collect();
    let mut known = versions(source_of, None, &used);
    if by_registry {
        // A registry has no `v` in front.
        for one in known.newest.iter_mut().chain(&mut known.available) {
            if let Some((_, version)) = Version::of_tag(one) {
                version.bare().clone_into(one);
            }
        }
    }
    let version = wanted.version.clone().or_else(|| known.newest.clone());
    let tag = version.as_deref().zip(source_of);
    let tag = tag.and_then(|(version, facts)| tag_of(facts, version));
    let read = tag.zip(source_of);
    let read = read.and_then(|(tag, facts)| module_at(facts, named.folder, &tag));
    if read.is_none() && source_of.is_some() {
        if let Some(version) = &wanted.version {
            return Err(Error::Invalid(format!(
                "There is no such module in the version `{}`, as far as the copy on this machine knows. Fetch there, or choose another version.",
                tidy(version, 80)
            )));
        }
    }
    // Without a version, how it is now is all there is.
    let is_exact = read.is_some();
    let module = read.or_else(|| {
        let unit = source_of?.terraform.tree.unit(named.folder)?;
        Some(unit.module.clone())
    });
    Ok(Looked {
        known,
        version,
        module,
        is_exact,
    })
}

/// Finds out what it takes to call the module `named` from the repository of `snapshot`.
pub(crate) fn module(
    snapshot: &Snapshot,
    environment: &Environment,
    wanted: &Wanted,
    named: &Named,
) -> Result<ModuleAnswer, Error> {
    let own = &*snapshot.own;
    let mut units = own.terraform.tree.units.iter();
    if units.any(|unit| unit_id(own, unit).eq_ignore_ascii_case(&wanted.module)) {
        return Err(Error::Invalid(
            "This module is in the repository itself. It is called by its folder.".to_owned(),
        ));
    }
    let source_of = snapshot.project(named.host, named.path);
    let source_of = source_of.filter(|facts| {
        let unit = facts.terraform.tree.unit(named.folder);
        // A stack is run where it is, and called by nobody.
        unit.is_some_and(|unit| unit_id(facts, unit).eq_ignore_ascii_case(&wanted.module))
    });
    let callers = callers(snapshot, &wanted.module);
    if source_of.is_none() && callers.is_empty() {
        return Err(Error::Invalid(format!(
            "No repository on this machine has or uses the module `{}`.",
            tidy(&wanted.module, 200)
        )));
    }
    // An id has it in lower case.
    let path = source_of
        .and_then(|facts| facts.project())
        .unwrap_or(named.path);
    let named = &Named { path, ..*named };
    let written = source(named, &callers);
    let Looked {
        known,
        version,
        module: read,
        is_exact,
    } = look(source_of.map(|facts| &**facts), &callers, named, wanted)?;
    let reach = reach(own, named.host, read.is_some(), &environment.rules);
    let missing = lacking(own, read.as_ref(), version.is_some());
    let is_here = |one: &&Caller| one.facts.root == own.root;
    let first = callers.iter().find(is_here);
    let why_not = if let Some(first) = first {
        let stack = tidy(&unit_name(own, first.unit), 100);
        format!("It is called here already, in `{stack}`.")
    } else if let Some(no) = reach.reasons.iter().find(|one| one.state == Reached::No) {
        no.text.clone()
    } else {
        "What it is given decides what it makes, and only a plan shows that.".to_owned()
    };
    let name = callers.first().map(|one| one.to.name.clone());
    let name = name.unwrap_or_else(|| match named.folder {
        "" => path.to_owned(),
        folder => format!("{path}//{folder}"),
    });
    let mut users: Vec<ModuleUser> = callers
        .iter()
        .filter(|one| !is_here(one))
        .map(Caller::user)
        .collect();
    sort_users(&mut users);
    users.truncate(MAX_USERS);
    let has_all = is_exact && read.as_ref().is_some_and(|module| !module.is_incomplete);
    Ok(ModuleAnswer {
        id: wanted.module.clone(),
        kind: ModuleKind::Terraform,
        name,
        project: source_of.map(|facts| facts.label()),
        folder: source_of.map(|facts| facts.root.to_string_lossy().into_owned()),
        description: source_of.and_then(|facts| facts.description.clone()),
        file: None,
        files: Vec::new(),
        source: written,
        version,
        newest: known.newest,
        available: known.available,
        version_certainty: known.certainty,
        inputs: read.as_ref().map(inputs).unwrap_or_default(),
        inputs_complete: has_all,
        users,
        installed: first.map(|one| Installed {
            version: one.version().map(|version| tidy(version, 100)),
            place: one.place(),
        }),
        reach,
        missing,
        direct: false,
        why_not: Some(why_not),
        excerpt: None,
        jobs: Vec::new(),
        indexes: Vec::new(),
        stacks: stacks(own)
            .take(MAX_NAMED * 4)
            .map(|unit| unit_name(own, unit))
            .collect(),
    })
}
