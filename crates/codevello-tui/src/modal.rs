//! What captures the keyboard: approvals, questions, the pickers and the help overlay.

use crate::app::App;
use crate::input::{is_ctrl, Chord};
use crate::settings::Settings;
use crate::state::{NoticeLevel, Scroll};
use codevello_agent::{ApprovalDecision, ApprovalKind, ApprovalRequest, Question};
use codevello_core::{AppConfig, PermissionMode, DEMO_PROFILE};
use crossterm::event::{KeyCode, KeyEvent};
use std::borrow::Cow;
use std::cell::Cell;

/// Every mode a session can be switched to.
pub(crate) const MODES: [PermissionMode; 3] = [
    PermissionMode::ReadOnly,
    PermissionMode::AskOnWrite,
    PermissionMode::Auto,
];
/// Those a session can start in, which are also the ones Shift+Tab steps through.
pub(crate) const DEFAULT_MODES: [PermissionMode; 2] =
    [PermissionMode::ReadOnly, PermissionMode::AskOnWrite];

/// What a mode means: in the few words of the status bar, and as a sentence.
pub(crate) fn describe(mode: PermissionMode) -> (&'static str, &'static str) {
    match mode {
        PermissionMode::ReadOnly => (
            "changes blocked",
            "Edits are refused; every shell command asks.",
        ),
        PermissionMode::AskOnWrite => (
            "asks before changes",
            "Every change is shown first and needs approval.",
        ),
        PermissionMode::Auto => (
            "asks for risky steps",
            "Edits and commands run at once; risky steps ask.",
        ),
    }
}

/// Ticks of the animation clock without a key before a sheet takes one: about half a second.
pub(crate) const QUIET_TICKS: usize = 5;

/// Holds back the keys of someone who is still typing something else. A sheet opens when the
/// agent decides, not the user, so a key may land on it that was meant for the composer. Keys
/// count only once the sheet has been drawn and no key was pressed for [`QUIET_TICKS`]; one
/// pressed sooner is dropped and starts the wait again.
#[derive(Default)]
pub(crate) struct Guard {
    /// Tick of the first frame that showed the sheet, or of the last key held back since.
    /// The view reports the frame, hence the cell.
    quiet_since: Cell<Option<usize>>,
}

impl Guard {
    /// Called by the view with every frame that shows the sheet.
    pub fn shown(&self, tick: usize) {
        if self.quiet_since.get().is_none() {
            self.quiet_since.set(Some(tick));
        }
    }

    /// Whether a key pressed at `tick` would reach the sheet.
    pub fn is_open(&self, tick: usize) -> bool {
        let since = self.quiet_since.get();
        since.is_some_and(|since| tick.saturating_sub(since) >= QUIET_TICKS)
    }

    /// Starts the wait again, for a sheet that has been drawn.
    pub fn hold(&self, tick: usize) {
        if self.quiet_since.get().is_some() {
            self.quiet_since.set(Some(tick));
        }
    }

    /// Whether the key pressed at `tick` reaches the sheet; one that does not is held back.
    fn admits(&self, tick: usize) -> bool {
        let open = self.is_open(tick);
        if !open {
            self.hold(tick);
        }
        open
    }
}

/// A question from the running turn, shown as a sheet above the composer.
pub(crate) struct Approval {
    pub request: ApprovalRequest,
    pub scroll: Scroll,
    pub guard: Guard,
    /// The answer for the whole session whose key was pressed once. It takes a second press,
    /// and the sheet says so in between.
    confirming: Option<ApprovalDecision>,
    /// Whether the last row of the body has been on screen. The view reports it.
    read: Cell<bool>,
}

/// A question from the model, shown as a sheet like an approval. An answer in the user's
/// own words is typed into the composer; what was being typed there waits in `draft`.
pub(crate) struct Asking {
    pub question: Question,
    pub selected: usize,
    pub draft: String,
    pub guard: Guard,
}

/// The keys that answer a question: what each does in the few words of the sheet's footer,
/// and as the help overlay puts it. A narrow footer loses its end, where the composer's own
/// hint repeats what is lost.
#[rustfmt::skip]
pub(crate) static ANSWERS: [(&str, &str, &str); 4] = [
    ("Number", "pick", "pick the answer with that number"),
    ("↑↓ Enter", "choose", "pick the highlighted answer"),
    ("Esc", "decline", "decline to answer; the agent is told so"),
    ("Type", "your own answer", "answer in your own words, then Enter"),
];

/// An answer to an approval: the keys that give it and how the footer names it.
pub(crate) type Choice = (&'static [Chord], ApprovalDecision, Cow<'static, str>);

/// Longest beginning of a command the footer names; "deny" has to fit behind it.
const MAX_BEGINNING_CHARS: usize = 24;

pub(crate) static DECISIONS: [Choice; 5] = [
    (
        &[Chord::Key(KeyCode::Char('y')), Chord::Key(KeyCode::Enter)],
        ApprovalDecision::AllowOnce,
        Cow::Borrowed("allow once"),
    ),
    (
        &[Chord::Key(KeyCode::Char('a'))],
        ApprovalDecision::AllowForSession,
        Cow::Borrowed("allow for the session, pressed twice"),
    ),
    (
        &[Chord::Key(KeyCode::Char('p'))],
        ApprovalDecision::AllowAlike,
        Cow::Borrowed("allow commands that begin like it, pressed twice"),
    ),
    (
        &[Chord::Key(KeyCode::Char('w'))],
        ApprovalDecision::AllowAlways,
        Cow::Borrowed("always allow reading in that repository, pressed twice"),
    ),
    (
        &[Chord::Key(KeyCode::Char('n')), Chord::Key(KeyCode::Esc)],
        ApprovalDecision::Deny,
        Cow::Borrowed("deny"),
    ),
];

impl Approval {
    pub fn new(request: ApprovalRequest) -> Self {
        Self {
            request,
            scroll: Scroll::from_top(),
            guard: Guard::default(),
            confirming: None,
            read: Cell::new(false),
        }
    }

    /// Called by the view once the last row of the body is on screen.
    pub fn mark_read(&self) {
        self.read.set(true);
    }

    /// Whether everything that is being approved has been on screen.
    pub fn is_read(&self) -> bool {
        self.read.get()
    }

    /// The answers on offer. "For the session" is one only where the policy would not ask
    /// again anyway, and it is named by what it covers, or by what its second press does.
    pub fn choices(&self, mode: PermissionMode) -> impl Iterator<Item = Choice> {
        let kind = &self.request.kind;
        let exact = kind.can_allow_for_session(mode).then_some(match kind {
            ApprovalKind::ShellCommand { .. } => "allow it this session",
            ApprovalKind::ReadElsewhere { .. } => "allow for this session",
            _ => "allow this tool for the session",
        });
        let alike = kind.beginning_to_allow(mode).map(|beginning| {
            let short: String = beginning.chars().take(MAX_BEGINNING_CHARS).collect();
            format!("allow `{short} …`")
        });
        let always = kind.can_allow_always();
        let label = move |decision, label: &Cow<'static, str>| match decision {
            ApprovalDecision::AllowAlways => always.then_some("always allow".into()),
            ApprovalDecision::AllowForSession => exact.map(Cow::Borrowed),
            ApprovalDecision::AllowAlike => alike.clone().map(Cow::Owned),
            _ => Some(label.clone()),
        };
        let confirming = self.confirming;
        DECISIONS.iter().filter_map(move |(keys, decision, text)| {
            let mut label = label(*decision, text)?;
            if confirming == Some(*decision) {
                label = match decision {
                    ApprovalDecision::AllowAlways => "once more to save it in your settings",
                    _ => "once more to allow for the whole session",
                }
                .into();
            }
            Some((*keys, *decision, label))
        })
    }

    /// What the key pressed at `tick` decides, if anything; a key that decides nothing may
    /// scroll the body. Esc denies at once, because nobody types it into a message. Every
    /// other key waits for the guard, allowing waits until the end of the body has been on
    /// screen, and allowing for the whole session takes a second press.
    fn decide(
        &mut self,
        key: KeyEvent,
        mode: PermissionMode,
        tick: usize,
    ) -> Option<ApprovalDecision> {
        let chord = Chord::of(key);
        if chord != Chord::Key(KeyCode::Esc) && !self.guard.admits(tick) {
            return None;
        }
        let mut choices = self.choices(mode);
        let choice = choices.find(|(keys, ..)| keys.contains(&chord));
        let confirming = std::mem::take(&mut self.confirming);
        match choice.map(|(_, decision, _)| decision) {
            None => {
                scroll_with(&mut self.scroll, key.code);
                None
            }
            Some(ApprovalDecision::Deny) => Some(ApprovalDecision::Deny),
            Some(_) if !self.is_read() => None,
            Some(
                decision @ (ApprovalDecision::AllowForSession
                | ApprovalDecision::AllowAlike
                | ApprovalDecision::AllowAlways),
            ) if confirming != Some(decision) => {
                self.confirming = Some(decision);
                None
            }
            allowed => allowed,
        }
    }
}

pub(crate) struct ModelOption {
    pub profile: String,
    pub model: String,
    pub detail: String,
    pub is_active: bool,
}

pub(crate) struct ModelPicker {
    pub options: Vec<ModelOption>,
    pub selected: usize,
    /// Whether the endpoint is still being asked which models it serves.
    pub loading: bool,
    /// Why the endpoint's own list is missing, if it is.
    pub note: Option<String>,
}

impl ModelPicker {
    /// Every configured model, plus those in `live` that the active connection reports.
    pub fn new(config: &AppConfig, live: &[String]) -> Self {
        let mut options = Vec::new();
        let in_use = config.active_model_profile().0;
        for (name, profile) in &config.profiles {
            let is_active_profile = *name == in_use;
            // Next to a real connection the demo is only in the way.
            if name == DEMO_PROFILE && !is_active_profile {
                continue;
            }
            let mut models = profile.available_models.clone();
            if !models.contains(&profile.model) {
                models.insert(0, profile.model.clone());
            }
            if is_active_profile {
                crate::app::add_missing(&mut models, live.iter().cloned());
            }
            let label = profile.effective_label(name);
            let boundary = profile.data_boundary.label();
            options.extend(models.into_iter().map(|model| ModelOption {
                is_active: is_active_profile && model == profile.model,
                profile: name.clone(),
                detail: format!("{label} · {boundary}"),
                model,
            }));
        }
        let selected = options.iter().position(|option| option.is_active);
        Self {
            selected: selected.unwrap_or(0),
            options,
            loading: false,
            note: None,
        }
    }

    /// Takes in what the endpoint answered, keeping the highlighted row where it was.
    pub fn merge(&mut self, config: &AppConfig, live: Result<Vec<String>, String>) {
        let highlighted = self.options.get(self.selected);
        let highlighted = highlighted.map(|option| (option.profile.clone(), option.model.clone()));
        let note = live.as_ref().err();
        let note = note.map(|error| format!("Only configured models; the endpoint said: {error}"));
        *self = Self::new(config, &live.unwrap_or_default());
        self.note = note;
        let same = |option: &ModelOption| {
            Some((option.profile.clone(), option.model.clone())) == highlighted
        };
        self.selected = self.options.iter().position(same).unwrap_or(self.selected);
    }
}

pub(crate) enum Modal {
    Theme {
        selected: usize,
        /// Theme to return to when the preview is dismissed.
        original: String,
    },
    Model(ModelPicker),
    Mode {
        selected: usize,
    },
    Settings(Settings),
    Help(Scroll),
}

/// Moves a list selection with the arrow keys or `j`/`k`; reports whether `code` was one of them.
pub(crate) fn navigate(selected: &mut usize, len: usize, code: KeyCode) -> bool {
    let last = len.saturating_sub(1);
    match code {
        KeyCode::Up | KeyCode::Char('k') => *selected = selected.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => *selected = (*selected + 1).min(last),
        _ => return false,
    }
    true
}

/// Whether `code` moves a view without being a character. Nobody pastes these, so several of
/// them at once are a held key.
pub(crate) fn is_paging_key(code: KeyCode) -> bool {
    use KeyCode::{Down, PageDown, PageUp, Up};
    matches!(code, Up | Down | PageUp | PageDown)
}

/// Scrolls a read-only view with the arrow keys, `j`/`k` or the page keys.
fn scroll_with(scroll: &mut Scroll, code: KeyCode) {
    match code {
        KeyCode::Up | KeyCode::Char('k') => scroll.by(-1),
        KeyCode::Down | KeyCode::Char('j') => scroll.by(1),
        KeyCode::PageUp => scroll.page(-1),
        KeyCode::PageDown => scroll.page(1),
        _ => {}
    }
}

/// Zero-based index for the digit keys `1`–`9`.
pub(crate) fn digit_index(c: char) -> Option<usize> {
    "123456789".find(c)
}

impl App {
    /// Routes a key to the open modal. Each handler returns the modal to keep, or `None` to close.
    pub(crate) async fn on_modal_key(&mut self, key: KeyEvent) {
        // Control chords are not text, and no dialog binds one.
        if is_ctrl(key) {
            return;
        }
        let Some(modal) = self.state.modal.take() else {
            return;
        };
        self.state.modal = match modal {
            Modal::Theme { selected, original } => self.theme_key(selected, original, key.code),
            Modal::Model(picker) => self.model_key(picker, key.code),
            Modal::Mode { selected } => self.mode_key(selected, key.code).await,
            Modal::Settings(settings) => self.settings_key(settings, key.code).await,
            Modal::Help(mut scroll) => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | '?') => None,
                code => {
                    scroll_with(&mut scroll, code);
                    Some(Modal::Help(scroll))
                }
            },
        };
        if self.state.modal.is_none() {
            self.forget_models();
        }
    }

    /// Keys while an approval is shown: answer it, scroll what it shows, or stop the turn.
    pub(crate) fn on_approval_key(&mut self, key: KeyEvent) {
        if Chord::of(key) == Chord::Ctrl('c') {
            return self.stop_turn();
        }
        let state = &mut self.state;
        let approval = state.approval.as_mut();
        let Some(decision) = approval.and_then(|open| open.decide(key, state.mode, state.tick))
        else {
            return;
        };
        if let Some(approval) = state.approval.take() {
            let decision = match (&approval.request.kind, decision) {
                (ApprovalKind::ReadElsewhere { place }, ApprovalDecision::AllowAlways) => {
                    state.keep_readable(place)
                }
                _ => decision,
            };
            // A stopped turn has dropped its receiver; there is nobody left to tell.
            let _ = approval.request.responder.send(decision);
        }
        state.activity.clear();
    }

    /// Keys while a question is shown: pick an answer, type one, decline, or stop the turn.
    pub(crate) fn on_question_key(&mut self, key: KeyEvent) {
        let state = &mut self.state;
        let Some(asking) = &mut state.question else {
            return;
        };
        // Declining and stopping are not typed into a message, so they need no guard.
        let at_once = matches!(Chord::of(key), Chord::Ctrl('c') | Chord::Key(KeyCode::Esc));
        if !at_once && !asking.guard.admits(state.tick) {
            return;
        }
        let options = &asking.question.options;
        let typed = state.composer.text.trim();
        let pick = |index: usize| options.get(index).map(|option| option.label.clone());
        let numbered = |c: char| digit_index(c).filter(|_| typed.is_empty()).and_then(pick);
        let answer = match Chord::of(key) {
            Chord::Ctrl('c') => return self.stop_turn(),
            Chord::Key(KeyCode::Esc) => None,
            Chord::Key(KeyCode::Enter) if typed.is_empty() => pick(asking.selected),
            Chord::Key(KeyCode::Enter) => Some(typed.to_owned()),
            Chord::Key(KeyCode::Char(c)) if numbered(c).is_some() => numbered(c),
            Chord::Key(code @ (KeyCode::Up | KeyCode::Down)) => {
                navigate(&mut asking.selected, options.len(), code);
                return;
            }
            _ => return self.edit(key),
        };
        if let Some(question) = state.close_question() {
            // A stopped turn has dropped its receiver; there is nobody left to tell.
            let _ = question.responder.send(answer);
        }
        state.activity.clear();
    }

    fn theme_key(&mut self, mut selected: usize, original: String, code: KeyCode) -> Option<Modal> {
        let state = &mut self.state;
        match code {
            KeyCode::Enter => {
                state.config.theme.clone_from(&state.theme.id);
                self.save_config_or_notify();
                None
            }
            KeyCode::Esc => {
                state.theme = state.themes.get(&original);
                None
            }
            _ => {
                let themes = state.themes.list();
                if navigate(&mut selected, themes.len(), code) {
                    state.theme = themes[selected].clone();
                }
                Some(Modal::Theme { selected, original })
            }
        }
    }

    fn model_key(&mut self, mut picker: ModelPicker, code: KeyCode) -> Option<Modal> {
        match code {
            KeyCode::Enter => {
                let config = &mut self.state.config;
                if let Some(option) = picker.options.get(picker.selected) {
                    config.active_profile.clone_from(&option.profile);
                    if let Some(profile) = config.profiles.get_mut(&option.profile) {
                        profile.model.clone_from(&option.model);
                    }
                    self.save_config_or_notify();
                }
                None
            }
            KeyCode::Esc => None,
            _ => {
                navigate(&mut picker.selected, picker.options.len(), code);
                Some(Modal::Model(picker))
            }
        }
    }

    async fn mode_key(&mut self, mut selected: usize, code: KeyCode) -> Option<Modal> {
        let chosen = match code {
            KeyCode::Enter => MODES.get(selected),
            KeyCode::Char(c @ '1'..='3') => digit_index(c).and_then(|i| MODES.get(i)),
            KeyCode::Esc => None,
            _ => {
                navigate(&mut selected, MODES.len(), code);
                return Some(Modal::Mode { selected });
            }
        };
        if let Some(mode) = chosen {
            self.set_mode(*mode).await;
        }
        None
    }

    /// Saves the config from a picker, where a failure has no inline place to be shown.
    fn save_config_or_notify(&mut self) {
        if let Err(error) = self.state.save_config() {
            self.state.notify(NoticeLevel::Error, "Settings", error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{approval_request, key, question, render, settle, test_app};
    use codevello_agent::AgentEvent;
    use codevello_tools::UnifiedDiff;
    use crossterm::event::{Event, KeyModifiers};
    use tokio::sync::oneshot::error::TryRecvError;
    use tokio::sync::oneshot::Receiver;

    /// An app whose approval sheet has been on screen long enough to take keys.
    async fn app_with_approval() -> (App, tempfile::TempDir, Receiver<ApprovalDecision>) {
        let (mut app, dir) = test_app().await;
        let (request, decision) = approval_request();
        app.state.apply(AgentEvent::ApprovalRequested(request));
        settle(&mut app);
        (app, dir, decision)
    }

    fn mcp_request() -> (ApprovalRequest, Receiver<ApprovalDecision>) {
        let (mut request, decision) = approval_request();
        request.kind = ApprovalKind::McpWrite {
            server: "tracker".into(),
            tool: "add_note".into(),
            args_preview: "{}".into(),
        };
        (request, decision)
    }

    /// The same for a call that can be allowed for the session.
    async fn app_with_mcp_approval() -> (App, tempfile::TempDir, Receiver<ApprovalDecision>) {
        let (mut app, dir) = test_app().await;
        let (request, decision) = mcp_request();
        app.state.apply(AgentEvent::ApprovalRequested(request));
        settle(&mut app);
        (app, dir, decision)
    }

    /// Forty changed lines: more than a sheet shows at once.
    fn long_diff() -> UnifiedDiff {
        let old = (0..40).map(|n| format!("line {n}\n")).collect::<Vec<_>>();
        let old = old.concat();
        UnifiedDiff::between("notes.txt", &old, &old.replace("line", "row"))
    }

    /// Presses the keys the way someone typing does: one every tick, none of them alone
    /// long enough for a sheet to take it.
    async fn type_keys(app: &mut App, codes: &[KeyCode]) {
        for code in codes {
            app.state.tick += 1;
            app.on_key(key(*code)).await;
        }
    }

    #[test]
    fn navigate_clamps_at_both_ends() {
        let mut selected = 0;
        assert!(navigate(&mut selected, 3, KeyCode::Up));
        assert_eq!(selected, 0);
        for _ in 0..5 {
            navigate(&mut selected, 3, KeyCode::Char('j'));
        }
        assert_eq!(selected, 2);
        assert!(!navigate(&mut selected, 3, KeyCode::Enter));
        assert!(navigate(&mut selected, 0, KeyCode::Down));
        assert_eq!(selected, 0);
    }

    #[tokio::test]
    async fn approval_keys_send_their_decision_and_close() {
        for (code, expected) in [
            (KeyCode::Enter, ApprovalDecision::AllowOnce),
            (KeyCode::Char('Y'), ApprovalDecision::AllowOnce),
            (KeyCode::Char('n'), ApprovalDecision::Deny),
            (KeyCode::Esc, ApprovalDecision::Deny),
        ] {
            let (mut app, _dir, mut decision) = app_with_approval().await;
            app.on_key(key(code)).await;
            assert!(app.state.approval.is_none());
            assert_eq!(decision.try_recv(), Ok(expected));
        }
    }

    #[tokio::test]
    async fn allowing_for_the_session_is_offered_only_where_it_has_an_effect() {
        let (mut app, _dir, mut decision) = app_with_approval().await;
        app.on_key(key(KeyCode::Char('a'))).await;
        app.on_key(key(KeyCode::Char('a'))).await;
        assert!(app.state.approval.is_some(), "ask mode asks for every edit");
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));

        let (mut app, _dir, mut decision) = app_with_mcp_approval().await;
        app.on_key(key(KeyCode::Char('a'))).await;
        app.on_key(key(KeyCode::Char('a'))).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowForSession));
    }

    #[tokio::test]
    async fn allowing_for_the_session_takes_two_presses_in_a_row() {
        let (mut app, _dir, mut decision) = app_with_mcp_approval().await;
        let footer = |app: &App| {
            let screen = render(&app.state, 100, 30);
            let hints = screen.lines().find(|row| row.contains("N / Esc deny"));
            hints.unwrap_or_default().to_owned()
        };
        assert!(footer(&app).contains("A allow this tool for the session"));

        // One press asks for the second; any other key in between takes the first one back.
        for code in [KeyCode::Char('a'), KeyCode::Down, KeyCode::Char('a')] {
            app.on_key(key(code)).await;
            assert_eq!(decision.try_recv(), Err(TryRecvError::Empty), "{code:?}");
        }
        assert!(footer(&app).contains("A once more to allow for the whole session"));
        app.on_key(key(KeyCode::Char('a'))).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowForSession));
    }

    #[tokio::test]
    async fn keys_typed_while_an_approval_arrives_do_not_answer_it() {
        use KeyCode::{Char, Enter};
        let (mut app, _dir) = test_app().await;
        let (request, mut decision) = mcp_request();
        app.state.apply(AgentEvent::ApprovalRequested(request));

        // Before the sheet was drawn nothing answers it, however long it has been open.
        app.state.tick += 10 * QUIET_TICKS;
        app.on_key(key(Enter)).await;
        render(&app.state, 100, 30);
        // Every key the sheet binds, typed without a pause, then a last one just too early.
        type_keys(
            &mut app,
            &[
                Char('y'),
                Char('a'),
                Char('a'),
                Char('p'),
                Char('p'),
                Char('n'),
                Enter,
            ],
        )
        .await;
        app.state.tick += QUIET_TICKS - 1;
        app.on_key(key(Enter)).await;
        assert!(app.state.approval.is_some());
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));

        app.state.tick += QUIET_TICKS;
        app.on_key(key(Enter)).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowOnce));
    }

    #[tokio::test]
    async fn the_keys_that_close_a_dialog_do_not_answer_the_approval_behind_it() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/help").await;
        let (request, mut decision) = approval_request();
        app.state.apply(AgentEvent::ApprovalRequested(request));
        render(&app.state, 100, 30);
        app.state.tick += 10 * QUIET_TICKS;

        app.on_key(key(KeyCode::Enter)).await;
        assert!(app.state.modal.is_none(), "the first Enter closes the help");
        app.on_key(key(KeyCode::Enter)).await;
        assert!(app.state.approval.is_some(), "the sheet was never drawn");
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));

        settle(&mut app);
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowOnce));
    }

    #[tokio::test]
    async fn several_keys_arriving_at_once_never_approve() {
        let (mut app, _dir, mut decision) = app_with_approval().await;
        let together = |codes: &[KeyCode]| -> Vec<Event> {
            codes.iter().map(|code| Event::Key(key(*code))).collect()
        };
        for codes in [
            [KeyCode::Char('y'), KeyCode::Enter],
            [KeyCode::Down, KeyCode::Char('y')],
        ] {
            app.on_burst(together(&codes)).await;
            assert!(app.state.approval.is_some(), "{codes:?}");
            assert_eq!(decision.try_recv(), Err(TryRecvError::Empty), "{codes:?}");
        }
        app.on_burst(together(&[KeyCode::Enter])).await;
        assert_eq!(
            decision.try_recv(),
            Err(TryRecvError::Empty),
            "the burst started the wait again"
        );

        app.state.tick += QUIET_TICKS;
        app.on_burst(together(&[KeyCode::Enter])).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowOnce));
    }

    #[tokio::test]
    async fn a_held_paging_key_that_arrives_in_bundles_keeps_scrolling() {
        let (mut app, _dir) = test_app().await;
        let (mut request, _decision) = approval_request();
        request.kind = ApprovalKind::FileWrite { diff: long_diff() };
        app.state.apply(AgentEvent::ApprovalRequested(request));
        render(&app.state, 80, 24);
        app.state.tick += QUIET_TICKS;

        let held = [KeyCode::Down; 3].map(|code| Event::Key(key(code)));
        app.on_burst(held.to_vec()).await;
        app.on_key(key(KeyCode::Down)).await;
        assert!(render(&app.state, 80, 24).contains("5–12 of 82"));
    }

    #[tokio::test]
    async fn escape_denies_at_once_and_a_typed_n_waits_like_any_letter() {
        let (mut app, _dir) = test_app().await;
        let (request, mut decision) = approval_request();
        app.state.apply(AgentEvent::ApprovalRequested(request));
        render(&app.state, 100, 30);
        app.on_key(key(KeyCode::Char('n'))).await;
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));
        app.on_key(key(KeyCode::Esc)).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::Deny));
    }

    #[tokio::test]
    async fn an_approval_is_given_only_after_its_last_row_was_on_screen() {
        let (mut app, _dir) = test_app().await;
        let (mut request, mut decision) = approval_request();
        request.kind = ApprovalKind::FileWrite { diff: long_diff() };
        app.state.apply(AgentEvent::ApprovalRequested(request));
        assert!(render(&app.state, 80, 24).contains("74 more rows below"));
        app.state.tick += QUIET_TICKS;

        app.on_key(key(KeyCode::Enter)).await;
        assert!(
            app.state.approval.is_some(),
            "most of the diff was never shown"
        );
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));

        for _ in 0..200 {
            app.on_key(key(KeyCode::Down)).await;
        }
        assert!(render(&app.state, 80, 24).contains("+ row 39"));
        app.on_key(key(KeyCode::PageUp)).await;
        assert!(!render(&app.state, 80, 24).contains("more rows below"));
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowOnce));
    }

    #[tokio::test]
    async fn scrolling_an_approval_decides_nothing() {
        let (mut app, _dir, mut decision) = app_with_approval().await;
        for code in [
            KeyCode::Down,
            KeyCode::Char('j'),
            KeyCode::PageUp,
            KeyCode::Char('x'),
        ] {
            app.on_key(key(code)).await;
        }
        assert!(app.state.approval.is_some());
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));
    }

    #[tokio::test]
    async fn an_approval_waits_behind_an_open_dialog_and_is_answered_after_it() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        let (request, mut decision) = approval_request();
        app.state
            .apply(codevello_agent::AgentEvent::ApprovalRequested(request));
        assert!(matches!(app.state.modal, Some(Modal::Settings(_))));

        app.on_key(key(KeyCode::Char('n'))).await;
        assert_eq!(
            decision.try_recv(),
            Err(TryRecvError::Empty),
            "the dialog took the key"
        );
        app.on_key(key(KeyCode::Esc)).await;
        app.on_key(key(KeyCode::Esc)).await;
        assert!(app.state.modal.is_none());
        assert!(
            app.state.approval.is_some(),
            "closing the dialog answers nothing"
        );

        settle(&mut app);
        app.on_key(key(KeyCode::Char('y'))).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowOnce));
    }

    #[tokio::test]
    async fn question_keys_pick_an_answer_take_a_typed_one_or_decline() {
        use KeyCode::{Char, Down, Enter, Esc, Up};
        let cases: [(&[KeyCode], Option<&str>); 7] = [
            (&[Char('2')], Some("SQLite")),
            (&[Enter], Some("PostgreSQL")),
            (&[Down, Down, Enter], Some("SQLite")),
            (&[Down, Up, Enter], Some("PostgreSQL")),
            (&[Char('n'), Char('o'), Char('1'), Enter], Some("no1")),
            (&[Char('9'), Enter], Some("9")),
            (&[Esc], None),
        ];
        for (keys, expected) in cases {
            let (mut app, _dir) = test_app().await;
            app.state.composer.set("half a draft");
            let (asked, mut answer) = question();
            app.state.apply(AgentEvent::QuestionAsked(asked));
            assert_eq!(app.state.composer.text, "", "the composer takes the answer");
            settle(&mut app);

            for code in keys {
                assert_eq!(answer.try_recv(), Err(TryRecvError::Empty), "{keys:?}");
                app.on_key(key(*code)).await;
            }
            assert_eq!(
                answer.try_recv(),
                Ok(expected.map(str::to_owned)),
                "{keys:?}"
            );
            assert!(app.state.question.is_none());
            assert_eq!(app.state.composer.text, "half a draft");
        }
    }

    #[tokio::test]
    async fn keys_typed_while_a_question_arrives_neither_answer_it_nor_start_an_answer() {
        use KeyCode::{Char, Enter};
        let (mut app, _dir) = test_app().await;
        app.state.composer.set("half a dra");
        let (asked, mut answer) = question();
        app.state.apply(AgentEvent::QuestionAsked(asked));
        app.on_key(key(Char('f'))).await;
        render(&app.state, 100, 30);
        type_keys(&mut app, &[Char('t'), Char('2'), Enter]).await;
        assert_eq!(answer.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(app.state.composer.text, "");

        app.state.tick += QUIET_TICKS;
        app.on_key(key(Char('2'))).await;
        assert_eq!(answer.try_recv(), Ok(Some("SQLite".to_owned())));
        assert_eq!(app.state.composer.text, "half a dra");
    }

    #[tokio::test]
    async fn a_question_waits_behind_an_open_dialog_and_ends_with_the_turn() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/help").await;
        app.state.composer.set("draft");
        let (asked, mut answer) = question();
        app.state.apply(AgentEvent::QuestionAsked(asked));

        app.on_key(key(KeyCode::Enter)).await;
        assert!(app.state.modal.is_none(), "the dialog took the key");
        assert_eq!(answer.try_recv(), Err(TryRecvError::Empty));

        app.state.busy_since = Some(0);
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
            .await;
        assert!(!app.state.is_busy() && app.state.question.is_none());
        assert_eq!(answer.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(app.state.composer.text, "draft");
    }

    #[tokio::test]
    async fn the_model_picker_keeps_its_highlight_when_the_endpoint_answers() {
        let (app, _dir) = test_app().await;
        let mut picker = ModelPicker::new(&app.state.config, &[]);
        let (profile, model) = {
            let active = &picker.options[picker.selected];
            assert!(active.is_active);
            (active.profile.clone(), active.model.clone())
        };

        let live = vec!["a-new-model".to_owned(), model.clone()];
        picker.merge(&app.state.config, Ok(live));
        assert_eq!(picker.options[picker.selected].model, model);
        assert!(picker
            .options
            .iter()
            .any(|o| o.model == "a-new-model" && o.profile == profile));
        assert_eq!(picker.note, None);

        picker.merge(&app.state.config, Err("HTTP 401".to_owned()));
        assert!(picker.note.as_deref().unwrap().contains("HTTP 401"));
        assert!(!picker.options.iter().any(|o| o.model == "a-new-model"));
    }

    /// Opens the theme picker and moves the selection to a theme other than the current one.
    async fn preview_another_theme(app: &mut App) {
        app.run_command("/theme").await;
        let towards_another = match app.state.modal {
            Some(Modal::Theme { selected: 0, .. }) => KeyCode::Down,
            _ => KeyCode::Up,
        };
        app.on_key(key(towards_another)).await;
    }

    #[tokio::test]
    async fn theme_picker_previews_and_restores_on_escape() {
        let (mut app, _dir) = test_app().await;
        let original = app.state.theme.id.clone();
        preview_another_theme(&mut app).await;
        assert_ne!(app.state.theme.id, original);

        app.on_key(key(KeyCode::Esc)).await;
        assert!(app.state.modal.is_none());
        assert_eq!(app.state.theme.id, original);
        assert_eq!(app.state.config.theme, original);
    }

    #[tokio::test]
    async fn theme_picker_saves_the_previewed_theme_on_enter() {
        let (mut app, _dir) = test_app().await;
        preview_another_theme(&mut app).await;
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.state.config.theme, app.state.theme.id);
        let saved = std::fs::read_to_string(&app.state.paths.user_config_file).unwrap();
        assert!(saved.contains(&app.state.theme.id));
    }

    #[tokio::test]
    async fn mode_picker_applies_digit_shortcuts_to_state_and_policy() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/mode").await;
        app.on_key(key(KeyCode::Char('1'))).await;
        assert!(app.state.modal.is_none());
        assert_eq!(app.state.mode, PermissionMode::ReadOnly);
        assert_eq!(app.policy.read().await.mode(), PermissionMode::ReadOnly);

        app.run_command("/mode").await;
        app.on_key(key(KeyCode::Down)).await;
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.state.mode, PermissionMode::AskOnWrite);
    }
    #[tokio::test]
    async fn the_auto_mode_is_chosen_by_name_and_says_what_it_is_not() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/mode").await;
        app.on_key(key(KeyCode::Char('3'))).await;
        assert_eq!(app.state.mode, PermissionMode::AskOnWrite);
        assert!(render(&app.state, 100, 30).contains("turned off by the security configuration"));

        app.policy.write().await.set_allow_auto_mode(true);
        app.set_mode(PermissionMode::Auto).await;
        assert_eq!(app.state.mode, PermissionMode::Auto);
        assert_eq!(app.policy.read().await.mode(), PermissionMode::Auto);
        let screen = render(&app.state, 100, 30);
        assert!(screen.contains("Auto mode is on") && screen.contains("no sandbox"));
        assert!(screen.contains("auto · asks for risky steps"));

        app.on_key(key(KeyCode::BackTab)).await;
        assert_eq!(app.state.mode, PermissionMode::ReadOnly);
    }

    #[tokio::test]
    async fn commands_alike_are_allowed_by_a_key_of_their_own() {
        let (mut app, _dir) = test_app().await;
        let (request, mut decision) = approval_request();
        let kind = ApprovalKind::ShellCommand {
            command: "npm test -- --watch=false".into(),
            beginning: Some("npm test".into()),
            directory: None,
        };
        let request = ApprovalRequest { kind, ..request };
        app.state.apply(AgentEvent::ApprovalRequested(request));
        settle(&mut app);
        let screen = render(&app.state, 100, 30);
        let footer = "A allow it this session  ·  P allow `npm test …`  ·  N / Esc deny";
        assert!(screen.contains(footer), "{screen}");

        // The first press of one key is not half of the other.
        for code in ['a', 'p'] {
            app.on_key(key(KeyCode::Char(code))).await;
            assert_eq!(decision.try_recv(), Err(TryRecvError::Empty), "{code}");
        }
        app.on_key(key(KeyCode::Char('p'))).await;
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowAlike));
    }

    /// A question about the repository `sdk`, which is in the folder of the test.
    async fn app_asked_about_sdk() -> (App, tempfile::TempDir, Receiver<ApprovalDecision>) {
        let (mut app, dir) = test_app().await;
        let (request, decision) = approval_request();
        let root = dir.path().join("sdk");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let place = codevello_core::Place {
            root,
            is_repository: true,
        };
        let kind = ApprovalKind::ReadElsewhere { place };
        let request = ApprovalRequest { kind, ..request };
        app.state.apply(AgentEvent::ApprovalRequested(request));
        settle(&mut app);
        (app, dir, decision)
    }

    #[tokio::test]
    async fn reading_elsewhere_is_asked_with_name_and_place_and_can_be_kept() {
        let (mut app, dir, mut decision) = app_asked_about_sdk().await;
        let screen = render(&app.state, 140, 30);
        assert!(screen.contains("reading in another repository"), "{screen}");
        assert!(screen.contains("Repository") && screen.contains("sdk"));
        assert!(screen.contains("Place") && screen.contains("W always allow"));

        app.on_key(key(KeyCode::Char('w'))).await;
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));
        let screen = render(&app.state, 140, 30);
        assert!(screen.contains("once more to save it"), "{screen}");
        app.on_key(key(KeyCode::Char('w'))).await;

        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowAlways));
        let saved = std::fs::read_to_string(&app.state.paths.user_config_file).unwrap();
        assert!(saved.contains("readable_folders"), "{saved}");
        let sdk = dir.path().join("sdk").to_string_lossy().into_owned();
        assert_eq!(app.state.config.security.readable_folders, [sdk]);
    }

    #[tokio::test]
    async fn what_cannot_be_saved_holds_for_the_session_and_says_so() {
        let (mut app, dir, mut decision) = app_asked_about_sdk().await;
        // A folder where the file would be.
        app.state.paths.user_config_file = dir.path().to_path_buf();
        for _ in 0..2 {
            app.on_key(key(KeyCode::Char('w'))).await;
        }
        assert_eq!(decision.try_recv(), Ok(ApprovalDecision::AllowForSession));
        assert_eq!(app.state.config.security.readable_folders.len(), 0);
        assert!(render(&app.state, 140, 40).contains("Not saved"));
    }

    #[tokio::test]
    async fn only_reading_elsewhere_can_be_allowed_for_good() {
        let (mut app, _dir, mut decision) = app_with_mcp_approval().await;
        for _ in 0..2 {
            app.on_key(key(KeyCode::Char('w'))).await;
        }
        assert_eq!(decision.try_recv(), Err(TryRecvError::Empty));
    }
}
