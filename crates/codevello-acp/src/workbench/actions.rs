//! Changes to a repository in two steps: `actions/preview` looks and says what would happen,
//! `actions/run` does that and nothing else. There is no way to run what was not shown.

use super::{git, gitlab, repo, unknown};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{locked, Server};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a preview may be answered. What it says about a server gets old.
const LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Previews kept at once; the oldest makes way.
const MAX_WAITING: usize = 16;

/// How much care a change asks of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Care {
    /// Easily taken back and seen by nobody else.
    Safe,
    /// Others see it.
    Shared,
    /// Something is replaced or gone for others. The user has to type [`Preview::confirm`].
    Danger,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    /// In words, as something that will happen.
    pub text: String,
    /// The command or request it comes down to, for whoever wants to know. Never a secret.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    pub title: String,
    pub care: Care,
    pub steps: Vec<Step>,
    /// What the user should know first, such as who else is affected.
    pub warnings: Vec<String>,
    /// Why it cannot be done now. Such a preview cannot be run.
    pub blocked: Option<String>,
    /// How to take it back; `None` if there is no way.
    pub undo: Option<String>,
    /// What the button says, such as `Create branch`.
    pub button: String,
    /// The name to type before a change of [`Care::Danger`].
    pub confirm: Option<String>,
    /// A gentler way to the same end: what to ask `actions/preview` instead, with a `label`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<Value>,
    /// What agents will be asked, word for word.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<codevello_repo::Task>,
}

type Work = Box<dyn FnOnce() -> BoxFuture<'static, Result<Value, RpcError>> + Send>;

/// A change that was looked at. `run` first looks again whether everything is as it was shown,
/// and refuses with the reason `changed` if it is not.
pub(crate) struct Prepared {
    pub preview: Preview,
    pub run: Work,
}

struct Waiting {
    root: PathBuf,
    since: Instant,
    prepared: Prepared,
}

#[derive(Default)]
pub(crate) struct Actions(Mutex<HashMap<String, Waiting>>);

impl Actions {
    fn keep(&self, root: &Path, prepared: Prepared) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let mut waiting = locked(&self.0);
        waiting.retain(|_, one| one.since.elapsed() < LIFETIME);
        if waiting.len() >= MAX_WAITING {
            let oldest = waiting.iter().min_by_key(|(_, one)| one.since);
            if let Some(oldest) = oldest.map(|(id, _)| id.clone()) {
                waiting.remove(&oldest);
            }
        }
        let one = Waiting {
            root: root.to_owned(),
            since: Instant::now(),
            prepared,
        };
        waiting.insert(id.clone(), one);
        id
    }

    /// Hands a preview out for good, so that a second click does nothing twice.
    fn take(&self, root: &Path, id: &str, typed: Option<&str>) -> Result<Work, RpcError> {
        let gone = || {
            let why = "This preview is no longer valid. Look at the change again.";
            RpcError::refused("expired", why)
        };
        let mut waiting = locked(&self.0);
        let one = waiting.get(id).ok_or_else(gone)?;
        if one.root != root || one.since.elapsed() >= LIFETIME {
            return Err(gone());
        }
        let preview = &one.prepared.preview;
        if let Some(why) = &preview.blocked {
            return Err(RpcError::refused("blocked", why.clone()));
        }
        if preview.care == Care::Danger
            && (preview.confirm.is_none() || preview.confirm.as_deref() != typed)
        {
            let why = "Type the name exactly as shown to go on.";
            return Err(RpcError::refused("unconfirmed", why));
        }
        Ok(waiting.remove(id).ok_or_else(gone)?.prepared.run)
    }
}

#[derive(Deserialize)]
struct Wanted {
    /// `<area>.<name>`, such as `git.newBranch`.
    kind: String,
}

#[derive(Deserialize)]
struct Run {
    id: String,
    confirm: Option<String>,
}

pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    match action {
        "preview" => {
            let Wanted { kind } = params(request.clone())?;
            let (area, name) = kind.split_once('.').unwrap_or(("", &kind));
            let prepared = match area {
                "git" => git::prepare(server, root, name, request).await?,
                "gitlab" => gitlab::prepare(server, root, name, request).await?,
                "repo" => repo::prepare(server, root, name, request).await?,
                _ => return Err(unknown_kind(area, name)),
            };
            let preview = json!(prepared.preview);
            let id = server.prepared.keep(root, prepared);
            Ok(json!({ "id": id, "preview": preview }))
        }
        "run" => {
            let Run { id, confirm } = params(request)?;
            let work = server.prepared.take(root, &id, confirm.as_deref())?;
            work().await
        }
        _ => Err(unknown("actions", action)),
    }
}

pub(super) fn unknown_kind(area: &str, kind: &str) -> RpcError {
    RpcError::invalid_params(format!("unknown action `{area}.{kind}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(care: Care, blocked: Option<&str>) -> Prepared {
        Prepared {
            preview: Preview {
                title: "Move tag 1.4.0".into(),
                care,
                steps: Vec::new(),
                warnings: Vec::new(),
                blocked: blocked.map(str::to_owned),
                undo: None,
                button: "Move tag".into(),
                confirm: (care == Care::Danger).then(|| "1.4.0".into()),
                alternative: None,
                tasks: Vec::new(),
            },
            run: Box::new(|| Box::pin(async { Ok(json!({ "done": true })) })),
        }
    }

    #[tokio::test]
    async fn a_preview_runs_once_and_only_in_its_repository() {
        let (actions, here) = (Actions::default(), Path::new("/a"));
        let id = actions.keep(here, prepared(Care::Safe, None));
        assert!(actions.take(Path::new("/b"), &id, None).is_err());
        let Ok(work) = actions.take(here, &id, None) else {
            panic!("refused the first time");
        };
        assert_eq!(work().await.ok(), Some(json!({ "done": true })));
        assert!(actions.take(here, &id, None).is_err());
    }

    #[test]
    fn danger_needs_the_name_and_a_mistyped_one_can_be_corrected() {
        let (actions, here) = (Actions::default(), Path::new("/a"));
        let id = actions.keep(here, prepared(Care::Danger, None));
        assert!(actions.take(here, &id, None).is_err());
        assert!(actions.take(here, &id, Some("1.4")).is_err());
        assert!(actions.take(here, &id, Some("1.4.0")).is_ok());
    }

    #[test]
    fn what_is_blocked_never_runs() {
        let (actions, here) = (Actions::default(), Path::new("/a"));
        let id = actions.keep(here, prepared(Care::Safe, Some("no remote")));
        assert!(actions.take(here, &id, None).is_err());
    }

    #[test]
    fn old_previews_make_way() {
        let (actions, here) = (Actions::default(), Path::new("/a"));
        let first = actions.keep(here, prepared(Care::Safe, None));
        for _ in 0..MAX_WAITING {
            actions.keep(here, prepared(Care::Safe, None));
        }
        assert!(actions.take(here, &first, None).is_err());
    }
}
