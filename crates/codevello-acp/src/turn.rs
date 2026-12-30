//! One turn of the agent, told to the editor as it happens.

use crate::chats::{Asking, Chats};
use crate::context;
use crate::messages::tell_taken;
use crate::prompt::{assemble, Assembled};
use crate::protocol::{
    approval_call, approval_decision, approval_options, diff_content, goes_on, output_content,
    question_answer, question_form, text, tool_kind, unsaved_request, update, ClientFeatures,
};
use crate::rpc::{Outbox, RpcError};
use crate::server::locked;
use crate::session::{Session, Work};
use crate::transcript::{self, ROLE_COMPACTION, ROLE_THOUGHT};
use crate::META_PREFIX;
use codevello_agent::{
    AgentEvent, ApprovalDecision, ApprovalKind, ApprovalRequest, Compaction, Connection, Prompt,
    Question,
};
use codevello_core::{
    AppConfig, BrandIdentity, ChangeTexts, ConfigError, ConfigPaths, PermissionMode, Place,
    SavedChange, SavedMessage, ROLE_ASSISTANT, ROLE_USER,
};
use codevello_llm::{ContextWindow, TokenUsage};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use tokio::sync::mpsc;

const AGENT_EVENT_BUFFER: usize = 256;

/// Reasons an editor can act on: another model or a repetition without the images.
const IMAGES_UNSUPPORTED: &str = "images_unsupported";
const IMAGE_REFUSED: &str = "image_refused";

/// What the reporter of a turn needs besides the session it reports on.
#[derive(Clone)]
pub(crate) struct Channel {
    pub out: Outbox,
    pub features: ClientFeatures,
    pub brand: BrandIdentity,
    pub paths: ConfigPaths,
}

impl Channel {
    pub(crate) async fn update(&self, session: &Session, kind: &str, fields: Value) {
        let params = update(&session.id, kind, fields);
        self.out.notify("session/update", params).await;
    }

    /// Something the user should know that is not part of the answer. An editor without
    /// notices gets it as a paragraph of the answer instead.
    pub(crate) async fn notice(
        &self,
        session: &Session,
        severity: &str,
        title: &str,
        description: &str,
    ) {
        if self.features.notices {
            let fields = json!({
                "severity": severity,
                "title": title,
                "description": description,
            });
            return self.update(session, "notice", fields).await;
        }
        let paragraph = format!("\n\n> **{title}.** {description}\n\n");
        let fields = json!({ "content": text(&paragraph) });
        self.update(session, "agent_message_chunk", fields).await;
    }

    /// Saves the conversation as it is now. A failure must not end the turn, but the user
    /// has to know that the conversation will not outlive the window.
    pub(crate) async fn save(&self, session: &Session) {
        if let Some(problem) = session.transcript.save().await {
            self.notice(session, "warning", "Conversation not saved", &problem)
                .await;
        }
    }
}

/// Why a turn failed.
pub(crate) struct Failure {
    pub error: RpcError,
    /// What does it again.
    pub again: Work,
}

/// Runs one turn of `session` and returns why it failed, if it did. Dropped half-way, as a
/// cancelled turn is, it leaves nothing running. With `without_images` the conversation goes
/// on without those it has so far.
pub(crate) async fn run(
    channel: &Channel,
    chats: &Chats,
    session: &Session,
    work: Work,
    connection: Connection,
    without_images: bool,
) -> Option<Failure> {
    let mut engine = session.engine.lock().await;
    if without_images {
        engine.leave_out_images();
    }
    context::count(session, &engine).await;
    let mut reporter = Reporter::new(channel, chats, session);
    let prompt = if let Work::Prompt(blocks) = &work {
        let assembled = assemble(&engine, &session.root, blocks).await;
        let has_images = !assembled.prompt.images.is_empty() && !without_images;
        if has_images && connection.sees_images().await == Some(false) {
            // Nothing was said yet: the user decides before anything is sent.
            return Some(Failure {
                error: RpcError::refused(IMAGES_UNSUPPORTED, unseen(session)),
                again: work,
            });
        }
        let mut prompt = prompted(channel, session, assembled).await;
        if without_images {
            prompt.leave_out_images();
        }
        Some(prompt)
    } else {
        session.transcript.note(transcript::drop_unfinished);
        None
    };
    let (events, mut incoming) = mpsc::channel(AGENT_EVENT_BUFFER);
    let turn = async {
        match prompt {
            Some(prompt) => engine.run_turn(prompt, &connection, events).await,
            None => engine.resume_turn(&connection, events).await,
        }
    };
    let report = async {
        while let Some(event) = incoming.recv().await {
            reporter.report(event).await;
        }
    };
    tokio::join!(turn, report);
    let message = reporter.error?;
    let error = match reporter.refused_images {
        Some(true) => RpcError::refused(IMAGES_UNSUPPORTED, message),
        Some(false) => RpcError::refused(IMAGE_REFUSED, message),
        None => RpcError::failed(message),
    };
    Some(Failure {
        error,
        again: Work::Resume,
    })
}

/// Adds a prompt to the conversation, says what is missing in it, and returns what goes to the
/// model.
async fn prompted(channel: &Channel, session: &Session, assembled: Assembled) -> Prompt {
    let is_first = session.transcript.title().is_none();
    note_prompt(session, &assembled, session.mode().await);
    announce_prompt(channel, session, &assembled, is_first).await;
    assembled.prompt
}

pub(crate) fn note_prompt(session: &Session, assembled: &Assembled, mode: PermissionMode) {
    let config = session.config();
    session.transcript.note(|record| {
        let (profile, connection) = config.active_model_profile();
        profile.clone_into(&mut record.profile);
        record.model.clone_from(&connection.model);
        record.mode = Some(mode);
        record.messages.push(SavedMessage {
            attachments: assembled.attached.clone(),
            images: assembled.prompt.images.clone(),
            ..SavedMessage::new(ROLE_USER, assembled.written.clone())
        });
    });
}

/// The rest of a prompt that [`note_prompt`] has added. The first one of a conversation gives
/// it its title.
pub(crate) async fn announce_prompt(
    channel: &Channel,
    session: &Session,
    assembled: &Assembled,
    is_first: bool,
) {
    let notice = |severity, title, body| channel.notice(session, severity, title, body);
    for refused in &assembled.refused {
        notice("warning", "Not attached", refused).await;
    }
    for shortened in &assembled.shortened {
        notice("info", "Attached in part", shortened).await;
    }
    let images = &assembled.prompt.images;
    if !images.is_empty() {
        // Saved first: until then the conversation has no place on the disk.
        channel.save(session).await;
        session.transcript.keep_images(images.clone()).await;
    }
    if let Some(title) = session.transcript.title().filter(|_| is_first) {
        let fields = json!({ "title": title });
        channel.update(session, "session_info_update", fields).await;
    }
}

fn unseen(session: &Session) -> String {
    let model = session.sight().model;
    format!(
        "The model {model} does not see images. Choose another model, or send the message \
         without them. If the model does see them, set `images` of the connection to `yes`."
    )
}

/// Compacts the conversation because the user asked for it, and says what came of it. Dropped
/// half-way, it leaves the conversation as it was.
pub(crate) async fn compact(
    channel: &Channel,
    chats: &Chats,
    session: &Session,
    connection: Connection,
) {
    let mut engine = session.engine.lock().await;
    let done = engine.compact(&connection).await;
    let reporter = Reporter::new(channel, chats, session);
    if done.after == done.before {
        let body = "The conversation is still too short to gain anything from it.";
        return reporter.notice("info", "Nothing to compact", body).await;
    }
    reporter.compacted(done).await;
    context::count(session, &engine).await;
    // The provider has not counted the shorter conversation yet.
    let usage = TokenUsage {
        total_tokens: locked(&session.usage).estimate(),
        estimated: true,
        ..TokenUsage::default()
    };
    let fields = usage_fields(&usage, session.window());
    reporter.update("usage_update", fields).await;
}

/// The id an editor knows a tool call by. The protocol asks for one that is unique in the
/// session, and a model may repeat its own from one answer to the next: an approval would
/// then land on a call the user has already answered.
fn call_id_for_editor() -> String {
    format!("call_{}", uuid::Uuid::new_v4().simple())
}

/// Ends the turn in the conversation, whether it finished, failed or was cancelled, and saves
/// it with everything the engine has to go on with.
pub(crate) async fn close(channel: &Channel, session: &Session) {
    // Read by a turn that was stopped before it could say so.
    tell_taken(channel, session).await;
    let history = session.engine.lock().await.saved_history();
    let mode = session.mode().await;
    session.transcript.note(|record| {
        transcript::cancel_open_calls(record);
        record.history = serde_json::to_value(history).ok();
        record.mode = Some(mode);
    });
    channel.save(session).await;
}

/// How full the context is. A size nobody knows is 0, which no meter can be drawn from; the
/// protocol has no word for that, nor for where the numbers come from, so `_meta` says it.
pub(crate) fn usage_fields(usage: &TokenUsage, window: ContextWindow) -> Value {
    let mut details = json!({
        "used": if usage.estimated { "estimated" } else { "measured" },
        "window": window.source,
    });
    // A conversation that was opened again only knows its total.
    if usage.prompt_tokens > 0 {
        details["inputTokens"] = usage.prompt_tokens.into();
        details["cachedTokens"] = usage.cached_tokens.into();
        details["outputTokens"] = usage.completion_tokens.into();
        details["reasoningTokens"] = usage.reasoning_tokens.into();
    }
    json!({
        "used": usage.total_tokens,
        "size": window.tokens.unwrap_or(0),
        "_meta": { format!("{META_PREFIX}usage"): details },
    })
}

struct OpenCall {
    /// The id the editor knows it by.
    id: String,
    /// Where it stands in the conversation.
    at: usize,
}

struct Reporter<'a> {
    channel: &'a Channel,
    chats: &'a Chats,
    session: &'a Session,
    /// Calls that have started and not finished, by the model's id.
    open: HashMap<String, OpenCall>,
    /// The call that wants to change a file and asks about it, by the model's id.
    asking: Option<(String, Asking<'a>)>,
    error: Option<String>,
    /// Set if images were the reason: because of the model, or because of one image.
    refused_images: Option<bool>,
}

impl<'a> Reporter<'a> {
    fn new(channel: &'a Channel, chats: &'a Chats, session: &'a Session) -> Self {
        Self {
            channel,
            chats,
            session,
            open: HashMap::new(),
            asking: None,
            error: None,
            refused_images: None,
        }
    }

    /// Notes that a call asks about the file at `path`, and says which other chats have to do
    /// with it. Noted first: of two that ask at the same time, one at least gets to know.
    fn asks_about(&mut self, call_id: &str, path: &Path, shown: &str) -> Option<Value> {
        // Let go of the last one first, or it would take the new note along.
        self.asking = None;
        self.asking = Some((call_id.to_owned(), self.session.files.ask(path)));
        self.chats.same_file(self.session, path, shown)
    }

    async fn update(&self, kind: &str, fields: Value) {
        self.channel.update(self.session, kind, fields).await;
    }

    /// The id the editor has for a call of the model.
    fn known(&self, call_id: &str) -> &str {
        self.open.get(call_id).map_or("", |call| &call.id)
    }

    async fn report(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::TextDelta(delta) => {
                self.said(ROLE_ASSISTANT, &delta);
                self.chunk("agent_message_chunk", &delta).await;
            }
            AgentEvent::ThinkingDelta(delta) => {
                self.said(ROLE_THOUGHT, &delta);
                self.chunk("agent_thought_chunk", &delta).await;
            }
            AgentEvent::ToolStarted {
                call_id,
                tool_name,
                summary,
            } => self.tool_started(call_id, &tool_name, &summary).await,
            AgentEvent::ToolOutput { call_id, output } => {
                self.tool_output(&call_id, &output).await;
            }
            AgentEvent::ToolFinished { .. } => self.tool_finished(event).await,
            AgentEvent::ApprovalRequested(request) => self.ask_approval(request).await,
            AgentEvent::QuestionAsked(question) => self.ask_question(question).await,
            AgentEvent::UnsavedChanges(file) => {
                let policy = self.session.policy.read().await.clone();
                let resolved = policy.resolve_path(Path::new(&file.path)).ok();
                let same_file =
                    resolved.and_then(|path| self.asks_about(&file.call_id, &path, &file.path));
                let call = self.known(&file.call_id);
                let params = unsaved_request(&self.session.id, call, &file.path, same_file);
                let answer = self
                    .channel
                    .out
                    .request("session/request_permission", params);
                let _ = file.responder.send(goes_on(&answer.await));
            }
            AgentEvent::OutputTruncated { max_tokens } => {
                let body = format!(
                    "The model reached its output limit of {max_tokens} tokens, so the answer is \
                     incomplete. Raise `max_tokens` of the connection to allow longer answers."
                );
                self.notice("warning", "Answer cut off", &body).await;
            }
            AgentEvent::Compacted(done) => self.compacted(done).await,
            AgentEvent::CompactionFailed(why) => {
                self.notice("warning", "History not compacted", &why).await;
            }
            AgentEvent::McpAuthRequired { server, detail } => {
                self.sign_in_required(&server, &detail).await;
            }
            AgentEvent::UsageUpdated { usage, window } => {
                self.update("usage_update", usage_fields(&usage, window))
                    .await;
                locked(&self.session.usage).last = usage;
            }
            AgentEvent::ImagesRefused { by_model } => self.refused_images = Some(by_model),
            AgentEvent::Error(message) => {
                self.error.get_or_insert(message);
            }
            AgentEvent::HistoryChanged(history) => {
                locked(&self.session.usage).history_changed(&history);
                let history = serde_json::to_value(history).ok();
                self.session
                    .transcript
                    .note(|record| record.history = history);
                self.channel.save(self.session).await;
            }
            AgentEvent::Proposed { call_id, proposal } => {
                let Some(OpenCall { id: known, .. }) = self.open.get(&call_id) else {
                    return;
                };
                let meta = json!({ format!("{META_PREFIX}proposal"): proposal });
                let fields = json!({ "toolCallId": known, "_meta": meta });
                self.update("tool_call_update", fields).await;
            }
            AgentEvent::MessagesTaken => tell_taken(self.channel, self.session).await,
            AgentEvent::TurnCompleted => {}
        }
    }

    async fn sign_in_required(&self, server: &str, detail: &str) {
        self.session.mcp.sign_in_required(server, detail).await;
        let how = if self.channel.features.mcp {
            "Sign in again in the settings of the MCP servers.".to_owned()
        } else {
            let app = &self.channel.brand.app_id;
            format!("Run `{app} mcp login {server}` in a terminal to sign in again.")
        };
        let title = format!("MCP sign-in required ({server})");
        let body = format!("{detail}\n{how}");
        self.notice("warning", &title, &body).await;
    }

    fn said(&self, role: &str, delta: &str) {
        let transcript = &self.session.transcript;
        transcript.note(|record| transcript::add_text(record, role, delta));
    }

    async fn chunk(&self, kind: &str, delta: &str) {
        self.update(kind, json!({ "content": text(delta) })).await;
    }

    async fn tool_started(&mut self, call_id: String, tool_name: &str, summary: &str) {
        let known = call_id_for_editor();
        let fields = json!({
            "toolCallId": known,
            "title": summary,
            "name": tool_name,
            "kind": tool_kind(tool_name),
            "status": "in_progress",
        });
        let mut at = 0;
        self.session
            .transcript
            .note(|record| at = transcript::tool_started(record, tool_name, summary));
        self.update("tool_call", fields).await;
        self.open.insert(call_id, OpenCall { id: known, at });
        // Should the program be killed during the call, the user still finds it.
        self.channel.save(self.session).await;
    }

    /// Reports how a call ended, and keeps what it changed. Takes no other event.
    async fn tool_finished(&mut self, event: AgentEvent) {
        let AgentEvent::ToolFinished {
            call_id,
            summary,
            is_error,
            duration_ms,
            output,
            change,
            diff,
            ..
        } = event
        else {
            return;
        };
        if let (Some(change), false) = (&change, is_error) {
            self.session.files.note_changed(&change.absolute_path);
        }
        if self.asking.as_ref().is_some_and(|(of, _)| *of == call_id) {
            self.asking = None;
        }
        let duration_ms = u64::try_from(duration_ms).ok();
        let mut changed = diff.map(|diff| SavedChange {
            path: diff.path,
            additions: diff.additions,
            deletions: diff.deletions,
            id: None,
            undone: false,
        });
        if let (Some(changed), Some(change), false) = (&mut changed, &change, is_error) {
            let texts = ChangeTexts {
                before: change.before.clone(),
                after: change.after.clone(),
            };
            changed.id = self.session.transcript.keep_change(texts).await;
        }
        let mut meta = json!({ format!("{META_PREFIX}durationMs"): duration_ms });
        if let Some(changed) = &changed {
            meta[format!("{META_PREFIX}change")] = transcript::change_meta(changed);
        }
        let Some(OpenCall { id: known, at }) = self.open.remove(&call_id) else {
            return;
        };
        self.session.transcript.note(|record| {
            transcript::tool_finished(record, at, is_error, &summary, duration_ms, changed);
        });
        let result = match &change {
            Some(change) => diff_content(change, &summary),
            None => json!({ "type": "content", "content": text(&summary) }),
        };
        let printed = output.as_deref().map(output_content);
        let content: Vec<Value> = printed.into_iter().chain([result]).collect();
        let mut raw = json!({ "summary": summary });
        if let Some(output) = output {
            raw["output"] = output.into();
        }
        let fields = json!({
            "toolCallId": known,
            "status": if is_error { "failed" } else { "completed" },
            "content": content,
            "rawOutput": raw,
            "_meta": meta,
        });
        self.update("tool_call_update", fields).await;
    }

    /// What a running command has printed so far. The protocol has an update replace the
    /// content of a call, so each one carries all of it.
    async fn tool_output(&self, call_id: &str, output: &str) {
        let Some(OpenCall { id: known, .. }) = self.open.get(call_id) else {
            return;
        };
        let fields = json!({
            "toolCallId": known,
            "content": [output_content(output)],
            "rawOutput": { "output": output },
        });
        self.update("tool_call_update", fields).await;
    }

    /// Puts the approval to the editor's user and hands the decision to the engine. While
    /// the editor is asked, the call counts as pending.
    async fn ask_approval(&mut self, request: ApprovalRequest) {
        let same_file = match (&request.kind, &request.change) {
            (ApprovalKind::FileWrite { diff }, Some(change)) => {
                self.asks_about(&request.call_id, &change.absolute_path, &diff.path)
            }
            _ => None,
        };
        let mode = self.session.mode().await;
        let options = approval_options(&request.kind, mode);
        let call_id = self.known(&request.call_id);
        let params = json!({
            "sessionId": self.session.id,
            "toolCall": approval_call(
                call_id,
                &request.kind,
                request.change.as_ref(),
                &request.reason,
                same_file,
            ),
            "options": &options,
        });
        let asked = "session/request_permission";
        let answer = self.channel.out.request(asked, params).await;
        let mut decision = approval_decision(&answer, &options);
        if let (ApprovalKind::ReadElsewhere { place }, ApprovalDecision::AllowAlways) =
            (&request.kind, decision)
        {
            decision = self.keep_readable(place).await;
        }
        if decision != ApprovalDecision::Deny {
            let fields = json!({ "toolCallId": call_id, "status": "in_progress" });
            self.update("tool_call_update", fields).await;
        }
        let _ = request.responder.send(decision);
    }

    /// Writes a place that may always be read into the user's settings and opens it in every
    /// chat. Where that fails, the answer holds for this chat.
    async fn keep_readable(&self, place: &Place) -> ApprovalDecision {
        let (paths, project) = (self.channel.paths.clone(), self.session.root.clone());
        let folder = place.root.clone();
        let saved = tokio::task::spawn_blocking(move || {
            AppConfig::update(&paths, &project, |config| {
                config.security.add_readable_folder(&folder);
                Ok::<_, ConfigError>(())
            })
        });
        if let Ok(Ok((config, ()))) = saved.await {
            for session in self.chats.all() {
                session.set_readable_folders(&config).await;
            }
            return ApprovalDecision::AllowAlways;
        }
        let why = "Your settings could not be written, so reading there is allowed for this chat \
                   only.";
        self.notice("warning", "Not saved", why).await;
        ApprovalDecision::AllowForSession
    }

    /// Puts the model's question to the user as a form. An editor without forms cannot ask,
    /// which the model is told the same way as a user who declines.
    async fn ask_question(&self, asked: Question) {
        let answer = if self.channel.features.forms {
            let form = question_form(
                &self.session.id,
                asked.call_id.as_deref().map(|call| self.known(call)),
                &asked.question,
                &asked.options,
            );
            let answer = self.channel.out.request("elicitation/create", form).await;
            question_answer(&answer)
        } else {
            None
        };
        if let Some(OpenCall { at, .. }) = asked.call_id.as_ref().and_then(|c| self.open.get(c)) {
            self.session.transcript.note(|record| {
                transcript::question_answered(record, *at, &asked.question, answer.as_deref());
            });
        }
        let _ = asked.responder.send(answer);
    }

    async fn compacted(&self, done: Compaction) {
        // What was counted described the conversation as it was.
        locked(&self.session.usage).last = TokenUsage::default();
        let how = if done.summarised {
            "summarised by the model"
        } else {
            "kept as one-line previews because the summary request failed"
        };
        let why = if done.automatic {
            "The context window was almost full"
        } else {
            "As you asked"
        };
        let (before, after) = (done.before, done.after);
        let body = format!("{why}: {before} → {after} messages, {how}.");
        self.session.transcript.note(|record| {
            let entry = SavedMessage::new(ROLE_COMPACTION, body.as_str());
            record.messages.push(entry);
        });
        if !self.channel.features.compaction {
            return self.notice("info", "History compacted", &body).await;
        }
        let fields = json!({
            // Never used twice in a session, as the protocol requires.
            "compactionId": format!("cmp_{}", uuid::Uuid::new_v4().simple()),
            "status": "completed",
            "_meta": { format!("{META_PREFIX}detail"): body },
        });
        self.update("compaction_update", fields).await;
    }

    async fn notice(&self, severity: &str, title: &str, description: &str) {
        self.channel
            .notice(self.session, severity, title, description)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_llm::WindowSource;

    #[test]
    fn a_meter_can_tell_measured_estimated_and_unknown_apart() {
        let measured = TokenUsage {
            prompt_tokens: 90,
            completion_tokens: 10,
            total_tokens: 100,
            cached_tokens: 60,
            reasoning_tokens: 4,
            estimated: false,
        };
        let known = ContextWindow {
            tokens: Some(1_000),
            source: WindowSource::Server,
        };
        assert_eq!(
            usage_fields(&measured, known),
            json!({
                "used": 100,
                "size": 1_000,
                "_meta": { "codevello/usage": {
                    "used": "measured", "window": "server", "inputTokens": 90,
                    "cachedTokens": 60, "outputTokens": 10, "reasoningTokens": 4,
                } },
            })
        );
        let estimated = TokenUsage {
            total_tokens: 100,
            estimated: true,
            ..TokenUsage::default()
        };
        assert_eq!(
            usage_fields(&estimated, ContextWindow::default()),
            json!({
                "used": 100,
                "size": 0,
                "_meta": { "codevello/usage": { "used": "estimated", "window": "unknown" } },
            })
        );
    }
}
