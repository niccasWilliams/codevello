//! The conversation of a session as it is saved, and how a saved one is told again.

use crate::prompt::shown;
use crate::protocol::{text, tool_kind, ClientFeatures};
use crate::META_PREFIX;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use codevello_agent::SavedHistory;
use codevello_core::{
    ChangeTexts, Image, PermissionMode, SavedChange, SavedMessage, SavedQuestion, SavedToolCall,
    SavedToolStatus, SessionClaim, SessionError, SessionRecord, SessionStore, MAX_CHANGE_BYTES,
    ROLE_ASSISTANT, ROLE_USER,
};
use codevello_llm::MessageRole;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub(crate) const ROLE_THOUGHT: &str = "thought";
const ROLE_TOOL: &str = "tool";
pub(crate) const ROLE_COMPACTION: &str = "compaction";

/// Texts of changes held in memory because they may not be written to the disk.
const MAX_HELD_BYTES: usize = 4 * MAX_CHANGE_BYTES;

const CANCELLED: &str = "Cancelled";

/// Collects what is said in a session and writes it to the store.
pub(crate) struct Transcript {
    store: SessionStore,
    state: Mutex<State>,
    /// Held while the file is written. A save that was abandoned with its turn goes on in the
    /// background and must not overwrite a later one.
    writing: Mutex<()>,
}

struct State {
    record: SessionRecord,
    /// Taken with the first save: until then nobody else knows the session.
    claim: Option<SessionClaim>,
    /// Deleted, or handed over to the same chat opened again: what still arrives here is not
    /// written any more.
    is_over: bool,
    /// A failure was handed to the caller, who told the user. Once is enough.
    failed: bool,
    /// The texts of changes that hold what looks like a credential, for as long as this runs.
    held: BTreeMap<String, ChangeTexts>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Transcript {
    pub(crate) fn new(
        store: SessionStore,
        record: SessionRecord,
        claim: Option<SessionClaim>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            state: Mutex::new(State {
                record,
                claim,
                is_over: false,
                failed: false,
                held: BTreeMap::new(),
            }),
            writing: Mutex::new(()),
        })
    }

    /// Changes the record; what it says is saved with the next [`Self::save`].
    pub(crate) fn note<T>(&self, change: impl FnOnce(&mut SessionRecord) -> T) -> T {
        change(&mut locked(&self.state).record)
    }

    pub(crate) fn title(&self) -> Option<String> {
        self.store.title(&locked(&self.state).record)
    }

    /// Writes the conversation, unless nothing was said yet. Returns why that failed the
    /// first time it does.
    pub(crate) async fn save(self: &Arc<Self>) -> Option<String> {
        let transcript = self.clone();
        let saved = tokio::task::spawn_blocking(move || transcript.write()).await;
        let problem = match saved {
            Ok(Ok(())) => return None,
            Ok(Err(error)) => error.to_string(),
            Err(_) => "the conversation could not be written".to_owned(),
        };
        tracing::warn!(problem, "the conversation was not saved");
        let told = std::mem::replace(&mut locked(&self.state).failed, true);
        (!told).then_some(problem)
    }

    fn write(&self) -> Result<(), SessionError> {
        let _writing = locked(&self.writing);
        let record = {
            let mut state = locked(&self.state);
            if state.is_over || state.record.messages.is_empty() {
                return Ok(());
            }
            if state.claim.is_none() {
                state.claim = Some(self.store.claim(&state.record.id)?);
            }
            state.record.clone()
        };
        self.store.save(&record).map(drop)
    }

    /// Keeps what a file held before and after a change, and returns the name to ask for it by.
    /// `None` where that is too much, or the disk refuses.
    pub(crate) async fn keep_change(self: &Arc<Self>, texts: ChangeTexts) -> Option<String> {
        let transcript = self.clone();
        let kept = tokio::task::spawn_blocking(move || transcript.keep(texts)).await;
        kept.ok().flatten()
    }

    /// Keeps the images of a message for when the conversation is opened again. Without them it
    /// goes on just as well now, so a disk that refuses is no reason to stop.
    pub(crate) async fn keep_images(self: &Arc<Self>, images: Vec<Image>) {
        let transcript = self.clone();
        let keep = move || {
            let _writing = locked(&transcript.writing);
            let id = {
                let state = locked(&transcript.state);
                if state.is_over || state.claim.is_none() {
                    return;
                }
                state.record.id.clone()
            };
            for image in &images {
                if let Err(error) = transcript.store.keep_image(&id, image) {
                    tracing::warn!(%error, "an image was not kept");
                }
            }
        };
        let _ = tokio::task::spawn_blocking(keep).await;
    }

    fn keep(&self, texts: ChangeTexts) -> Option<String> {
        if texts.bytes() > MAX_CHANGE_BYTES {
            return None;
        }
        let _writing = locked(&self.writing);
        let id = {
            let state = locked(&self.state);
            // Without a claim nothing was saved, so this would belong to nobody.
            if state.is_over || state.claim.is_none() {
                return None;
            }
            state.record.id.clone()
        };
        let change = uuid::Uuid::new_v4().simple().to_string();
        match self.store.keep_change(&id, &change, &texts) {
            Ok(true) => return Some(change),
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, "the texts of a change were not kept");
                return None;
            }
        }
        let held = &mut locked(&self.state).held;
        let total: usize = held.values().map(ChangeTexts::bytes).sum();
        if total + texts.bytes() > MAX_HELD_BYTES {
            return None;
        }
        held.insert(change.clone(), texts);
        Some(change)
    }

    /// The change `id` with its texts, if there is one and they were kept.
    pub(crate) fn change(&self, id: &str) -> Option<(SavedChange, ChangeTexts)> {
        let (change, held, session) = {
            let state = locked(&self.state);
            let calls = state.record.messages.iter().filter_map(|m| m.tool.as_ref());
            let mut changes = calls.filter_map(|tool| tool.change.as_ref());
            let change = changes.find(|change| change.id.as_deref() == Some(id))?;
            let held = state.held.get(id).cloned();
            (change.clone(), held, state.record.id.clone())
        };
        let texts = held.or_else(|| self.store.change_texts(&session, id))?;
        Some((change, texts))
    }

    /// Hands the conversation over to the same chat opened again: what `read` makes of the saved
    /// one, and the right to write it. If that fails, nothing has changed here.
    pub(crate) fn hand_over<T>(
        &self,
        read: impl FnOnce() -> Result<T, SessionError>,
    ) -> Result<(T, SessionClaim), SessionError> {
        // Whatever is being saved right now is read as well.
        let _writing = locked(&self.writing);
        let saved = read()?;
        let mut state = locked(&self.state);
        let claim = match state.claim.take() {
            Some(claim) => claim,
            None => self.store.claim(&state.record.id)?,
        };
        state.is_over = true;
        Ok((saved, claim))
    }

    /// Removes the conversation from the disk and keeps it from coming back.
    pub(crate) fn delete(&self) -> Result<(), SessionError> {
        let _writing = locked(&self.writing);
        let mut state = locked(&self.state);
        state.is_over = true;
        state.claim = None;
        self.store.delete(&state.record.id)
    }
}

/// Adds streamed text: to the entry it continues, or as a new one.
pub(crate) fn add_text(record: &mut SessionRecord, role: &str, delta: &str) {
    match record.messages.last_mut() {
        Some(last) if last.role == role => last.content.push_str(delta),
        _ => record.messages.push(SavedMessage::new(role, delta)),
    }
}

/// Drops what a failed request had said so far: the next one says it anew.
pub(crate) fn drop_unfinished(record: &mut SessionRecord) {
    let said = |message: &SavedMessage| [ROLE_ASSISTANT, ROLE_THOUGHT].contains(&&*message.role);
    while record.messages.last().is_some_and(said) {
        record.messages.pop();
    }
}

/// Returns where the call stands in the conversation.
pub(crate) fn tool_started(record: &mut SessionRecord, name: &str, title: &str) -> usize {
    let call = SavedToolCall {
        name: name.to_owned(),
        title: title.to_owned(),
        status: SavedToolStatus::Running,
        duration_ms: None,
        change: None,
        asked: None,
    };
    record.messages.push(SavedMessage {
        tool: Some(call),
        ..SavedMessage::new(ROLE_TOOL, "")
    });
    record.messages.len() - 1
}

/// Keeps what the call that stands `at` a place asked the user, and what was answered.
pub(crate) fn question_answered(
    record: &mut SessionRecord,
    at: usize,
    question: &str,
    answer: Option<&str>,
) {
    if let Some(tool) = record.messages.get_mut(at).and_then(|m| m.tool.as_mut()) {
        tool.asked = Some(SavedQuestion {
            question: question.to_owned(),
            answer: answer.map(str::to_owned),
        });
    }
}

/// Records how the call that stands `at` a place ended.
pub(crate) fn tool_finished(
    record: &mut SessionRecord,
    at: usize,
    is_error: bool,
    outcome: &str,
    duration_ms: Option<u64>,
    change: Option<SavedChange>,
) {
    let Some(message) = record.messages.get_mut(at) else {
        return;
    };
    let Some(tool) = message.tool.as_mut() else {
        return;
    };
    outcome.clone_into(&mut message.content);
    tool.status = if is_error {
        SavedToolStatus::Failed
    } else {
        SavedToolStatus::Completed
    };
    tool.duration_ms = duration_ms;
    tool.change = change;
}

/// Marks every call that has not ended as cancelled: its turn is over, and an approval it
/// may have waited for is no longer asked for.
pub(crate) fn cancel_open_calls(record: &mut SessionRecord) {
    for message in &mut record.messages {
        let Some(tool) = &mut message.tool else {
            continue;
        };
        if tool.status == SavedToolStatus::Running {
            tool.status = SavedToolStatus::Cancelled;
            CANCELLED.clone_into(&mut message.content);
        }
    }
}

/// The history the agent goes on with. A conversation without one, as the terminal saves it,
/// continues from what was said in it.
pub(crate) fn history(record: &SessionRecord) -> Result<SavedHistory, serde_json::Error> {
    if let Some(history) = &record.history {
        return serde_json::from_value(history.clone());
    }
    let said = record.messages.iter().filter_map(|message| {
        let role = match message.role.as_str() {
            ROLE_USER => MessageRole::User,
            ROLE_ASSISTANT => MessageRole::Assistant,
            _ => return None,
        };
        (!message.content.is_empty()).then_some((role, message.content.as_str()))
    });
    Ok(SavedHistory::from_texts(said))
}

/// The less permissive of the mode the conversation had and the configured one: a file must
/// not loosen what the configuration says.
pub(crate) fn mode(record: &SessionRecord, configured: PermissionMode) -> PermissionMode {
    record
        .mode
        .map_or(configured, |mode| mode.stricter(configured))
}

/// The conversation as updates for the editor, `(kind, fields)` in the order it happened.
/// Entries carry ids that stay the same each time it is loaded.
pub(crate) fn replay(
    record: &SessionRecord,
    root: &Path,
    features: ClientFeatures,
    kept: &BTreeSet<String>,
) -> Vec<(&'static str, Value)> {
    let entries = record.messages.iter().enumerate();
    entries
        .flat_map(|(index, message)| replayed(index, message, root, features, kept))
        .collect()
}

fn replayed(
    index: usize,
    message: &SavedMessage,
    root: &Path,
    features: ClientFeatures,
    kept: &BTreeSet<String>,
) -> Vec<(&'static str, Value)> {
    let time = message.timestamp.to_string();
    let chunk = |content: Value| {
        json!({
            "messageId": format!("msg_{index}"),
            "content": content,
            "_meta": { format!("{META_PREFIX}time"): time },
        })
    };
    if let Some(tool) = &message.tool {
        return vec![("tool_call", replayed_call(index, message, tool, root, kept))];
    }
    match message.role.as_str() {
        ROLE_USER => {
            let written = (!message.content.is_empty()).then(|| text(&message.content));
            let attached = message
                .attachments
                .iter()
                .map(|uri| json!({ "type": "resource_link", "uri": uri, "name": shown(uri) }));
            let images = message.images.iter().map(replayed_image);
            let blocks = written.into_iter().chain(images).chain(attached);
            blocks
                .map(|block| ("user_message_chunk", chunk(block)))
                .collect()
        }
        ROLE_ASSISTANT => vec![("agent_message_chunk", chunk(text(&message.content)))],
        ROLE_THOUGHT => vec![("agent_thought_chunk", chunk(text(&message.content)))],
        ROLE_COMPACTION if features.compaction => {
            let fields = json!({
                "compactionId": format!("cmp_{index}"),
                "status": "completed",
                "_meta": {
                    format!("{META_PREFIX}detail"): message.content,
                    format!("{META_PREFIX}time"): time,
                },
            });
            vec![("compaction_update", fields)]
        }
        _ => Vec::new(),
    }
}

/// An image of a message, or a sentence in its place if it is no longer there. `_meta` says
/// which, and what is known about it.
fn replayed_image(image: &Image) -> Value {
    let described = json!({
        "id": image.id,
        "name": image.name,
        "width": image.width,
        "height": image.height,
        "bytes": image.bytes,
        "missing": image.data().is_none(),
    });
    let mut block = match image.data() {
        Some(data) => json!({
            "type": "image",
            "data": STANDARD.encode(data),
            "mimeType": image.format.media_type(),
        }),
        None => text(&format!("[{image}: no longer stored]")),
    };
    block["_meta"] = json!({ format!("{META_PREFIX}image"): described });
    block
}

/// A change as `_meta` of its call names it. With an `id` its texts can be asked for.
pub(crate) fn change_meta(change: &SavedChange) -> Value {
    json!({
        "path": change.path,
        "additions": change.additions,
        "deletions": change.deletions,
        "id": change.id,
        "undone": change.undone,
    })
}

/// A finished call in one update. The protocol has no status for a cancelled one: it is
/// reported as failed and marked in `_meta`.
fn replayed_call(
    index: usize,
    message: &SavedMessage,
    tool: &SavedToolCall,
    root: &Path,
    kept: &BTreeSet<String>,
) -> Value {
    let (status, cancelled) = match tool.status {
        SavedToolStatus::Completed => ("completed", false),
        SavedToolStatus::Failed => ("failed", false),
        SavedToolStatus::Running | SavedToolStatus::Cancelled => ("failed", true),
    };
    let outcome = if cancelled {
        CANCELLED
    } else {
        &message.content
    };
    // Not for a file that is gone since, nor for a knowledge document outside the project.
    let changed = tool.change.iter().map(|change| root.join(&change.path));
    let locations: Vec<Value> = changed
        .filter(|path| path.is_file())
        .map(|path| json!({ "path": path.to_string_lossy() }))
        .collect();
    let mut meta = json!({
        format!("{META_PREFIX}time"): message.timestamp.to_string(),
        format!("{META_PREFIX}durationMs"): tool.duration_ms,
        format!("{META_PREFIX}cancelled"): cancelled,
    });
    if let Some(change) = &tool.change {
        let mut change = change.clone();
        change.id = change.id.filter(|id| kept.contains(id));
        meta[format!("{META_PREFIX}change")] = change_meta(&change);
    }
    if let Some(asked) = &tool.asked {
        // In full, so that an editor shows the question as it was asked, not as a call.
        meta[format!("{META_PREFIX}question")] =
            json!({ "question": asked.question, "answer": asked.answer });
    }
    json!({
        "toolCallId": format!("call_{index}"),
        "title": tool.title,
        "name": tool.name,
        "kind": tool_kind(&tool.name),
        "status": status,
        "content": [{ "type": "content", "content": text(outcome) }],
        "locations": locations,
        "rawOutput": { "summary": outcome },
        "_meta": meta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> SessionRecord {
        SessionRecord::new("/work".into(), "demo".into(), "model".into())
    }

    #[test]
    fn text_continues_its_entry_until_something_else_comes_between() {
        let mut record = record();
        record.messages.push(SavedMessage::new(ROLE_USER, "hi"));
        for (role, delta) in [
            (ROLE_THOUGHT, "Let me "),
            (ROLE_THOUGHT, "see."),
            (ROLE_ASSISTANT, "I will "),
            (ROLE_ASSISTANT, "read."),
        ] {
            add_text(&mut record, role, delta);
        }
        let first = tool_started(&mut record, "read_file", "Read a.md");
        let second = tool_started(&mut record, "read_file", "Read b.md");
        // Side by side, the later one may be done first.
        tool_finished(&mut record, second, true, "Not found", Some(1), None);
        tool_finished(&mut record, first, false, "3 lines", Some(5), None);
        add_text(&mut record, ROLE_ASSISTANT, "Done.");

        let updates = replay(
            &record,
            Path::new("/work"),
            ClientFeatures::default(),
            &BTreeSet::new(),
        );

        let told: Vec<(&str, &str)> = updates
            .iter()
            .map(|(kind, fields)| {
                let shown = &fields["content"]["text"];
                (*kind, shown.as_str().or(fields["title"].as_str()).unwrap())
            })
            .collect();
        assert_eq!(
            told,
            [
                ("user_message_chunk", "hi"),
                ("agent_thought_chunk", "Let me see."),
                ("agent_message_chunk", "I will read."),
                ("tool_call", "Read a.md"),
                ("tool_call", "Read b.md"),
                ("agent_message_chunk", "Done."),
            ]
        );
        let outcomes: Vec<&Value> = updates
            .iter()
            .map(|(_, update)| &update["rawOutput"]["summary"])
            .filter(|summary| !summary.is_null())
            .collect();
        assert_eq!(outcomes, ["3 lines", "Not found"]);
    }

    #[test]
    fn a_call_that_never_ended_is_told_as_cancelled_however_the_program_ended() {
        let root = Path::new("/work");
        let mut killed = record();
        tool_started(&mut killed, "run_shell", "$ make");
        let mut stopped = killed.clone();
        cancel_open_calls(&mut stopped);

        assert_eq!(
            stopped.messages[0].tool.as_ref().unwrap().status,
            SavedToolStatus::Cancelled
        );
        for record in [killed, stopped] {
            let updates = replay(&record, root, ClientFeatures::default(), &BTreeSet::new());
            let (kind, call) = &updates[0];
            assert_eq!((*kind, &call["status"]), ("tool_call", &json!("failed")));
            assert_eq!(call["_meta"]["codevello/cancelled"], true);
            assert_eq!(call["rawOutput"]["summary"], "Cancelled");
        }
    }

    #[test]
    fn entries_the_editor_or_this_version_does_not_know_are_left_out() {
        let mut record = record();
        for role in [ROLE_COMPACTION, "from_the_future"] {
            record.messages.push(SavedMessage::new(role, "text"));
        }
        let knows = ClientFeatures {
            compaction: true,
            ..ClientFeatures::default()
        };
        let root = Path::new("/work");

        let unknown = replay(&record, root, ClientFeatures::default(), &BTreeSet::new());
        assert_eq!(unknown.len(), 0);
        let updates = replay(&record, root, knows, &BTreeSet::new());
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].0, "compaction_update");
        assert_eq!(updates[0].1["_meta"]["codevello/detail"], "text");
    }

    #[test]
    fn a_saved_mode_tightens_the_configured_one_and_never_loosens_it() {
        use PermissionMode::{AskOnWrite, Auto, ReadOnly};
        // (saved, configured, used)
        let cases = [
            (None, AskOnWrite, AskOnWrite),
            (Some(ReadOnly), AskOnWrite, ReadOnly),
            (Some(AskOnWrite), AskOnWrite, AskOnWrite),
            (Some(AskOnWrite), ReadOnly, ReadOnly),
            // The auto mode never comes back on its own, whatever the file says.
            (Some(Auto), AskOnWrite, AskOnWrite),
            (Some(Auto), ReadOnly, ReadOnly),
        ];
        for (saved, configured, used) in cases {
            let record = SessionRecord {
                mode: saved,
                ..record()
            };
            assert_eq!(mode(&record, configured), used, "{saved:?} {configured:?}");
        }
    }
}
