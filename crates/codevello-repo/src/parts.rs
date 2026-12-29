//! What a repository consists of, by meaning: the parts one would name to a colleague who asks
//! how repositories are set up here.

use crate::facts::Facts;
use crate::index::may_be_same_host;
use crate::index::{Index, Snapshot};
use crate::jobs::{holds_nothing_up, purposes, Purpose};
use crate::model::{join, tidy, Certainty, Place};
use crate::packages::Ecosystem;
use crate::pipeline::place;
use crate::quote::without_secrets;
use crate::terraform;
use crate::tools::{settings, Settings, Tool, TOOLS};
use crate::uses::{judge, listed, Pin, State, Target, UseKind};
use crate::version::Version;
use codevello_gitlab::include::{includes, Ask, At, Component, Site, Workspace};
use codevello_gitlab::pipeline::parts as documents;
use codevello_gitlab::source::{read_text, Source};
use codevello_gitlab::view::{shown, View, ENTRY};
use codevello_gitlab::yaml::Span;
use codevello_terraform::environment::By;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, PoisonError};

const MAX_BYTES: u64 = 256 * 1024;
const MAX_ENTRIES: usize = 2_000;
const MAX_WORDS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Aspect {
    Check,
    Component,
    Include,
    Release,
    Package,
    Module,
    Provider,
    Image,
    Versions,
    Branches,
    Tool,
    Stages,
    Backend,
    Environments,
    Job,
    File,
    Folder,
}

impl Aspect {
    pub fn word(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Component => "component",
            Self::Include => "include",
            Self::Release => "release",
            Self::Package => "package",
            Self::Module => "module",
            Self::Provider => "provider",
            Self::Image => "image",
            Self::Versions => "versions",
            Self::Branches => "branches",
            Self::Tool => "tool",
            Self::Stages => "stages",
            Self::Backend => "backend",
            Self::Environments => "environments",
            Self::Job => "job",
            Self::File => "file",
            Self::Folder => "folder",
        }
    }
}

/// How changes travel in a repository, as `codevello-git` knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    pub stages: Vec<String>,
    pub certainty: Certainty,
}

/// Lines of a file, for an agent that cannot read it itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Excerpt {
    /// Inside the repository.
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub aspect: Aspect,
    pub name: String,
    /// In words, as something that is there.
    pub said: String,
    pub why: &'static str,
    pub place: Option<Place>,
    pub certainty: Certainty,
    pub version: Option<String>,
    /// The version changes by itself.
    pub moves: bool,
    /// A check that nothing waits for.
    pub is_loose: bool,
    pub list: Vec<String>,
    pub settings: Option<Settings>,
    /// The project whose include brings it, in lower case.
    pub from: Option<String>,
    /// The server that project is on. The same path on another one is another project.
    pub server: Option<String>,
    pub comment: Option<String>,
    /// The id of the use, where another version can be written.
    pub usage: Option<String>,
    pub excerpt: Option<Excerpt>,
    /// Counts only if the template says so: a job or folder with a name of its own.
    pub is_unusual: bool,
}

impl Part {
    fn new(aspect: Aspect, name: &str, said: String, why: &'static str) -> Self {
        Self {
            aspect,
            name: name.to_owned(),
            said,
            why,
            place: None,
            certainty: Certainty::Read,
            version: None,
            moves: false,
            is_loose: false,
            list: Vec::new(),
            settings: None,
            from: None,
            server: None,
            comment: None,
            usage: None,
            excerpt: None,
            is_unusual: false,
        }
    }

    /// `check:tests`, the name patterns are about.
    pub fn key(&self) -> String {
        format!("{}:{}", self.aspect.word(), tidy(&self.name, 300))
    }
}

/// All that is known of one repository for a comparison.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    pub list: Vec<Part>,
    /// Something of the pipeline could not be read, so it may have more.
    pub is_open: bool,
    pub unseen: Vec<String>,
    pub jobs: usize,
    pub entry: Option<Place>,
    /// Kinds of packages it has at all.
    pub ecosystems: BTreeSet<&'static str>,
    /// Folders Terraform is run in.
    pub stacks: usize,
}

impl Parts {
    pub fn find(&self, part: &Part) -> Option<&Part> {
        let mut all = self.list.iter();
        all.find(|one| {
            one.aspect == part.aspect
                && one.name.eq_ignore_ascii_case(&part.name)
                && may_be_same_host(one.server.as_deref(), part.server.as_deref())
        })
    }
}

/// An entry under `include`, as somebody wrote it.
#[derive(Debug, Clone)]
pub(crate) struct Written {
    pub aspect: Aspect,
    pub host: Option<String>,
    pub project: String,
    /// The component, or the file without a slash in front.
    pub name: String,
    pub version: Option<String>,
    pub inputs: BTreeMap<String, String>,
    pub path: String,
    pub line: usize,
    pub comment: Option<String>,
    pub text: String,
}

impl Written {
    pub fn key(&self) -> String {
        match self.aspect {
            Aspect::Component => format!("{}/{}", self.project, self.name),
            _ => format!("{}:{}", self.project, self.name),
        }
    }
}

fn site_of(facts: &Facts) -> Site {
    Site {
        repo: facts.repo.clone(),
        root: facts.root.clone(),
        at: At::Working,
    }
}

/// The lines of `span` in `source`, without credentials.
fn lines(source: &Source, path: &str, span: Span) -> (usize, String) {
    let first = source.position(span.start).line;
    let content = source.slice(span).trim_end();
    let last = source.position(span.start + content.len()).line;
    let clean = without_secrets(path, &source.text);
    let lines = clean.lines().skip(first).take(last + 1 - first);
    (first + 1, lines.collect::<Vec<_>>().join("\n"))
}

/// What the pipeline files of a repository include from others.
pub(crate) fn written_includes(workspace: &mut Workspace, facts: &Facts) -> Vec<Written> {
    let site = site_of(facts);
    let mut paths: Vec<&str> = Vec::new();
    for raw in &facts.uses {
        let is_include = matches!(raw.kind, UseKind::Include | UseKind::Component);
        if is_include && !paths.contains(&raw.path.as_str()) {
            paths.push(&raw.path);
        }
    }
    // What the pipeline itself starts with counts before what other files say.
    paths.sort_by_key(|path| (*path != ENTRY, *path));
    let mut found = Vec::new();
    for path in paths {
        let Some(file) = workspace.files.read(&join(&facts.root, path)) else {
            continue;
        };
        let source = Arc::clone(workspace.files.get(file));
        let config = documents(&source.parsed).config;
        let Some(node) = config.as_ref().and_then(|config| config.get("include")) else {
            continue;
        };
        for include in includes(node) {
            let expand = |text: &str| {
                let expanded = workspace.expand(text, &site);
                expanded.unwrap_or_else(|_| text.to_owned())
            };
            let own_host = facts.host().map(str::to_owned);
            let (aspect, host, project, name, version) = match &include.ask {
                Ask::Component(address) => {
                    let Some((path, version)) = address.split_once('@') else {
                        continue;
                    };
                    let address = format!("{}@{version}", expand(path));
                    let Some(one) = Component::parse(&address) else {
                        continue;
                    };
                    let host =
                        Some(one.host.to_ascii_lowercase()).filter(|host| !host.contains('$'));
                    let (project, name) = (one.project.to_owned(), one.name.to_owned());
                    let version = Some(version.to_owned());
                    (Aspect::Component, host.or(own_host), project, name, version)
                }
                Ask::Project {
                    project,
                    file: Some(file),
                    reference,
                } => {
                    let project = expand(project).trim_matches('/').to_owned();
                    let file = expand(file).trim_start_matches('/').to_owned();
                    (Aspect::Include, own_host, project, file, reference.clone())
                }
                _ => continue,
            };
            let is_own = facts
                .project()
                .is_some_and(|own| own.eq_ignore_ascii_case(&project));
            if is_own {
                continue;
            }
            let inputs = include.entry.get("inputs").and_then(|node| node.map());
            let inputs = inputs.into_iter().flatten().filter_map(|entry| {
                let value = shown(&entry.key, entry.value.text()?);
                Some((tidy(&entry.key, 100), tidy(&value, 200)))
            });
            let (line, text) = lines(&source, path, include.entry.span);
            found.push(Written {
                aspect,
                host,
                project,
                name,
                version,
                inputs: inputs.collect(),
                path: path.to_owned(),
                line,
                comment: (source.comment_above(include.entry.span.start))
                    .map(|comment| tidy(&comment, 300)),
                text,
            });
        }
    }
    found
}

/// Finds the parts of `facts`, among the repositories of `snapshot`.
pub(crate) fn parts(index: &Index, snapshot: &Snapshot, facts: &Facts, way: Option<&Way>) -> Parts {
    let mut parts = Parts::default();
    let workspace = index.workspace(&facts.root);
    let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
    workspace.set_repos(snapshot.repos());
    let includes = written_includes(&mut workspace, facts);
    from_includes(snapshot, facts, includes, &mut parts);
    if let Some(view) = workspace.view(&facts.root.join(ENTRY)) {
        parts.entry = Some(Place::new(&facts.root.join(ENTRY), None));
        from_pipeline(&workspace, facts, &view, &mut parts);
    }
    drop(workspace);
    from_packages(snapshot, facts, &mut parts);
    from_terraform(snapshot, facts, &mut parts);
    from_images(facts, &mut parts);
    from_versions(facts, way, &mut parts);
    from_files(facts, &mut parts);
    parts
}

fn from_includes(snapshot: &Snapshot, facts: &Facts, includes: Vec<Written>, parts: &mut Parts) {
    let uses = listed(snapshot, facts);
    for one in includes {
        let key = one.key();
        let mut part = Part::new(
            one.aspect,
            &key,
            format!("Uses {}", tidy(&key, MAX_WORDS)),
            "What is improved there reaches this repository with a new version.",
        );
        if parts.find(&part).is_some() {
            continue;
        }
        let last = one.line + one.text.lines().count();
        let usage = uses.iter().find(|(_, raw)| {
            let same = match &raw.target {
                Target::Component { project, name, .. } => {
                    *project == one.project && *name == one.name
                }
                Target::Project { path, .. } => {
                    raw.kind == UseKind::Include && *path == one.project
                }
                _ => false,
            };
            same && raw.path == one.path && (one.line..last).contains(&raw.line)
        });
        if let Some((id, raw)) = usage {
            let judged = judge(snapshot, facts, raw);
            part.moves =
                judged.state == State::Moving || matches!(judged.pin, Pin::Branch | Pin::None);
            part.usage = raw.edit.as_ref().map(|_| id.clone());
        }
        part.place = Some(Place::inside(&facts.root, &one.path, one.line));
        part.version = one.version;
        part.server = one.host;
        part.comment = one.comment;
        part.from = Some(one.project.to_lowercase());
        part.excerpt = Some(Excerpt {
            path: one.path,
            line: one.line,
            text: one.text,
        });
        parts.list.push(part);
    }
}

fn from_gaps(facts: &Facts, view: &View, parts: &mut Parts) {
    let gaps = view.pipeline.gaps.len();
    if !view.pipeline.is_whole() {
        parts.is_open = true;
        parts.unseen.push(match gaps {
            0 => format!(
                "Of {}, an include was read in another version than the one that is named.",
                facts.label()
            ),
            1 => format!(
                "Of {}, one include could not be read, so its pipeline may have more.",
                facts.label()
            ),
            _ => format!(
                "Of {}, {gaps} includes could not be read, so its pipeline may have more.",
                facts.label()
            ),
        });
    }
}

fn from_pipeline(workspace: &Workspace, facts: &Facts, view: &View, parts: &mut Parts) {
    from_gaps(facts, view, parts);
    let mut by_purpose: BTreeMap<Purpose, Part> = BTreeMap::new();
    for (name, _) in view
        .pipeline
        .jobs()
        .filter(|(name, _)| !name.starts_with('.'))
    {
        let Some(job) = view.pipeline.job(name) else {
            continue;
        };
        parts.jobs += 1;
        let node = view.pipeline.without_references(&job.node);
        let definition = view.pipeline.definitions(name).last();
        let file = definition.and_then(|one| view.place(one.key_span.file));
        let other = file.filter(|(site, ..)| site.root != facts.root);
        let from = other.and_then(|(site, ..)| Some(site.repo.as_ref()?.label().to_lowercase()));
        let at = definition.and_then(|one| place(workspace, one.key_span));
        let excerpt = definition.zip(file).and_then(|(one, (_, path, _))| {
            let source = workspace.files.try_get(one.key_span.file)?;
            let mut span = one.key_span;
            span.end = one.value.span.end.max(span.end);
            let (line, text) = lines(source, path, span);
            Some(Excerpt {
                path: path.clone(),
                line,
                text,
            })
        });
        let comment = definition.and_then(|one| {
            let source = workspace.files.try_get(one.key_span.file)?;
            source.comment_above(one.key_span.start)
        });
        let shown = tidy(name, MAX_WORDS);
        // Of a file in Git there is no line to open.
        let origin = match other.filter(|_| at.is_none()) {
            Some((site, ..)) => (site.repo.as_ref()).map_or_else(String::new, |repo| {
                format!(" from {}", tidy(&repo.label(), MAX_WORDS))
            }),
            None => String::new(),
        };
        let found = purposes(name, &node);
        for (purpose, is_seen) in &found {
            let about = purpose.about();
            let aspect = match purpose {
                Purpose::Release | Purpose::Publish => Aspect::Release,
                purpose if purpose.is_check() => Aspect::Check,
                _ => Aspect::Job,
            };
            let mut part = Part::new(
                aspect,
                about.key,
                format!("The job `{shown}`{origin} {}", about.does),
                about.why,
            );
            part.certainty = if *is_seen {
                Certainty::Read
            } else {
                Certainty::Guessed
            };
            part.is_loose = purpose.is_check() && holds_nothing_up(&node);
            part.place.clone_from(&at);
            part.from.clone_from(&from);
            part.comment = comment.as_ref().map(|comment| tidy(comment, 300));
            part.excerpt.clone_from(&excerpt);
            // Of several jobs for one thing the strictest counts, and among those the surest.
            let rank = |part: &Part| (part.is_loose, part.certainty == Certainty::Guessed);
            let known = by_purpose.get(purpose);
            if known.is_none_or(|known| rank(&part) < rank(known)) {
                by_purpose.insert(*purpose, part);
            }
        }
        if found.is_empty() && from.is_none() {
            let mut part = Part::new(
                Aspect::Job,
                name,
                format!("The job `{shown}`"),
                "The template counts it as standard.",
            );
            part.is_unusual = true;
            part.place = at;
            part.excerpt = excerpt;
            parts.list.push(part);
        }
    }
    parts.list.extend(by_purpose.into_values());
    from_stages(workspace, view, parts);
}

fn from_stages(workspace: &Workspace, view: &View, parts: &mut Parts) {
    if let Some(node) = view.pipeline.get("stages").filter(|node| !node.is_null()) {
        let stages: Vec<_> = node
            .items()
            .iter()
            .filter_map(|one| one.text())
            .map(str::to_owned)
            .collect();
        let shown = tidy(&stages.join(", "), MAX_WORDS);
        let mut part = Part::new(
            Aspect::Stages,
            "order",
            format!("Has the stages {shown}"),
            "Shared parts of a pipeline need these stages to be there.",
        );
        part.place = place(workspace, node.span);
        part.list = stages;
        parts.list.push(part);
    }
}

fn from_packages(snapshot: &Snapshot, facts: &Facts, parts: &mut Parts) {
    for one in &facts.published {
        parts.ecosystems.insert(one.ecosystem.word());
    }
    for raw in &facts.uses {
        if let Target::Package { ecosystem, .. } = &raw.target {
            parts.ecosystems.insert(ecosystem.word());
        }
    }
    for (id, raw) in listed(snapshot, facts) {
        let Target::Package { ecosystem, key } = &raw.target else {
            continue;
        };
        let mut part = Part::new(
            Aspect::Package,
            &format!("{}/{key}", ecosystem.word()),
            format!("Uses the package {}", tidy(&raw.name, MAX_WORDS)),
            "It does what every repository would otherwise write itself.",
        );
        if parts.find(&part).is_some() {
            continue;
        }
        let judged = judge(snapshot, facts, raw);
        part.moves = matches!(judged.pin, Pin::None | Pin::Latest | Pin::Branch);
        part.version.clone_from(&raw.written);
        part.usage = raw.edit.as_ref().map(|_| id);
        part.place = Some(Place::inside(&facts.root, &raw.path, raw.line));
        part.list = vec![ecosystem.word().to_owned()];
        parts.list.push(part);
    }
}

/// What its stacks have in common with those of others: versions, where the state is, and what
/// tells environments apart. Which resources they make is their own business.
fn from_terraform(snapshot: &Snapshot, facts: &Facts, parts: &mut Parts) {
    for (id, raw) in listed(snapshot, facts) {
        let (aspect, server, why) = match (&raw.target, raw.kind) {
            (Target::Module { host, .. }, _) => (
                Aspect::Module,
                Some(host.clone()),
                "What is improved there reaches this repository with a new version.",
            ),
            (Target::Project { host, .. }, UseKind::Module) => (
                Aspect::Module,
                host.clone(),
                "What is improved there reaches this repository with a new version.",
            ),
            (Target::Provider { .. }, _) => (
                Aspect::Provider,
                None,
                "Shared modules need a provider that is recent enough.",
            ),
            _ => continue,
        };
        let what = if aspect == Aspect::Module {
            "module"
        } else {
            "provider"
        };
        let said = format!("Uses the {what} {}", tidy(&raw.name, MAX_WORDS));
        let mut part = Part::new(aspect, &raw.name, said, why);
        if aspect == Aspect::Module {
            let judged = judge(snapshot, facts, raw);
            part.moves = matches!(judged.pin, Pin::None | Pin::Latest | Pin::Branch);
        }
        part.version.clone_from(&raw.written);
        part.server = server;
        part.usage = raw.edit.as_ref().map(|_| id);
        part.place = Some(Place::inside(&facts.root, &raw.path, raw.line));
        let number = |part: &Part| part.version.as_deref().and_then(number_of);
        let known = parts.list.iter().position(|one| {
            one.aspect == aspect && one.name == part.name && one.server == part.server
        });
        // Of several stacks the one that is furthest behind counts.
        match known {
            Some(at) if number(&part) < number(&parts.list[at]) && number(&part).is_some() => {
                parts.list[at] = part;
            }
            Some(_) => {}
            None => parts.list.push(part),
        }
    }
    let stacks: Vec<_> = terraform::stacks(facts).collect();
    parts.stacks = stacks.len();
    let mut kinds = BTreeSet::new();
    let mut place = None;
    for backend in stacks
        .iter()
        .filter_map(|unit| unit.module.backend.as_ref())
    {
        kinds.insert(tidy(&backend.keeps.kind, 60));
        place = place.or(Some(&backend.at));
    }
    if let Some(at) = place {
        let kinds: Vec<_> = kinds.into_iter().collect();
        let mut part = Part::new(
            Aspect::Backend,
            "kind",
            format!("Keeps its state in {}", kinds.join(", ")),
            "Everybody works with the same state, and two cannot change it at once.",
        );
        part.place = Some(Place::inside(&facts.root, &at.path, at.line));
        part.list = kinds;
        parts.list.push(part);
    }
    let environments = || stacks.iter().flat_map(|unit| &unit.environments);
    let ways: BTreeSet<_> = environments().map(|one| one.by).collect();
    if !ways.is_empty() {
        let ways: Vec<_> = ways.into_iter().map(told_apart).collect();
        let mut part = Part::new(
            Aspect::Environments,
            "layout",
            format!("Tells environments apart by {}", ways.join(" and ")),
            "Who knows one repository knows where to change something for one environment.",
        );
        part.place = environments()
            .find_map(|one| one.at.as_ref())
            .map(|at| Place::inside(&facts.root, &at.path, at.line));
        if !environments().all(|one| one.is_read) {
            part.certainty = Certainty::Guessed;
        }
        part.list = ways.into_iter().map(str::to_owned).collect();
        parts.list.push(part);
    }
}

fn told_apart(by: By) -> &'static str {
    match by {
        By::Folder => "a folder for each",
        By::Variables => "files of variables",
        By::Workspace => "workspaces",
        By::Backend => "settings of the backend",
    }
}

/// The version in a text such as `~> 3.90`.
fn number_of(text: &str) -> Option<Version> {
    let bare = text.trim_start_matches(['^', '~', '=', '>', ' ']);
    Version::of_tag(bare).map(|(_, version)| version)
}

/// Images by their address, each with the lowest version that is used of it.
fn from_images(facts: &Facts, parts: &mut Parts) {
    let mut lowest: BTreeMap<&str, (Version, &crate::uses::Raw)> = BTreeMap::new();
    for raw in &facts.uses {
        let (Target::Image { address }, Some(tag)) = (&raw.target, &raw.written) else {
            continue;
        };
        let version = Version::parse(tag).filter(|_| !tag.contains(['$', '@']));
        let Some(version) = version else { continue };
        let known = lowest.get(address.as_str());
        if known.is_none_or(|(known, _)| version < *known) {
            lowest.insert(address, (version, raw));
        }
    }
    for (address, (version, raw)) in lowest {
        let mut part = Part::new(
            Aspect::Image,
            address,
            format!(
                "Uses the image {}:{}",
                tidy(&raw.name, MAX_WORDS),
                version.tag
            ),
            "Fixes in the image reach this repository.",
        );
        part.version = Some(version.tag);
        part.place = Some(Place::inside(&facts.root, &raw.path, raw.line));
        parts.list.push(part);
    }
}

fn from_versions(facts: &Facts, way: Option<&Way>, parts: &mut Parts) {
    if let Some(version) = facts.version() {
        let mut part = Part::new(
            Aspect::Versions,
            "tags",
            format!("Has version tags, the newest is {}", tidy(&version.tag, 60)),
            "Others can hold on to a version, and see what changed between two.",
        );
        part.version = Some(version.tag.clone());
        // `1.2.0`, `v1.2.0` and `sdk/1.2.0` are three ways to write one.
        let before = version.tag.len() - version.bare().len();
        let before = &version.tag[..before];
        let form = if facts.versions.is_empty() {
            "name/1.2.3"
        } else if before.starts_with('v') {
            "v1.2.3"
        } else {
            "1.2.3"
        };
        part.list = vec![form.to_owned()];
        parts.list.push(part);
    }
    if let Some(way) = way {
        let mut part = Part::new(
            Aspect::Branches,
            "way",
            format!(
                "Changes travel over {}",
                tidy(&way.stages.join(", "), MAX_WORDS)
            ),
            "Who knows one repository knows how to get a change into all of them.",
        );
        part.certainty = way.certainty;
        part.list.clone_from(&way.stages);
        parts.list.push(part);
    }
}

/// A file or folder many repositories have, under one of several names.
struct Usual {
    name: &'static str,
    also: &'static [&'static str],
    why: &'static str,
    /// Its text helps whoever has to write one.
    is_quoted: bool,
}

const fn usual(
    name: &'static str,
    also: &'static [&'static str],
    is_quoted: bool,
    why: &'static str,
) -> Usual {
    Usual {
        name,
        also,
        why,
        is_quoted,
    }
}

const FILES: [Usual; 12] = [
    usual(
        "README",
        &["README.md", "README.rst", "README.txt", "readme.md"],
        false,
        "Who opens the repository learns what it is.",
    ),
    usual(
        "CODEOWNERS",
        &[".gitlab/CODEOWNERS", "docs/CODEOWNERS"],
        true,
        "GitLab asks the right people for a review.",
    ),
    usual(
        "CHANGELOG",
        &["CHANGELOG.md", "CHANGELOG.rst"],
        false,
        "Others see what a new version changes for them.",
    ),
    usual(
        "LICENSE",
        &["LICENSE.md", "LICENSE.txt", "COPYING"],
        false,
        "It is clear who may use it.",
    ),
    usual(
        "CONTRIBUTING",
        &["CONTRIBUTING.md"],
        true,
        "Others know how to hand in a change.",
    ),
    usual(
        "SECURITY",
        &["SECURITY.md"],
        true,
        "Who finds a hole knows whom to tell.",
    ),
    usual(
        "AGENTS.md",
        &["CLAUDE.md"],
        false,
        "An agent keeps to the rules of the repository.",
    ),
    usual(
        ".gitignore",
        &[],
        true,
        "Results of a build are not committed by mistake.",
    ),
    usual(
        ".gitattributes",
        &[],
        true,
        "Line endings are the same on every system.",
    ),
    usual(
        ".dockerignore",
        &[],
        true,
        "Nothing ends up in the image that does not belong there.",
    ),
    usual(
        "Dockerfile",
        &["Containerfile"],
        true,
        "It is delivered as an image, like the others.",
    ),
    usual(
        ".gitlab/merge_request_templates",
        &[],
        false,
        "A merge request says what a reviewer needs.",
    ),
];

const FOLDERS: [Usual; 9] = [
    usual("src", &[], false, "Code is where everybody looks for it."),
    usual(
        "tests",
        &["test"],
        false,
        "Tests are where everybody looks for them.",
    ),
    usual("docs", &["doc"], false, "Longer texts have a place."),
    usual(
        "deploy",
        &["deployment", "chart", "charts", "helm", "k8s"],
        false,
        "What it takes to deliver it lies beside the code.",
    ),
    usual(
        "templates",
        &[],
        false,
        "GitLab finds components only there.",
    ),
    usual(
        "modules",
        &[],
        false,
        "Parts that are used more than once are kept apart.",
    ),
    usual(
        "environments",
        &["envs"],
        false,
        "Every system has its own values.",
    ),
    usual("examples", &[], false, "Others see how to use it."),
    usual(
        "migrations",
        &[],
        false,
        "Changes to the database are kept with the code.",
    ),
];

fn from_files(facts: &Facts, parts: &mut Parts) {
    let entries = fs::read_dir(&facts.root).into_iter().flatten().flatten();
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for entry in entries.take(MAX_ENTRIES) {
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.file_type() {
            Ok(about) if about.is_dir() => folders.push(name),
            Ok(about) if about.is_file() => files.push(name),
            // A link may lead anywhere.
            _ => {}
        }
    }
    files.sort();
    folders.sort();
    let read = |path: &str| read_text(&join(&facts.root, path), MAX_BYTES);
    let quoted = |path: &str, text: &str| Excerpt {
        path: path.to_owned(),
        line: 1,
        text: without_secrets(path, text),
    };
    let manifest = |name: &str| read(name).filter(|_| files.iter().any(|file| file == name));
    let (pyproject, package) = (manifest("pyproject.toml"), manifest("package.json"));
    for tool in TOOLS {
        let own = tool.file(&files).map(|name| {
            let text = read(name).unwrap_or_default();
            (
                name.as_str(),
                settings(name, &text),
                Some(quoted(name, &text)),
            )
        });
        let inside = |name: &'static str, found: Option<Settings>| {
            let settings = found?;
            let excerpt = in_words(&settings).map(|text| Excerpt {
                path: name.to_owned(),
                line: settings.values().map(|(_, line)| *line).min().unwrap_or(1),
                text,
            });
            Some((name, Some(settings), excerpt))
        };
        let python = || inside("pyproject.toml", tool.in_pyproject(pyproject.as_ref()?));
        let node = || inside("package.json", tool.in_package(package.as_ref()?));
        if let Some((path, settings, excerpt)) = own.or_else(python).or_else(node) {
            parts
                .list
                .push(set_up(facts, tool, path, settings, excerpt));
        }
    }
    for one in &FILES {
        let names = std::iter::once(&one.name).chain(one.also);
        let is_there = |name: &&&str| {
            let at_top = files.iter().any(|file| file == **name);
            at_top || name.contains('/') && is_plain(&facts.root, name)
        };
        if let Some(name) = names.into_iter().find(is_there) {
            let mut part = Part::new(Aspect::File, one.name, format!("Has {name}"), one.why);
            part.place = Some(Place::new(&join(&facts.root, name), None));
            let text = one.is_quoted.then(|| read(name)).flatten();
            part.excerpt = text.map(|text| quoted(name, &text));
            parts.list.push(part);
        }
    }
    for folder in folders.iter().filter(|name| !name.starts_with('.')) {
        let known =
            (FOLDERS.iter()).find(|one| one.name == folder || one.also.contains(&folder.as_str()));
        let name = known.map_or(folder.as_str(), |one| one.name);
        let why = known.map_or("The template counts it as standard.", |one| one.why);
        let said = format!("Has the folder {}", tidy(folder, MAX_WORDS));
        let mut part = Part::new(Aspect::Folder, name, said, why);
        part.is_unusual = known.is_none();
        part.place = Some(Place::new(&facts.root.join(folder), None));
        parts.list.push(part);
    }
}

/// Whether `path` is a file or folder and no link on the way to one.
fn is_plain(root: &Path, path: &str) -> bool {
    let mut at = root.to_owned();
    path.split('/').all(|part| {
        at.push(part);
        fs::symlink_metadata(&at).is_ok_and(|about| !about.file_type().is_symlink())
    })
}

fn in_words(settings: &Settings) -> Option<String> {
    let lines = settings
        .iter()
        .map(|(name, (value, _))| format!("{name} = {value}"));
    let text = lines.collect::<Vec<_>>().join("\n");
    (!text.is_empty()).then_some(text)
}

fn set_up(
    facts: &Facts,
    tool: &Tool,
    path: &str,
    settings: Option<Settings>,
    excerpt: Option<Excerpt>,
) -> Part {
    let mut part = Part::new(
        Aspect::Tool,
        tool.key,
        format!("{} is set up in {path}", tool.name),
        tool.why,
    );
    let line = settings.as_ref().and_then(|settings| {
        let lines = settings.values().map(|(_, line)| *line);
        lines.min()
    });
    part.place = Some(Place::new(&join(&facts.root, path), line));
    if tool.key.ends_with("-version") {
        let version = settings
            .as_ref()
            .and_then(|settings| settings.get("version"));
        part.version = version.map(|(version, _)| version.clone());
    }
    part.settings = settings;
    part.excerpt = excerpt;
    part
}

/// Whether a repository has packages of this kind at all.
pub(crate) fn has_manifest(root: &Path, ecosystem: Ecosystem) -> bool {
    let names: &[&str] = match ecosystem {
        Ecosystem::Npm => &["package.json"],
        Ecosystem::Python => &["pyproject.toml", "requirements.txt"],
    };
    names.iter().any(|name| is_plain(root, name))
}
