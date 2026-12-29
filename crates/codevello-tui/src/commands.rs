//! Slash commands: the table behind the completion popup and what each command does.

use crate::app::{App, Work};
use crate::modal::{Modal, ModelPicker, MODES};
use crate::state::{NoticeLevel, Scroll};
use codevello_core::ContextSourceKind;
use codevello_mcp::{McpServerHealth, McpServerStatus};
use codevello_tools::{BackgroundCommand, BackgroundState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Config,
    Model,
    Theme,
    Login,
    Mode,
    Mcp,
    Context,
    Jobs,
    Compact,
    Clear,
    Help,
    Quit,
}

pub(crate) struct CommandSpec {
    pub name: &'static str,
    pub command: Command,
    pub description: &'static str,
}

const fn spec(name: &'static str, command: Command, description: &'static str) -> CommandSpec {
    CommandSpec {
        name,
        command,
        description,
    }
}

pub(crate) static COMMANDS: [CommandSpec; 12] = [
    spec("/config", Command::Config, "Open settings"),
    spec("/model", Command::Model, "Switch connection or model"),
    spec("/theme", Command::Theme, "Pick a theme with live preview"),
    spec(
        "/login",
        Command::Login,
        "Store an API key in the OS keychain",
    ),
    spec("/mode", Command::Mode, "Change the permission mode"),
    spec("/mcp", Command::Mcp, "Show MCP servers and their tools"),
    spec(
        "/context",
        Command::Context,
        "Show loaded project rules and preferences",
    ),
    spec(
        "/jobs",
        Command::Jobs,
        "Show commands in the background; `stop c1` ends one",
    ),
    spec(
        "/compact",
        Command::Compact,
        "Summarise older messages to free up context",
    ),
    spec("/clear", Command::Clear, "Start a new, empty conversation"),
    spec("/help", Command::Help, "Show every key and command"),
    spec("/quit", Command::Quit, "Exit"),
];

/// Commands whose name starts with `prefix`, in menu order but with an exact match first,
/// so that Enter on `/mode` does not run `/model`.
pub(crate) fn matching(prefix: &str) -> Vec<&'static CommandSpec> {
    let prefix = prefix.to_lowercase();
    let mut specs: Vec<_> = COMMANDS
        .iter()
        .filter(|spec| spec.name.starts_with(&prefix))
        .collect();
    specs.sort_by_key(|spec| spec.name != prefix);
    specs
}

fn command_line(command: &BackgroundCommand) -> String {
    let state = match command.state {
        BackgroundState::Running => "running".to_owned(),
        BackgroundState::Exited(Some(code)) => format!("exit code {code}"),
        BackgroundState::Exited(None) => "did not exit normally".to_owned(),
        BackgroundState::TimedOut => "its time was up".to_owned(),
        BackgroundState::StoppedByUser | BackgroundState::StoppedByModel => "stopped".to_owned(),
    };
    let first = command.command.lines().next().unwrap_or_default();
    let last = command.last_line.as_deref().unwrap_or_default();
    let last = if last.is_empty() {
        String::new()
    } else {
        format!("\n    {last}")
    };
    format!("{}  {state}  $ {first}{last}", command.id)
}

impl Command {
    /// Reads the command name from the first word of `input`.
    pub fn parse(input: &str) -> Option<Self> {
        let name = input.split_whitespace().next()?;
        COMMANDS
            .iter()
            .find(|spec| spec.name == name)
            .map(|spec| spec.command)
            .or((name == "/exit").then_some(Self::Quit))
    }
}

impl App {
    pub(crate) async fn run_command(&mut self, input: &str) {
        let Some(command) = Command::parse(input) else {
            let body = format!("`{input}` is not a command. Type / to see the list.");
            return self.notify(NoticeLevel::Warning, "Unknown command", body);
        };
        match command {
            Command::Quit => self.state.should_quit = true,
            Command::Config => self.open_settings(),
            Command::Login => self.open_login(),
            Command::Model => self.open_model_picker(),
            Command::Theme => self.open_theme_picker(),
            Command::Mode => self.open_mode_picker(),
            Command::Mcp => self.show_mcp().await,
            Command::Context => self.show_context(),
            Command::Jobs => self.show_jobs(input).await,
            Command::Help => self.state.modal = Some(Modal::Help(Scroll::from_top())),
            // The agent owns the history for the whole turn; waiting for it would freeze the UI.
            Command::Compact | Command::Clear if self.state.is_busy() => self.notify(
                NoticeLevel::Warning,
                "Request in progress",
                "Stop the current request with Esc before changing the history.",
            ),
            // The model writes the summary, which takes as long as an answer does.
            Command::Compact => self.start(Work::Compact),
            Command::Clear => {
                self.engine.lock().await.clear_history();
                self.state.start_over();
            }
        }
    }

    /// The answer to a command, brought into view because the user just asked for it.
    fn notify(&mut self, level: NoticeLevel, title: &str, body: impl Into<String>) {
        self.state.notify(level, title, body);
        self.state.scroll.follow();
    }

    fn open_theme_picker(&mut self) {
        let current = &self.state.theme.id;
        let selected = self
            .state
            .themes
            .list()
            .iter()
            .position(|t| t.id == *current);
        self.state.modal = Some(Modal::Theme {
            selected: selected.unwrap_or(0),
            original: current.clone(),
        });
    }

    fn open_mode_picker(&mut self) {
        let selected = MODES.iter().position(|mode| *mode == self.state.mode);
        self.state.modal = Some(Modal::Mode {
            selected: selected.unwrap_or(0),
        });
    }

    /// Opens with the configured models at once; what the endpoint serves is added when
    /// it answers.
    fn open_model_picker(&mut self) {
        let mut picker = ModelPicker::new(&self.state.config, &[]);
        picker.loading = true;
        self.state.modal = Some(Modal::Model(picker));
        self.ask_for_models();
    }

    async fn show_mcp(&mut self) {
        self.state.mcp_statuses = self.mcp.read().await.statuses().to_vec();
        let servers = &self.state.mcp_statuses;
        let body = if servers.is_empty() {
            format!(
                "No MCP servers configured.\nAdd one under `[mcp_servers.<name>]` in {} \
                 (stdio, or streamable HTTP with OAuth).",
                self.state.paths.user_config_file.display()
            )
        } else {
            let lines: Vec<String> = servers.iter().flat_map(server_lines).collect();
            lines.join("\n")
        };
        self.notify(NoticeLevel::Info, "MCP servers", body);
    }

    async fn show_jobs(&mut self, input: &str) {
        let commands = self.state.background.clone();
        let mut words = input.split_whitespace().skip(1);
        if words.next() == Some("stop") {
            let mut ids: Vec<String> = words.map(str::to_owned).collect();
            if ids.is_empty() {
                let all = commands.list().into_iter();
                ids = all.map(|command| command.id).collect();
            }
            for id in &ids {
                commands.stop(id, BackgroundState::StoppedByUser);
            }
            // The processes are killed, so this takes only a moment. Without a name it would be
            // a wait for whatever ends next.
            if !ids.is_empty() {
                commands.ended(&ids).await;
            }
        }
        let list = commands.list();
        let body = if list.is_empty() {
            "No command runs in the background.".to_owned()
        } else {
            let lines: Vec<String> = list.iter().map(command_line).collect();
            lines.join("\n")
        };
        self.notify(NoticeLevel::Info, "Commands in the background", body);
    }

    fn show_context(&mut self) {
        let sources = self.state.context.sources.iter().map(|source| {
            let origin = match (&source.path, source.kind) {
                (Some(path), _) => path.display().to_string(),
                (None, ContextSourceKind::UserPreferences) => "settings".to_owned(),
                (None, ContextSourceKind::Environment) => "detected on this machine".to_owned(),
                (None, _) => "built in".to_owned(),
            };
            format!("● {} ({} B) · {origin}", source.kind.label(), source.bytes)
        });
        let mut body = sources.collect::<Vec<_>>().join("\n");
        if body.is_empty() {
            "No project rules or preferences are loaded.".clone_into(&mut body);
        }
        self.notify(NoticeLevel::Info, "Active context", body);
    }
}

fn server_lines(server: &McpServerStatus) -> impl Iterator<Item = String> + '_ {
    let health = match &server.health {
        McpServerHealth::Connected { tool_count } => format!("● connected ({tool_count} tools)"),
        McpServerHealth::AuthRequired { detail } => format!("◐ sign-in required ({detail})"),
        McpServerHealth::Error { detail, .. } => format!("✗ error ({detail})"),
        McpServerHealth::Starting => "◌ starting".to_owned(),
        McpServerHealth::Disabled => "○ disabled".to_owned(),
    };
    let tools = server.tools.iter().map(|tool| {
        let description = tool.description.as_deref().unwrap_or("–");
        format!("  ⎿ {} · {description}", tool.name)
    });
    let title = format!("{} [{}] — {health}", server.name, server.transport_label);
    std::iter::once(title).chain(tools)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TimelineItem;
    use crate::test_support::test_app;

    #[test]
    fn parses_names_aliases_and_ignores_arguments() {
        assert_eq!(Command::parse("/model gpt-4.1"), Some(Command::Model));
        assert_eq!(Command::parse("/exit"), Some(Command::Quit));
        assert_eq!(Command::parse("/mod"), None);
        assert_eq!(Command::parse("  "), None);
    }

    #[test]
    fn every_command_is_reachable_by_its_own_name() {
        for spec in &COMMANDS {
            assert_eq!(Command::parse(spec.name), Some(spec.command));
            assert!(matching(spec.name).iter().any(|m| m.name == spec.name));
        }
        assert_eq!(matching("/").len(), COMMANDS.len());
    }

    #[tokio::test]
    async fn commands_in_the_background_are_listed_and_stopped() {
        const SLEEP: &str = if cfg!(windows) {
            "Start-Sleep 60"
        } else {
            "sleep 60"
        };
        let (mut app, dir) = test_app().await;
        let last = |app: &App| match app.state.timeline.last() {
            Some(TimelineItem::Notice { body, .. }) => body.clone(),
            _ => panic!("expected a notice"),
        };
        app.run_command("/jobs").await;
        assert_eq!(last(&app), "No command runs in the background.");

        let redactor = codevello_core::SecretRedactor::new();
        let commands = app.state.background.clone();
        let hour = std::time::Duration::from_secs(3_600);
        let start = || commands.start(dir.path(), SLEEP, hour, redactor.clone());
        start().unwrap();
        start().unwrap();
        app.run_command("/jobs stop c1").await;
        assert_eq!(
            last(&app),
            format!("c1  stopped  $ {SLEEP}\nc2  running  $ {SLEEP}")
        );
        app.run_command("/jobs stop").await;
        assert!(!last(&app).contains("running"));
        app.run_command("/clear").await;
        assert_eq!(commands.list(), []);
    }

    #[tokio::test]
    async fn unknown_command_leaves_a_warning() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/nope").await;
        let Some(TimelineItem::Notice { level, body, .. }) = app.state.timeline.last() else {
            panic!("expected a notice");
        };
        assert_eq!(*level, NoticeLevel::Warning);
        assert!(body.contains("`/nope`"));
    }

    #[tokio::test]
    async fn the_model_picker_opens_at_once_and_fills_in_when_the_endpoint_answers() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/model").await;
        let Some(Modal::Model(picker)) = &app.state.modal else {
            panic!("expected the model picker");
        };
        assert!(picker.loading, "the endpoint is asked in the background");
        assert!(picker.options[picker.selected].is_active);

        app.models_answered().await;
        let Some(Modal::Model(picker)) = &app.state.modal else {
            panic!("expected the model picker");
        };
        assert!(!picker.loading);
        assert_eq!(picker.note, None);
        assert_eq!(
            picker.options[picker.selected].profile,
            app.state.config.active_profile
        );
    }

    #[tokio::test]
    async fn help_opens_the_overlay() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/help").await;
        assert!(matches!(app.state.modal, Some(Modal::Help(_))));
    }

    #[tokio::test]
    async fn history_commands_are_refused_while_a_turn_runs() {
        let (mut app, _dir) = test_app().await;
        app.state.busy_since = Some(0);
        app.run_command("/clear").await;
        let Some(TimelineItem::Notice { title, .. }) = app.state.timeline.last() else {
            panic!("expected a notice");
        };
        assert_eq!(title, "Request in progress");
    }

    fn last_notice(app: &App) -> (&str, &str) {
        match app.state.timeline.last() {
            Some(TimelineItem::Notice { title, body, .. }) => (title, body),
            _ => panic!("expected a notice"),
        }
    }

    #[tokio::test]
    async fn compact_summarises_in_the_background_and_reports_what_it_did() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/compact").await;
        assert!(app.state.is_busy(), "the summary is written like an answer");
        app.turn_finished().await;
        assert_eq!(last_notice(&app).0, "Nothing to compact");

        // Each demo turn is a prompt, a tool call, its result and an answer.
        for prompt in ["first", "second"] {
            app.start_turn(prompt.to_owned()).await;
            app.turn_finished().await;
        }
        app.state.token_usage.total_tokens = 42;
        app.run_command("/compact").await;
        app.turn_finished().await;

        let expected = "8 → 5 messages, summarised by the model.";
        assert_eq!(last_notice(&app), ("History compacted", expected));
        assert_eq!(app.state.token_usage.total_tokens, 0);
        assert!(!app.state.is_busy());
    }

    #[tokio::test]
    async fn context_names_where_each_source_comes_from() {
        let (mut app, _dir) = test_app().await;
        app.reload_context().await;
        app.run_command("/context").await;
        let (_, body) = last_notice(&app);
        for origin in [
            "● Built-in instructions (",
            "B) · built in\n",
            "B) · settings\n",
            "B) · detected on this machine",
        ] {
            assert!(body.contains(origin), "missing {origin:?} in:\n{body}");
        }
    }

    #[tokio::test]
    async fn clear_resets_the_conversation_and_what_would_be_saved_of_it() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/context").await;
        app.state.token_usage.total_tokens = 42;
        app.state.record("user", "not for the disk".to_owned());
        let cleared = app.state.session.id.clone();

        app.run_command("/clear").await;
        assert!(app.state.timeline.is_empty());
        assert_eq!(app.state.token_usage.total_tokens, 0);
        assert!(app.state.session.messages.is_empty());
        assert_ne!(
            app.state.session.id, cleared,
            "a new session, not the old one emptied"
        );
    }
}
