//! What it takes to use something of another repository here: a component, a file to include, a
//! package, or a module of Terraform. Everything is found out from the repositories on this machine and how they use it.

use crate::change::{check, needs_quotes};
use crate::environment::{is_public_index, Environment, Internet, Rules};
use crate::facts::Facts;
use crate::index::{is_same_host, may_be_same_host, Index, Snapshot};
use crate::model::{tidy, Certainty, Place};
use crate::packages::{key, Ecosystem};
use crate::parts::{has_manifest, written_includes, Aspect, Excerpt, Written};
use crate::plan::{editable, replace, Plan, Step};
use crate::quote::without_secrets;
use crate::terraform::{self, NamedModule};
use crate::uses::{listed, Target, UseKind};
use crate::version::{offered, Version};
use crate::Error;
use codevello_gitlab::git::RefKind;
use codevello_gitlab::images::written as images_in;
use codevello_gitlab::include::{includes, Ask, At, Located, Site, Standing, Workspace};
use codevello_gitlab::pipeline::{
    parts as documents, ExtendsProblem, Input, Pipeline, GLOBAL_KEYS,
};
use codevello_gitlab::view::{looks_like_pipeline, shown, ENTRY};
use codevello_gitlab::yaml::{self, Entry, FileId, Node, Value};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, PoisonError};

const MAX_AVAILABLE: usize = 40;
pub(crate) const MAX_USERS: usize = 100;
const MAX_FILES: usize = 100;
pub(crate) const MAX_NAMED: usize = 5;
/// Values of a pipeline that are compared before giving up.
const MAX_COMPARED: usize = 1_000_000;

/// What to look at.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    /// The id of a node of the map.
    pub module: String,
    pub file: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleKind {
    Component,
    Include,
    Package,
    Terraform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reached {
    Yes,
    No,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reason {
    pub state: Reached,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reach {
    pub state: Reached,
    pub reasons: Vec<Reason>,
}

impl Reach {
    /// What stands against it, or is not known.
    pub fn doubts(&self) -> impl Iterator<Item = &str> {
        let doubts = self.reasons.iter();
        let doubts = doubts.filter(|reason| reason.state != Reached::Yes);
        doubts.map(|reason| reason.text.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleInput {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usual: Option<String>,
    /// Terraform only: its value is a secret.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleUser {
    pub project: String,
    pub folder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub inputs: BTreeMap<String, String>,
    pub place: Place,
    /// As it is written there.
    #[serde(skip)]
    pub(crate) excerpt: Excerpt,
}

#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub place: Place,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lacking {
    pub id: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleAnswer {
    pub id: String,
    pub kind: ModuleKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub files: Vec<String>,
    /// Terraform only: how a call names it, without a version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    pub available: Vec<String>,
    pub version_certainty: Certainty,
    pub inputs: Vec<ModuleInput>,
    pub inputs_complete: bool,
    pub users: Vec<ModuleUser>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<Installed>,
    pub reach: Reach,
    pub missing: Vec<Lacking>,
    pub direct: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// Its own file in that version, for whoever cannot read it there.
    #[serde(skip)]
    pub(crate) excerpt: Option<Excerpt>,
    #[serde(skip)]
    pub(crate) jobs: Vec<String>,
    /// Hosts its package comes from.
    #[serde(skip)]
    pub(crate) indexes: Vec<String>,
    /// The folders of this repository that a module of Terraform can be called from.
    #[serde(skip)]
    pub(crate) stacks: Vec<String>,
}

impl ModuleAnswer {
    /// `platform/components/lint`, or the file or package.
    pub(crate) fn label(&self) -> String {
        match (&self.project, &self.file, self.kind) {
            (Some(project), _, ModuleKind::Component) => format!("{project}/{}", self.name),
            (Some(project), Some(file), ModuleKind::Include) => format!("{project}/{file}"),
            (Some(project), None, ModuleKind::Include) => project.clone(),
            _ => self.name.clone(),
        }
    }
}

enum Id {
    Component {
        host: Option<String>,
        project: String,
        name: String,
    },
    Project {
        host: Option<String>,
        project: String,
    },
    Package {
        ecosystem: Ecosystem,
        key: String,
    },
    Terraform {
        host: Option<String>,
        path: String,
        folder: String,
    },
}

/// Whether `text` is a path or name as projects, files and packages have it, so that it can stand
/// in a file and in a sentence.
fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 300
        && !text.starts_with('-')
        && !text.split('/').any(|part| part.is_empty() || part == "..")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/@+".contains(c))
}

fn parse(id: &str) -> Result<Id, Error> {
    let nothing = || {
        let id = tidy(id, 120);
        Error::Invalid(format!(
            "`{id}` cannot be used elsewhere. Choose a component, a package, a module, or a repository with a remote."
        ))
    };
    let (kind, rest) = id.split_once(':').ok_or_else(nothing)?;
    let on_host = |rest: &str| {
        let (host, path) = rest.split_once('/')?;
        let host = Some(host.to_owned()).filter(|host| host != "?");
        let is_host = host.as_deref().is_none_or(|host| {
            host.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
        });
        (is_host && is_path(path)).then(|| (host, path.to_owned()))
    };
    match kind {
        "component" => {
            let (host, path) = on_host(rest).ok_or_else(nothing)?;
            let (project, name) = path.rsplit_once('/').ok_or_else(nothing)?;
            Ok(Id::Component {
                host,
                project: project.to_owned(),
                name: name.to_owned(),
            })
        }
        "repository" => {
            let (host, project) = on_host(rest).ok_or_else(nothing)?;
            Ok(Id::Project { host, project })
        }
        "module" => {
            let (place, folder) = rest.split_once("//").unwrap_or((rest, ""));
            let (host, path) = on_host(place).ok_or_else(nothing)?;
            if !folder.is_empty() && !is_path(folder) {
                return Err(nothing());
            }
            Ok(Id::Terraform {
                host,
                path,
                folder: folder.to_owned(),
            })
        }
        "package" => {
            let (ecosystem, name) = rest.split_once(':').ok_or_else(nothing)?;
            let ecosystem = match ecosystem {
                "npm" => Ecosystem::Npm,
                "python" => Ecosystem::Python,
                _ => return Err(nothing()),
            };
            if !is_path(name) {
                return Err(nothing());
            }
            Ok(Id::Package {
                ecosystem,
                key: key(ecosystem, name),
            })
        }
        _ => Err(nothing()),
    }
}

/// Finds out what it takes to use `wanted` in the repository of `snapshot`.
pub fn module(
    index: &Index,
    snapshot: &Snapshot,
    environment: &Environment,
    wanted: &Wanted,
) -> Result<ModuleAnswer, Error> {
    if let Some(version) = &wanted.version {
        check(version, UseKind::Component)?;
    }
    let id = parse(&wanted.module)?;
    if let Some(file) = &wanted.file {
        let is_yaml = [".yml", ".yaml"].iter().any(|end| file.ends_with(end));
        if !matches!(id, Id::Project { .. }) || !is_path(file) || !is_yaml {
            return Err(Error::Invalid(
                "`file` is the path of a YAML file inside the repository.".to_owned(),
            ));
        }
    }
    match id {
        Id::Component {
            host,
            project,
            name,
        } => included(
            index,
            snapshot,
            environment,
            wanted,
            host.as_deref(),
            &project,
            Some(name),
        ),
        Id::Project { host, project } => included(
            index,
            snapshot,
            environment,
            wanted,
            host.as_deref(),
            &project,
            None,
        ),
        Id::Package { ecosystem, key } => package(snapshot, environment, wanted, ecosystem, &key),
        Id::Terraform { host, path, folder } => terraform::module(
            snapshot,
            environment,
            wanted,
            &NamedModule {
                host: host.as_deref(),
                path: &path,
                folder: &folder,
            },
        ),
    }
}

/// The versions somebody can choose from, newest first, and how sure they are.
pub(crate) struct Known {
    pub newest: Option<String>,
    pub available: Vec<String>,
    pub certainty: Certainty,
}

pub(crate) fn versions(source: Option<&Facts>, name: Option<&str>, used: &[String]) -> Known {
    let tags = source.map(|source| source.versions_of(name, None));
    let tags = tags.unwrap_or_default();
    let mut found: Vec<Version> = tags.to_vec();
    let certainty = if source.is_some() {
        Certainty::Read
    } else {
        // Nobody asked its repository, so this is only the newest that is in use.
        found = used
            .iter()
            .filter_map(|version| Version::of_tag(version).map(|(_, version)| version))
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        found.dedup_by(|a, b| a.tag == b.tag);
        Certainty::Guessed
    };
    let releases = offered(&found, None);
    let chosen: Vec<&Version> = if releases.is_empty() {
        found.iter().collect()
    } else {
        releases
    };
    Known {
        newest: chosen.first().map(|version| version.tag.clone()),
        available: (chosen.iter().take(MAX_AVAILABLE))
            .map(|version| version.tag.clone())
            .collect(),
        certainty,
    }
}

/// The newest first; what cannot be compared last.
pub(crate) fn sort_users(users: &mut [ModuleUser]) {
    let version = |user: &ModuleUser| {
        let version = user.version.as_deref()?;
        let bare = version.trim_start_matches(['^', '~', '=', '>', ' ']);
        Version::of_tag(bare).map(|(_, version)| version)
    };
    users.sort_by(|a, b| {
        version(b)
            .cmp(&version(a))
            .then_with(|| a.project.cmp(&b.project))
    });
}

fn user(facts: &Facts, one: Written) -> ModuleUser {
    ModuleUser {
        project: facts.label(),
        folder: facts.root.to_string_lossy().into_owned(),
        version: one.version,
        inputs: one.inputs,
        place: Place::inside(&facts.root, &one.path, one.line),
        excerpt: Excerpt {
            path: one.path,
            line: one.line,
            text: one.text,
        },
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one question after the other about one thing"
)]
fn included(
    index: &Index,
    snapshot: &Snapshot,
    environment: &Environment,
    wanted: &Wanted,
    host: Option<&str>,
    project: &str,
    component: Option<String>,
) -> Result<ModuleAnswer, Error> {
    let own = &snapshot.own;
    let source = snapshot.project(host, project).cloned();
    // An id has it in lower case; whoever named the project knows how it is written.
    let project = source
        .as_ref()
        .and_then(|facts| facts.project())
        .unwrap_or(project)
        .to_owned();
    if source
        .as_ref()
        .is_some_and(|source| source.id() == own.id())
    {
        return Err(Error::Invalid(
            "This is the repository itself. It uses its own files with `include: local`."
                .to_owned(),
        ));
    }
    let workspace = index.workspace(&own.root);
    let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
    workspace.set_repos(snapshot.repos());
    let aspect = if component.is_some() {
        Aspect::Component
    } else {
        Aspect::Include
    };
    let fits = |one: &Written| {
        one.aspect == aspect
            && may_be_same_host(one.host.as_deref(), host)
            && one.project.eq_ignore_ascii_case(&project)
            && component.as_ref().is_none_or(|name| *name == one.name)
    };
    let mut here: Vec<Written> = written_includes(&mut workspace, own);
    here.retain(|one| fits(one));
    let mut elsewhere: Vec<(Arc<Facts>, Written)> = Vec::new();
    for facts in snapshot.all.iter().filter(|facts| facts.id() != own.id()) {
        let is_user = facts.uses.iter().any(|raw| {
            let (_, path) = raw.target.project().unwrap_or_default();
            path.eq_ignore_ascii_case(&project)
        });
        if is_user {
            let found = written_includes(&mut workspace, facts);
            let found = found.into_iter().filter(|one| fits(one));
            elsewhere.extend(found.map(|one| (Arc::clone(facts), one)));
        }
    }
    let used: Vec<_> = (elsewhere.iter())
        .filter_map(|(_, one)| one.version.clone())
        .collect();
    let known = versions(source.as_deref(), component.as_deref(), &used);
    let version = wanted.version.clone().or(known.newest.clone());
    let site = Site {
        repo: own.repo.clone(),
        root: own.root.clone(),
        at: At::Working,
    };

    let mut files = Vec::new();
    let mut file = wanted.file.clone();
    if component.is_none() {
        files = files_of(
            &mut workspace,
            &site,
            (host, &project),
            version.as_deref(),
            &elsewhere,
        );
        if file.is_none() && files.len() == 1 {
            file = files.first().cloned();
        }
        // Without a file nobody can say more than who uses any of them.
        if let Some(file) = &file {
            here.retain(|one| one.name == *file);
            elsewhere.retain(|(_, one)| one.name == *file);
        }
    }
    let is_chosen = component.is_some() || file.is_some();
    let main = || {
        let git = &source.as_ref()?.repo.as_ref()?.git;
        git.default_branch()
    };
    let reference = version.clone().or_else(main);
    let ask = match (&component, &file) {
        (Some(name), _) => {
            let host = host.or(own.host()).unwrap_or("$CI_SERVER_FQDN");
            let reference = reference.as_deref().unwrap_or("~latest");
            Some(Ask::Component(format!(
                "{host}/{project}/{name}@{reference}"
            )))
        }
        (None, Some(file)) => Some(Ask::Project {
            project: project.clone(),
            file: Some(file.clone()),
            reference: reference.clone(),
        }),
        (None, None) => None,
    };
    // The server of this repository is the only one an include can ask.
    let ask = ask.filter(|_| may_be_same_host(own.host(), host));
    let located = ask.and_then(|ask| workspace.locate(&ask, &site, &site).ok()?.pop());
    let located = located.filter(|one| !matches!(one.standing, Standing::Other { .. }));
    if is_chosen && located.is_none() && source.is_some() && wanted.version.is_some() {
        return Err(Error::Invalid(format!(
            "There is no `{}` in the version `{}`, as far as the copy on this machine knows. Fetch there, or choose another version.",
            component.as_ref().or(file.as_ref()).map_or("", String::as_str),
            wanted.version.as_deref().unwrap_or_default()
        )));
    }

    let mut users: Vec<_> = elsewhere
        .into_iter()
        .map(|(facts, one)| user(&facts, one))
        .collect();
    sort_users(&mut users);
    let installed = here.first().map(|one| Installed {
        version: one.version.clone(),
        place: Place::inside(&own.root, &one.path, one.line),
    });
    let mut answer = ModuleAnswer {
        id: wanted.module.clone(),
        kind: if component.is_some() {
            ModuleKind::Component
        } else {
            ModuleKind::Include
        },
        name: component
            .or_else(|| file.clone())
            .unwrap_or_else(|| project.clone()),
        project: Some(project.clone()),
        folder: (source.as_ref()).map(|source| source.root.to_string_lossy().into_owned()),
        description: source
            .as_ref()
            .and_then(|source| source.description.clone()),
        file,
        files,
        source: None,
        version,
        newest: known.newest,
        available: known.available,
        version_certainty: known.certainty,
        inputs: Vec::new(),
        inputs_complete: false,
        users,
        installed: installed.filter(|_| is_chosen),
        reach: Reach {
            state: Reached::Unknown,
            reasons: Vec::new(),
        },
        missing: Vec::new(),
        direct: false,
        why_not: None,
        excerpt: None,
        jobs: Vec::new(),
        indexes: Vec::new(),
        stacks: Vec::new(),
    };
    let mut images = Vec::new();
    let mut stages = Vec::new();
    if let Some(located) = &located {
        let looked = look_inside(&mut workspace, located, &answer.users);
        answer.inputs = looked.inputs;
        answer.inputs_complete = looked.is_complete;
        answer.excerpt = Some(looked.excerpt);
        answer.jobs = looked.jobs;
        images = looked.images;
        stages = looked.stages;
    } else {
        answer.inputs = as_others_do(&answer.users);
    }
    answer.reach = reach(own, host, &images, located.is_some(), &environment.rules);
    answer.missing = lacking(&mut workspace, own, &answer, &stages);
    let is_tag = located.as_ref().is_some_and(
        |one| matches!(&one.standing, Standing::Fetched { kind, .. } if *kind == RefKind::Tag),
    );
    answer.why_not = why_not(&answer, is_chosen, is_tag);
    if answer.why_not.is_none() {
        // Whether the entry fits into the file as it is written, and does no more than it says.
        answer.why_not = match new_entry(own, &answer) {
            Ok(new) => {
                let more = side_effect(&mut workspace, own, &new);
                answer.missing.extend(more.clone().map(|text| Lacking {
                    id: "effect",
                    text,
                    place: None,
                }));
                more
            }
            Err(error) => Some(error.to_string()),
        };
    }
    drop(workspace);
    answer.direct = answer.why_not.is_none();
    answer.users.truncate(MAX_USERS);
    Ok(answer)
}

/// The files of a project that others can include, the most used first.
fn files_of(
    workspace: &mut Workspace,
    site: &Site,
    (host, project): (Option<&str>, &str),
    version: Option<&str>,
    elsewhere: &[(Arc<Facts>, Written)],
) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (_, one) in elsewhere {
        *counts.entry(one.name.clone()).or_default() += 1;
    }
    let source = workspace.project(project, host, version, site).ok();
    let source = source.filter(|(source, _)| {
        let known = source.repo.as_ref().and_then(|repo| repo.host());
        may_be_same_host(known, host)
    });
    if let Some((source, _)) = source {
        let listing = workspace.listing(&source);
        let paths = listing.iter().filter(|path| {
            path.as_str() != ENTRY && !path.starts_with("templates/") && is_path(path)
        });
        for path in paths.take(MAX_FILES).cloned().collect::<Vec<_>>() {
            let Ok(file) = workspace.read(&source, &path) else {
                continue;
            };
            if looks_like_pipeline(&path, workspace.files.get(file)) {
                counts.entry(path).or_default();
            }
        }
    }
    let mut files: Vec<_> = counts
        .into_iter()
        .filter(|(path, _)| is_path(path))
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    files
        .into_iter()
        .map(|(path, _)| path)
        .take(MAX_FILES)
        .collect()
}

struct Looked {
    inputs: Vec<ModuleInput>,
    is_complete: bool,
    excerpt: Excerpt,
    jobs: Vec<String>,
    stages: Vec<String>,
    images: Vec<String>,
}

fn look_inside(workspace: &mut Workspace, located: &Located, users: &[ModuleUser]) -> Looked {
    let inputs = workspace.inputs(located.file, &located.site);
    let source = Arc::clone(workspace.files.get(located.file));
    let pipeline = workspace.pipeline(located.file, &located.site);
    let own_name = |text: &str| !text.contains("$[[");
    let mut jobs = Vec::new();
    let mut stages: Vec<String> = Vec::new();
    for (name, _) in pipeline.jobs().filter(|(name, _)| !name.starts_with('.')) {
        jobs.push(tidy(name, 200));
        let job = pipeline.job(name);
        let stage = job.as_ref().and_then(|job| job.node.get("stage"));
        let stage = stage.and_then(|node| node.text()).unwrap_or("test");
        if own_name(stage) && !stages.iter().any(|known| known == stage) {
            stages.push(stage.to_owned());
        }
    }
    let images: BTreeSet<_> = images_in(&pipeline.root)
        .into_iter()
        .map(|(image, _)| image.to_owned())
        .collect();
    Looked {
        inputs: inputs
            .list
            .iter()
            .map(|input| described(input, users))
            .collect(),
        is_complete: inputs.complete,
        excerpt: Excerpt {
            path: located.path.clone(),
            line: 1,
            text: without_secrets(&located.path, &source.text),
        },
        jobs,
        stages,
        images: images.into_iter().collect(),
    }
}

/// What most of those who set `input` give it.
fn usual(users: &[ModuleUser], input: &str) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for value in users.iter().filter_map(|user| user.inputs.get(input)) {
        *counts.entry(value).or_default() += 1;
    }
    let all: usize = counts.values().sum();
    let (value, count) = counts.into_iter().max_by_key(|(_, count)| *count)?;
    (count * 2 > all).then(|| value.to_owned())
}

fn described(input: &Input, users: &[ModuleUser]) -> ModuleInput {
    let default = input.default.as_ref().map(|node: &Arc<Node>| {
        let text = node.text().map_or_else(
            || {
                let items = node.items();
                let items: Vec<_> = items.iter().filter_map(|item| item.text()).collect();
                items.join(", ")
            },
            str::to_owned,
        );
        tidy(&shown(&input.name, &text), 200)
    });
    ModuleInput {
        name: tidy(&input.name, 100),
        kind: tidy(&input.kind, 40),
        required: input.is_required(),
        description: input.description.as_ref().map(|text| tidy(text, 300)),
        default,
        options: input
            .options
            .iter()
            .take(50)
            .map(|one| tidy(one, 100))
            .collect(),
        usual: usual(users, &input.name),
        sensitive: false,
    }
}

/// Without its file, the inputs others set are all there is to go by.
fn as_others_do(users: &[ModuleUser]) -> Vec<ModuleInput> {
    let names: BTreeSet<_> = users.iter().flat_map(|user| user.inputs.keys()).collect();
    let inputs = names.into_iter().map(|name| ModuleInput {
        name: name.clone(),
        kind: "string".to_owned(),
        // Set by everybody is as good as needed.
        required: users.iter().all(|user| user.inputs.contains_key(name)),
        description: None,
        default: None,
        options: Vec::new(),
        usual: usual(users, name),
        sensitive: false,
    });
    inputs.collect()
}

pub(crate) fn overall(reasons: Vec<Reason>) -> Reach {
    let has = |state| reasons.iter().any(|reason| reason.state == state);
    let state = if has(Reached::No) {
        Reached::No
    } else if has(Reached::Unknown) || reasons.is_empty() {
        Reached::Unknown
    } else {
        Reached::Yes
    };
    Reach { state, reasons }
}

/// Whether the server and the jobs of `own` get what they need for it.
fn reach(
    own: &Facts,
    host: Option<&str>,
    images: &[String],
    is_read: bool,
    rules: &Rules,
) -> Reach {
    let mut reasons = Vec::new();
    let mut say = |state, text: String| reasons.push(Reason { state, text });
    match (own.host(), host) {
        (Some(own), Some(host)) if is_same_host(Some(own), Some(host)) => {
            say(Reached::Yes, format!("It is on the same server, {}.", tidy(own, 100)));
        }
        (Some(one), Some(two)) if may_be_same_host(Some(one), Some(two)) => say(
            Reached::Unknown,
            format!(
                "It is not known whether {} and {} are the same server.",
                tidy(two, 100),
                tidy(one, 100)
            ),
        ),
        (Some(own), Some(host)) => say(
            Reached::No,
            format!(
                "It is on {}, and GitLab takes components and files of projects only from its own server, here {}.",
                tidy(host, 100),
                tidy(own, 100)
            ),
        ),
        _ => say(
            Reached::Unknown,
            "It is not known which server this repository belongs to.".to_owned(),
        ),
    }
    let is_open = |image: &&String| image.contains('$');
    let (open, plain): (Vec<_>, Vec<_>) = images.iter().partition(is_open);
    let (blocked, free): (Vec<_>, Vec<_>) = plain
        .into_iter()
        .partition(|image| rules.forbids_image(image));
    let names = |images: &[&String]| {
        let names = images
            .iter()
            .take(MAX_NAMED)
            .map(|image| format!("`{}`", tidy(image, 200)));
        names.collect::<Vec<_>>().join(", ")
    };
    if !blocked.is_empty() {
        let text = format!(
            "Jobs here cannot get {}, as your rules have it.",
            names(&blocked)
        );
        say(Reached::No, text);
    }
    if !free.is_empty() {
        let is_said = rules.registries.is_some() || rules.internet.is_some();
        if is_said {
            say(Reached::Yes, format!("Jobs here may get {}.", names(&free)));
        } else {
            let text = format!(
                "It needs {}, and nobody said where jobs here get images from.",
                names(&free)
            );
            say(Reached::Unknown, text);
        }
    }
    if !open.is_empty() {
        let text = format!("Which image {} is, a variable decides.", names(&open));
        say(Reached::Unknown, text);
    }
    if !is_read {
        let text = "Its file could not be read on this machine, so its images are not known.";
        say(Reached::Unknown, text.to_owned());
    }
    overall(reasons)
}

fn lacking(
    workspace: &mut Workspace,
    own: &Facts,
    answer: &ModuleAnswer,
    stages: &[String],
) -> Vec<Lacking> {
    let mut missing = Vec::new();
    let mut say = |id, text, place| missing.push(Lacking { id, text, place });
    if answer.version.is_none() {
        say(
            "version",
            "It has no version to hold on to. Somebody has to publish one, or it follows a branch."
                .to_owned(),
            None,
        );
    }
    let needed: Vec<_> = answer
        .inputs
        .iter()
        .filter(|input| input.required)
        .collect();
    for input in needed {
        let text = match &input.usual {
            Some(usual) => format!(
                "The input `{}` needs a value. Others mostly write `{usual}`.",
                input.name
            ),
            None => format!("The input `{}` needs a value.", input.name),
        };
        say("input", text, None);
    }
    let entry = own.root.join(ENTRY);
    let Some(view) = workspace.view(&entry) else {
        say(
            "pipeline",
            "There is no pipeline file here yet.".to_owned(),
            None,
        );
        return missing;
    };
    let place = |line| Some(Place::new(&entry, line));
    let known = view.pipeline.stages();
    for stage in stages.iter().filter(|stage| !known.contains(stage)) {
        let text = format!(
            "Its jobs run in the stage `{}`, which is not here.",
            tidy(stage, 100)
        );
        let line = view
            .pipeline
            .get("stages")
            .map(|node| view.source.position(node.span.start).line + 1);
        say("stage", text, place(line));
    }
    if answer.installed.is_none() {
        for job in answer.jobs.iter().filter(|job| view.pipeline.has_job(job)) {
            let text = format!("There is a job `{job}` here already. Two of one name become one.");
            say("job", text, place(None));
        }
    }
    missing
}

/// Why one entry in the file is not all it takes.
fn why_not(answer: &ModuleAnswer, is_chosen: bool, is_tag: bool) -> Option<String> {
    if !is_chosen {
        return Some("Choose the file to include first.".to_owned());
    }
    if let Some(installed) = &answer.installed {
        let version = installed
            .version
            .as_deref()
            .map_or_else(String::new, |version| {
                format!(", in the version `{}`", tidy(version, 60))
            });
        return Some(format!("It is used here already{version}."));
    }
    if answer.reach.state == Reached::No {
        let reasons = answer.reach.reasons.iter();
        let no = reasons.clone().find(|reason| reason.state == Reached::No);
        return no.map(|reason| reason.text.clone());
    }
    if let Some(first) = answer.missing.first() {
        return Some(first.text.clone());
    }
    if !is_tag || !answer.inputs_complete {
        return Some("Its file could not be read in exactly this version, so nobody can say that one entry is enough.".to_owned());
    }
    None
}

/// What the pipeline would do differently with the entry, besides having more jobs. An included
/// file is merged into the pipeline, so it can reach every job in it.
fn side_effect(workspace: &mut Workspace, own: &Facts, new: &NewEntry) -> Option<String> {
    let entry = own.root.join(ENTRY);
    let before = workspace.view(&entry)?.pipeline;
    if !before.is_whole() {
        return Some("Something this pipeline includes could not be read, so nobody can say whether the new jobs change one that comes from there.".to_owned());
    }
    workspace.files.open(entry.clone(), new.after.clone());
    let after = workspace.view(&entry).map(|view| view.pipeline);
    workspace.files.close(&entry);
    let after = after?;
    if !after.is_whole() {
        return Some("It includes something itself that could not be read in the version it names, so nobody can say what else comes with it.".to_owned());
    }
    let mut steps = MAX_COMPARED;
    let named = |name: &str| tidy(name, 100);
    for one in after.root.map().into_iter().flatten() {
        let known = before.get(&one.key);
        if known.is_some_and(|known| is_same(known, &one.value, &mut steps)) {
            continue;
        }
        let name = named(&one.key);
        if GLOBAL_KEYS.contains(&one.key.as_str()) {
            return Some(format!(
                "It also sets `{name}`, which counts for every job of this pipeline."
            ));
        }
        if known.is_some() {
            return Some(format!(
                "There is `{name}` here already. Two of one name become one."
            ));
        }
        if let Some(why) = hangs_on(&after, &one.key) {
            return Some(why);
        }
    }
    None
}

/// What a job needs that is not in `pipeline`.
fn hangs_on(pipeline: &Pipeline, name: &str) -> Option<String> {
    let job = pipeline.job(name)?;
    let named = |name: &str| tidy(name, 100);
    let name = named(name);
    match job.problems.first() {
        Some(ExtendsProblem::Unknown { name: base, .. }) => {
            let base = named(base);
            return Some(format!(
                "Its job `{name}` extends `{base}`, which is not here."
            ));
        }
        Some(_) => return Some(format!("What its job `{name}` extends leads nowhere.")),
        None => {}
    }
    let lists = ["needs", "dependencies"];
    let waits_for = lists.iter().filter_map(|key| job.node.get(key));
    for need in waits_for.flat_map(|list| list.items()) {
        let is_optional = need.get("optional").and_then(|one| one.text()) == Some("true");
        let is_elsewhere = ["project", "pipeline"]
            .iter()
            .any(|key| need.get(key).is_some());
        let wanted = need.text().or_else(|| need.get("job")?.text());
        let wanted = wanted.filter(|wanted| !pipeline.has_job(wanted));
        if let Some(wanted) = wanted.filter(|_| !is_optional && !is_elsewhere) {
            let wanted = named(wanted);
            return Some(format!(
                "Its job `{name}` waits for `{wanted}`, which is not here."
            ));
        }
    }
    None
}

/// Whether two values say the same, wherever they are written. Gives up on what is shared so
/// often that it takes too long, and calls it different.
fn is_same(one: &Arc<Node>, two: &Arc<Node>, steps: &mut usize) -> bool {
    if Arc::ptr_eq(one, two) {
        return true;
    }
    *steps = steps.saturating_sub(1);
    if *steps == 0 || one.tag != two.tag {
        return false;
    }
    match (&one.value, &two.value) {
        (Value::Null, Value::Null) => true,
        (Value::Scalar(one), Value::Scalar(two)) => one == two,
        (Value::Seq(one), Value::Seq(two)) => {
            one.len() == two.len() && one.iter().zip(two).all(|(a, b)| is_same(a, b, steps))
        }
        (Value::Map(one), Value::Map(two)) => {
            let same =
                |(a, b): (&Entry, &Entry)| a.key == b.key && is_same(&a.value, &b.value, steps);
            one.0.len() == two.0.len() && one.0.iter().zip(&two.0).all(same)
        }
        _ => false,
    }
}

/// What this repository lacks to take a package from one of `indexes`.
fn package_lacks(
    own: &Facts,
    ecosystem: Ecosystem,
    has_version: bool,
    indexes: &[String],
) -> Vec<Lacking> {
    let mut missing = Vec::new();
    if !has_version {
        missing.push(Lacking {
            id: "version",
            text: "No version of it is known on this machine.".to_owned(),
            place: None,
        });
    }
    if !has_manifest(&own.root, ecosystem) {
        let what = match ecosystem {
            Ecosystem::Npm => "`package.json`",
            Ecosystem::Python => "`pyproject.toml` or `requirements.txt`",
        };
        missing.push(Lacking {
            id: "manifest",
            text: format!("There is no {what} at the top of this repository to name it in."),
            place: None,
        });
    }
    let unknown: Vec<_> = indexes
        .iter()
        .filter(|host| !own.traces.indexes.contains(host))
        .collect();
    if own
        .traces
        .indexes
        .iter()
        .all(|host| !indexes.contains(host))
    {
        if let Some(host) = unknown.first() {
            missing.push(Lacking {
                id: "registry",
                text: format!(
                    "Others get their packages from `{}`, which is not set up here.",
                    tidy(host, 200)
                ),
                place: None,
            });
        }
    }
    missing
}

/// Who uses a package, and where they get it from.
#[derive(Default)]
struct Takers {
    name: Option<String>,
    users: Vec<ModuleUser>,
    installed: Option<Installed>,
    indexes: BTreeSet<String>,
}

fn takers(snapshot: &Snapshot, target: &Target) -> Takers {
    let mut found = Takers::default();
    for facts in &snapshot.all {
        let uses = listed(snapshot, facts);
        let Some((_, raw)) = uses.into_iter().find(|(_, raw)| raw.target == *target) else {
            continue;
        };
        found.name.get_or_insert_with(|| raw.name.clone());
        let place = Place::inside(&facts.root, &raw.path, raw.line);
        if facts.id() == snapshot.own.id() {
            found.installed = Some(Installed {
                version: raw.written.clone(),
                place,
            });
            continue;
        }
        found.indexes.extend(facts.traces.indexes.iter().cloned());
        let written = raw.written.as_deref().unwrap_or("");
        found.users.push(ModuleUser {
            project: facts.label(),
            folder: facts.root.to_string_lossy().into_owned(),
            version: raw.written.clone(),
            inputs: BTreeMap::new(),
            place,
            excerpt: Excerpt {
                path: raw.path.clone(),
                line: raw.line,
                text: tidy(&format!("{} {written}", raw.name), 200),
            },
        });
    }
    sort_users(&mut found.users);
    found
}

fn package(
    snapshot: &Snapshot,
    environment: &Environment,
    wanted: &Wanted,
    ecosystem: Ecosystem,
    key: &str,
) -> Result<ModuleAnswer, Error> {
    let own = &snapshot.own;
    let source = snapshot.publisher(ecosystem, key).cloned();
    if source
        .as_ref()
        .is_some_and(|source| source.id() == own.id())
    {
        return Err(Error::Invalid(
            "This repository publishes the package itself.".to_owned(),
        ));
    }
    let target = Target::Package {
        ecosystem,
        key: key.to_owned(),
    };
    let Takers {
        name,
        users,
        installed,
        mut indexes,
    } = takers(snapshot, &target);
    if source.is_none() && users.is_empty() && installed.is_none() {
        return Err(Error::Invalid(format!(
            "Nobody on this machine publishes or uses the package `{}`.",
            tidy(key, 120)
        )));
    }
    let published = source.as_ref().and_then(|source| {
        let mut all = source.published.iter();
        all.find(|one| one.ecosystem == ecosystem && self::key(ecosystem, &one.name) == key)
    });
    let name = published.map(|one| one.name.clone()).or(name);
    let name = name.unwrap_or_else(|| key.to_owned());
    indexes.extend(
        source
            .iter()
            .flat_map(|source| source.traces.indexes.iter().cloned()),
    );
    let indexes: Vec<String> = indexes
        .into_iter()
        .filter(|host| !is_public_index(host))
        .collect();
    let used: Vec<_> = users
        .iter()
        .filter_map(|user| user.version.as_deref())
        .map(|version| {
            version
                .trim_start_matches(['^', '~', '=', '>', ' '])
                .to_owned()
        })
        .collect();
    let known = versions(source.as_deref(), Some(&name), &used);
    // A tag may have a name or a `v` in front that no package index knows.
    let bare = |tag: &String| {
        Version::of_tag(tag).map_or_else(|| tag.clone(), |(_, version)| version.bare().to_owned())
    };
    let newest = known.newest.as_ref().map(bare);
    let version = wanted.version.clone().or_else(|| newest.clone());
    let missing = package_lacks(own, ecosystem, version.is_some(), &indexes);
    let reach = package_reach(own, &indexes, &environment.rules);
    Ok(ModuleAnswer {
        id: wanted.module.clone(),
        kind: ModuleKind::Package,
        name,
        project: source.as_ref().map(|source| source.label()),
        folder: (source.as_ref()).map(|source| source.root.to_string_lossy().into_owned()),
        description: source
            .as_ref()
            .and_then(|source| source.description.clone()),
        file: None,
        files: Vec::new(),
        source: None,
        version,
        newest,
        available: known.available.iter().map(bare).collect(),
        version_certainty: known.certainty,
        inputs: Vec::new(),
        inputs_complete: true,
        why_not: Some(match &installed {
            Some(_) => "It is used here already.".to_owned(),
            None => "A package also changes the lock file, which its package manager has to write."
                .to_owned(),
        }),
        users: users.into_iter().take(MAX_USERS).collect(),
        installed,
        reach,
        missing,
        direct: false,
        excerpt: None,
        jobs: Vec::new(),
        indexes,
        stacks: Vec::new(),
    })
}

fn package_reach(own: &Facts, indexes: &[String], rules: &Rules) -> Reach {
    let mut reasons = Vec::new();
    for host in indexes.iter().take(MAX_NAMED) {
        let shown = tidy(host, 200);
        let (state, text) = if own.traces.indexes.contains(host) {
            (
                Reached::Yes,
                format!("This repository gets packages from `{shown}` already."),
            )
        } else if rules.reaches(host) || rules.internet == Some(Internet::Yes) {
            (
                Reached::Yes,
                format!("Jobs here get to `{shown}`, as your rules have it."),
            )
        } else {
            (
                Reached::Unknown,
                format!("Nobody said whether jobs here get to `{shown}`."),
            )
        };
        reasons.push(Reason { state, text });
    }
    if reasons.iter().any(|reason| reason.state == Reached::Yes) {
        // One index that has it is enough.
        reasons.retain(|reason| reason.state == Reached::Yes);
    }
    if reasons.is_empty() {
        reasons.push(Reason {
            state: Reached::Unknown,
            text: "No repository on this machine names the index it comes from.".to_owned(),
        });
    }
    overall(reasons)
}

/// The lines of a new entry, each without what stands in front of the first dash.
fn entry_lines(answer: &ModuleAnswer) -> Result<Vec<String>, Error> {
    let unwritable =
        || Error::Blocked("Its name cannot be written into the file as it is.".to_owned());
    let project = answer.project.as_deref().filter(|project| is_path(project));
    let project = project.ok_or_else(unwritable)?;
    let version = answer.version.as_deref().ok_or_else(unwritable)?;
    check(version, UseKind::Component)?;
    if answer.kind == ModuleKind::Component {
        let name = Some(&answer.name)
            .filter(|name| is_path(name))
            .ok_or_else(unwritable)?;
        return Ok(vec![format!(
            "- component: $CI_SERVER_FQDN/{project}/{name}@{version}"
        )]);
    }
    let file = answer
        .file
        .as_deref()
        .filter(|file| is_path(file))
        .ok_or_else(unwritable)?;
    let version = if needs_quotes(version) {
        format!("'{version}'")
    } else {
        version.to_owned()
    };
    Ok(vec![
        format!("- project: {project}"),
        format!("  ref: {version}"),
        format!("  file: /{file}"),
    ])
}

struct NewEntry {
    before: String,
    after: String,
    line: usize,
    added: String,
}

/// The pipeline file with one entry more. It is read again: everything else in it has to be what
/// it was.
fn new_entry(own: &Facts, answer: &ModuleAnswer) -> Result<NewEntry, Error> {
    let by_hand = |why: &str| {
        Error::Blocked(format!(
            "{ENTRY} {why}, so the entry has to be added by hand or by an agent."
        ))
    };
    let lines = entry_lines(answer)?;
    let before = editable(&own.root, &own.root.join(ENTRY))?;
    let parsed = yaml::parse(&before, FileId::default());
    if !parsed.issues.is_empty() {
        return Err(by_hand("has mistakes in it"));
    }
    let config = documents(&parsed)
        .config
        .filter(|config| config.map().is_some());
    let config = config.ok_or_else(|| by_hand("is empty"))?;
    let line_break = if before.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let start_of = |at: usize| before[..at].rfind('\n').map_or(0, |at| at + 1);
    let (at, indent, is_first) = if let Some(node) = config.get("include") {
        let items = node.seq().filter(|items| !items.is_empty());
        let (first, last) = items
            .and_then(|items| Some((items.first()?, items.last()?)))
            .ok_or_else(|| by_hand("writes its includes in another way"))?;
        let start = start_of(first.span.start);
        let lead = &before[start..first.span.start];
        let indent = lead.find('-').filter(|_| lead.trim() == "-");
        let indent = indent.ok_or_else(|| by_hand("writes its includes in another way"))?;
        let content = before[last.span.start..last.span.end].trim_end();
        let end = last.span.start + content.len();
        let end = before[end..]
            .find('\n')
            .map_or(before.len(), |more| end + more + 1);
        (end, indent, false)
    } else {
        let mut start = start_of(config.span.start);
        // A comment right above a key belongs to it.
        while start > 0 {
            let above = start_of(start - 1);
            if !before[above..start].trim_start().starts_with('#') {
                break;
            }
            start = above;
        }
        (start, 2, true)
    };
    let mut added = String::new();
    if at > 0 && !before[..at].ends_with('\n') {
        added.push_str(line_break);
    }
    if is_first {
        added.push_str("include:");
        added.push_str(line_break);
    }
    for line in &lines {
        added.push_str(&" ".repeat(indent));
        added.push_str(line);
        added.push_str(line_break);
    }
    if is_first {
        added.push_str(line_break);
    }
    let after = format!("{}{added}{}", &before[..at], &before[at..]);
    if !is_only_new(&before, &after) {
        return Err(by_hand("would not say the same afterwards"));
    }
    Ok(NewEntry {
        line: before[..at].matches('\n').count() + 1,
        added,
        before,
        after,
    })
}

/// Whether `after` has exactly one include more than `before`, and everything else as it was.
fn is_only_new(before: &str, after: &str) -> bool {
    let read = |text: &str| {
        let parsed = yaml::parse(text, FileId::default());
        let config = documents(&parsed).config?;
        let rest: Vec<_> = config
            .map()?
            .iter()
            .filter(|entry| entry.key != "include")
            .map(|entry| {
                (
                    entry.key.clone(),
                    text[entry.value.span.start..entry.value.span.end]
                        .trim_end()
                        .to_owned(),
                )
            })
            .collect();
        let includes: Vec<_> = config.get("include").map(includes).unwrap_or_default();
        let includes: Vec<_> = includes.into_iter().map(|include| include.ask).collect();
        parsed.issues.is_empty().then_some((rest, includes))
    };
    let (Some((old, includes)), Some((new, more))) = (read(before), read(after)) else {
        return false;
    };
    old == new && more.len() == includes.len() + 1 && more.starts_with(&includes)
}

/// Prepares adding `module` to the pipeline file. Only what one entry settles; anything else is
/// for an agent.
pub fn add_include(snapshot: &Snapshot, module: &ModuleAnswer) -> Result<Plan, Error> {
    let own = &snapshot.own;
    let label = tidy(&module.label(), 200);
    let path = own.root.join(ENTRY);
    let made = match &module.why_not {
        Some(why) => Err(why.clone()),
        None => new_entry(own, module).map_err(|error| error.to_string()),
    };
    let (new, blocked) = match made {
        Ok(new) => (Some(new), None),
        Err(why) => (None, Some(why)),
    };
    let version = tidy(module.version.as_deref().unwrap_or_default(), 60);
    let mut steps = Vec::new();
    if let Some(new) = &new {
        let lines = new.added.lines().filter(|line| !line.is_empty());
        steps.push(Step {
            text: format!("Add one entry to {ENTRY}, line {}.", new.line),
            detail: Some(
                lines
                    .map(|line| format!("+ {line}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        });
        if !module.jobs.is_empty() {
            let names: Vec<_> = module
                .jobs
                .iter()
                .take(MAX_NAMED)
                .map(|job| format!("`{job}`"))
                .collect();
            steps.push(Step {
                text: format!("The next pipeline then also runs {}.", names.join(", ")),
                detail: None,
            });
        }
    }
    let unsure = module
        .reach
        .reasons
        .iter()
        .filter(|reason| reason.state == Reached::Unknown);
    let warnings = unsure.map(|reason| reason.text.clone()).collect();
    Ok(Plan {
        title: format!("Add {label} {version}"),
        steps,
        warnings,
        blocked,
        undo: Some("Take the change back in Git.".to_owned()),
        button: "Add entry".to_owned(),
        run: Box::new(move || {
            let Some(new) = new else {
                return Err(Error::Blocked("There is nothing to add.".to_owned()));
            };
            let root = path.parent().unwrap_or(Path::new("")).to_owned();
            if editable(&root, &path)? != new.before {
                return Err(Error::Changed(format!(
                    "{ENTRY} was changed since you looked. Look at the change again."
                )));
            }
            replace(&path, &new.after).map_err(|error| Error::File {
                doing: "write",
                path: path.clone(),
                error,
            })?;
            Ok(format!("{ENTRY} includes {label} {version} now."))
        }),
    })
}
