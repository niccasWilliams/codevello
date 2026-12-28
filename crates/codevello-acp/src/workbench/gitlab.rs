//! Its project on a GitLab server.

use super::unknown;
use crate::rpc::RpcError;
use crate::server::Server;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub(super) async fn handle(
    _server: &Arc<Server>,
    _root: &Path,
    action: &str,
    _request: Value,
) -> Result<Value, RpcError> {
    Err(unknown("gitlab", action))
}

/// Looks at what `kind` would do, without doing it. `kind` comes without the area in front.
pub(super) async fn prepare(
    _server: &Arc<Server>,
    _root: &Path,
    kind: &str,
    _request: Value,
) -> Result<super::actions::Prepared, RpcError> {
    Err(super::actions::unknown_kind("gitlab", kind))
}
