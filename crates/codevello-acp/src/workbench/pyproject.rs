//! `pyproject.toml` as it reads, for a view beside its text.

use super::repo::{answer, blocking, look, INDEX};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::Server;
use codevello_repo::{private_rules, pyproject};
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NAME: &str = "pyproject.toml";
/// More than any such file holds. Beyond it nothing is read, so that a wrong file costs nothing.
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Asked {
    path: PathBuf,
    /// What the editor holds, saved or not. Without it the file on disk is read.
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    roots: Vec<PathBuf>,
}

fn refused(text: impl Into<String>) -> RpcError {
    RpcError::refused("invalid_value", text)
}

/// The file as it really lies below `root`. Only a file of that one name is read, and none
/// that a link leads to.
fn real_file(root: &Path, path: &Path) -> Result<PathBuf, RpcError> {
    let is_named = path.file_name().is_some_and(|name| name == NAME);
    if !path.is_absolute() || !is_named {
        return Err(refused(format!("`path` must be a {NAME} with its folder.")));
    }
    let folder = path.parent().and_then(|at| dunce::canonicalize(at).ok());
    let folder = folder.filter(|folder| folder.starts_with(root));
    let Some(folder) = folder else {
        let text = format!("{} is not in the folder that is open.", path.display());
        return Err(refused(text));
    };
    Ok(folder.join(NAME))
}

fn on_disk(file: &Path) -> Result<String, RpcError> {
    let missing = || refused(format!("{} cannot be read.", file.display()));
    let about = fs::symlink_metadata(file).map_err(|_| missing())?;
    if !about.is_file() {
        return Err(missing());
    }
    if about.len() > MAX_BYTES {
        return Err(refused("The file is too large to be shown this way."));
    }
    fs::read_to_string(file).map_err(|_| missing())
}

pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    request: Value,
) -> Result<Value, RpcError> {
    let asked: Asked = params(request)?;
    let file = real_file(root, &asked.path)?;
    if asked
        .text
        .as_ref()
        .is_some_and(|text| text.len() as u64 > MAX_BYTES)
    {
        return Err(refused("The file is too large to be shown this way."));
    }
    let config = server.host.paths.user_dir.clone();
    let mut told = blocking(move || {
        let text = match asked.text {
            Some(text) => text,
            None => on_disk(&file)?,
        };
        // The repository the file is in, which need not be the one the editor has open.
        let folder = file.parent().unwrap_or(&file);
        let snapshot = look(folder, asked.roots, &private_rules(&config));
        answer(pyproject(&INDEX, &snapshot, &file, &text))
    })
    .await?;
    server.host.redactor.redact_json(&mut told);
    Ok(told)
}
