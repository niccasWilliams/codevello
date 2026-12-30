//! The repository behind a chat, for the editor to show and to change: `docs/workbench.md`.
//!
//! Only the editor calls these methods, for its user. The model has no way to them; what it may
//! read comes through [`tools`], under the policy.

mod actions;
mod git;
mod gitlab;
mod guide;
mod proposal;
mod pyproject;
mod repo;
mod say;
mod template;
mod tools;

pub(crate) use actions::Actions;
pub(crate) use gitlab::Gitlab;
pub(crate) use tools::{attach, Roots};

use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use crate::session::workspace_root;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

#[derive(Deserialize)]
struct At {
    cwd: String,
}

/// Answers `<area>/<action>` for the repository at `cwd`.
pub(crate) async fn handle(
    server: &Arc<Server>,
    area: &str,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    let at: At = params(request.clone())?;
    let root = workspace_root(&at.cwd)?;
    match area {
        "repo" => repo::handle(server, &root, action, request).await,
        "git" => git::handle(server, &root, action, request).await,
        "gitlab" => gitlab::handle(server, &root, action, request).await,
        _ => actions::handle(server, &root, action, request).await,
    }
}

/// What always matters about the repository at `root`, for the system prompt: where its jobs run
/// and how changes travel. Only what somebody wrote down, because a guess in the prompt would
/// become a fact. The same words as long as nothing changes.
pub(crate) async fn standing(host: &Host, root: &Path) -> Option<String> {
    let (rules, strategy) = tokio::join!(repo::rules(host, root), git::written(host, root));
    let mut lines = rules.map_or_else(Vec::new, |rules| say::environment(&rules));
    if let Some((strategy, origin)) = strategy {
        lines.extend(say::written_strategy(&strategy, origin));
    }
    (!lines.is_empty()).then(|| say::standing(&lines))
}

/// Whether `method` is one of the workbench that changes nothing, so that it can be dropped half
/// way. Running an action and signing in or out is finished once it was begun.
pub(crate) fn only_looks(method: &str) -> bool {
    let name = method.strip_prefix(crate::EXTENSION_PREFIX);
    let Some((area, action)) = name.and_then(|name| name.split_once('/')) else {
        return false;
    };
    match area {
        "repo" | "git" => true,
        "gitlab" => !["signIn", "signOut"].contains(&action),
        "actions" => action == "preview",
        _ => false,
    }
}

fn unknown(area: &str, action: &str) -> RpcError {
    RpcError::method_not_found(&format!("{}{area}/{action}", crate::EXTENSION_PREFIX))
}
