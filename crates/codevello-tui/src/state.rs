//! Everything a frame is rendered from: session, conversation, composer and what is open on top.

use crate::composer::{Completions, Composer};
use crate::layout::LayoutCache;
use crate::modal::{Approval, Asking, Guard, Modal};
use crate::queue::Queue;
use codevello_agent::{
    facts_by_name, AgentEvent, ApprovalDecision, AttachedFileInfo, Compaction, Question,
};
use codevello_core::{
    AppConfig, BrandIdentity, ConfigPaths, ContextBundle, PermissionMode, Place, SavedMessage,
    SeasonalEffect, SecurityFloor, SessionRecord, Theme, ThemeRegistry, AUTO_MODE_WARNING,
    DEMO_PROFILE,
};
use codevello_llm::{ContextWindow, TokenUsage};
use codevello_mcp::McpServerStatus;
use codevello_tools::{BackgroundCommands, UnifiedDiff};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Interval of the animation clock; elapsed time is derived from it so frames stay reproducible.
pub(crate) const TICK: Duration = Duration::from_millis(120);

pub(crate) struct ToolCard {
    pub call_id: String,
    /// What the tool does, e.g. `Read src/main.rs`.
    pub summary: String,
    /// What a command has printed so far, or printed in all.
    pub output: String,
    /// `None` while the tool is still running.
    pub outcome: Option<ToolOutcome>,
}

pub(crate) struct ToolOutcome {
    /// What came of it, e.g. `src/main.rs (42 lines)`, or why it failed.
    pub result: String,
    pub is_error: bool,
    pub duration_ms: u128,
    pub diff: Option<UnifiedDiff>,
}

/// One piece of a reply, kept in the order the model produced it.
pub(crate) enum Part {
    Thinking(String),
    Text(String),
    Tool(ToolCard),
}

/// A vertical scroll position. Only the view knows how text wraps, so every frame reports
/// the scrollable range through [`Scroll::resolve`] and movement stays within it.
#[derive(Default)]
pub(crate) struct Scroll {
    /// First visible row; `None` follows the end as content grows.
    top: Option<usize>,
    limit: Cell<usize>,
    page: Cell<u16>,
}

impl Scroll {
    pub fn from_top() -> Self {
        Self {
            top: Some(0),
            ..Self::default()
        }
    }

    pub fn by(&mut self, rows: i16) {
        let limit = self.limit.get();
        let top = self.top.map_or(limit, |top| top.min(limit));
        let top = top.saturating_add_signed(isize::from(rows));
        self.top = Some(top).filter(|&top| top < limit);
    }

    pub fn page(&mut self, pages: i16) {
        let page = i16::try_from(self.page.get()).unwrap_or(i16::MAX);
        self.by(pages.saturating_mul(page));
    }

    pub fn home(&mut self) {
        self.top = (self.limit.get() > 0).then_some(0);
    }

    pub fn follow(&mut self) {
        self.top = None;
    }

    /// Called by the view with the rows of content and of the viewport; returns the first
    /// row to show. For content a paragraph scrolls itself, which ends at `u16::MAX` rows.
    pub fn resolve(&self, content: usize, viewport: u16) -> u16 {
        let content = content.min(usize::from(u16::MAX));
        u16::try_from(self.resolve_rows(content, viewport)).unwrap_or(u16::MAX)
    }

    /// Like [`Self::resolve`], for a view that cuts out the visible rows itself.
    pub fn resolve_rows(&self, content: usize, viewport: u16) -> usize {
        let limit = content.saturating_sub(usize::from(viewport));
        self.limit.set(limit);
        self.page.set(viewport.saturating_sub(2).max(1));
        self.top.map_or(limit, |top| top.min(limit))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeLevel {
    Info,
    Success,
    Warning,
    Error,
}

pub(crate) enum TimelineItem {
    User {
        text: String,
        attachments: Vec<AttachedFileInfo>,
    },
    Assistant(Vec<Part>),
    Notice {
        level: NoticeLevel,
        title: String,
        body: String,
    },
}

pub(crate) struct AppState {
    pub brand: BrandIdentity,
    pub paths: ConfigPaths,
    pub config: AppConfig,
    pub themes: ThemeRegistry,
    pub theme: Theme,
    pub workspace_root: PathBuf,
    pub workspace_files: Vec<String>,
    pub context: ContextBundle,
    pub mode: PermissionMode,
    pub mcp_statuses: Vec<McpServerStatus>,
    pub session: SessionRecord,

    /// Security switches the organisation pinned; the settings show them as locked.
    pub floor: SecurityFloor,

    pub timeline: Vec<TimelineItem>,
    /// The timeline's rows as the view last laid them out. Whatever changes an item other
    /// than the last one has to say so here.
    pub layout: RefCell<LayoutCache>,
    pub scroll: Scroll,
    pub show_thinking: bool,
    pub token_usage: TokenUsage,
    /// The context window the last turn reported, and the model it belongs to.
    pub context_window: Option<(String, ContextWindow)>,
    pub composer: Composer,
    /// Messages sent while a turn was running; each starts a turn of its own when one ends.
    pub queue: Queue,
    pub background: BackgroundCommands,
    /// What the running turn waits on: an approval or, never at the same time, a question
    /// from the model. It is shown once no dialog covers it.
    pub approval: Option<Approval>,
    pub question: Option<Asking>,
    pub modal: Option<Modal>,
    pub should_quit: bool,

    /// Animation clock, advanced once per [`TICK`].
    pub tick: usize,
    /// Tick at which the running turn started; `None` while idle.
    pub busy_since: Option<usize>,
    pub activity: String,
    pub started_in_december: bool,
}

/// An empty session on the active connection.
pub(crate) fn new_session(workspace_root: &Path, config: &AppConfig) -> SessionRecord {
    let (profile, connection) = config.active_model_profile();
    SessionRecord::new(
        workspace_root.display().to_string(),
        profile.to_owned(),
        connection.model.clone(),
    )
}

impl AppState {
    pub fn display_name(&self) -> &str {
        let custom = &self.config.branding.display_name;
        let themed = &self.theme.branding.display_name;
        themed
            .as_deref()
            .or(custom.as_deref())
            .unwrap_or(&self.brand.display_name)
    }

    pub fn badge(&self) -> Option<&str> {
        let custom = &self.config.branding.badge;
        let themed = &self.theme.branding.badge;
        themed
            .as_deref()
            .or(custom.as_deref())
            .or(self.brand.badge.as_deref())
    }

    pub fn is_busy(&self) -> bool {
        self.busy_since.is_some()
    }

    /// How long the running turn has been going.
    pub fn elapsed(&self) -> Duration {
        let ticks = self.busy_since.map_or(0, |since| self.tick - since);
        TICK * u32::try_from(ticks).unwrap_or(u32::MAX)
    }

    pub fn snow_active(&self) -> bool {
        match self.config.seasonal_effect {
            SeasonalEffect::Snow => true,
            SeasonalEffect::Off => false,
            SeasonalEffect::Auto => self.theme.id == "winter" || self.started_in_december,
        }
    }

    pub fn completions(&self) -> Completions<'_> {
        self.composer.completions(&self.workspace_files)
    }

    pub fn is_demo(&self) -> bool {
        self.config.active_model_profile().0 == DEMO_PROFILE
    }

    /// Nothing was asked yet and no connection exists: the start screen explains the basics.
    pub fn is_first_run(&self) -> bool {
        let only_demo = self.config.profiles.keys().all(|name| name == DEMO_PROFILE);
        self.timeline.is_empty() && only_demo
    }

    pub fn notify(
        &mut self,
        level: NoticeLevel,
        title: impl Into<String>,
        body: impl Into<String>,
    ) {
        self.timeline.push(TimelineItem::Notice {
            level,
            title: title.into(),
            body: body.into(),
        });
    }

    pub fn record(&mut self, role: &str, content: String) {
        let message = SavedMessage::new(role, content);
        self.session.messages.push(message);
    }

    /// The context window of the model in use: as its last turn found it, or else as its name
    /// and the configuration say.
    pub fn window(&self) -> ContextWindow {
        let (_, profile) = self.config.active_model_profile();
        match &self.context_window {
            Some((model, window)) if *model == profile.model => *window,
            _ => facts_by_name(profile, &profile.model).window,
        }
    }

    /// Forgets the conversation: the timeline, the token count, and the session that would
    /// otherwise be written to disk on exit with everything that was just cleared.
    pub fn start_over(&mut self) {
        self.timeline.clear();
        self.layout.get_mut().clear();
        self.token_usage = TokenUsage::default();
        self.session = new_session(&self.workspace_root, &self.config);
        self.scroll.follow();
    }

    pub fn finish_turn(&mut self) {
        self.busy_since = None;
        self.activity.clear();
        self.approval = None;
        self.close_question();
    }

    /// Whether the turn is waiting for the user to approve or answer something.
    pub fn is_asking(&self) -> bool {
        self.approval.is_some() || self.question.is_some()
    }

    /// Takes the open question off the screen and gives the composer its draft back.
    pub fn close_question(&mut self) -> Option<Question> {
        let asking = self.question.take()?;
        self.composer.set(asking.draft);
        Some(asking.question)
    }

    pub fn show_message(&mut self, text: String, attachments: Vec<AttachedFileInfo>) {
        self.record("user", text.clone());
        self.timeline.push(TimelineItem::User { text, attachments });
    }

    /// Shows what the running turn has read of the queue, behind what it had said by then.
    pub fn show_taken(&mut self) {
        for taken in self.queue.taken() {
            self.record_reply();
            for problem in taken.problems {
                self.not_attached(problem);
            }
            self.show_message(taken.text, taken.attachments);
        }
    }

    pub fn not_attached(&mut self, why: String) {
        self.notify(NoticeLevel::Warning, "Not attached", why);
    }

    /// Hands the queued messages back to the composer, ahead of the draft, instead of
    /// sending them.
    pub fn unqueue(&mut self) {
        let mut parts = self.queue.drain();
        if !parts.is_empty() {
            parts.push(std::mem::take(&mut self.composer.text));
            self.composer.set(parts.join("\n").trim_end());
        }
    }

    /// Persists the user config and returns a message suited as inline feedback.
    pub fn save_config(&mut self) -> Result<String, String> {
        self.config
            .save_user_config(&self.paths)
            .map(|()| "Saved".to_owned())
            .map_err(|e| format!("Could not save settings: {e}"))
    }

    /// Writes a place that may always be read into the user's settings and says so. Where that
    /// fails, the answer holds for the session.
    pub fn keep_readable(&mut self, place: &Place) -> ApprovalDecision {
        let before = self.config.security.readable_folders.clone();
        self.config.security.add_readable_folder(&place.root);
        match self.save_config() {
            Ok(_) => {
                let body = format!(
                    "{} can be read in every session. The Security tab of /config takes it back.",
                    place.root.display()
                );
                self.notify(NoticeLevel::Info, "Saved in your settings", body);
                ApprovalDecision::AllowAlways
            }
            Err(problem) => {
                self.config.security.readable_folders = before;
                let body = format!("{problem}. It is allowed for this session.");
                self.notify(NoticeLevel::Warning, "Not saved", body);
                ApprovalDecision::AllowForSession
            }
        }
    }

    pub fn apply(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::ThinkingDelta(delta) => {
                self.activity = "Thinking…".into();
                self.streamed(Part::Thinking).push_str(&delta);
            }
            AgentEvent::TextDelta(delta) => {
                self.activity = "Writing…".into();
                self.streamed(Part::Text).push_str(&delta);
            }
            AgentEvent::ToolStarted {
                call_id, summary, ..
            } => {
                self.activity.clone_from(&summary);
                self.reply().push(Part::Tool(ToolCard {
                    call_id,
                    summary,
                    output: String::new(),
                    outcome: None,
                }));
            }
            AgentEvent::ToolOutput { call_id, output } => self.show_output(&call_id, output),
            AgentEvent::ToolFinished {
                call_id,
                summary: result,
                is_error,
                duration_ms,
                output,
                diff,
                ..
            } => {
                self.activity = "Reading the result…".into();
                self.show_output(&call_id, output.unwrap_or_default());
                let outcome = ToolOutcome {
                    result,
                    is_error,
                    duration_ms,
                    diff,
                };
                self.finish_tool(&call_id, outcome);
            }
            AgentEvent::ApprovalRequested(request) => {
                self.activity = "Waiting for your approval…".into();
                self.approval = Some(Approval::new(request));
            }
            AgentEvent::QuestionAsked(question) => self.ask(question),
            AgentEvent::OutputTruncated { max_tokens } => self.explain_cut_off(max_tokens),
            AgentEvent::Compacted(done) => self.explain_compaction(done),
            AgentEvent::CompactionFailed(why) => {
                // As for a cut off answer: the notice splits the reply on screen.
                self.record_reply();
                self.notify(NoticeLevel::Warning, "History not compacted", why);
            }
            AgentEvent::McpAuthRequired { server, detail } => {
                self.explain_sign_in(&server, &detail);
            }
            AgentEvent::UsageUpdated { usage, window } => {
                self.token_usage = usage;
                let (_, profile) = self.config.active_model_profile();
                self.context_window = Some((profile.model.clone(), window));
            }
            AgentEvent::Error(error) => {
                // What failed this request would fail the queued ones too.
                self.unqueue();
                self.notify(NoticeLevel::Error, "Request failed", error);
            }
            // The terminal keeps what was said, not what the model was sent.
            // The terminal has no files open, so it is never asked about unsaved changes.
            // The error that follows a refusal of images says it all.
            AgentEvent::HistoryChanged(_)
            | AgentEvent::UnsavedChanges(_)
            | AgentEvent::Proposed { .. }
            | AgentEvent::ImagesRefused { .. } => {}
            AgentEvent::MessagesTaken => self.show_taken(),
            AgentEvent::TurnCompleted => {
                self.record_reply();
                self.finish_turn();
            }
        }
    }

    /// Shows the model's question. The composer takes the answer, so what was being typed
    /// there is set aside until the question is closed.
    fn ask(&mut self, question: Question) {
        self.activity = "Waiting for your answer…".into();
        let draft = std::mem::take(&mut self.composer.text);
        self.composer.clear();
        self.question = Some(Asking {
            question,
            selected: 0,
            draft,
            guard: Guard::default(),
        });
    }

    pub fn warn_of_auto_mode(&mut self) {
        self.notify(NoticeLevel::Warning, "Auto mode is on", AUTO_MODE_WARNING);
    }

    fn explain_sign_in(&mut self, server: &str, detail: &str) {
        let app = &self.brand.app_id;
        let fix = format!("Run `{app} mcp login {server}` in a terminal to sign in again.");
        let title = format!("MCP sign-in required ({server})");
        self.notify(NoticeLevel::Warning, title, format!("{detail}\n{fix}"));
    }

    fn explain_cut_off(&mut self, max_tokens: u32) {
        // The notice ends the reply on screen; what was written of it still belongs in the session.
        self.record_reply();
        let body = format!(
            "The model reached its output limit of {max_tokens} tokens, so the answer is \
             incomplete. Raise `max_tokens` under `[profiles.{}]` in {} to allow longer answers.",
            self.config.active_model_profile().0,
            self.paths.user_config_file.display()
        );
        self.notify(NoticeLevel::Warning, "Answer cut off", body);
    }

    fn explain_compaction(&mut self, done: Compaction) {
        if done.after == done.before {
            let body = "The conversation is still short enough to keep as it is.";
            return self.notify(NoticeLevel::Info, "Nothing to compact", body);
        }
        // Between two tool rounds, the notice splits the reply on screen; what was written of
        // it still belongs in the session. A reply before `/compact` is already there.
        if done.automatic {
            self.record_reply();
        }
        // The meter described the history that was just replaced.
        self.token_usage = TokenUsage::default();
        let why = if done.automatic {
            "The context window was almost full: "
        } else {
            ""
        };
        let how = if done.summarised {
            "summarised by the model"
        } else {
            "kept as one-line previews because the summary request failed"
        };
        let body = format!("{why}{} → {} messages, {how}.", done.before, done.after);
        self.notify(NoticeLevel::Success, "History compacted", body);
    }

    /// Saves the reply that just ended to the session, unless a notice ended the turn instead.
    fn record_reply(&mut self) {
        if let Some(TimelineItem::Assistant(parts)) = self.timeline.last() {
            let texts = parts.iter().filter_map(|part| match part {
                Part::Text(text) if !text.trim().is_empty() => Some(text.trim()),
                _ => None,
            });
            let content = texts.collect::<Vec<_>>().join("\n\n");
            if !content.is_empty() {
                self.record("assistant", content);
            }
        }
    }

    /// The reply being streamed, started on demand.
    fn reply(&mut self) -> &mut Vec<Part> {
        if !matches!(self.timeline.last(), Some(TimelineItem::Assistant(_))) {
            self.timeline.push(TimelineItem::Assistant(Vec::new()));
        }
        match self.timeline.last_mut() {
            Some(TimelineItem::Assistant(parts)) => parts,
            _ => unreachable!("the timeline ends with the reply ensured above"),
        }
    }

    /// The thinking or text at the end of the reply, as built by `kind`, for a delta to
    /// continue; a tool call or a change of kind in between starts a new part.
    fn streamed(&mut self, kind: fn(String) -> Part) -> &mut String {
        let parts = self.reply();
        let wanted = std::mem::discriminant(&kind(String::new()));
        if parts.last().map(std::mem::discriminant) != Some(wanted) {
            parts.push(kind(String::new()));
        }
        match parts.last_mut() {
            Some(Part::Thinking(text) | Part::Text(text)) => text,
            _ => unreachable!("`kind` builds thinking or text"),
        }
    }

    fn finish_tool(&mut self, call_id: &str, outcome: ToolOutcome) {
        if let Some(card) = self.changing_card(call_id) {
            card.outcome = Some(outcome);
        }
    }

    fn show_output(&mut self, call_id: &str, output: String) {
        if let Some(card) = self.changing_card(call_id) {
            card.output = output;
        }
    }

    /// The tool card of a call, about to change. It is looked up by call id because a notice
    /// may have split its reply.
    fn changing_card(&mut self, call_id: &str) -> Option<&mut ToolCard> {
        let replies = self.timeline.iter_mut().enumerate().rev();
        let mut cards = replies
            .filter_map(|(index, item)| match item {
                TimelineItem::Assistant(parts) => Some((index, parts)),
                _ => None,
            })
            .flat_map(|(index, parts)| parts.iter_mut().map(move |part| (index, part)))
            .filter_map(|(index, part)| match part {
                Part::Tool(card) => Some((index, card)),
                _ => None,
            });
        let (index, card) = cards.find(|(_, card)| card.call_id == call_id)?;
        self.layout.get_mut().invalidate(index);
        Some(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_stays_within_what_the_view_reported() {
        let mut scroll = Scroll::default();
        scroll.by(-5);
        assert_eq!(
            scroll.resolve(100, 20),
            80,
            "nothing is known to scroll yet"
        );

        scroll.by(-3);
        assert_eq!(scroll.resolve(100, 20), 77);
        scroll.page(-1);
        assert_eq!(scroll.resolve(100, 20), 59);
        scroll.home();
        scroll.by(-9);
        assert_eq!(scroll.resolve(100, 20), 0);
        scroll.by(1);
        assert_eq!(scroll.resolve(100, 20), 1);
    }

    #[test]
    fn a_conversation_longer_than_a_paragraph_can_scroll_is_reachable_to_both_ends() {
        let mut scroll = Scroll::default();
        assert_eq!(scroll.resolve_rows(100_000, 20), 99_980);
        scroll.by(-10);
        assert_eq!(scroll.resolve_rows(100_000, 20), 99_970);
        scroll.home();
        assert_eq!(scroll.resolve_rows(100_000, 20), 0);
    }

    #[test]
    fn a_scrolled_view_stays_put_and_the_end_follows_new_content() {
        let mut scroll = Scroll::default();
        scroll.resolve(100, 20);
        scroll.by(-10);
        assert_eq!(
            scroll.resolve(130, 20),
            70,
            "new output must not move the view"
        );

        scroll.by(i16::MAX);
        assert_eq!(scroll.resolve(130, 20), 110);
        assert_eq!(
            scroll.resolve(150, 20),
            130,
            "back at the end it follows again"
        );
    }
}
