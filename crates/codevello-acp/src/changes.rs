//! The file changes of a conversation after the fact: comparing them once more, and taking
//! them back.

use crate::rpc::RpcError;
use crate::session::Session;
use codevello_core::{
    ChangeTexts, PolicyDecision, PolicyEngine, SavedChange, SessionRecord, ToolAction, ToolRisk,
    ROLE_USER,
};
use codevello_tools::{prepare_undo, PendingUndo, ToolError};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Undo {
    pub session_id: String,
    changes: Vec<String>,
    /// Only say what would happen.
    #[serde(default)]
    pub check: bool,
}

/// All of the changes to one file that are to be taken back.
struct FilePlan {
    path: String,
    changes: Vec<String>,
    /// What to do, or why the file is left alone.
    undo: Result<PendingUndo, String>,
}

impl FilePlan {
    fn report(&self) -> Value {
        let (action, reason) = match &self.undo {
            Ok(PendingUndo::Restore(_)) => ("restore", None),
            Ok(PendingUndo::Delete { .. }) => ("delete", None),
            Err(why) => ("keep", Some(why)),
        };
        json!({ "path": self.path, "action": action, "reason": reason })
    }
}

/// Takes changes back, file by file: each one that still holds exactly what the agent left in
/// it gets back what it held before, and one the agent created is deleted. The others are named
/// and not touched. The caller has seen to it that no turn is running.
pub(crate) async fn undo(session: &Session, wanted: &Undo) -> Result<Value, RpcError> {
    let commands = session
        .transcript
        .note(|record| ran_commands(record, &wanted.changes));
    let mut files = plan(session, &wanted.changes).await?;
    let policy = session.policy.read().await.clone();
    if !wanted.check {
        for file in &mut files {
            match file.undo.as_ref().map(PendingUndo::commit) {
                Ok(Ok(())) => {
                    if let Ok(path) = policy.resolve_path(Path::new(&file.path)) {
                        session.files.note_changed(&path);
                    }
                }
                Ok(Err(error)) => file.undo = Err(reason(&error)),
                Err(_) => {}
            }
        }
        remember(session, &files).await;
    }
    let files: Vec<Value> = files.iter().map(FilePlan::report).collect();
    Ok(json!({ "files": files, "commands": commands }))
}

async fn plan(session: &Session, wanted: &[String]) -> Result<Vec<FilePlan>, RpcError> {
    let named: Vec<SavedChange> = session.transcript.note(|record| {
        let calls = record.messages.iter().filter_map(|m| m.tool.as_ref());
        let changes = calls.filter_map(|tool| tool.change.clone());
        let is_wanted = |change: &SavedChange| {
            let id = change.id.as_ref();
            !change.undone && id.is_some_and(|id| wanted.contains(id))
        };
        changes.filter(is_wanted).collect()
    });
    if named.is_empty() {
        let why = "There is nothing left to take back.";
        return Err(RpcError::refused("nothing_to_undo", why));
    }
    let mut paths: Vec<&String> = Vec::new();
    for change in &named {
        if !paths.contains(&&change.path) {
            paths.push(&change.path);
        }
    }
    let mut files = Vec::new();
    for path in paths {
        let of_file = named.iter().filter(|change| change.path == *path);
        let changes: Vec<String> = of_file.filter_map(|change| change.id.clone()).collect();
        files.push(FilePlan {
            undo: plan_file(session, path, &changes).await,
            path: path.clone(),
            changes,
        });
    }
    Ok(files)
}

async fn plan_file(
    session: &Session,
    path: &str,
    changes: &[String],
) -> Result<PendingUndo, String> {
    let policy = session.policy.read().await.clone();
    let action = ToolAction {
        tool_name: "edit_file".to_owned(),
        risk: ToolRisk::Write,
        target_path: Some(PathBuf::from(path)),
        command: None,
        summary: format!("Take back the changes to {path}"),
    };
    // The user's own click stands for the approval of a mode that asks.
    if let PolicyDecision::Deny { reason } = policy.evaluate(&action) {
        return Err(reason);
    }
    let resolved = policy.resolve_path(Path::new(path))?;
    if !resolved.starts_with(policy.workspace_root()) {
        return Err("It is not in the project.".to_owned());
    }
    let engine = session.engine.lock().await;
    if engine.unsaved_text(path).await.is_some() {
        return Err("It has changes in the editor that are not saved.".to_owned());
    }
    drop(engine);
    let (transcript, ids) = (session.transcript.clone(), changes.to_vec());
    let (path, texts) = (path.to_owned(), move || {
        let texts = ids.iter().map(|id| Some(transcript.change(id)?.1));
        texts.collect::<Option<Vec<ChangeTexts>>>()
    });
    let computed = tokio::task::spawn_blocking(move || {
        let texts = texts().ok_or("What it held before is not kept any more.")?;
        let whole = joined(texts).ok_or("It was changed between two changes of the agent.")?;
        let undo = prepare_undo(&policy, &path, whole.before, whole.after);
        undo.map_err(|error| reason(&error))
    });
    let failed = |_| "It could not be read.".to_owned();
    computed.await.map_err(failed)?
}

/// Several changes to one file as a single one. `None` if somebody else changed it between two
/// of them: taking them back would take that along.
fn joined(texts: Vec<ChangeTexts>) -> Option<ChangeTexts> {
    let mut texts = texts.into_iter();
    let first = texts.next()?;
    texts.try_fold(first, |whole, next| {
        (next.before.as_ref() == Some(&whole.after)).then_some(ChangeTexts {
            before: whole.before,
            after: next.after,
        })
    })
}

fn reason(error: &ToolError) -> String {
    match error {
        ToolError::Stale(_) => "It was changed since.".to_owned(),
        error => error.to_string(),
    }
}

/// Whether the answers `changes` come from also ran commands or tools of MCP servers, whose
/// effects nobody can take back.
fn ran_commands(record: &SessionRecord, changes: &[String]) -> bool {
    let answers = record.messages.split(|message| message.role == ROLE_USER);
    let mut answers = answers.map(|answer| answer.iter().filter_map(|m| m.tool.as_ref()));
    answers.any(|calls| {
        let is_wanted = |change: &SavedChange| {
            let id = change.id.as_ref();
            id.is_some_and(|id| changes.contains(id))
        };
        let mut calls = calls.clone();
        calls
            .clone()
            .any(|call| call.change.as_ref().is_some_and(is_wanted))
            && calls.any(|call| call.name == "run_shell" || call.name.starts_with("mcp__"))
    })
}

/// Marks what was taken back in the conversation and has the agent know with the next message.
async fn remember(session: &Session, files: &[FilePlan]) {
    let done = |file: &&FilePlan| file.undo.is_ok();
    let undone: Vec<&FilePlan> = files.iter().filter(done).collect();
    if undone.is_empty() {
        return;
    }
    session.transcript.note(|record| {
        let calls = record.messages.iter_mut().filter_map(|m| m.tool.as_mut());
        for change in calls.filter_map(|tool| tool.change.as_mut()) {
            let id = change.id.as_ref();
            let is_undone = |file: &&FilePlan| id.is_some_and(|id| file.changes.contains(id));
            change.undone |= undone.iter().any(is_undone);
        }
    });
    let names = |deleted: bool| {
        let of_kind = undone
            .iter()
            .filter(|file| matches!(file.undo, Ok(PendingUndo::Delete { .. })) == deleted);
        let names: Vec<String> = of_kind.map(|file| format!("`{}`", file.path)).collect();
        names.join(", ")
    };
    let mut told =
        "[From the editor, not typed by the user] The user took back changes of yours.".to_owned();
    for (names, what) in [
        (
            names(false),
            "hold again what they held before your changes",
        ),
        (names(true), "were created by you and are deleted"),
    ] {
        if !names.is_empty() {
            told = format!("{told} These files {what}: {names}.");
        }
    }
    told.push_str(
        " Do not make the changes again unless asked, and read a file before you change it.",
    );
    session.engine.lock().await.tell(told);
}
