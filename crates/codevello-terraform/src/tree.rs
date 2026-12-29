//! All Terraform of a repository: what its folders are for each other, and its environments.

use crate::environment::{environment_in, By, Mention};
use crate::hcl::parse;
use crate::module::{At, File, Module};
use crate::source::{resolve, Source};
use crate::state::Keeps;
use regex::Regex;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// What a file is for Terraform, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Code,
    Lock,
    /// Values for variables. They can be secret, so nobody reads more than its name.
    Variables,
    /// Settings for `-backend-config`, of which only the ones that name the state are kept.
    Backend,
    /// Terragrunt, which is not read.
    Terragrunt,
}

impl FileKind {
    pub fn of(name: &str) -> Option<Self> {
        let ends = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
        if name == ".terraform.lock.hcl" {
            Some(Self::Lock)
        } else if ["terragrunt.hcl", "root.hcl"].contains(&name) {
            Some(Self::Terragrunt)
        } else if ends(&[".tf", ".tf.json", ".tofu", ".tofu.json"]) {
            Some(Self::Code)
        } else if ends(&[".tfvars", ".tfvars.json"]) {
            Some(Self::Variables)
        } else if ends(&[".tfbackend"]) || name.contains("backend") && ends(&[".hcl", ".conf"]) {
            Some(Self::Backend)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// Has a state of its own: somebody runs Terraform in it.
    Stack,
    /// Is called by others.
    Module,
    Example,
}

#[derive(Debug, Clone)]
pub struct Environment {
    pub name: String,
    pub by: By,
    /// The pipeline or a file names it. Otherwise only its name sounds like one.
    pub is_read: bool,
    pub at: Option<At>,
}

/// A folder, and what follows from the others around it.
#[derive(Debug, Clone)]
pub struct Unit {
    pub module: Module,
    pub role: Role,
    pub role_is_read: bool,
    pub environments: Vec<Environment>,
    /// Every place its state can be at, by environment if there are several.
    pub states: Vec<Keeps>,
}

/// Another folder of the repository that a module names and that has no Terraform in it.
#[derive(Debug, Clone)]
pub struct Missing {
    pub folder: String,
    pub call: String,
    pub path: String,
    pub at: At,
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    /// In the order of their folders.
    pub units: Vec<Unit>,
    pub missing: Vec<Missing>,
    /// Files of Terragrunt.
    pub terragrunt: Vec<At>,
}

impl Tree {
    pub fn unit(&self, folder: &str) -> Option<&Unit> {
        let found = self
            .units
            .binary_search_by(|unit| unit.module.folder.as_str().cmp(folder));
        found.ok().map(|place| &self.units[place])
    }
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_below(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|r| r.starts_with('/'))
}

/// Something a pipeline names, and where.
pub type Named = (Mention, At);

/// Reads the files of a repository. Those with values for variables may come without their text.
/// `named` is what its pipelines say.
pub fn read(files: &[File], named: &[Named]) -> Tree {
    let mut code: BTreeMap<&str, Vec<&File>> = BTreeMap::new();
    let mut locks: BTreeMap<&str, &File> = BTreeMap::new();
    let mut others = Vec::new();
    let mut tree = Tree::default();
    for file in files {
        match FileKind::of(name_of(&file.path)) {
            Some(FileKind::Code) => code.entry(folder_of(&file.path)).or_default().push(file),
            Some(FileKind::Lock) => {
                locks.insert(folder_of(&file.path), file);
            }
            Some(kind @ (FileKind::Variables | FileKind::Backend)) => others.push((kind, file)),
            Some(FileKind::Terragrunt) => tree.terragrunt.push(At {
                path: file.path.as_str().into(),
                line: 1,
            }),
            None => {}
        }
    }
    let modules: Vec<Module> = code
        .iter()
        .filter_map(|(folder, files)| Module::read(folder, files, locks.get(folder).copied()))
        .collect();
    tree.missing = missing(&modules);
    let roles = roles(&modules);
    tree.units = modules
        .into_iter()
        .zip(roles)
        .map(|(module, (role, role_is_read))| Unit {
            states: module.backend.iter().map(|one| one.keeps.clone()).collect(),
            module,
            role,
            role_is_read,
            environments: Vec::new(),
        })
        .collect();
    environments(&mut tree.units, &code, &others, named);
    tree
}

fn missing(modules: &[Module]) -> Vec<Missing> {
    let known: HashSet<&str> = modules.iter().map(|one| one.folder.as_str()).collect();
    let mut missing = Vec::new();
    for module in modules {
        for call in &module.calls {
            let Source::Local(path) = &call.from else {
                continue;
            };
            // Outside of the repository, nobody can say whether it is there.
            let Some(folder) = resolve(&module.folder, path) else {
                continue;
            };
            if !known.contains(folder.as_str()) {
                missing.push(Missing {
                    folder,
                    call: call.name.clone(),
                    path: path.clone(),
                    at: call.source.at.clone(),
                });
            }
        }
    }
    missing
}

fn has_part(folder: &str, parts: &[&str]) -> bool {
    folder.split('/').any(|part| parts.contains(&part))
}

fn roles(modules: &[Module]) -> Vec<(Role, bool)> {
    let is_example = |module: &Module| has_part(&module.folder, &["examples", "example"]);
    let mut called = HashSet::new();
    for module in modules.iter().filter(|one| !is_example(one)) {
        for call in &module.calls {
            if let Source::Local(path) = &call.from {
                called.extend(resolve(&module.folder, path).filter(|to| *to != module.folder));
            }
        }
    }
    let is_below_modules = |module: &Module| has_part(&module.folder, &["modules", "module"]);
    let has_modules = modules.iter().any(is_below_modules);
    let role = |module: &Module| {
        if is_example(module) {
            return (Role::Example, true);
        }
        if module.backend.is_some() || module.locked.is_some() {
            return (Role::Stack, true);
        }
        if called.contains(&module.folder) {
            return (Role::Module, true);
        }
        let takes_part = module.variables.is_empty() || module.sets_up_provider;
        let is_module = is_below_modules(module)
            || !takes_part
            || module.folder.is_empty() && has_modules && !module.sets_up_provider;
        (if is_module { Role::Module } else { Role::Stack }, false)
    };
    modules.iter().map(role).collect()
}

/// What a file for an environment calls it: `prod` of `env/prod.tfvars` or
/// `prod/terraform.tfvars`.
fn environment_of_file(path: &str) -> (String, bool) {
    let name = name_of(path);
    let stem = name.split('.').next().unwrap_or(name);
    if let Some(found) = environment_in(stem) {
        // `prod-eu` says more than `prod`.
        let is_plain = !stem.contains("backend") && !stem.contains("terraform");
        return (if is_plain { stem.to_owned() } else { found }, true);
    }
    match environment_in(name_of(folder_of(path))) {
        Some(found) => (found, true),
        None => (stem.to_owned(), false),
    }
}

fn add(environments: &mut Vec<Environment>, new: Environment) {
    let known = environments.iter_mut().find(|one| one.name == new.name);
    match known {
        Some(known) if !known.is_read && new.is_read => *known = new,
        Some(_) => {}
        None => environments.push(new),
    }
}

fn environments(
    units: &mut [Unit],
    code: &BTreeMap<&str, Vec<&File>>,
    others: &[(FileKind, &File)],
    named: &[Named],
) {
    let stacks: Vec<usize> = (0..units.len())
        .filter(|place| units[*place].role == Role::Stack)
        .collect();
    for &place in &stacks {
        let unit = &mut units[place];
        let folder = unit.module.folder.clone();
        let mention = named
            .iter()
            .find(|(one, _)| one.by == By::Folder && one.means(&folder));
        let parts: Vec<&str> = folder.split('/').collect();
        if let Some(name) = parts.iter().rev().find_map(|part| environment_in(part)) {
            unit.environments.push(Environment {
                name,
                by: By::Folder,
                is_read: mention.is_some(),
                at: Some(mention.map_or(&unit.module.at, |(_, at)| at).clone()),
            });
        }
        for file in code.get(folder.as_str()).into_iter().flatten() {
            for new in workspaces_in(file) {
                unit.module.uses_workspaces = true;
                add(&mut unit.environments, new);
            }
        }
    }
    for (kind, file) in others {
        let nearest = stacks
            .iter()
            .filter(|place| is_below(&file.path, &units[**place].module.folder))
            .max_by_key(|place| units[**place].module.folder.len());
        // Next to the only stack instead of below it.
        let owner = nearest.or(stacks.first().filter(|_| stacks.len() == 1));
        let Some(&owner) = owner else { continue };
        file_environment(&mut units[owner], *kind, file, named);
    }
    // A workspace of a pipeline belongs to whichever stack it runs; only with one it is clear.
    if let [only] = stacks.as_slice() {
        let workspaces = named.iter().filter(|(one, _)| one.by == By::Workspace);
        for (mention, at) in workspaces.filter(|(one, _)| !one.what.contains('*')) {
            units[*only].module.uses_workspaces = true;
            let new = Environment {
                name: mention.what.clone(),
                by: By::Workspace,
                is_read: true,
                at: Some(at.clone()),
            };
            add(&mut units[*only].environments, new);
        }
    }
}

fn file_environment(unit: &mut Unit, kind: FileKind, file: &File, named: &[Named]) {
    let by = if kind == FileKind::Backend {
        By::Backend
    } else {
        By::Variables
    };
    if let (By::Backend, Some(backend)) = (by, &unit.module.backend) {
        let document = parse(&file.text);
        let settings = document.body.attributes.iter();
        let settings = settings.map(|one| (one.name.as_str(), &one.value));
        unit.states.push(backend.keeps.with(settings));
    }
    let is_named = named
        .iter()
        .any(|(one, _)| one.by == by && one.means(&file.path));
    let (name, sounds_like_one) = environment_of_file(&file.path);
    let is_general = ["terraform", "backend", "common", "default", "defaults"].contains(&&*name);
    if sounds_like_one || is_named && !is_general {
        let new = Environment {
            name,
            by,
            is_read: is_named,
            at: Some(At {
                path: file.path.as_str().into(),
                line: 1,
            }),
        };
        add(&mut unit.environments, new);
    }
}

/// `terraform.workspace == "prod"`.
fn workspaces_in(file: &File) -> Vec<Environment> {
    static COMPARED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"terraform\.workspace\s*[!=]=\s*"([\w.-]+)""#).expect("the pattern is valid")
    });
    let found = COMPARED.captures_iter(&file.text).filter_map(|one| {
        let name = one.get(1)?;
        Some(Environment {
            name: name.as_str().to_owned(),
            by: By::Workspace,
            is_read: true,
            at: Some(At {
                path: file.path.as_str().into(),
                line: file.text[..name.start()].matches('\n').count() + 1,
            }),
        })
    });
    found.filter(|one| one.name != "default").take(20).collect()
}
