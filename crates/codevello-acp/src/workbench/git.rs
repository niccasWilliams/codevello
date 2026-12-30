//! Its branches: `codevello_git` finds out and acts, this passes it on.

use super::actions::{Care, Prepared, Preview, Step};
use super::{actions, gitlab, guide, say, unknown};
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use codevello_core::SecretRedactor;
use codevello_git::guide::GitFacts;
use codevello_git::{Desk, GitError, Origin, Store, Strategy};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    if action == "strategy/plan" {
        return guide::answer(server, root, request).await;
    }
    if !["status", "branches", "strategy", "sync"].contains(&action) {
        return Err(unknown("git", action));
    }
    let desk = open(server, root).await?;
    let answer = match action {
        "status" => desk.status().await.map(|status| json!(status)),
        "branches" => desk.branches().await.map(|branches| json!(branches)),
        "sync" => {
            // Git looks at the checkout, the server is asked by whoever holds the sign-in.
            let address = desk.server().map(|(_, address)| address.to_owned());
            let seen = gitlab::seen(server, address.as_deref()).await;
            desk.sync(seen).await.map(|sync| json!(sync))
        }
        _ => desk.strategy().await.map(|strategy| json!(strategy)),
    };
    answer.map_err(|error| refused(&server.host.redactor, &error))
}

/// What Git says for a plan, and the name the repository has in the user's files.
pub(super) async fn facts(server: &Server, root: &Path) -> Result<(String, GitFacts), RpcError> {
    let desk = open(server, root).await?;
    let facts = desk.facts().await;
    let facts = facts.map_err(|error| refused(&server.host.redactor, &error))?;
    Ok((desk.key(), facts))
}

/// The strategy somebody wrote down.
pub(super) async fn written(host: &Host, root: &Path) -> Option<(Strategy, Origin)> {
    codevello_git::written(root, &Store::new(&host.paths.user_dir)).await
}

/// The strategy that holds, guessed if nobody wrote one down.
pub(super) async fn strategy(server: &Server, root: &Path) -> Result<Strategy, RpcError> {
    let known = strategy_with_origin(server, root).await?;
    Ok(known.0)
}

pub(super) async fn strategy_with_origin(
    server: &Server,
    root: &Path,
) -> Result<(Strategy, Origin), RpcError> {
    let answer = open(server, root).await?.strategy().await;
    let answer = answer.map_err(|error| refused(&server.host.redactor, &error))?;
    Ok((answer.strategy, answer.origin))
}

/// Where the branch stands, for the model.
pub(super) async fn tell(server: &Arc<Server>, root: &Path) -> Result<String, RpcError> {
    let desk = open(server, root).await?;
    let (status, strategy) = tokio::join!(desk.status(), desk.strategy());
    let redactor = &server.host.redactor;
    let status = status.map_err(|error| refused(redactor, &error))?;
    let strategy = strategy.map_err(|error| refused(redactor, &error))?;
    Ok(say::branch(&status, &strategy))
}

/// Looks at what `kind` would do, without doing it. `kind` comes without the area in front.
pub(super) async fn prepare(
    server: &Arc<Server>,
    root: &Path,
    kind: &str,
    request: Value,
) -> Result<Prepared, RpcError> {
    if kind == "savePlan" {
        return guide::prepare_save(server, root, request).await;
    }
    let redactor = server.host.redactor.clone();
    let plan = open(server, root).await?.prepare(kind, request).await;
    let plan = plan.map_err(|error| refused(&redactor, &error))?;
    let (preview, run) = plan
        .ok_or_else(|| actions::unknown_kind("git", kind))?
        .split();
    Ok(Prepared {
        preview: shown(preview),
        run: Box::new(move || {
            Box::pin(async move {
                let done = run().await.map_err(|error| refused(&redactor, &error))?;
                let mut answer = json!(done);
                redactor.redact_json(&mut answer);
                Ok(answer)
            })
        }),
    })
}

async fn open(server: &Server, root: &Path) -> Result<Desk, RpcError> {
    let store = Store::new(&server.host.paths.user_dir);
    let desk = Desk::open(root, &store).await;
    desk.map_err(|error| refused(&server.host.redactor, &error))
}

fn refused(redactor: &SecretRedactor, error: &GitError) -> RpcError {
    let text = redactor.redact(&error.to_string());
    match error {
        GitError::Invalid(_) => RpcError::invalid_params(text),
        _ => RpcError::refused(error.reason(), text),
    }
}

fn shown(preview: codevello_git::Preview) -> Preview {
    let step = |step: codevello_git::Step| Step {
        text: step.text,
        detail: step.detail,
    };
    Preview {
        title: preview.title,
        care: match preview.care {
            codevello_git::Care::Safe => Care::Safe,
            codevello_git::Care::Shared => Care::Shared,
            codevello_git::Care::Danger => Care::Danger,
        },
        steps: preview.steps.into_iter().map(step).collect(),
        warnings: preview.warnings,
        blocked: preview.blocked,
        undo: preview.undo,
        button: preview.button,
        confirm: preview.confirm,
        alternative: None,
        tasks: Vec::new(),
    }
}
