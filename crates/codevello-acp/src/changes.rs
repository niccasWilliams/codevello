//! The file changes of a conversation after the fact: comparing them once more.

use crate::rpc::RpcError;
use crate::session::Session;
use codevello_core::PolicyEngine;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OneChange {
    pub session_id: String,
    id: String,
}

/// What a file held before and after a change, for the editor to compare. Asked for one by one,
/// so that opening a long conversation does not carry them all.
pub(crate) async fn get(session: &Session, wanted: OneChange) -> Result<Value, RpcError> {
    let transcript = session.transcript.clone();
    let id = wanted.id;
    let found = tokio::task::spawn_blocking(move || transcript.change(&id)).await;
    let Some((change, texts)) = found.ok().flatten() else {
        let why = "What the file held before and after this change is not kept any more.";
        return Err(RpcError::refused("not_kept", why));
    };
    readable(&*session.policy.read().await, &change.path)?;
    Ok(json!({ "path": change.path, "before": texts.before, "after": texts.after }))
}

/// Holds a file that was changed to what holds for reading it now: rules may have come since.
fn readable(policy: &PolicyEngine, path: &str) -> Result<(), RpcError> {
    let refused = |why: String| RpcError::refused("blocked", why);
    let resolved = policy.resolve_path(Path::new(path)).map_err(refused)?;
    if policy.is_protected_file(&resolved) {
        return Err(refused(format!("`{path}` is a protected file.")));
    }
    Ok(())
}
