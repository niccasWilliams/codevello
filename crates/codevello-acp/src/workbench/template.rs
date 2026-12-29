//! The template of a repository, what it takes to use something here, and the tasks for an agent
//! that come of both. A task is only words: the editor opens a chat with them, and that chat has
//! the rights of any other.

use super::actions::{Care, Prepared, Preview, Step};
use super::repo::{answer, blocking, look, prepared, refusal, INDEX};
use super::{git, say};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::Server;
use codevello_repo::{
    add_include, align, distance, environment, install, kind_from, make_folder, module, new_folder,
    private_rules, private_templates, start, template, Certainty, Distance, Error, ModuleAnswer,
    ModuleKind, RepositoryKind, Snapshot, Task, TemplateAnswer, Wanted, Way, Ways,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

const MAX_TARGETS: usize = 20;

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Asked {
    /// As everywhere in the workbench: from the settings of the user.
    roots: Vec<PathBuf>,
    /// The folder of a repository to take as template instead of the one that holds.
    with: Option<PathBuf>,
    #[serde(rename = "for")]
    kind: Option<String>,
    module: Option<String>,
    file: Option<String>,
    version: Option<String>,
    inputs: BTreeMap<String, String>,
    differences: Option<Vec<String>>,
    targets: Option<Vec<PathBuf>>,
    folder: Option<PathBuf>,
}

impl Asked {
    fn wanted(&self) -> Result<Wanted, RpcError> {
        let module = self.module.clone();
        Ok(Wanted {
            module: module.ok_or_else(|| RpcError::invalid_params("`module` is needed"))?,
            file: self.file.clone(),
            version: self.version.clone(),
        })
    }

    fn kind(&self) -> Result<Option<RepositoryKind>, RpcError> {
        self.kind.as_deref().map(kind_of).transpose()
    }
}

pub(super) fn kind_of(word: &str) -> Result<RepositoryKind, RpcError> {
    let wrong = || RpcError::invalid_params("`for` is a kind of repository, such as `application`");
    kind_from(word).ok_or_else(wrong)
}

#[expect(clippy::needless_pass_by_value, reason = "it is handed to `map_err`")]
fn refused(error: Error) -> RpcError {
    refusal(&error)
}

/// What the user sees of the machine: the repositories, and the folder of their files.
struct Desk {
    server: Arc<Server>,
    asked: Asked,
    config: PathBuf,
}

impl Desk {
    fn new(server: &Arc<Server>, asked: Asked) -> Self {
        Self {
            server: Arc::clone(server),
            config: server.host.paths.user_dir.clone(),
            asked,
        }
    }

    async fn look(&self, root: &Path) -> Result<Arc<Snapshot>, RpcError> {
        let (config, cwd) = (self.config.clone(), root.to_owned());
        let roots = self.asked.roots.clone();
        blocking(move || Ok(Arc::new(look(&cwd, roots, &private_rules(&config))))).await
    }

    async fn template(
        &self,
        snapshot: &Arc<Snapshot>,
        kind: Option<RepositoryKind>,
    ) -> Result<Arc<TemplateAnswer>, RpcError> {
        let (snapshot, config) = (Arc::clone(snapshot), self.config.clone());
        let with = self.asked.with.clone();
        blocking(move || {
            let private = private_templates(&config);
            let found = template(&INDEX, &snapshot, &private, with.as_deref(), kind);
            found.map(Arc::new).map_err(refused)
        })
        .await
    }

    async fn way(&self, root: &Path) -> Option<Way> {
        let (strategy, origin) = git::strategy_with_origin(&self.server, root).await.ok()?;
        Some(Way {
            stages: strategy.stages,
            certainty: match origin {
                codevello_git::Origin::Guessed => Certainty::Guessed,
                _ => Certainty::Stated,
            },
        })
    }

    /// The branch new work starts from.
    async fn base(&self, root: &Path) -> Option<String> {
        let strategy = git::strategy(&self.server, root).await.ok()?;
        Some(strategy.start_from).filter(|branch| !branch.is_empty())
    }

    async fn distance(&self, snapshot: &Arc<Snapshot>) -> Result<Distance, RpcError> {
        let answer = self.template(snapshot, None).await?;
        let there = match answer.root() {
            Some(root) => self.way(root).await,
            None => None,
        };
        let here = self.way(&snapshot.own().root).await;
        let (snapshot, config) = (Arc::clone(snapshot), self.config.clone());
        blocking(move || {
            let private = private_templates(&config);
            let ways = Ways { there, here };
            distance(&INDEX, &snapshot, &private, &answer, &ways).map_err(refused)
        })
        .await
    }

    async fn module(&self, snapshot: &Arc<Snapshot>) -> Result<ModuleAnswer, RpcError> {
        let wanted = self.asked.wanted()?;
        let (snapshot, config) = (Arc::clone(snapshot), self.config.clone());
        blocking(move || {
            let here = environment(&private_rules(&config), snapshot.own());
            module(&INDEX, &snapshot, &here, &wanted).map_err(refused)
        })
        .await
    }
}

/// `repo/template`, `repo/distance` and `repo/module`.
pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    let asked: Asked = params(request)?;
    server.roots.note(root, &asked.roots);
    let desk = Desk::new(server, asked);
    let snapshot = desk.look(root).await?;
    let mut answer = match action {
        "template" => {
            let kind = desk.asked.kind()?;
            answer(&*desk.template(&snapshot, kind).await?)?
        }
        "distance" => answer(desk.distance(&snapshot).await?)?,
        _ => answer(desk.module(&snapshot).await?)?,
    };
    server.host.redactor.redact_json(&mut answer);
    Ok(answer)
}

/// How far the repository is from its template, for the model.
pub(super) async fn tell(
    server: &Arc<Server>,
    root: &Path,
    name: Option<&str>,
) -> Result<String, RpcError> {
    let asked = Asked {
        roots: server.roots.of(root),
        ..Asked::default()
    };
    let desk = Desk::new(server, asked);
    let snapshot = desk.look(root).await?;
    let found = desk.distance(&snapshot).await?;
    let text = say::distance(&found, &snapshot.own().root, name);
    Ok(server.host.redactor.redact(&text))
}

/// Prepares one entry in the pipeline file. Where that is not all it takes, an agent can go on.
pub(super) async fn prepare_include(
    server: &Arc<Server>,
    root: &Path,
    request: Value,
) -> Result<Prepared, RpcError> {
    let desk = Desk::new(server, params(request)?);
    let snapshot = desk.look(root).await?;
    let module = desk.module(&snapshot).await?;
    if module.kind == ModuleKind::Terraform {
        let why = "A module of Terraform is no include. An agent calls it, with `repo.install`.";
        return Err(RpcError::refused("invalid_value", why));
    }
    if module.kind == ModuleKind::Package {
        let why = module.why_not.unwrap_or_default();
        return Err(RpcError::refused("invalid_value", why));
    }
    let is_open = module.installed.is_none()
        && (module.kind == ModuleKind::Component || module.file.is_some());
    let plan = add_include(&snapshot, &module).map_err(refused)?;
    let mut prepared = prepared(plan);
    if prepared.preview.blocked.is_some() && is_open {
        prepared.preview.alternative = Some(json!({
            "kind": "repo.install", "label": "Let an agent do it",
            "module": module.id, "file": module.file, "version": module.version,
        }));
    }
    Ok(prepared)
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Install,
    Align,
    Start,
}

/// The tasks of one request, and for which repositories there is none.
#[derive(Default)]
struct Made {
    tasks: Vec<Task>,
    without: Vec<String>,
    warnings: Vec<String>,
    /// The folder to make first.
    folder: Option<PathBuf>,
}

/// Prepares `repo.install`, `repo.align` or `repo.startFromTemplate`. Running it looks again and
/// answers the tasks only if they are word for word the ones that were shown.
pub(super) async fn prepare_tasks(
    server: &Arc<Server>,
    root: &Path,
    kind: &str,
    request: Value,
) -> Result<Prepared, RpcError> {
    let work = match kind {
        "install" => Work::Install,
        "align" => Work::Align,
        _ => Work::Start,
    };
    let asked: Asked = params(request)?;
    let desk = Desk::new(server, asked.clone());
    let made = make(&desk, root, work).await?;
    let preview = preview(&made);
    let (again, root): (Weak<Server>, _) = (Arc::downgrade(server), root.to_owned());
    Ok(Prepared {
        preview,
        run: Box::new(move || {
            Box::pin(async move {
                let gone = || RpcError::failed("The program is about to end.");
                let desk = Desk::new(&again.upgrade().ok_or_else(gone)?, asked);
                let now = make(&desk, &root, work).await?;
                if now.tasks != made.tasks {
                    let why = "What the task says was changed since you looked. Look at it again.";
                    return Err(RpcError::refused("changed", why));
                }
                if let Some(folder) = made.folder {
                    blocking(move || make_folder(&folder).map_err(refused)).await?;
                }
                let text = match made.tasks.len() {
                    1 => "The chat has its task.".to_owned(),
                    count => format!("{count} chats have their tasks."),
                };
                Ok(json!({ "text": text, "tasks": made.tasks }))
            })
        }),
    })
}

async fn make(desk: &Desk, root: &Path, work: Work) -> Result<Made, RpcError> {
    let snapshot = desk.look(root).await?;
    let mut made = Made::default();
    if work == Work::Start {
        let kind = desk.asked.kind()?;
        let folder = desk.asked.folder.clone();
        let folder = folder.ok_or_else(|| RpcError::invalid_params("`folder` is needed"))?;
        let answer = desk.template(&snapshot, kind).await?;
        let (task, folder) = blocking(move || {
            let folder = new_folder(&folder).map_err(refused)?;
            let task = start(&INDEX, &snapshot, &answer, &folder).map_err(refused)?;
            Ok((task, folder))
        })
        .await?;
        made.tasks.push(task);
        made.folder = Some(folder);
    } else {
        for target in targets(desk, &snapshot)? {
            let label = target.own().label();
            match one(desk, &target, work, &mut made.warnings).await {
                Ok(task) => made.tasks.push(task),
                // What is wrong with the request is wrong for all of them.
                Err(error) if error.reason() == Some("blocked") => {
                    made.without.push(format!("{label}: {}", error.message));
                }
                Err(error) => return Err(error),
            }
        }
    }
    for task in &mut made.tasks {
        let redactor = &desk.server.host.redactor;
        task.title = redactor.redact(&task.title);
        task.prompt = redactor.redact(&task.prompt);
    }
    Ok(made)
}

/// The repositories to make a task for, each as if somebody looked from there.
fn targets(desk: &Desk, snapshot: &Arc<Snapshot>) -> Result<Vec<Arc<Snapshot>>, RpcError> {
    let Some(folders) = &desk.asked.targets else {
        return Ok(vec![Arc::clone(snapshot)]);
    };
    if folders.is_empty() || folders.len() > MAX_TARGETS {
        let text = format!("Choose between 1 and {MAX_TARGETS} repositories.");
        return Err(RpcError::refused("invalid_value", text));
    }
    let mut targets: Vec<Arc<Snapshot>> = Vec::new();
    for folder in folders {
        let seen = snapshot.seen_from(folder).ok_or_else(|| {
            let folder = folder.display();
            let text = format!("{folder} is none of the repositories that were found.");
            RpcError::refused("invalid_value", text)
        })?;
        if targets.iter().all(|one| one.own().root != seen.own().root) {
            targets.push(Arc::new(seen));
        }
    }
    Ok(targets)
}

async fn one(
    desk: &Desk,
    target: &Arc<Snapshot>,
    work: Work,
    warnings: &mut Vec<String>,
) -> Result<Task, RpcError> {
    let base = desk.base(&target.own().root).await;
    let base = base.as_deref();
    if work == Work::Align {
        let found = desk.distance(target).await?;
        warnings.extend(found.unseen.iter().map(|text| about(target, text)));
        let ids = desk.asked.differences.as_deref();
        return align(target, &found, ids, base).map_err(refused);
    }
    let found = desk.module(target).await?;
    let task = install(target, &found, &desk.asked.inputs, base).map_err(refused)?;
    let doubts = found.reach.doubts();
    warnings.extend(doubts.map(|text| about(target, text)));
    Ok(task)
}

fn about(target: &Snapshot, text: &str) -> String {
    format!("{}: {text}", target.own().label())
}

fn preview(made: &Made) -> Preview {
    let mut steps = Vec::new();
    if let Some(folder) = &made.folder {
        steps.push(Step {
            text: format!("Create the empty folder {}.", folder.display()),
            detail: None,
        });
    }
    for task in &made.tasks {
        steps.push(Step {
            text: format!("Open a chat with the task: {}", task.title),
            detail: Some(format!("Works in {}", task.cwd)),
        });
    }
    let nothing = made.without.iter().map(|text| Step {
        text: format!("No task for {text}"),
        detail: None,
    });
    steps.extend(nothing);
    steps.push(Step {
        text: "No file is changed yet. The chat has the rights of any other.".to_owned(),
        detail: None,
    });
    let (title, button) = match made.tasks.as_slice() {
        [one] => (one.title.clone(), "Open chat".to_owned()),
        all => {
            let count = all.len();
            (
                format!("{count} tasks for agents"),
                format!("Open {count} chats"),
            )
        }
    };
    let blocked = made.tasks.is_empty().then(|| made.without.join(" "));
    Preview {
        title: if blocked.is_some() {
            "There is nothing to hand over".to_owned()
        } else {
            title
        },
        care: Care::Safe,
        steps,
        warnings: made.warnings.clone(),
        blocked,
        undo: Some(match &made.folder {
            Some(folder) => format!("Close the chat and delete {}.", folder.display()),
            None => "Close the chat.".to_owned(),
        }),
        button,
        confirm: None,
        alternative: None,
        tasks: made.tasks.clone(),
    }
}
