//! How the jobs of a repository take part in its map: where each comes from, which image it
//! runs in, what it builds and where it delivers.
//!
//! Read from the pipeline as it is put together, so a job that a component brings counts like
//! one written here. What no file says in so many words is `Guessed`.

use crate::built::{fetched, made, only_plans, script};
use crate::environment::Environment;
use crate::facts::{component_name, image_use, project_id, Facts};
use crate::index::Index;
use crate::jobs::{purposes, Purpose};
use crate::map::{Builder, EdgeKind};
use crate::model::{tidy, Certainty, Place};
use crate::pipeline::{artifacts, inherited, needs, place, Replacements};
use crate::terraform::{stacks, unit_id};
use crate::uses::{Raw, Target, UseKind};
use codevello_gitlab::include::{Site, Workspace};
use codevello_gitlab::view::{redacted, View, ENTRY};
use codevello_gitlab::yaml::Node;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::{Arc, PoisonError};

const MAX_JOBS: usize = 200;
const MAX_LINKS: usize = 40;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Works {
    /// The file the pipeline starts with. Without one there are no jobs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Place>,
    pub stages: Vec<WorksStage>,
    /// An include could not be read, so there may be more jobs, and more that they use.
    pub incomplete: bool,
    /// There are more jobs than are told.
    pub cut: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorksStage {
    pub name: String,
    pub jobs: Vec<WorksJob>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorksJob {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// What it is for, as `runs tests`.
    pub does: Vec<String>,
    /// `Guessed` if only its name says what it is for.
    pub certainty: Certainty,
    /// Somebody has to start it.
    pub manual: bool,
    pub needs: Vec<String>,
    /// What it hands on that is no image.
    pub artifacts: Vec<String>,
    /// Where it delivers to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// The environment it only plans for: it names it, and what it runs changes nothing there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plans: Option<String>,
    pub links: Vec<Link>,
}

/// What a job has to do with something on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// It, or a job it extends, is written in the files of a component or of another repository.
    From,
    /// It runs in the image.
    Image,
    /// The image runs beside it as a service.
    Service,
    /// The image it builds starts from this one.
    Base,
    Builds,
    Pushes,
    /// It fetches the package.
    Installs,
    /// It delivers to what the stack looks after.
    Deploys,
    /// It shows what would change in what the stack looks after, and changes nothing.
    Plans,
    /// It starts a pipeline in the repository.
    Starts,
}

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    /// The id of a node of the map.
    pub to: String,
    pub how: How,
    /// The version or tag, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Jobs here cannot reach it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    pub certainty: Certainty,
}

/// What reading the jobs of one pipeline needs.
struct Reading<'a> {
    workspace: &'a Workspace,
    view: &'a View,
    own: &'a Facts,
    environment: &'a Environment,
    fixes: Replacements<'a>,
    /// The images Dockerfiles start from.
    bases: Vec<&'a Raw>,
}

impl Builder<'_> {
    /// The jobs of the repository the map is of, with the nodes and edges that only they show.
    pub(crate) fn works(&mut self, index: &Index, environment: &Environment) -> Works {
        let snapshot = self.snapshot;
        let own: &Facts = &snapshot.own;
        let workspace = index.workspace(&own.root);
        let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
        workspace.set_repos(snapshot.repos());
        let path = own.root.join(ENTRY);
        let Some(view) = workspace.view(&path) else {
            return Works::default();
        };
        let reading = Reading {
            workspace: &workspace,
            view: &view,
            own,
            environment,
            fixes: Replacements::new(snapshot, environment),
            bases: (own.uses.iter())
                .filter(|raw| raw.kind == UseKind::Image && !is_yaml(&raw.path))
                .collect(),
        };
        let mut stages: Vec<WorksStage> = (view.pipeline.stages().into_iter())
            .map(|name| WorksStage {
                name,
                jobs: Vec::new(),
            })
            .collect();
        let names: Vec<&str> = (view.pipeline.jobs())
            .map(|(name, _)| name)
            .filter(|name| !name.starts_with('.'))
            .collect();
        for name in names.iter().take(MAX_JOBS) {
            let Some(job) = view.pipeline.job(name) else {
                continue;
            };
            let node = view.pipeline.without_references(&job.node);
            let stage = node.get("stage").and_then(|node| node.text());
            let stage = stage.unwrap_or("test").to_owned();
            let shown = self.job(&reading, name, &job.bases, &node);
            match stages.iter_mut().find(|known| known.name == stage) {
                Some(known) => known.jobs.push(shown),
                None => stages.push(WorksStage {
                    name: stage,
                    jobs: vec![shown],
                }),
            }
        }
        stages.retain(|stage| !stage.jobs.is_empty());
        Works {
            entry: Some(Place::new(&path, None)),
            stages,
            incomplete: !view.pipeline.is_whole(),
            cut: names.len() > MAX_JOBS,
        }
    }

    fn job(
        &mut self,
        reading: &Reading,
        name: &str,
        bases: &[String],
        node: &Arc<Node>,
    ) -> WorksJob {
        let view = reading.view;
        let key = view.pipeline.definitions(name).last();
        let found = purposes(name, node);
        let is_seen = found.is_empty() || found.iter().any(|(_, is_seen)| *is_seen);
        let rules = node.get("rules").map(Node::items).unwrap_or_default();
        let word = |node: &Node| node.get("when").and_then(|node| node.text()) == Some("manual");
        let environment = node.get("environment").filter(|node| !node.is_null());
        let ends = environment.and_then(|node| node.get("action")?.text());
        let environment = environment
            .filter(|_| !matches!(ends, Some("stop" | "prepare" | "verify" | "access")))
            .and_then(|node| node.get("name").unwrap_or(node).text())
            .map(|text| tidy(text, 100));
        let mut links = self.origins(reading, name, bases);
        let is_trigger = node.get("trigger").is_some();
        if !is_trigger {
            links.extend(self.runs_in(reading, name, node));
        }
        let before = inherited(&view.pipeline, node, "before_script");
        let run = script(before, node);
        links.extend(self.makes(reading, &run));
        links.extend(self.fetches(reading.own, &run));
        // A plan names the environment it is for and brings nothing there.
        let is_plan = environment.is_some() && only_plans(&run);
        if let Some(name) = &environment {
            let how = if is_plan { How::Plans } else { How::Deploys };
            links.extend(stacks_for(reading.own, name, how));
        }
        let (environment, plans) = if is_plan {
            (None, environment)
        } else {
            (environment, None)
        };
        let mut does: Vec<String> = (found.iter())
            .filter(|(purpose, _)| !(is_plan && *purpose == Purpose::Deploy))
            .map(|(purpose, _)| purpose.about().does.to_owned())
            .collect();
        if is_plan {
            does.push("plans what would change".to_owned());
        }
        links.extend(self.starts(reading, node));
        let mut seen = HashSet::new();
        links.retain(|link| seen.insert((link.to.clone(), link.how)));
        links.truncate(MAX_LINKS);
        WorksJob {
            name: name.to_owned(),
            place: key.and_then(|key| place(reading.workspace, key.key_span)),
            does,
            certainty: if is_seen {
                Certainty::Read
            } else {
                Certainty::Guessed
            },
            manual: word(node) || rules.iter().any(|rule| word(rule)),
            needs: needs(node),
            artifacts: artifacts(node),
            environment,
            plans,
            links,
        }
    }

    /// The components and repositories whose files the job, or one it extends, is written in.
    fn origins(&self, reading: &Reading, name: &str, bases: &[String]) -> Vec<Link> {
        let view = reading.view;
        let names = std::iter::once(name).chain(bases.iter().map(String::as_str));
        let written = names.flat_map(|name| view.pipeline.definitions(name));
        let mut links = Vec::new();
        for definition in written {
            let span = definition.key_span;
            let Some((site, path, _)) = view.place(span.file) else {
                continue;
            };
            if site.root == view.site.root {
                continue;
            }
            if let Some(to) = self.origin(site, path) {
                links.push(Link {
                    to,
                    how: How::From,
                    label: None,
                    blocked: None,
                    place: place(reading.workspace, span),
                    certainty: Certainty::Read,
                });
            }
        }
        links
    }

    /// The node for a file of another repository: the component it defines, or else the
    /// repository, if the map has either.
    fn origin(&self, site: &Site, path: &str) -> Option<String> {
        let repo = site.repo.as_ref()?;
        let project = repo.project()?;
        let component = component_name(path).and_then(|name| {
            let end = format!("/{}/{name}", project.to_ascii_lowercase());
            let mut ids = self.nodes.keys();
            ids.find(|id| id.starts_with("component:") && id.ends_with(&end))
        });
        let repository = || {
            let found = self.snapshot.project(repo.host(), project);
            let id = found.map_or_else(|| project_id(repo.host(), project), |facts| facts.id());
            self.nodes.contains_key(&id).then_some(id)
        };
        component.cloned().or_else(repository)
    }

    /// The image a job runs in and those beside it, with what stands in their way.
    fn runs_in(&mut self, reading: &Reading, name: &str, node: &Arc<Node>) -> Vec<Link> {
        let pipeline = &reading.view.pipeline;
        let named = |node: &'_ Arc<Node>| Arc::clone(node.get("name").unwrap_or(node));
        let image = inherited(pipeline, node, "image").map(named);
        let services = inherited(pipeline, node, "services");
        let services = services.map(Node::items).unwrap_or_default();
        let services = services.into_iter().map(named);
        let all = (image.into_iter().map(|node| (How::Image, node)))
            .chain(services.map(|node| (How::Service, node)));
        let mut links = Vec::new();
        for (how, written) in all {
            let Some(text) = written.text().filter(|text| !text.is_empty()) else {
                continue;
            };
            // Somebody may have put a password into an address.
            if redacted(text) != text {
                continue;
            }
            let raw = image_use(text, None, "");
            let Target::Image { address } = &raw.target else {
                continue;
            };
            let (to, _) = self.image(reading.own, &raw.name, address);
            let at = place(reading.workspace, written.span);
            let is_blocked = reading.environment.rules.forbids_image(text);
            let label = raw.written.as_deref().map(|tag| tidy(tag, 80));
            // One that a component brings is not among the uses the files here name.
            let from = reading.own.id();
            let kind = EdgeKind::Image;
            let edge = self.edge(&from, &to, kind, label.clone(), at.clone(), Certainty::Read);
            if is_blocked {
                edge.blocked = Some(true);
                let finding = reading.fixes.finding(name, text, at.clone());
                self.remark(&to, finding);
            }
            links.push(Link {
                to,
                how,
                label,
                blocked: is_blocked.then_some(true),
                place: at,
                certainty: Certainty::Read,
            });
        }
        links
    }

    /// The images the commands of a job build and push, and what a build starts from.
    fn makes(&mut self, reading: &Reading, run: &[&str]) -> Vec<Link> {
        let own = reading.own;
        let mut links = Vec::new();
        for one in made(run) {
            if redacted(&one.image) != one.image {
                continue;
            }
            let raw = image_use(&one.image, None, "");
            let Target::Image { address } = &raw.target else {
                continue;
            };
            let (to, is_sure) = self.image(own, &raw.name, address);
            let certainty = if is_sure {
                Certainty::Read
            } else {
                Certainty::Guessed
            };
            let label = raw.written.as_deref().map(|tag| tidy(tag, 80));
            let kind = EdgeKind::Publishes;
            self.edge(&own.id(), &to, kind, label.clone(), None, certainty);
            let steps = [(How::Builds, one.is_built), (How::Pushes, one.is_pushed)];
            for (how, _) in steps.into_iter().filter(|(_, is_done)| *is_done) {
                links.push(Link {
                    to: to.clone(),
                    how,
                    label: label.clone(),
                    blocked: None,
                    place: None,
                    certainty,
                });
            }
            if one.is_built {
                links.extend(self.starts_from(reading, one.dockerfile.as_deref()));
            }
        }
        links
    }

    /// The images of the Dockerfile a build reads. Which file that is depends on where the
    /// command runs, so it stays a guess; with one Dockerfile in all, it is that one.
    fn starts_from(&mut self, reading: &Reading, dockerfile: Option<&str>) -> Vec<Link> {
        let named = |raw: &&&Raw| Some(raw.path.as_str()) == dockerfile;
        let mut bases: Vec<&Raw> = reading.bases.iter().filter(named).copied().collect();
        let files: HashSet<&str> = reading.bases.iter().map(|raw| raw.path.as_str()).collect();
        if bases.is_empty() && files.len() == 1 {
            bases.clone_from(&reading.bases);
        }
        let mut links = Vec::new();
        for raw in bases {
            let Target::Image { address } = &raw.target else {
                continue;
            };
            let (to, _) = self.image(reading.own, &raw.name, address);
            links.push(Link {
                to,
                how: How::Base,
                label: raw.written.as_deref().map(|tag| tidy(tag, 80)),
                blocked: None,
                place: Some(Place::inside(&reading.own.root, &raw.path, raw.line)),
                certainty: Certainty::Guessed,
            });
        }
        links
    }

    /// The packages of the repository that a job fetches: all of a kind, if it runs the program
    /// that installs that kind. Nothing says which of them the job needs.
    fn fetches(&self, own: &Facts, run: &[&str]) -> Vec<Link> {
        let from = own.id();
        let mut links = Vec::new();
        for ecosystem in fetched(run) {
            let start = format!("package:{}:", ecosystem.word());
            let taken = self.edges.values().filter(|edge| {
                edge.from == from && edge.kind == EdgeKind::Package && edge.to.starts_with(&start)
            });
            links.extend(taken.map(|edge| Link {
                to: edge.to.clone(),
                how: How::Installs,
                label: None,
                blocked: None,
                place: None,
                certainty: Certainty::Guessed,
            }));
        }
        links
    }

    /// The repository a job starts a pipeline in, if the map has it.
    fn starts(&self, reading: &Reading, node: &Node) -> Option<Link> {
        let trigger = node.get("trigger")?;
        let project = trigger.get("project").unwrap_or(trigger);
        let text = project.text()?;
        let expanded = reading.workspace.expand(text, &reading.view.site);
        let name = expanded.unwrap_or_else(|_| text.to_owned());
        let name = name.trim_matches('/');
        let host = reading.own.host();
        let found = self.snapshot.project(host, name);
        let to = found.map_or_else(|| project_id(host, name), |facts| facts.id());
        self.nodes.contains_key(&to).then(|| Link {
            to,
            how: How::Starts,
            label: None,
            blocked: None,
            place: place(reading.workspace, project.span),
            certainty: Certainty::Read,
        })
    }
}

/// The stacks of the repository that are for the environment a job delivers to or plans for.
/// Only the name joins them, so it is a guess.
fn stacks_for(own: &Facts, environment: &str, how: How) -> Vec<Link> {
    let fits = stacks(own).filter(|unit| {
        let mut names = unit.environments.iter();
        names.any(|one| one.name.eq_ignore_ascii_case(environment))
    });
    fits.map(|unit| Link {
        to: unit_id(own, unit),
        how,
        label: None,
        blocked: None,
        place: None,
        certainty: Certainty::Guessed,
    })
    .collect()
}

fn is_yaml(path: &str) -> bool {
    let extension = std::path::Path::new(path).extension();
    extension.is_some_and(|end| end.eq_ignore_ascii_case("yml") || end.eq_ignore_ascii_case("yaml"))
}
