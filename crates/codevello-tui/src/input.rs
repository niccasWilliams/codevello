//! Input on the main screen: the key table, the completion popup, the composer and pastes.

use crate::app::App;
use crate::composer::Completions;
use crate::modal::{is_paging_key, navigate, Modal};
use crate::state::Scroll;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind};
use std::fmt;

const MOUSE_SCROLL_ROWS: i16 = 3;

/// Plain Ctrl, as opposed to the right Alt key: Windows reports that one as Ctrl+Alt,
/// and many keyboard layouts need it to type `@`, `{` or `\`.
pub(crate) fn is_ctrl(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT)
}

/// A key press reduced to what bindings distinguish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chord {
    Key(KeyCode),
    Shift(KeyCode),
    Ctrl(char),
}

impl Chord {
    pub fn of(key: KeyEvent) -> Self {
        let newline = KeyModifiers::SHIFT | KeyModifiers::ALT;
        match key.code {
            KeyCode::Char(c) if is_ctrl(key) => Self::Ctrl(c.to_ascii_lowercase()),
            KeyCode::Char(c) => Self::Key(KeyCode::Char(c.to_ascii_lowercase())),
            // Many terminals cannot tell Shift+Enter from Enter, but all report Alt+Enter.
            KeyCode::Enter if key.modifiers.intersects(newline) => Self::Shift(KeyCode::Enter),
            code => Self::Key(code),
        }
    }
}

/// How the help and the footers spell a key. The names are spelled out here because the
/// terminal library's own differ between platforms.
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let code = match self {
            Self::Ctrl(c) => return write!(f, "Ctrl+{}", c.to_ascii_uppercase()),
            Self::Shift(code) => return write!(f, "Shift+{}", Self::Key(*code)),
            Self::Key(KeyCode::Char(c)) => return write!(f, "{}", c.to_ascii_uppercase()),
            Self::Key(code) => code,
        };
        f.write_str(match code {
            KeyCode::Enter => "Enter",
            KeyCode::Esc => "Esc",
            KeyCode::Tab => "Tab",
            KeyCode::BackTab => "Shift+Tab",
            KeyCode::Up => "↑",
            KeyCode::Down => "↓",
            KeyCode::PageUp => "PgUp",
            KeyCode::PageDown => "PgDn",
            KeyCode::Home => "Home",
            KeyCode::End => "End",
            _ => return write!(f, "{code}"),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Send,
    Newline,
    Complete,
    Up,
    Down,
    Cancel,
    Interrupt,
    ClearDraft,
    Quit,
    ToggleThinking,
    CycleMode,
    PageUp,
    PageDown,
    Home,
    End,
    Help,
}

pub(crate) struct Binding {
    pub chord: Chord,
    pub action: Action,
    pub help: &'static str,
}

const fn bind(chord: Chord, action: Action, help: &'static str) -> Binding {
    Binding {
        chord,
        action,
        help,
    }
}

const fn key(code: KeyCode) -> Chord {
    Chord::Key(code)
}

/// Every key of the main screen. Keys are dispatched from this table and the help overlay is
/// rendered from it; rows with the same help text are shown as one.
#[rustfmt::skip]
pub(crate) static KEYS: [Binding; 16] = [
    bind(key(KeyCode::Enter), Action::Send, "Send the message; while a request runs, queue it"),
    bind(Chord::Shift(KeyCode::Enter), Action::Newline, "Start a new line (also Alt+Enter)"),
    bind(key(KeyCode::Tab), Action::Complete, "Complete the selected command or file"),
    bind(key(KeyCode::Up), Action::Up, "Move within the draft, or recall earlier prompts"),
    bind(key(KeyCode::Down), Action::Down, "Move within the draft, or recall earlier prompts"),
    bind(key(KeyCode::Esc), Action::Cancel, "Remove the last queued message, or stop the request"),
    bind(Chord::Ctrl('c'), Action::Interrupt, "Stop the request, clear the draft, then quit"),
    bind(Chord::Ctrl('u'), Action::ClearDraft, "Clear the draft"),
    bind(Chord::Ctrl('d'), Action::Quit, "Quit, when the draft is empty"),
    bind(Chord::Ctrl('t'), Action::ToggleThinking, "Show or hide the model's thinking"),
    bind(key(KeyCode::BackTab), Action::CycleMode, "Switch the permission mode"),
    bind(key(KeyCode::PageUp), Action::PageUp, "Scroll the conversation"),
    bind(key(KeyCode::PageDown), Action::PageDown, "Scroll the conversation"),
    bind(key(KeyCode::Home), Action::Home, "Ends of the line; of the conversation on an empty draft"),
    bind(key(KeyCode::End), Action::End, "Ends of the line; of the conversation on an empty draft"),
    bind(key(KeyCode::Char('?')), Action::Help, "Show this help, on an empty draft"),
];

/// Terminals without bracketed paste, the Windows console among them, deliver a paste as a
/// burst of key presses. Keys still following an Enter within one burst cannot have been
/// typed, so such a burst becomes one paste instead of sending its first line.
pub(crate) fn coalesce(mut burst: Vec<Event>) -> Vec<Event> {
    burst.retain(|event| !matches!(event, Event::Key(key) if key.kind != KeyEventKind::Press));
    let typed = |event: &Event| match event {
        Event::Key(key) if !is_ctrl(*key) => match key.code {
            KeyCode::Char(c) => Some(c),
            KeyCode::Enter => Some('\n'),
            KeyCode::Tab => Some('\t'),
            _ => None,
        },
        _ => None,
    };
    match burst.iter().map(typed).collect::<Option<String>>() {
        Some(text) if text.trim_end_matches('\n').contains('\n') => vec![Event::Paste(text)],
        _ => burst,
    }
}

impl App {
    /// Handles what the terminal delivered in one go. Several keys at once were pasted, or
    /// typed before the screen caught up with them, so none of them approves anything: the
    /// guard of an open approval starts to wait again. A held paging key is neither, it only
    /// arrives in bundles over a slow link.
    pub(crate) async fn on_burst(&mut self, burst: Vec<Event>) {
        let events = coalesce(burst);
        let keys = events.iter().filter_map(|event| match event {
            Event::Key(key) => Some(key.code),
            _ => None,
        });
        let keys: Vec<KeyCode> = keys.collect();
        let typed_ahead = keys.len() > 1 && !keys.iter().copied().all(is_paging_key);
        if let (true, Some(approval)) = (typed_ahead, &self.state.approval) {
            approval.guard.hold(self.state.tick);
        }
        for event in events {
            self.on_event(event).await;
        }
    }

    pub(crate) async fn on_event(&mut self, event: Event) {
        match event {
            Event::Key(key) => self.on_key(key).await,
            Event::Paste(text) => self.on_paste(&text),
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => self.on_wheel(-MOUSE_SCROLL_ROWS),
                MouseEventKind::ScrollDown => self.on_wheel(MOUSE_SCROLL_ROWS),
                _ => {}
            },
            _ => {}
        }
    }

    /// The wheel scrolls what is in front: the help, the body of an approval, or the
    /// conversation when nothing covers it.
    fn on_wheel(&mut self, rows: i16) {
        let state = &mut self.state;
        let scroll = match &mut state.modal {
            Some(Modal::Help(scroll)) => scroll,
            Some(_) => return,
            None => match &mut state.approval {
                Some(approval) => &mut approval.scroll,
                None => &mut state.scroll,
            },
        };
        scroll.by(rows);
    }

    pub(crate) async fn on_key(&mut self, key: KeyEvent) {
        if self.state.modal.is_some() {
            return self.on_modal_key(key).await;
        }
        if self.state.approval.is_some() {
            return self.on_approval_key(key);
        }
        if self.state.question.is_some() {
            return self.on_question_key(key);
        }
        let chord = Chord::of(key);
        match KEYS.iter().find(|binding| binding.chord == chord) {
            Some(binding) if self.on_completion(binding.action).await => {}
            Some(binding) => self.perform(binding.action).await,
            None => self.edit(key),
        }
    }

    /// Navigation and acceptance in the command or file popup. Returns whether one is
    /// showing and took the action.
    async fn on_completion(&mut self, action: Action) -> bool {
        let completions = self.state.completions();
        let (len, selected) = (completions.len(), self.state.composer.selected);
        if len == 0 {
            return false;
        }
        // The list is rebuilt from the draft and the files of the moment, so a selection made
        // on an earlier one is looked up, never trusted to be in range. The popup has the key
        // either way.
        match (action, completions) {
            (Action::Up, _) => navigate(&mut self.state.composer.selected, len, KeyCode::Up),
            (Action::Down, _) => navigate(&mut self.state.composer.selected, len, KeyCode::Down),
            (Action::Complete | Action::Send, Completions::Files(paths)) => {
                if let Some(path) = paths.get(selected) {
                    let path = (*path).to_owned();
                    self.state.composer.complete_mention(&path);
                }
                true
            }
            (Action::Complete, Completions::Commands(specs)) => {
                if let Some(spec) = specs.get(selected) {
                    self.state.composer.set(spec.name);
                }
                true
            }
            (Action::Send, Completions::Commands(specs)) => {
                if let Some(spec) = specs.get(selected) {
                    self.state.composer.clear();
                    self.run_command(spec.name).await;
                }
                true
            }
            _ => false,
        }
    }

    async fn perform(&mut self, action: Action) {
        let state = &mut self.state;
        let (busy, empty) = (state.is_busy(), state.composer.text.is_empty());
        let composer = &mut state.composer;
        match action {
            Action::Send => self.submit().await,
            Action::Newline => composer.insert('\n'),
            Action::Up => composer.up(),
            Action::Down => composer.down(),
            Action::Cancel if !busy => {}
            // Esc works through the queue first, so stopping never sends what was queued.
            Action::Cancel => {
                if !state.queue.withdraw() {
                    self.stop_turn();
                }
            }
            Action::Interrupt if busy => self.stop_turn(),
            Action::Interrupt | Action::ClearDraft if !empty => composer.clear(),
            Action::Interrupt => state.should_quit = true,
            Action::Quit => state.should_quit = empty,
            Action::ToggleThinking => state.show_thinking = !state.show_thinking,
            Action::CycleMode => state.mode = self.policy.write().await.cycle_mode(),
            Action::PageUp => state.scroll.page(-1),
            Action::PageDown => state.scroll.page(1),
            Action::Home if empty => state.scroll.home(),
            Action::Home => composer.line_start(),
            Action::End if empty => state.scroll.follow(),
            Action::End => composer.line_end(),
            Action::Help if empty => state.modal = Some(Modal::Help(Scroll::from_top())),
            Action::Help => composer.insert('?'),
            Action::Complete | Action::ClearDraft => {}
        }
    }

    /// Keys without a binding edit the draft.
    pub(crate) fn edit(&mut self, key: KeyEvent) {
        let composer = &mut self.state.composer;
        match key.code {
            KeyCode::Backspace => composer.backspace(),
            KeyCode::Delete => composer.delete(),
            KeyCode::Left => composer.move_left(),
            KeyCode::Right => composer.move_right(),
            KeyCode::Char(c) if !is_ctrl(key) => composer.insert(c),
            _ => {}
        }
    }

    /// Pasted text goes to whatever is being typed: a settings field or the draft.
    fn on_paste(&mut self, text: &str) {
        match &mut self.state.modal {
            Some(Modal::Settings(settings)) => {
                if let Some(edit) = &mut settings.editing {
                    edit.buffer.extend(text.chars().filter(|c| !c.is_control()));
                }
            }
            None if self.state.approval.is_none() => self.state.composer.insert_str(text),
            _ => {}
        }
    }

    /// Sends the draft: a command runs at once, a message starts a turn or waits for the
    /// running one to read it.
    async fn submit(&mut self) {
        let text = self.state.composer.text.trim();
        if text.starts_with('/') {
            let command = self.state.composer.submit();
            self.run_command(&command).await;
        } else if !text.is_empty() {
            let prompt = self.state.composer.submit();
            if self.state.is_busy() {
                self.state.queue.push(prompt);
            } else {
                self.start_turn(prompt).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Part, TimelineItem};
    use crate::test_support::{approval_request, key, render, test_app};
    use codevello_agent::{AgentEvent, ApprovalKind, ApprovalRequest, Inbox as _};
    use codevello_core::PermissionMode;

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    async fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            app.on_key(key(KeyCode::Char(c))).await;
        }
    }

    async fn send(app: &mut App, text: &str) {
        type_text(app, text).await;
        app.on_key(key(KeyCode::Enter)).await;
    }

    #[test]
    fn every_chord_is_bound_once_and_has_a_readable_name() {
        for (index, binding) in KEYS.iter().enumerate() {
            assert!(!binding.help.is_empty() && !binding.chord.to_string().is_empty());
            let again = KEYS.iter().skip(index + 1);
            assert!(again.into_iter().all(|other| other.chord != binding.chord));
        }
        let names: Vec<String> = KEYS.iter().map(|b| b.chord.to_string()).collect();
        for name in [
            "Enter",
            "Shift+Enter",
            "Shift+Tab",
            "Ctrl+C",
            "↑",
            "PgDn",
            "?",
        ] {
            assert!(
                names.iter().any(|n| n == name),
                "missing {name} in {names:?}"
            );
        }
    }

    #[test]
    fn chords_ignore_case_and_treat_alt_enter_as_shift_enter() {
        let shifted = KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT);
        assert_eq!(Chord::of(shifted), Chord::Key(KeyCode::Char('y')));
        let alt_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT);
        assert_eq!(Chord::of(alt_enter), Chord::Shift(KeyCode::Enter));
        assert_eq!(Chord::of(ctrl('C')), Chord::Ctrl('c'));
    }

    #[test]
    fn a_burst_with_keys_after_enter_becomes_one_paste() {
        let press = |code| Event::Key(key(code));
        let keys = |text: &str| -> Vec<Event> {
            let code = |c| {
                if c == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(c)
                }
            };
            text.chars().map(|c| press(code(c))).collect()
        };
        assert_eq!(coalesce(keys("a\nb")), [Event::Paste("a\nb".to_owned())]);
        assert_eq!(
            coalesce(keys("hi\n")),
            keys("hi\n"),
            "typing ends with Enter"
        );

        let mut with_arrow = keys("a\nb");
        with_arrow.push(press(KeyCode::Left));
        assert_eq!(coalesce(with_arrow.clone()), with_arrow);

        let release = KeyEvent::new_with_kind(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert_eq!(coalesce(vec![Event::Key(release)]), vec![]);
    }

    #[tokio::test]
    async fn ctrl_c_clears_the_draft_before_it_quits() {
        let (mut app, _dir) = test_app().await;
        type_text(&mut app, "draft").await;
        app.on_key(ctrl('c')).await;
        assert_eq!(app.state.composer.text, "");
        assert!(!app.state.should_quit);
        app.on_key(ctrl('c')).await;
        assert!(app.state.should_quit);
    }

    #[tokio::test]
    async fn unbound_ctrl_keys_type_nothing_but_altgr_does() {
        let (mut app, _dir) = test_app().await;
        app.on_key(ctrl('a')).await;
        assert_eq!(app.state.composer.text, "");
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        app.on_key(KeyEvent::new(KeyCode::Char('@'), altgr)).await;
        assert_eq!(app.state.composer.text, "@");
    }

    #[tokio::test]
    async fn shift_tab_cycles_the_permission_mode() {
        let (mut app, _dir) = test_app().await;
        let before = app.state.mode;
        app.on_key(key(KeyCode::BackTab)).await;
        assert_eq!(app.state.mode, before.next());
        assert_eq!(app.policy.read().await.mode(), before.next());
    }

    #[tokio::test]
    async fn shift_enter_adds_a_line_instead_of_sending() {
        let (mut app, _dir) = test_app().await;
        type_text(&mut app, "a").await;
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT))
            .await;
        type_text(&mut app, "b").await;
        assert_eq!(app.state.composer.text, "a\nb");
        assert!(app.state.timeline.is_empty());
    }

    #[tokio::test]
    async fn enter_sends_the_prompt_and_starts_a_turn() {
        let (mut app, _dir) = test_app().await;
        send(&mut app, "explain this").await;
        assert!(app.state.is_busy());
        assert_eq!(app.state.composer.text, "");
        assert!(matches!(
            app.state.timeline.as_slice(),
            [TimelineItem::User { text, .. }] if text == "explain this"
        ));
        assert_eq!(app.state.session.messages.len(), 1);
    }

    #[tokio::test]
    async fn the_arrow_keys_recall_earlier_prompts() {
        let (mut app, _dir) = test_app().await;
        app.state.busy_since = Some(0);
        send(&mut app, "one").await;
        send(&mut app, "two").await;
        app.on_key(key(KeyCode::Up)).await;
        app.on_key(key(KeyCode::Up)).await;
        assert_eq!(app.state.composer.text, "one");
        app.on_key(key(KeyCode::Down)).await;
        assert_eq!(app.state.composer.text, "two");
    }

    #[tokio::test]
    async fn a_message_the_turn_has_read_shows_where_it_was_read_and_is_not_sent_again() {
        let (mut app, _dir) = test_app().await;
        send(&mut app, "first").await;
        app.state.apply(AgentEvent::TextDelta("Looking.".into()));
        // Held, so that the turn of the demo model does not read the message itself.
        let engine = app.engine.clone().lock_owned().await;
        send(&mut app, "only the timeout").await;
        let taken = app.state.queue.take(&engine).await;
        assert_eq!(taken[0].text, "only the timeout");
        assert!(app.state.queue.is_empty());

        app.state.apply(AgentEvent::MessagesTaken);
        app.state.apply(AgentEvent::TextDelta("Thirty.".into()));
        let shown: Vec<&str> = app
            .state
            .timeline
            .iter()
            .map(|item| match item {
                TimelineItem::User { text, .. } => text.as_str(),
                TimelineItem::Assistant(_) => "answer",
                TimelineItem::Notice { .. } => "notice",
            })
            .collect();
        assert_eq!(shown, ["first", "answer", "only the timeout", "answer"]);
    }

    #[tokio::test]
    async fn messages_sent_during_a_turn_queue_and_escape_removes_the_newest_first() {
        let (mut app, _dir) = test_app().await;
        send(&mut app, "first").await;
        send(&mut app, "second").await;
        send(&mut app, "third").await;
        assert_eq!(app.state.queue.texts(), ["second", "third"]);
        assert_eq!(app.state.timeline.len(), 1);

        app.on_key(key(KeyCode::Esc)).await;
        assert_eq!(app.state.queue.texts(), ["second"]);
        assert!(app.state.is_busy());
        app.on_key(key(KeyCode::Esc)).await;
        assert!(
            app.state.is_busy(),
            "the queue empties before the turn stops"
        );
        app.on_key(key(KeyCode::Esc)).await;
        assert!(!app.state.is_busy());
    }

    #[tokio::test]
    async fn a_question_mark_opens_help_only_on_an_empty_draft() {
        let (mut app, _dir) = test_app().await;
        type_text(&mut app, "why?").await;
        assert_eq!(app.state.composer.text, "why?");
        app.state.composer.clear();
        type_text(&mut app, "?").await;
        assert!(matches!(app.state.modal, Some(Modal::Help(_))));
        assert_eq!(app.state.composer.text, "");
    }

    #[tokio::test]
    async fn home_and_end_serve_the_draft_first_and_the_conversation_otherwise() {
        let (mut app, _dir) = test_app().await;
        type_text(&mut app, "abc").await;
        app.on_key(key(KeyCode::Home)).await;
        assert_eq!(app.state.composer.cursor, 0);
        app.on_key(key(KeyCode::Delete)).await;
        app.on_key(key(KeyCode::End)).await;
        assert_eq!(
            (app.state.composer.text.as_str(), app.state.composer.cursor),
            ("bc", 2)
        );
    }

    #[tokio::test]
    async fn a_paste_lands_in_the_draft_or_in_the_field_being_edited() {
        let (mut app, _dir) = test_app().await;
        app.on_event(Event::Paste("one\r\ntwo".to_owned())).await;
        assert_eq!(app.state.composer.text, "one\ntwo");
        assert!(
            app.state.timeline.is_empty(),
            "a pasted newline never sends"
        );

        app.state.composer.clear();
        app.run_command("/login").await;
        app.on_event(Event::Paste("sk-pasted\n".to_owned())).await;
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.api_key().as_deref(), Some("sk-pasted"));
        assert_eq!(app.state.composer.text, "");
    }

    #[tokio::test]
    async fn the_command_popup_navigates_completes_and_runs() {
        let (mut app, _dir) = test_app().await;
        type_text(&mut app, "/mo").await;
        app.on_key(key(KeyCode::Down)).await;
        app.on_key(key(KeyCode::Tab)).await;
        assert_eq!(app.state.composer.text, "/mode");

        // `/mode` is also a prefix of `/model`; the exact name must win.
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.state.composer.text, "");
        assert!(matches!(app.state.modal, Some(Modal::Mode { .. })));
    }

    #[tokio::test]
    async fn the_file_popup_inserts_the_selected_path() {
        let (mut app, _dir) = test_app().await;
        app.state.workspace_files = vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()];
        type_text(&mut app, "see @src").await;
        app.on_key(key(KeyCode::Down)).await;
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.state.composer.text, "see @src/main.rs ");
        assert!(app.state.timeline.is_empty());
    }

    #[tokio::test]
    async fn a_selection_made_on_a_longer_list_does_not_reach_past_a_shorter_one() {
        let (mut app, _dir) = test_app().await;
        app.state.workspace_files = vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()];
        type_text(&mut app, "@src/main.rs").await;
        for _ in "/main.rs".chars() {
            app.on_key(key(KeyCode::Left)).await;
        }
        app.on_key(key(KeyCode::Down)).await;
        assert_eq!(app.state.composer.selected, 1, "the second of two files");

        // The end of the line names one file only.
        app.on_key(key(KeyCode::End)).await;
        assert_eq!(app.state.completions().len(), 1);
        app.on_key(key(KeyCode::Enter)).await;
        assert_eq!(app.state.composer.text, "@src/main.rs ");

        // Even a selection that did get past the end of the list picks nothing.
        app.state.composer.set("@src");
        app.state.composer.selected = 5;
        app.on_key(key(KeyCode::Tab)).await;
        assert_eq!(
            app.state.composer.text, "@src",
            "no file stands in that row"
        );
    }

    #[tokio::test]
    async fn the_wheel_scrolls_what_is_in_front() {
        use crossterm::event::MouseEvent;
        let wheel = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            })
        };
        let (mut app, _dir) = test_app().await;
        let reply = |n: usize| TimelineItem::Assistant(vec![Part::Text(format!("reply-{n}"))]);
        app.state.timeline.extend((0..40).map(reply));
        let command = (0..40).map(|n| format!("echo step-{n}"));
        let command = command.collect::<Vec<_>>().join("\n");
        let (request, _decision) = approval_request();
        let kind = ApprovalKind::ShellCommand {
            command,
            beginning: None,
            directory: None,
        };
        let request = ApprovalRequest { kind, ..request };
        app.state.apply(AgentEvent::ApprovalRequested(request));

        let before = render(&app.state, 100, 30);
        assert!(before.contains("step-0") && before.contains("reply-39"));
        app.on_event(wheel(MouseEventKind::ScrollDown)).await;
        let sheet = render(&app.state, 100, 30);
        assert!(!sheet.contains("step-0") && sheet.contains("step-3"));
        assert!(
            sheet.contains("reply-39"),
            "the conversation stays where it is"
        );

        app.state.approval = None;
        render(&app.state, 100, 30);
        app.on_event(wheel(MouseEventKind::ScrollUp)).await;
        assert!(!render(&app.state, 100, 30).contains("reply-39"));
    }

    #[tokio::test]
    async fn escape_stops_a_running_turn() {
        let (mut app, _dir) = test_app().await;
        send(&mut app, "hello").await;
        app.on_key(key(KeyCode::Esc)).await;
        assert!(!app.state.is_busy());
        assert_eq!(app.state.mode, PermissionMode::default());
    }
}
