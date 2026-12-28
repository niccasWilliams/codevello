//! What the model thinks should hold for a repository. It is checked like a form of the editor and
//! shown to the user. It takes effect only through `actions/preview` and `actions/run`, which the
//! model cannot reach.

use super::actions::{Prepared, Preview};
use super::{git, repo, say};
use crate::rpc::RpcError;
use crate::server::Server;
use codevello_agent::HostAnswer;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::Arc;

const WHY_CHARS: usize = 500;

/// Checks what the model proposes and turns it into the action a click would ask for.
pub(super) async fn make(
    server: &Arc<Server>,
    root: &Path,
    arguments: &Value,
) -> Result<HostAnswer, RpcError> {
    let wanted = |key: &str| arguments[key].as_object().filter(|given| !given.is_empty());
    let (kind, action) = match (wanted("environment"), wanted("strategy")) {
        (Some(rules), None) => ("environment", environment(server, root, rules).await?),
        (None, Some(given)) => ("strategy", strategy(server, root, given).await?),
        _ => {
            let why = "Give either `environment` or `strategy`, as an object.";
            return Err(RpcError::invalid_params(why));
        }
    };
    let (_, name) = text(&action["kind"]).split_once('.').unwrap_or_default();
    // Looked at as the click would, so that nobody is offered what cannot be done.
    let looked = match kind {
        "environment" => repo::prepare(server, root, name, action.clone()).await?,
        _ => git::prepare(server, root, name, action.clone()).await?,
    };
    let Prepared { preview, .. } = looked;
    if let Some(why) = preview.blocked {
        return Err(RpcError::refused("blocked", why));
    }
    let why = say::one_line(text(&arguments["why"]), WHY_CHARS);
    let mut proposal = json!({
        "kind": kind,
        "title": preview.title,
        "why": server.host.redactor.redact(&why),
        "action": action,
    });
    proposal["action"]["label"] = preview.button.as_str().into();
    Ok(HostAnswer {
        content: told(&preview),
        summary: format!("Proposed: {}", preview.title),
        proposal: Some(proposal),
    })
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn told(preview: &Preview) -> String {
    let mut lines = vec![
        "The user sees this proposal with a button. Nothing is saved and nothing of it holds \
         until they click it; you are not told when they do."
            .to_owned(),
    ];
    lines.extend(preview.steps.iter().map(|step| format!("- {}", step.text)));
    lines.extend(preview.warnings.iter().map(|text| format!("Note: {text}")));
    lines.join("\n")
}

/// Rules for this repository alone. What the user said about it before stays, unless the
/// proposal names something else.
async fn environment(
    server: &Arc<Server>,
    root: &Path,
    given: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let known = ["name", "internet", "registries", "reachable", "notes"];
    refuse_unknown(given, &known)?;
    let (folder, mut rules) = repo::own_rules(&server.host, root).await?;
    for (key, value) in given.iter().filter(|(_, value)| !value.is_null()) {
        rules[key] = value.clone();
    }
    Ok(json!({ "kind": "repo.saveEnvironment", "folder": folder, "rules": rules }))
}

/// What the proposal leaves open stays as it is now.
async fn strategy(
    server: &Arc<Server>,
    root: &Path,
    given: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let known = [
        "kind",
        "name",
        "stages",
        "startFrom",
        "summary",
        "names",
        "mergeRequest",
        "versions",
    ];
    refuse_unknown(given, &known)?;
    let now = json!(git::strategy(server, root).await?);
    let mut strategy = Value::Object(given.clone());
    for key in &known[5..] {
        if strategy[*key].is_null() {
            strategy[*key] = now[*key].clone();
        }
    }
    Ok(json!({ "kind": "git.saveStrategy", "strategy": strategy, "origin": "private" }))
}

fn refuse_unknown(given: &Map<String, Value>, known: &[&str]) -> Result<(), RpcError> {
    match given.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(RpcError::invalid_params(format!(
            "there is no field `{}`; known are {}",
            say::one_line(key, 40),
            known.join(", ")
        ))),
        None => Ok(()),
    }
}
