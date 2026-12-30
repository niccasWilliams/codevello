//! The pipeline of a repository as its files describe it, merged over everything it includes.

use crate::environment::Environment;
use crate::facts::Facts;
use crate::index::{Index, Snapshot};
use crate::model::{sort_findings, tidy, Finding, Place, Severity};
use crate::uses::{listed, Raw, UseKind};
use crate::version::Version;
use codevello_gitlab::check;
use codevello_gitlab::images::{of, registry, DOCKER_HUB};
use codevello_gitlab::include::Workspace;
use codevello_gitlab::pipeline::Pipeline;
use codevello_gitlab::source;
use codevello_gitlab::view::{View, ENTRY};
use codevello_gitlab::yaml::{Node, Span};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError};

const MAX_JOBS: usize = 1_000;
const MAX_FINDINGS: usize = 200;
const MAX_ITEMS: usize = 50;

#[derive(Debug, Clone, Default, Serialize)]
pub struct WrittenPipeline {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Place>,
    pub stages: Vec<Stage>,
    pub findings: Vec<Finding>,
    pub incomplete: bool,
    #[serde(skip)]
    pub(crate) includes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stage {
    pub name: String,
    pub jobs: Vec<WrittenJob>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WrittenJob {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub needs: Vec<String>,
    pub artifacts: Vec<String>,
    pub when: Vec<String>,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

impl WrittenPipeline {
    pub(crate) fn jobs(&self) -> usize {
        self.stages.iter().map(|stage| stage.jobs.len()).sum()
    }
}

/// Puts the pipeline together. Without an entry file there is none.
pub fn pipeline(index: &Index, snapshot: &Snapshot, environment: &Environment) -> WrittenPipeline {
    let own = &snapshot.own;
    let workspace = index.workspace(&own.root);
    let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
    workspace.set_repos(snapshot.repos());
    let path = own.root.join(ENTRY);
    let Some(view) = workspace.view(&path) else {
        return WrittenPipeline::default();
    };
    let mut found: Vec<Finding> = check::check(&mut workspace, &view)
        .into_iter()
        .map(|finding| from_check(&workspace, finding))
        .collect();
    let mut written = WrittenPipeline {
        entry: Some(Place::new(&path, None)),
        incomplete: !view.pipeline.is_whole(),
        includes: view.pipeline.included.len(),
        ..WrittenPipeline::default()
    };
    let mut stages: Vec<Stage> = (view.pipeline.stages().into_iter())
        .map(|name| Stage {
            name,
            jobs: Vec::new(),
        })
        .collect();
    let fixes = Replacements::new(snapshot, environment);
    let names: Vec<String> = (view.pipeline.jobs())
        .map(|(name, _)| name)
        .filter(|name| !name.starts_with('.'))
        .map(str::to_owned)
        .collect();
    written.incomplete |= names.len() > MAX_JOBS;
    for name in names.into_iter().take(MAX_JOBS) {
        let Some(job) = view.pipeline.job(&name) else {
            continue;
        };
        let node = view.pipeline.without_references(&job.node);
        let stage = node.get("stage").and_then(|node| node.text());
        let stage = stage.unwrap_or("test").to_owned();
        let shown = job_of(&workspace, &view, &name, &node, &mut found, &fixes);
        match stages.iter_mut().find(|known| known.name == stage) {
            Some(known) => known.jobs.push(shown),
            None => stages.push(Stage {
                name: stage,
                jobs: vec![shown],
            }),
        }
    }
    let is_declared = view.pipeline.get("stages").is_some();
    stages.retain(|stage| !stage.jobs.is_empty() || is_declared && !stage.name.starts_with('.'));
    written.stages = stages;
    sort_findings(&mut found, MAX_FINDINGS);
    written.findings = found;
    written
}

fn from_check(workspace: &Workspace, finding: check::Finding) -> Finding {
    let severity = match finding.severity {
        check::Severity::Error => Severity::Error,
        check::Severity::Warning => Severity::Warning,
        check::Severity::Note => Severity::Note,
    };
    Finding {
        place: place(workspace, finding.span),
        ..Finding::new(finding.code, severity, finding.message)
    }
}

/// `None` for what was read from a commit: the file on disk may differ from it.
pub(crate) fn place(workspace: &Workspace, span: Span) -> Option<Place> {
    let source = workspace.files.try_get(span.file)?;
    let source::Place::Disk(path) = &source.place else {
        return None;
    };
    Some(Place::new(path, Some(source.position(span.start).line + 1)))
}

fn texts(node: Option<&Arc<Node>>) -> Vec<String> {
    let items = node.map(Node::items).unwrap_or_default();
    let texts = items.iter().filter_map(|item| item.text());
    texts.take(MAX_ITEMS).map(|text| tidy(text, 200)).collect()
}

fn job_of(
    workspace: &Workspace,
    view: &View,
    name: &str,
    node: &Node,
    findings: &mut Vec<Finding>,
    fixes: &Replacements,
) -> WrittenJob {
    let key = view
        .pipeline
        .definitions(name)
        .last()
        .map(|one| one.key_span);
    let origin = key.and_then(|key| view.place(key.file));
    let from = origin
        .filter(|(site, ..)| site.root != view.site.root)
        .and_then(|(site, path, _)| Some(format!("{} {path}", site.repo.as_ref()?.label())));
    let place = key.and_then(|key| place(workspace, key));
    let or_default = |keyword: &str| inherited(&view.pipeline, node, keyword);
    let is_trigger = node.get("trigger").is_some();
    let image = or_default("image").filter(|_| !is_trigger);
    let image = image.map(|node| node.get("name").unwrap_or(node));
    let mut images: Vec<(&str, &Node)> = of(node);
    if let Some(node) = image {
        images.extend(node.text().map(|text| (text, &**node)));
    }
    for (image, written) in images.into_iter().filter(|_| !is_trigger) {
        if fixes.environment.rules.forbids_image(image) {
            let place = self::place(workspace, written.span).or_else(|| place.clone());
            findings.push(fixes.finding(name, image, place));
        }
    }
    let environment = node.get("environment");
    let environment = environment.and_then(|node| node.get("name").unwrap_or(node).text());
    WrittenJob {
        name: name.to_owned(),
        place,
        from,
        image: image
            .and_then(|node| node.text())
            .map(|text| tidy(text, 300)),
        needs: needs(node),
        artifacts: artifacts(node),
        when: crate::when::when(node),
        tags: texts(or_default("tags")),
        environment: environment.map(|text| tidy(text, 100)),
    }
}

/// What holds for a job under `keyword`: its own word, or the one for all jobs unless it cuts
/// itself off from that with `inherit`.
pub(crate) fn inherited<'a>(
    pipeline: &'a Pipeline,
    node: &'a Node,
    keyword: &str,
) -> Option<&'a Arc<Node>> {
    // `inherit: default: false` and lists of keywords cut a job off from these.
    let inherits = || {
        let inherit = node.get("inherit").and_then(|node| node.get("default"));
        inherit.is_none_or(|node| match node.seq() {
            Some(items) => items.iter().any(|item| item.text() == Some(keyword)),
            None => node.text() != Some("false"),
        })
    };
    // Written at the top of a file, these three hold for all jobs as well.
    let is_global = ["image", "services", "before_script"].contains(&keyword);
    node.get(keyword).or_else(|| {
        let defaults = pipeline.get("default");
        let default = defaults.and_then(|node| node.get(keyword));
        default
            .or_else(|| pipeline.get(keyword).filter(|_| is_global))
            .filter(|_| inherits())
    })
}

pub(crate) fn needs(node: &Node) -> Vec<String> {
    let items = node.get("needs").map(Node::items).unwrap_or_default();
    let needs = items.iter().take(MAX_ITEMS).filter_map(|item| {
        if let Some(text) = item.text() {
            return Some(text.to_owned());
        }
        let part = |key: &str| item.get(key).and_then(|node| node.text());
        match (part("project"), part("job")) {
            (Some(project), Some(job)) => Some(format!("{project}: {job}")),
            (None, Some(job)) => Some(job.to_owned()),
            _ => None,
        }
    });
    needs.collect()
}

pub(crate) fn artifacts(node: &Node) -> Vec<String> {
    let mut handed_on = Vec::new();
    if let Some(artifacts) = node.get("artifacts") {
        handed_on.extend(texts(artifacts.get("paths")));
        let reports = artifacts.get("reports").and_then(|node| node.map());
        let reports = reports.into_iter().flatten();
        handed_on.extend(reports.map(|entry| format!("{} report", entry.key.replace('_', " "))));
    }
    if node.get("release").is_some() {
        handed_on.push("a release".to_owned());
    }
    handed_on.truncate(MAX_ITEMS);
    handed_on
}

/// Images from elsewhere that can take the place of one that is out of reach.
pub(crate) struct Replacements<'a> {
    environment: &'a Environment,
    /// The images within the rules by the last part of their name, the most used first.
    known: HashMap<String, Vec<(String, String, usize)>>,
    /// The own uses by the whole image, to say what to change.
    ids: HashMap<String, Vec<(String, &'a Raw)>>,
}

impl<'a> Replacements<'a> {
    pub fn new(snapshot: &'a Snapshot, environment: &'a Environment) -> Self {
        let mut counts: HashMap<(String, String), usize> = HashMap::new();
        for facts in &snapshot.all {
            for raw in facts.uses.iter().filter(|raw| raw.kind == UseKind::Image) {
                let Some(tag) = &raw.written else { continue };
                let image = whole_name(raw);
                if !image.contains('$') && !environment.rules.forbids_image(&image) {
                    *counts.entry((raw.name.clone(), tag.clone())).or_default() += 1;
                }
            }
        }
        let mut known: HashMap<String, Vec<_>> = HashMap::new();
        for ((name, tag), count) in counts {
            known
                .entry(last(&name))
                .or_default()
                .push((name, tag, count));
        }
        for images in known.values_mut() {
            images.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| (&a.0, &a.1).cmp(&(&b.0, &b.1))));
        }
        let mut ids: HashMap<String, Vec<_>> = HashMap::new();
        for (id, raw) in listed(snapshot, &snapshot.own) {
            if raw.kind == UseKind::Image {
                ids.entry(whole_name(raw)).or_default().push((id, raw));
            }
        }
        Self {
            environment,
            known,
            ids,
        }
    }

    /// The image others use for the same: the same name, and as much of the version as is
    /// written.
    fn for_image(&self, image: &str) -> Option<String> {
        let end = image.rfind('/').map_or(0, |at| at + 1);
        let (name, tag) = match image[end..].find(':') {
            Some(at) => (&image[..end + at], Some(&image[end + at + 1..])),
            None => (image, None),
        };
        let known = self.known.get(&last(name))?;
        let join = |(name, tag, _): &(String, String, usize)| format!("{name}:{tag}");
        let Some(tag) = tag else {
            return known.first().map(join);
        };
        if let Some(same) = known.iter().find(|(_, other, _)| other == tag) {
            return Some(join(same));
        }
        let numbers = Version::parse(tag)?.numbers;
        let near = known.iter().find(|(_, other, _)| {
            let other = Version::parse(other).map(|version| version.numbers);
            other.is_some_and(|other| other.starts_with(&numbers) || numbers.starts_with(&other))
        });
        near.map(join)
    }

    pub fn finding(&self, job: &str, image: &str, place: Option<Place>) -> Finding {
        let shown = tidy(image, 200);
        let host = registry(image).unwrap_or_default();
        let rules = &self.environment.rules;
        let from = if host == DOCKER_HUB && !image.starts_with(DOCKER_HUB) {
            format!("`{shown}` names no registry, so it comes from Docker Hub (docker.io)")
        } else {
            format!("`{shown}` comes from `{host}`")
        };
        let why = match &rules.registries {
            Some(registries) => {
                let some = registries.iter().take(3).map(|one| format!("`{one}`"));
                format!("allowed here: {}", some.collect::<Vec<_>>().join(", "))
            }
            None => "jobs here have no internet".to_owned(),
        };
        let mut text = format!("The job `{job}` cannot get its image. {from}; {why}.");
        let mut finding = Finding::new("image-not-reachable", Severity::Error, String::new());
        if let Some(other) = self.for_image(image) {
            text = format!("{text} Other repositories use `{other}`.");
            // Only where the image is written in this very repository can it be changed here.
            let line = place.as_ref().and_then(|place| place.line);
            let uses = self.ids.get(image).map(Vec::as_slice).unwrap_or_default();
            let here = uses.iter().find(|(_, raw)| {
                Some(raw.line) == line
                    && place
                        .as_ref()
                        .is_some_and(|place| place.path.replace('\\', "/").ends_with(&raw.path))
            });
            finding.fix = here.map(|(id, _)| {
                json!({
                    "kind": "repo.changeVersion",
                    "use": id,
                    "image": other,
                    "label": format!("Use {other}"),
                })
            });
        } else {
            text = format!("{text} Name one from there, or ask who runs your registry to add it.");
        }
        finding.text = text;
        finding.place = place;
        finding
    }
}

pub(crate) fn whole_name(raw: &Raw) -> String {
    match &raw.written {
        Some(tag) if tag.starts_with("sha256:") => format!("{}@{tag}", raw.name),
        Some(tag) => format!("{}:{tag}", raw.name),
        None => raw.name.clone(),
    }
}

fn last(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase()
}

/// The images of a repository that its rules put out of reach, for the map and the overview.
pub(crate) fn blocked_images<'a>(facts: &'a Facts, environment: &Environment) -> Vec<&'a Raw> {
    let images = facts.uses.iter().filter(|raw| raw.kind == UseKind::Image);
    images
        .filter(|raw| environment.rules.forbids_image(&whole_name(raw)))
        .collect()
}
