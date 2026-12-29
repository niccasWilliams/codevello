//! `git/strategy/plan`: puts together what `codevello_git::guide` has to know, and keeps a plan
//! for later. The plan itself is made there, without a model.

use super::actions::{Care, Prepared, Preview, Step};
use super::{git, gitlab, repo};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use codevello_core::fsutil::{lock, private_dir, write_private};
use codevello_core::UtcTime;
use codevello_git::guide::{
    plan, Answers, Certainty, GuidePlan, GuideStep, Server as OnServer, Situation, StepState,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// In the user's configuration directory, by repository.
const FILE: &str = "strategy-plans.json";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);
/// Differences to a saved plan that are listed.
const MAX_SINCE: usize = 20;
/// Steps the user may mark, far more than a plan has.
const MAX_DONE: usize = 100;

#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    roots: Vec<PathBuf>,
    answers: Option<Answers>,
    choice: Option<String>,
    done: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Save {
    /// Forgets the plan instead.
    #[serde(default)]
    forget: bool,
}

/// A plan as it was saved. What was seen then is compared with what is there now.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(rename = "savedAt")]
    at: UtcTime,
    answers: Answers,
    choice: String,
    #[serde(default)]
    done: Vec<String>,
    #[serde(default)]
    steps: Vec<Seen>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Seen {
    id: String,
    text: String,
    state: StepState,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    #[serde(flatten)]
    plan: GuidePlan,
    /// The steps the user said are done.
    done: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_at: Option<UtcTime>,
    /// What is different from the saved plan.
    since: Vec<String>,
}

/// What a plan is made from, with the plan that was saved.
struct Made {
    key: String,
    situation: Situation,
    saved: Option<Saved>,
}

async fn look(
    server: &Arc<Server>,
    root: &Path,
    roots: Vec<PathBuf>,
    on_server: impl FnOnce(Option<String>) -> OnServerWork,
) -> Result<Made, RpcError> {
    let ((key, git), around) = tokio::try_join!(
        git::facts(server, root),
        repo::around(&server.host, root, roots)
    )?;
    let on_server = on_server(git.newest.clone()).await;
    let mut consumers = around.consumers;
    for one in &mut consumers {
        // Only here it is known what the default branch is called.
        one.name_default(&git.main);
    }
    let file = path(&server.host);
    let named = key.clone();
    let saved = tokio::task::spawn_blocking(move || load(&file, &named)).await;
    Ok(Made {
        key,
        situation: Situation {
            shared: around.shared,
            looks_shared: around.looks_shared,
            consumers: consumers.into_iter().map(|one| one.0).collect(),
            server: on_server,
            git,
        },
        saved: saved.unwrap_or_default(),
    })
}

type OnServerWork = futures_util::future::BoxFuture<'static, OnServer>;

/// Asks GitLab, if the user is signed in there.
fn asking(server: &Arc<Server>, root: &Path) -> impl FnOnce(Option<String>) -> OnServerWork {
    let (server, root) = (server.clone(), root.to_owned());
    move |newest| {
        Box::pin(async move { gitlab::protection(&server, &root, newest.as_deref()).await })
    }
}

/// The answer to `git/strategy/plan`. Without `answers` and `choice` it goes on with the saved
/// plan.
pub(super) async fn answer(
    server: &Arc<Server>,
    root: &Path,
    request: Value,
) -> Result<Value, RpcError> {
    let asked: Asked = params(request)?;
    server.roots.note(root, &asked.roots);
    let made = look(server, root, asked.roots.clone(), asking(server, root)).await?;
    let (plan, answers, done) = planned(&made, &asked);
    let since = made.saved.as_ref().filter(|saved| {
        // Another way has other steps, which says nothing about what happened meanwhile.
        saved.answers == answers && saved.choice == plan.choice
    });
    let since = since.map_or_else(Vec::new, |saved| differences(&saved.steps, &plan.steps));
    let answer = Answer {
        plan,
        done,
        saved_at: made.saved.map(|saved| saved.at),
        since,
    };
    serde_json::to_value(answer).map_err(|error| RpcError::failed(error.to_string()))
}

/// What was asked for goes before what was saved.
fn planned(made: &Made, asked: &Asked) -> (GuidePlan, Answers, Vec<String>) {
    let saved = made.saved.as_ref();
    let answers = asked.answers.clone();
    let answers = answers.or_else(|| saved.map(|saved| saved.answers.clone()));
    let answers = answers.unwrap_or_default();
    let choice = asked.choice.as_deref();
    let choice = choice.or_else(|| {
        // An answer that was changed may well suggest another way.
        let same = saved.filter(|saved| saved.answers == answers);
        same.map(|saved| saved.choice.as_str())
    });
    let done = asked.done.clone();
    let mut done = done
        .or_else(|| saved.map(|saved| saved.done.clone()))
        .unwrap_or_default();
    done.truncate(MAX_DONE);
    let plan = plan(&made.situation, &answers, choice, &done);
    (plan, answers, done)
}

/// The plan for the model: from local facts alone, because this tool asks no server.
pub(super) async fn for_model(server: &Arc<Server>, root: &Path) -> Result<GuidePlan, RpcError> {
    let nobody_asked = |_| -> OnServerWork {
        let why = "The tool `gitlab` with the view `refs` shows it, where it is offered.";
        Box::pin(async move { OnServer::Unseen(why.to_owned()) })
    };
    let made = look(server, root, server.roots.of(root), nobody_asked).await?;
    let nothing = Asked {
        roots: Vec::new(),
        answers: None,
        choice: None,
        done: None,
    };
    Ok(planned(&made, &nothing).0)
}

/// What happened since a plan was saved. A step whose state is only assumed now is left out:
/// without the server everything there would look undone.
fn differences(then: &[Seen], now: &[GuideStep]) -> Vec<String> {
    let mut since = Vec::new();
    for step in now {
        let seen = then.iter().find(|seen| seen.id == step.id);
        let is_done = step.state == StepState::Done;
        match seen {
            None if !is_done => since.push(format!("New: {}", step.text)),
            Some(_) if step.certainty == Certainty::Guessed => {}
            Some(seen) if seen.state != StepState::Done && is_done => {
                since.push(format!("Done: {}", step.text));
            }
            Some(seen) if seen.state == StepState::Done && !is_done => {
                since.push(format!("No longer done: {}", step.text));
            }
            _ => {}
        }
    }
    let is_gone = |seen: &&Seen| now.iter().all(|step| step.id != seen.id);
    let gone = then.iter().filter(is_gone);
    let gone = gone.filter(|seen| seen.state != StepState::Done);
    since.extend(gone.map(|seen| format!("No longer needed: {}", seen.text)));
    since.truncate(MAX_SINCE);
    since
}

/// `git.savePlan`: keeps the answers, the way that was chosen and what is done.
pub(super) async fn prepare_save(
    server: &Arc<Server>,
    root: &Path,
    request: Value,
) -> Result<Prepared, RpcError> {
    let Save { forget } = params(request.clone())?;
    let asked: Asked = params(request)?;
    let made = look(server, root, asked.roots.clone(), asking(server, root)).await?;
    let (plan, answers, done) = planned(&made, &asked);
    let blocked = (forget && made.saved.is_none()).then(|| "There is no saved plan.".to_owned());
    let kept = (!forget).then(|| Saved {
        at: UtcTime::now(),
        answers,
        choice: plan.choice.clone(),
        done,
        steps: plan.steps.iter().map(Seen::of).collect(),
    });
    let (title, text, button, told) = if forget {
        let text = "Remove your answers and the chosen way from your own settings.";
        (
            "Forget the plan",
            text.to_owned(),
            "Forget",
            "The plan is forgotten.",
        )
    } else {
        let open = plan
            .steps
            .iter()
            .filter(|step| step.state != StepState::Done);
        let text = format!(
            "Keep your answers, the chosen way and what is done, in your own settings. {} of {} \
             steps are open.",
            open.count(),
            plan.steps.len()
        );
        (
            "Save the plan",
            text,
            "Save plan",
            "The plan is saved. Go on whenever you like.",
        )
    };
    let (file, key) = (path(&server.host), made.key);
    Ok(Prepared {
        preview: Preview {
            title: title.to_owned(),
            care: Care::Safe,
            steps: vec![Step { text, detail: None }],
            warnings: Vec::new(),
            blocked,
            undo: Some("Forget the plan, or save another one.".to_owned()),
            button: button.to_owned(),
            confirm: None,
            alternative: None,
            tasks: Vec::new(),
        },
        run: Box::new(move || {
            Box::pin(async move {
                let stored = tokio::task::spawn_blocking(move || store(&file, &key, kept)).await;
                let stored = stored.map_err(|error| RpcError::failed(error.to_string()))?;
                stored.map_err(|error| {
                    RpcError::refused("file", format!("The plan could not be saved: {error}"))
                })?;
                Ok(json!({ "text": told }))
            })
        }),
    })
}

impl Seen {
    fn of(step: &GuideStep) -> Self {
        Self {
            id: step.id.clone(),
            text: step.text.clone(),
            state: step.state,
        }
    }
}

fn path(host: &Host) -> PathBuf {
    host.paths.user_dir.join(FILE)
}

/// Everything that is saved. An error if there is a file that cannot be read: it is not replaced.
fn all(file: &Path) -> io::Result<Map<String, Value>> {
    let about = match fs::metadata(file) {
        Ok(about) => about,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(error),
    };
    if about.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("the file is too large"));
    }
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}

/// A plan that cannot be read is none: it can be made again with a few clicks.
fn load(file: &Path, key: &str) -> Option<Saved> {
    let all = all(file).ok()?;
    Saved::deserialize(all.get("repositories")?.get(key)?).ok()
}

fn store(file: &Path, key: &str, plan: Option<Saved>) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        private_dir(dir)?;
    }
    let _alone = lock(&file.with_extension("json.lock"), PATIENCE)?;
    let mut all = all(file)?;
    all.entry("version").or_insert(json!(1));
    let plans = all.entry("repositories").or_insert_with(|| json!({}));
    let Value::Object(plans) = plans else {
        return Err(io::Error::other("`repositories` is not an object"));
    };
    match plan {
        Some(plan) => {
            plans.insert(key.to_owned(), json!(plan));
        }
        None => {
            plans.remove(key);
        }
    }
    write_private(file, format!("{:#}\n", Value::Object(all)).as_bytes())
}
