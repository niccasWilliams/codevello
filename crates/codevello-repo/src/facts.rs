//! What the files of one repository say, without looking at any other.

use crate::built::{made, script};
use crate::environment::{is_public_index, read_shared, Shared, Traces};
use crate::files::{find, Kind, Stamps};
use crate::model::{join, tidy, Certainty, RepositoryKind};
use crate::packages::{self, Manifest, Published};
use crate::terraform::{Gathered, Written as Terraform};
use crate::uses::{Edit, Raw, Target, UseKind};
use crate::version::{parts_in, versions_in, Version};
use codevello_gitlab::git::RefKind;
use codevello_gitlab::images::{registry, written, DOCKER_HUB};
use codevello_gitlab::include::{includes, Ask, At, Component, Site, Workspace};
use codevello_gitlab::pipeline::{is_job, parts};
use codevello_gitlab::repos::Repo;
use codevello_gitlab::source::{read_text, Source, MAX_FILE_BYTES};
use codevello_gitlab::view::{looks_like_pipeline, redacted, ENTRY};
use codevello_gitlab::yaml::{Entry, Node, Style, Value};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use url::Url;

const MAX_USES: usize = 2_000;
const MAX_BUILT: usize = 60;

/// Everything read of one repository.
#[derive(Debug)]
pub struct Facts {
    pub root: PathBuf,
    /// `None` for a folder that is no repository.
    pub(crate) repo: Option<Arc<Repo>>,
    pub(crate) stamps: Stamps,
    pub(crate) cut_short: bool,
    pub(crate) kind: RepositoryKind,
    pub(crate) certainty: Certainty,
    pub(crate) description: Option<String>,
    /// The tags that are versions, newest first.
    pub(crate) versions: Vec<Version>,
    /// The same for parts that have versions of their own, such as `sdk/1.2.0`.
    pub(crate) parts: BTreeMap<String, Vec<Version>>,
    pub(crate) components: Vec<String>,
    pub(crate) published: Vec<Published>,
    pub(crate) uses: Vec<Raw>,
    pub(crate) shared: Shared,
    pub(crate) traces: Traces,
    /// The images jobs in its files build or push.
    pub(crate) built: Vec<Built>,
    /// Addresses files are included from that are on the web.
    pub(crate) remote: Vec<(String, String, usize)>,
    /// A file that fixes the versions of packages, and has to follow when one is changed.
    pub(crate) lock_files: Vec<String>,
    pub(crate) terraform: Terraform,
}

/// An image a job in the files of a repository builds or pushes.
#[derive(Debug, Clone)]
pub(crate) struct Built {
    /// Named like an image a job runs in; the line is that of the job.
    pub image: Raw,
    /// The job is written for whoever includes the file: the registry of "the project" is
    /// theirs then.
    pub for_others: bool,
}

/// What is collected on the way through the files.
#[derive(Default)]
struct Scan {
    components: BTreeSet<String>,
    seen: Evidence,
    manifests: Vec<Manifest>,
    uses: Vec<Raw>,
    built: Vec<Built>,
    remote: Vec<(String, String, usize)>,
    indexes: Vec<String>,
    scopes: HashMap<String, String>,
    has_proxy: bool,
    readme: Option<String>,
    lock_files: Vec<String>,
    terraform: Gathered,
}

impl Facts {
    /// Reads the repository or folder at `root` from the files.
    pub fn read(root: &Path) -> Self {
        Self::of(root, Repo::open(root).map(Arc::new))
    }

    pub(crate) fn of(root: &Path, repo: Option<Arc<Repo>>) -> Self {
        let found = find(root, repo.as_deref());
        let mut scan = Scan::default();
        let mut workspace = Workspace::default();
        let site = Site {
            repo: repo.clone(),
            root: root.to_owned(),
            at: At::Working,
        };
        for (path, kind) in &found.files {
            scan.file(&mut workspace, &site, path, *kind);
        }
        let tags = repo.as_ref().map(|repo| repo.git.ref_names(RefKind::Tag));
        let tags = tags.unwrap_or_default();
        let terraform = scan.terraform.read();
        scan.seen.has_infrastructure |= !terraform.tree.units.is_empty();
        scan.seen.has_shared_infrastructure = terraform.is_shared();
        let mut uses = scan.uses;
        let mut published = Vec::new();
        let mut description = None;
        for manifest in scan.manifests {
            uses.extend(manifest.uses);
            published.extend(manifest.published);
            description = description.or(manifest.description);
            scan.indexes.extend(manifest.indexes);
        }
        uses.extend(terraform.uses());
        packages::mark_scopes(&mut uses, &scan.scopes);
        uses.truncate(MAX_USES);
        let seen = Evidence {
            components: scan.components.len(),
            publishes: scan.seen.publishes && !published.is_empty(),
            is_built: published.iter().any(|one| one.is_built),
            ..scan.seen
        };
        let (kind, certainty) = kind_of(&seen);
        for one in &mut published {
            one.is_evident = kind == RepositoryKind::Library || seen.publishes && one.is_built;
        }
        let traces = traces(&uses, &scan.indexes, scan.has_proxy);
        let description = description.or(scan.readme);
        let description = description.map(|text| tidy(&text, 200));
        scan.built.truncate(MAX_BUILT);
        Self {
            root: root.to_owned(),
            repo,
            stamps: found.stamps,
            cut_short: found.cut_short || terraform.cut_short,
            kind,
            certainty,
            description: description.filter(|text| !text.is_empty()),
            versions: versions_in(&tags),
            parts: parts_in(&tags),
            components: scan.components.into_iter().collect(),
            published,
            uses,
            shared: read_shared(root),
            traces,
            built: scan.built,
            remote: scan.remote,
            lock_files: scan.lock_files,
            terraform,
        }
    }

    pub fn kind(&self) -> (RepositoryKind, Certainty) {
        (self.kind, self.certainty)
    }

    /// What to call it.
    pub fn label(&self) -> String {
        let folder = || {
            let name = self.root.file_name().unwrap_or(self.root.as_os_str());
            name.to_string_lossy().into_owned()
        };
        self.repo.as_ref().map_or_else(folder, |repo| repo.label())
    }

    pub(crate) fn project(&self) -> Option<&str> {
        self.repo.as_ref()?.project()
    }

    pub(crate) fn host(&self) -> Option<&str> {
        self.repo.as_ref()?.host()
    }

    /// The same for every checkout of a project.
    pub(crate) fn id(&self) -> String {
        match (self.host(), self.project()) {
            (Some(host), Some(project)) => project_id(Some(host), project),
            _ => format!("repository:{}", self.root.display()),
        }
    }

    /// The newest release, or without any the newest pre-release. Of a repository with several
    /// parts that have versions of their own, none stands for all.
    pub(crate) fn version(&self) -> Option<&Version> {
        let mut versions = &self.versions;
        if versions.is_empty() && self.parts.len() == 1 {
            versions = self.parts.values().next()?;
        }
        let release = versions.iter().find(|version| version.pre.is_none());
        release.or(versions.first())
    }

    /// The versions that count for somebody who takes `name` in the version `written`: those of
    /// the part the tag names, or of the one called like it, or of the whole repository.
    pub(crate) fn versions_of(&self, name: Option<&str>, written: Option<&str>) -> &[Version] {
        // `~latest` too is about the tags of the whole repository.
        let is_whole = written == Some("~latest");
        match written.and_then(Version::of_tag) {
            Some((Some(part), _)) => {
                if let Some(versions) = self.parts.get(&part.to_lowercase()) {
                    return versions;
                }
            }
            whole if (whole.is_some() || is_whole) && !self.versions.is_empty() => {
                return &self.versions;
            }
            _ => {}
        }
        let part = name.and_then(|name| {
            let name = name.to_lowercase();
            // `@group/sdk` and `com.example:sdk` are both called `sdk` in tags.
            let last = name.rsplit(['/', ':']).next().unwrap_or_default();
            let ends = |part: &&String| part.rsplit('/').next() == Some(last);
            let same = self.parts.get(&name);
            same.or_else(|| self.parts.get(self.parts.keys().find(ends)?))
        });
        part.unwrap_or(&self.versions)
    }
}

pub(crate) fn project_id(host: Option<&str>, project: &str) -> String {
    let project = project.to_ascii_lowercase();
    format!("repository:{}/{project}", host.unwrap_or("?"))
}

/// What the files show about the purpose of a repository.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each was seen or not on its own"
)]
struct Evidence {
    components: usize,
    has_inputs: bool,
    has_modules: bool,
    publishes: bool,
    is_built: bool,
    deploys: bool,
    has_docker: bool,
    has_manifest: bool,
    has_infrastructure: bool,
    /// All of it is made for other repositories to call.
    has_shared_infrastructure: bool,
}

/// What a repository is. `Read` only where a file says it in so many words.
fn kind_of(seen: &Evidence) -> (RepositoryKind, Certainty) {
    use Certainty::{Guessed, Read};
    use RepositoryKind::{Application, Component, Infrastructure, Library, Unknown};
    let is_app = seen.has_docker || seen.has_manifest;
    match seen {
        Evidence {
            components: 1..,
            has_inputs: true,
            ..
        } => (Component, Read),
        Evidence {
            publishes: true,
            deploys: false,
            ..
        } => (Library, Read),
        Evidence { deploys: true, .. } if is_app => (Application, Read),
        Evidence {
            components: 1.., ..
        } if !is_app => (Component, Guessed),
        Evidence {
            has_shared_infrastructure: true,
            ..
        } if !is_app => (Library, Guessed),
        Evidence {
            has_infrastructure: true,
            ..
        } if !is_app => (Infrastructure, Read),
        Evidence {
            is_built: true,
            has_docker: false,
            ..
        } => (Library, Guessed),
        _ if is_app || seen.deploys => (Application, Guessed),
        // Files with jobs for others, and nothing of its own to run them on.
        Evidence {
            has_modules: true, ..
        } => (Component, Guessed),
        _ => (Unknown, Guessed),
    }
}

/// The host of an address without what may stand in front of it, which can be a password.
fn host_of(address: &str) -> Option<String> {
    let url = Url::parse(address.trim()).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

fn traces(uses: &[Raw], indexes: &[String], has_proxy: bool) -> Traces {
    let images = uses.iter().filter(|raw| raw.kind == UseKind::Image);
    let registries: BTreeSet<_> = images
        .filter_map(|raw| registry(&raw.name))
        .map(str::to_ascii_lowercase)
        .collect();
    let indexes: BTreeSet<_> = indexes.iter().filter_map(|index| host_of(index)).collect();
    Traces {
        registries: registries.into_iter().collect(),
        indexes: indexes.into_iter().collect(),
        has_proxy,
    }
}

impl Scan {
    fn file(&mut self, workspace: &mut Workspace, site: &Site, path: &str, kind: Kind) {
        let full = join(&site.root, path);
        let at_root = !path.contains('/');
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        let read = || read_text(&full, MAX_FILE_BYTES);
        match kind {
            Kind::Yaml => {
                if let Some(file) = workspace.files.read(&full) {
                    let source = Arc::clone(workspace.files.get(file));
                    if looks_like_pipeline(path, &source) {
                        self.pipeline(workspace, site, path, &source);
                    }
                }
            }
            Kind::PackageJson | Kind::PyProject => {
                self.seen.has_manifest = true;
                let Some(text) = read() else { return };
                self.manifests.push(match kind {
                    Kind::PackageJson => packages::package_json(&text, path),
                    _ => packages::pyproject(&text, path),
                });
            }
            Kind::Requirements => {
                self.seen.has_manifest = true;
                let Some(text) = read() else { return };
                self.manifests.push(packages::requirements(&text, path));
            }
            Kind::NpmConfig | Kind::PipConfig => {
                for (scope, address) in packages::index_settings(&read().unwrap_or_default()) {
                    let is_own = host_of(&address).is_some_and(|host| !is_public_index(&host));
                    if let Some(scope) = scope.filter(|_| is_own) {
                        self.scopes.insert(scope, address.clone());
                    }
                    self.indexes.push(address);
                }
            }
            Kind::Dockerfile => {
                self.seen.has_docker = true;
                let Some(text) = read() else { return };
                self.uses.extend(base_images(&text, path));
            }
            Kind::Terraform(kind) => self.terraform.add(&full, path, kind),
            Kind::Marker => match name.as_str() {
                "readme.md" if at_root => {
                    self.readme = read().and_then(|text| first_paragraph(&text));
                }
                "readme.md" => {}
                _ if name.contains("lock") => self.lock_files.push(path.to_owned()),
                "chart.yaml" | "kustomization.yaml" | "ansible.cfg" => {
                    self.seen.has_infrastructure = true;
                }
                _ => self.seen.has_manifest = true,
            },
        }
    }

    fn pipeline(&mut self, workspace: &Workspace, site: &Site, path: &str, source: &Source) {
        static PUBLISH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?x)\b(?:
                (?:npm|pnpm|yarn(?:\ npm)?|uv|poetry|flit|hatch|pdm|cargo|lerna)\ publish
                | twine\ upload | semantic-release | mvnw?\ [^\n]*\bdeploy | gradlew?\ [^\n]*publish
                | nuget\ push | gem\ push )\b",
            )
            .expect("the pattern is valid")
        });
        static PROXY: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)\bhttps?_proxy["']?\s*[:=]\s*["']?[^\s"']"#)
                .expect("the pattern is valid")
        });
        let parsed = parts(&source.parsed);
        if let Some(name) = component_name(path) {
            self.components.insert(name.to_owned());
            let inputs = parsed.spec.as_ref().and_then(|spec| spec.get("inputs"));
            self.seen.has_inputs |= inputs.is_some();
        }
        self.seen.has_modules |= path != ENTRY;
        for line in source
            .text
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            self.seen.publishes |= PUBLISH.is_match(line);
            self.has_proxy |= PROXY.is_match(line);
        }
        self.terraform.named(path, &source.text);
        let for_others = component_name(path).is_some() || parsed.spec.is_some();
        let mut reader = Reader {
            workspace,
            site,
            path,
            source,
            for_others,
            scan: self,
        };
        let header = parsed.spec.as_ref().and_then(|spec| spec.get("include"));
        if let Some(node) = header {
            reader.includes(node);
        }
        let Some(config) = parsed.config else { return };
        for (image, node) in written(&config) {
            reader.image(image, node);
        }
        for entry in config.map().into_iter().flatten() {
            match entry.key.as_str() {
                "include" => reader.includes(&entry.value),
                "variables" => reader.variables(&entry.value),
                key if is_job(key, &entry.value) => reader.job(entry),
                _ => {}
            }
        }
    }
}

/// The name of the component a file defines.
pub(crate) fn component_name(path: &str) -> Option<&str> {
    let inside = path.strip_prefix("templates/")?;
    match inside.split_once('/') {
        Some((name, "template.yml")) => Some(name),
        Some(_) => None,
        None => inside.strip_suffix(".yml"),
    }
}

/// The first text of a README that is no heading, picture or badge.
fn first_paragraph(text: &str) -> Option<String> {
    let paragraphs = text.split("\n\n").flat_map(|part| part.split("\r\n\r\n"));
    let mut paragraphs = paragraphs.map(|part| {
        let lines = part.lines().map(str::trim);
        let lines: Vec<_> = lines.filter(|line| !line.starts_with('#')).collect();
        lines.join(" ")
    });
    paragraphs.find(|part| {
        part.trim()
            .starts_with(|c: char| c.is_alphanumeric() || c == '`' || c == '*')
    })
}

/// Reads one pipeline file.
struct Reader<'a> {
    workspace: &'a Workspace,
    site: &'a Site,
    path: &'a str,
    source: &'a Source,
    /// The file is made to be included elsewhere.
    for_others: bool,
    scan: &'a mut Scan,
}

impl Reader<'_> {
    fn line(&self, at: usize) -> usize {
        self.source.position(at).line + 1
    }

    fn raw(&self, kind: UseKind, name: String, target: Target, node: &Node) -> Raw {
        Raw {
            kind,
            name,
            target,
            written: None,
            path: self.path.to_owned(),
            line: self.line(node.span.start),
            is_internal: true,
            edit: None,
            whole: None,
            lock: None,
        }
    }

    /// Where `part` stands in the source of `node`, unless it is written with escapes.
    fn find(&self, node: &Node, part: &str) -> Option<std::ops::Range<usize>> {
        let at = node.span.start + self.source.slice(node.span).rfind(part)?;
        Some(at..at + part.len())
    }

    fn expand(&self, text: &str) -> String {
        let expanded = self.workspace.expand(text, self.site);
        expanded.unwrap_or_else(|_| text.to_owned())
    }

    /// Whether `project` is this repository itself, whose version is the commit that runs.
    fn is_own(&self, project: &str) -> bool {
        let own = self.site.repo.as_ref().and_then(|repo| repo.project());
        own.is_some_and(|own| own.eq_ignore_ascii_case(project.trim_matches('/')))
    }

    fn includes(&mut self, node: &Arc<Node>) {
        for entry in node.items() {
            // Several files of one project are one entry with one version.
            let Some(include) = includes(entry).into_iter().next() else {
                continue;
            };
            match include.ask {
                Ask::Component(address) => {
                    let node = entry.get("component").unwrap_or(entry);
                    self.component(&address, node);
                }
                Ask::Project {
                    project, reference, ..
                } => {
                    let project = self.expand(&project).trim_matches('/').to_owned();
                    if self.is_own(&project) {
                        continue;
                    }
                    let target = Target::Project {
                        host: self
                            .site
                            .repo
                            .as_ref()
                            .and_then(|repo| repo.host())
                            .map(str::to_owned),
                        path: project.clone(),
                    };
                    let place = entry.get("project").unwrap_or(entry);
                    let mut raw = self.raw(UseKind::Include, project, target, place);
                    match entry.get("ref").filter(|node| !node.is_null()) {
                        Some(node) => {
                            raw.line = self.line(node.span.start);
                            let is_plain = matches!(&node.value, Value::Scalar(scalar) if scalar.style == Style::Plain);
                            raw.edit = reference.as_deref().and_then(|text| {
                                let range = self.find(node, text)?;
                                Some(Edit {
                                    quote: is_plain,
                                    ..Edit::replace(range)
                                })
                            });
                        }
                        None => raw.edit = self.new_reference(entry),
                    }
                    raw.written = reference;
                    self.scan.uses.push(raw);
                }
                Ask::Remote(address) => {
                    if let Some(host) = host_of(&address) {
                        let line = self.line(entry.span.start);
                        self.scan.remote.push((host, self.path.to_owned(), line));
                    }
                }
                _ => {}
            }
        }
    }

    fn component(&mut self, address: &str, node: &Node) {
        let Some((path, version)) = address.split_once('@') else {
            return;
        };
        let expanded = format!("{}@{version}", self.expand(path));
        let Some(component) = Component::parse(&expanded) else {
            return;
        };
        if self.is_own(component.project) {
            return;
        }
        let target = Target::Component {
            host: component.host.to_ascii_lowercase(),
            project: component.project.to_owned(),
            name: component.name.to_owned(),
        };
        let name = format!("{}/{}", component.project, component.name);
        let mut raw = self.raw(UseKind::Component, name, target, node);
        raw.written = Some(version.to_owned());
        raw.edit = self.find(node, &format!("@{version}")).map(|range| {
            // The `@` stays where it is.
            Edit::replace(range.start + 1..range.end)
        });
        self.scan.uses.push(raw);
    }

    /// Where a `ref` can be added to an entry that has none: on a line of its own under
    /// `project`, or behind it in `{…}`.
    fn new_reference(&self, entry: &Node) -> Option<Edit> {
        let project = entry.map()?.entry("project")?;
        let (key, value) = (project.key_span, project.value.span);
        let after = value.end;
        if self.source.slice(entry.span).starts_with('{') {
            return Some(Edit {
                range: after..after,
                before: ", ref: '".to_owned(),
                after: "'".to_owned(),
                quote: false,
            });
        }
        let (start, line) = self.source.line_at(key.start);
        let end = start + line.len();
        if after > end
            || !line[..key.start - start]
                .chars()
                .all(|c| " -\"'".contains(c))
        {
            return None;
        }
        let is_windows = self.source.text[end..].starts_with("\r\n");
        let line_break = if is_windows { "\r\n" } else { "\n" };
        let indent = " ".repeat(key.start - start);
        Some(Edit {
            range: end..end,
            before: format!("{line_break}{indent}ref: '"),
            after: "'".to_owned(),
            quote: false,
        })
    }

    fn image(&mut self, image: &str, node: &Node) {
        // Somebody may have put a password into an address.
        if redacted(image) != image {
            return;
        }
        let whole = self.find(node, image);
        let mut raw = image_use(image, whole, self.path);
        raw.line = self.line(node.span.start);
        self.scan.uses.push(raw);
    }

    fn variables(&mut self, node: &Node) {
        for entry in node.map().into_iter().flatten() {
            let name = entry.key.to_ascii_uppercase();
            let is_index = name.ends_with("INDEX_URL") || name == "NPM_CONFIG_REGISTRY";
            let value = entry.value.text().filter(|_| is_index);
            // Some take several addresses at once.
            let values = value.unwrap_or_default().split_whitespace();
            self.scan.indexes.extend(values.map(str::to_owned));
        }
    }

    fn job(&mut self, entry: &Entry) {
        let job = &entry.value;
        if let Some(variables) = job.get("variables") {
            self.variables(variables);
        }
        self.scan.seen.deploys |= job.get("environment").is_some_and(|node| !node.is_null());
        let line = self.line(entry.key_span.start);
        for one in made(&script(job.get("before_script"), job)) {
            // Somebody may have put a password into an address.
            if redacted(&one.image) != one.image {
                continue;
            }
            let mut image = image_use(&one.image, None, self.path);
            image.line = line;
            self.scan.built.push(Built {
                image,
                for_others: self.for_others,
            });
        }
        let Some(trigger) = job.get("trigger") else {
            return;
        };
        if let Some(node) = trigger.get("include") {
            self.includes(node);
        }
        let project = trigger.get("project").unwrap_or(trigger);
        let Some(text) = project.text() else { return };
        let name = self.expand(text).trim_matches('/').to_owned();
        let target = Target::Project {
            host: self
                .site
                .repo
                .as_ref()
                .and_then(|repo| repo.host())
                .map(str::to_owned),
            path: name.clone(),
        };
        let mut raw = self.raw(UseKind::Trigger, name, target, project);
        let branch = trigger.get("branch").and_then(|node| node.text());
        raw.written = branch.map(str::to_owned);
        self.scan.uses.push(raw);
    }
}

/// An image in its parts. `whole` is where all of it is written.
pub(crate) fn image_use(image: &str, whole: Option<std::ops::Range<usize>>, path: &str) -> Raw {
    let name_from = image.rfind('/').map_or(0, |at| at + 1);
    let end = image[name_from..]
        .find([':', '@'])
        .map_or(image.len(), |at| name_from + at);
    let (name, version) = image.split_at(end);
    let written = version
        .strip_prefix(':')
        .or_else(|| version.strip_prefix('@'));
    let edit = whole.clone().map(|whole| Edit {
        range: whole.start + end..whole.end,
        before: ":".to_owned(),
        after: String::new(),
        quote: false,
    });
    Raw {
        kind: UseKind::Image,
        name: name.to_owned(),
        target: Target::Image {
            address: image_address(name),
        },
        written: written.map(str::to_owned),
        path: path.to_owned(),
        line: 1,
        is_internal: true,
        // A variable in the name may bring a tag along.
        edit: edit.filter(|_| !name.contains('$')),
        whole,
        lock: None,
    }
}

/// One name for all ways to write the same image: `python` is `docker.io/library/python`.
fn image_address(name: &str) -> String {
    let host = registry(name);
    if host != Some(DOCKER_HUB) {
        return name.to_owned();
    }
    let inside = name.strip_prefix("docker.io/").unwrap_or(name);
    let inside = inside.strip_prefix("library/").unwrap_or(inside);
    format!("{DOCKER_HUB}/{inside}")
}

/// The images a Dockerfile starts from, without its own stages and those a variable names.
fn base_images(text: &str, path: &str) -> Vec<Raw> {
    static FROM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\s*FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?")
            .expect("the pattern is valid")
    });
    let mut stages = BTreeSet::from(["scratch".to_owned()]);
    let mut images = Vec::new();
    let mut at = 0;
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let start = at;
        at += line.len();
        let Some(found) = FROM.captures(line) else {
            continue;
        };
        let Some(image) = found.get(1) else { continue };
        let is_stage = stages.contains(&image.as_str().to_ascii_lowercase());
        stages.extend(found.get(2).map(|name| name.as_str().to_ascii_lowercase()));
        if is_stage || image.as_str().contains('$') || redacted(image.as_str()) != image.as_str() {
            continue;
        }
        let whole = start + image.start()..start + image.end();
        let mut raw = image_use(image.as_str(), Some(whole), path);
        raw.line = number + 1;
        images.push(raw);
    }
    images
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_has_a_name_and_a_version() {
        for (image, name, version, address) in [
            ("python:3.12", "python", Some("3.12"), "docker.io/python"),
            (
                "docker.io/library/python",
                "docker.io/library/python",
                None,
                "docker.io/python",
            ),
            (
                "host.example.com:5000/a/b",
                "host.example.com:5000/a/b",
                None,
                "host.example.com:5000/a/b",
            ),
            (
                "host.example.com:5000/a:1",
                "host.example.com:5000/a",
                Some("1"),
                "host.example.com:5000/a",
            ),
            ("a/b@sha256:12", "a/b", Some("sha256:12"), "docker.io/a/b"),
            (
                "a/b:1@sha256:12",
                "a/b",
                Some("1@sha256:12"),
                "docker.io/a/b",
            ),
        ] {
            let raw = image_use(image, None, "x");
            assert_eq!((raw.name.as_str(), raw.written.as_deref()), (name, version));
            assert_eq!(
                raw.target,
                Target::Image {
                    address: address.to_owned()
                }
            );
        }
    }

    #[test]
    fn a_dockerfile_names_images_but_stages_are_none() {
        let text = "ARG BASE=x\nFROM --platform=linux/amd64 python:3.12 AS Build\r\nRUN true\nFROM build\nFROM $BASE\nfrom registry.example.com/run:1\n";
        let images = base_images(text, "Dockerfile");
        let found: Vec<_> = images
            .iter()
            .map(|raw| (raw.name.as_str(), raw.line))
            .collect();
        assert_eq!(found, [("python", 2), ("registry.example.com/run", 6)]);
        assert_eq!(&text[images[0].whole.clone().unwrap()], "python:3.12");
    }

    #[test]
    fn a_readme_is_described_by_its_first_text() {
        let text = "# Store\n\n[![badge](x)](y)\n\nSells things\nto people.\n\nMore.\n";
        assert_eq!(
            first_paragraph(text).as_deref(),
            Some("Sells things to people.")
        );
    }
}
