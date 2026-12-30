//! What the repository is: its environment, map and versions.

use super::actions::{Care, Prepared, Preview, Step};
use super::{say, template, unknown};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use codevello_git::{guide, Strategy};
use codevello_repo::{
    change_version, consumers, environment, intended_to_share, keep_difference, map, overview,
    pipeline, private_rules, private_templates, rules_from, save_rules, save_template,
    share_profile, templates_to_share, terraform, versions, Also, Certainty, Consumer, Environment,
    Error, Index, Layer, Look, NewVersion, Origin, Plan, PrivateRules, RepositoryKind, Scope,
    Snapshot, Takes, To,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// What was read of the repositories, for as long as the program runs. It is about files of this
/// machine and not about one editor.
pub(super) static INDEX: LazyLock<Index> = LazyLock::new(Index::default);

#[derive(Default, Deserialize)]
struct Asked {
    /// Folders to look for repositories in, from the settings of the user. Without them the
    /// folder the user has rules for, and the one around the repository.
    #[serde(default)]
    roots: Vec<PathBuf>,
    #[serde(default)]
    scope: Option<MapScope>,
    /// For the map of a folder.
    #[serde(default)]
    folder: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum MapScope {
    Repository,
    Folder,
}

#[derive(Deserialize)]
struct NewRules {
    folder: PathBuf,
    rules: Value,
}

#[derive(Deserialize)]
struct Shared {
    /// What holds in the repository, unless the user chose something else.
    rules: Option<Value>,
    /// How changes travel. Absent: what the user chose, if anything. `null`: not part of it.
    #[serde(default, deserialize_with = "present")]
    strategy: Option<Value>,
    /// The templates of the team by kind. Absent: as the file has them. `null`: none.
    #[serde(default, deserialize_with = "present")]
    templates: Option<Value>,
    /// Whether the differences the user declared as intended are part of it.
    #[serde(default)]
    intended: bool,
}

#[derive(Deserialize)]
struct NewTemplate {
    folder: PathBuf,
    #[serde(rename = "for")]
    kind: String,
    /// `null` forgets it.
    #[serde(default, deserialize_with = "present")]
    template: Option<Value>,
}

#[derive(Deserialize)]
struct Declared {
    difference: String,
    reason: Option<String>,
    #[serde(default = "yes")]
    keep: bool,
}

fn yes() -> bool {
    true
}

/// Tells `null` from a field that is not there.
fn present<'a, D: serde::Deserializer<'a>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
}

/// The strategy to share. One that was sent is checked like one that is saved.
async fn shared_strategy(
    host: &Host,
    root: &Path,
    request: &Value,
) -> Result<Option<Value>, RpcError> {
    match params::<Shared>(request.clone())?.strategy {
        Some(Value::Null) => Ok(None),
        Some(sent) => {
            let strategy: Strategy = params(sent)?;
            let checked = strategy.check();
            checked.map_err(|why| RpcError::refused("invalid_value", why))?;
            Ok(Some(json!(strategy)))
        }
        None => {
            let written = super::git::written(host, root).await;
            let own = written.filter(|(_, origin)| *origin == codevello_git::Origin::Private);
            Ok(own.map(|(strategy, _)| json!(strategy)))
        }
    }
}

#[derive(Deserialize)]
struct Changed {
    #[serde(rename = "use")]
    usage: String,
    to: Option<String>,
    /// Another image altogether, in place of `to`.
    image: Option<String>,
}

/// Reads files, and so runs where it holds up nothing else.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, RpcError> + Send + 'static,
) -> Result<T, RpcError> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|_| Err(RpcError::failed("The repository could not be read.")))
}

pub(super) fn refusal(error: &Error) -> RpcError {
    let reason = match error {
        Error::Changed(_) => "changed",
        Error::Invalid(_) => "invalid_value",
        Error::Blocked(_) => "blocked",
        Error::File { .. } => "file",
    };
    RpcError::refused(reason, error.to_string())
}

pub(super) fn answer(value: impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| RpcError::failed(error.to_string()))
}

pub(super) fn look(cwd: &Path, roots: Vec<PathBuf>, private: &PrivateRules) -> Snapshot {
    let folders = roots
        .into_iter()
        .filter(|root| root.is_absolute())
        .collect();
    let cwd = cwd.to_owned();
    INDEX.look(&Look { cwd, folders }, private)
}

fn real_folder(folder: &Path) -> Result<PathBuf, RpcError> {
    let real = Some(folder)
        .filter(|folder| folder.is_absolute())
        .and_then(|folder| dunce::canonicalize(folder).ok())
        .filter(|folder| folder.is_dir());
    real.ok_or_else(|| {
        let text = format!("There is no folder {}.", folder.display());
        RpcError::refused("invalid_value", text)
    })
}

pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    if ["template", "distance", "module"].contains(&action) {
        return template::handle(server, root, action, request).await;
    }
    if action == "pyproject" {
        return super::pyproject::handle(server, root, request).await;
    }
    if ![
        "environment",
        "overview",
        "pipeline",
        "map",
        "versions",
        "terraform",
    ]
    .contains(&action)
    {
        return Err(unknown("repo", action));
    }
    let asked: Asked = params(request)?;
    server.roots.note(root, &asked.roots);
    let (action, cwd) = (action.to_owned(), root.to_owned());
    let config = server.host.paths.user_dir.clone();
    let mut answer = blocking(move || {
        let private = private_rules(&config);
        if action == "map" && asked.scope == Some(MapScope::Folder) {
            let folder = asked.folder.as_deref().map(real_folder).transpose()?;
            let snapshot = match &folder {
                Some(folder) => INDEX.look_below(&cwd, folder),
                None => look(&cwd, asked.roots, &private),
            };
            return answer(map(
                &INDEX,
                &snapshot,
                &private,
                Scope::Folder,
                folder.as_deref(),
            ));
        }
        if action == "environment" {
            // The rules, and beside them what the files name around the jobs they hold for.
            let snapshot = look(&cwd, asked.roots, &private);
            let here = environment(&private, snapshot.own());
            let mut said = answer(&here)?;
            said["around"] = answer(codevello_repo::around(&INDEX, &snapshot, &here))?;
            return Ok(said);
        }
        let snapshot = look(&cwd, asked.roots, &private);
        let here = environment(&private, snapshot.own());
        match action.as_str() {
            "overview" => answer(overview(&INDEX, &snapshot, here)),
            "pipeline" => answer(pipeline(&INDEX, &snapshot, &here)),
            "map" => answer(map(&INDEX, &snapshot, &private, Scope::Repository, None)),
            "terraform" => answer(terraform(&snapshot)),
            _ => answer(versions(&snapshot)),
        }
    })
    .await?;
    server.host.redactor.redact_json(&mut answer);
    Ok(answer)
}

/// Who takes something from a repository, and whether it is made for that.
pub(super) struct Around {
    pub shared: Option<bool>,
    pub looks_shared: bool,
    pub consumers: Vec<Taker>,
}

/// A consumer whose branch may still be called "the default one".
pub(super) struct Taker(pub guide::Consumer, bool);

impl Taker {
    pub fn name_default(&mut self, main: &str) {
        if self.1 {
            self.0.takes = guide::Takes::Branch(main.to_owned());
        }
    }
}

pub(super) async fn around(
    host: &Host,
    root: &Path,
    roots: Vec<PathBuf>,
) -> Result<Around, RpcError> {
    let (config, cwd) = (host.paths.user_dir.clone(), root.to_owned());
    blocking(move || {
        let snapshot = look(&cwd, roots, &private_rules(&config));
        let consumers: Vec<Taker> = consumers(&snapshot).into_iter().map(taker).collect();
        let (kind, certainty) = snapshot.own().kind();
        let is_made_for_others = match kind {
            RepositoryKind::Library | RepositoryKind::Component => Some(true),
            RepositoryKind::Application | RepositoryKind::Infrastructure => Some(false),
            RepositoryKind::Unknown => None,
        };
        let shared = if consumers.is_empty() {
            is_made_for_others.filter(|_| certainty != Certainty::Guessed)
        } else {
            Some(true)
        };
        Ok(Around {
            shared,
            looks_shared: shared.or(is_made_for_others).unwrap_or(false),
            consumers,
        })
    })
    .await
}

fn taker(one: Consumer) -> Taker {
    let Consumer { user, takes } = one;
    let is_default = takes == Takes::DefaultBranch;
    let takes = match takes {
        Takes::Branch(name) => guide::Takes::Branch(name),
        Takes::DefaultBranch => guide::Takes::Branch(String::new()),
        Takes::Releases => guide::Takes::Releases,
        Takes::Fixed => guide::Takes::Fixed,
        Takes::Unknown => guide::Takes::Unknown,
    };
    let consumer = guide::Consumer {
        project: user.project,
        folder: user.folder,
        what: format!("{} {}", user.usage.kind.word(), user.usage.name),
        takes,
        usage: user.usage.id,
    };
    Taker(consumer, is_default)
}

/// The rules for the jobs of the repository at `root`.
pub(super) async fn rules(host: &Host, root: &Path) -> Option<Environment> {
    let (config, cwd) = (host.paths.user_dir.clone(), root.to_owned());
    let rules = blocking(move || Ok(environment(&private_rules(&config), &INDEX.own(&cwd))));
    rules.await.ok()
}

/// The folder of the repository and what the user said about it alone.
pub(super) async fn own_rules(host: &Host, root: &Path) -> Result<(String, Value), RpcError> {
    let (config, cwd) = (host.paths.user_dir.clone(), root.to_owned());
    blocking(move || {
        let facts = INDEX.own(&cwd);
        let folder = facts.root.to_string_lossy().into_owned();
        let layers = environment(&private_rules(&config), &facts).layers;
        let own = |layer: &Layer| layer.origin == Origin::Private && layer.folder == folder;
        let rules = layers.into_iter().find(own).map(|layer| layer.rules);
        Ok((folder, answer(rules.unwrap_or_default())?))
    })
    .await
}

/// One of the views, for the model.
pub(super) async fn tell(
    server: &Arc<Server>,
    root: &Path,
    view: &str,
    name: Option<&str>,
) -> Result<String, RpcError> {
    if view == "template" {
        return template::tell(server, root, name).await;
    }
    let (roots, config) = (server.roots.of(root), server.host.paths.user_dir.clone());
    let (view, cwd, name) = (view.to_owned(), root.to_owned(), name.map(str::to_owned));
    let text = blocking(move || {
        let private = private_rules(&config);
        let snapshot = look(&cwd, roots, &private);
        let here = environment(&private, snapshot.own());
        let (root, name) = (&snapshot.own().root.clone(), name.as_deref());
        Ok(match view.as_str() {
            "overview" => say::overview(&overview(&INDEX, &snapshot, here), root),
            "pipeline" => say::pipeline(&pipeline(&INDEX, &snapshot, &here), root, name),
            "map" => say::map(
                &map(&INDEX, &snapshot, &private, Scope::Repository, None),
                root,
                name,
            ),
            "versions" => say::versions(&versions(&snapshot), root, name),
            "terraform" => say::terraform(&terraform(&snapshot), root, name),
            _ => return Err(RpcError::invalid_params("there is no such `view`")),
        })
    })
    .await?;
    Ok(server.host.redactor.redact(&text))
}

/// Looks at what `kind` would do, without doing it. `kind` comes without the area in front.
pub(super) async fn prepare(
    server: &Arc<Server>,
    root: &Path,
    kind: &str,
    request: Value,
) -> Result<Prepared, RpcError> {
    match kind {
        "addInclude" => return template::prepare_include(server, root, request).await,
        "install" | "align" | "startFromTemplate" => {
            return template::prepare_tasks(server, root, kind, request).await;
        }
        _ => {}
    }
    let strategy = match kind {
        "shareProfile" => shared_strategy(&server.host, root, &request).await?,
        _ => None,
    };
    let (kind, cwd) = (kind.to_owned(), root.to_owned());
    let config = server.host.paths.user_dir.clone();
    let plan = blocking(move || {
        let refused = |error: Error| refusal(&error);
        match kind.as_str() {
            "saveEnvironment" => {
                let NewRules { folder, rules } = params(request)?;
                let rules = rules_from(&rules).map_err(refused)?;
                save_rules(&config, &folder, rules).map_err(refused)
            }
            "shareProfile" => {
                let Shared {
                    rules,
                    templates,
                    intended,
                    ..
                } = params(request)?;
                let facts = INDEX.own(&cwd);
                let rules = match rules.filter(|rules| !rules.is_null()) {
                    Some(rules) => rules_from(&rules).map_err(refused)?,
                    None => environment(&private_rules(&config), &facts).rules,
                };
                let templates = templates.as_ref().map(templates_to_share).transpose();
                let private = private_templates(&config);
                let also = Also {
                    strategy,
                    templates: templates.map_err(refused)?,
                    intended: intended.then(|| intended_to_share(&private, &facts)),
                };
                share_profile(&facts.root, &rules, also).map_err(refused)
            }
            "saveTemplate" => {
                let NewTemplate {
                    folder,
                    kind,
                    template,
                } = params(request)?;
                let needed = || RpcError::invalid_params("`template` is needed, or `null`");
                let name = template.ok_or_else(needed)?;
                let name = Some(&name).filter(|name| !name.is_null());
                let kind = template::kind_of(&kind)?;
                save_template(&config, &folder, kind, name).map_err(refused)
            }
            "keepDifference" => {
                let Declared {
                    difference,
                    reason,
                    keep,
                } = params(request)?;
                let root = &INDEX.own(&cwd).root;
                keep_difference(&config, root, &difference, reason.as_deref(), keep)
                    .map_err(refused)
            }
            "changeVersion" => {
                let Asked { roots, .. } = params(request.clone())?;
                let Changed { usage, to, image } = params(request)?;
                let to = match (to, image) {
                    (Some(to), None) => To::Version(to),
                    (None, Some(image)) => To::Image(image),
                    _ => return Err(RpcError::invalid_params("either `to` or `image` is needed")),
                };
                let private = private_rules(&config);
                let snapshot = look(&cwd, roots, &private);
                let here = environment(&private, snapshot.own());
                change_version(&snapshot, &here, &NewVersion { usage, to }).map_err(refused)
            }
            _ => Err(super::actions::unknown_kind("repo", &kind)),
        }
    })
    .await?;
    Ok(prepared(plan))
}

/// All changes here are to files of the user alone: nobody else sees them before Git does.
pub(super) fn prepared(plan: Plan) -> Prepared {
    let steps = plan.steps.into_iter().map(|step| Step {
        text: step.text,
        detail: step.detail,
    });
    let run = plan.run;
    Prepared {
        preview: Preview {
            title: plan.title,
            care: Care::Safe,
            steps: steps.collect(),
            warnings: plan.warnings,
            blocked: plan.blocked,
            undo: plan.undo,
            button: plan.button,
            confirm: None,
            alternative: None,
            tasks: Vec::new(),
        },
        run: Box::new(|| {
            Box::pin(blocking(move || {
                let text = run().map_err(|error| refusal(&error))?;
                Ok(json!({ "text": text }))
            }))
        }),
    }
}
