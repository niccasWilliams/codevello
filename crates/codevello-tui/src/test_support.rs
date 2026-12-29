//! Test fixtures: an app wired to in-memory services, and a renderer that returns plain text.

use crate::app::{App, TuiBootstrap};
use crate::modal::QUIET_TICKS;
use crate::state::AppState;
use crate::style::Palette;
use crate::view;
use codevello_agent::{ApprovalDecision, ApprovalKind, ApprovalRequest, Question};
use codevello_auth::MemorySecretStore;
use codevello_core::{
    AppConfig, BrandIdentity, ConfigPaths, ContextBundle, PermissionMode, PolicyEngine,
    SeasonalEffect, SecretRedactor, SessionStore, ThemeRegistry,
};
use codevello_mcp::{AuditLogger, McpManager};
use codevello_tools::{AnswerOption, UnifiedDiff};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use ratatui::Terminal;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::{oneshot, RwLock};

/// An app on the demo profile whose config lives in the returned temporary directory.
pub(crate) async fn test_app() -> (App, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let paths = ConfigPaths::new(root.join("config"), None);
    let redactor = SecretRedactor::new();
    let policy = PolicyEngine::new(root.clone(), PermissionMode::default(), true, true);
    let audit = AuditLogger::new(false, paths.audit_log_file.clone());

    let app = App::new(TuiBootstrap {
        brand: BrandIdentity::default(),
        // The automatic snowfall depends on the calendar; keep frames reproducible.
        config: AppConfig {
            seasonal_effect: SeasonalEffect::Off,
            ..AppConfig::default()
        },
        theme_registry: ThemeRegistry::load(&paths),
        workspace_root: root,
        workspace_name: "workspace".to_owned(),
        context: ContextBundle::default(),
        policy: Arc::new(RwLock::new(policy)),
        mcp: Arc::new(RwLock::new(McpManager::empty(audit))),
        secret_store: Arc::new(MemorySecretStore::new(redactor.clone())),
        session_store: SessionStore::new(paths.sessions_dir.clone(), redactor.clone()),
        redactor,
        paths,
    })
    .await;
    (app, dir)
}

/// The palette of the default theme.
pub(crate) fn palette() -> Palette {
    let nowhere = ConfigPaths::new(std::path::PathBuf::new(), None);
    Palette::from(&ThemeRegistry::load(&nowhere).get(""))
}

pub(crate) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// A pending approval for a one-line file edit, with the channel its decision arrives on.
pub(crate) fn approval_request() -> (ApprovalRequest, oneshot::Receiver<ApprovalDecision>) {
    let (responder, decision) = oneshot::channel();
    let diff = UnifiedDiff::between(
        "src/page.rs",
        "fn pages(total: usize, size: usize) -> usize {\n    total / size\n}\n",
        "fn pages(total: usize, size: usize) -> usize {\n    total.div_ceil(size)\n}\n",
    );
    let request = ApprovalRequest {
        call_id: "call-1".into(),
        tool_name: "edit_file".to_owned(),
        reason: "Writing requires reviewing and approving the diff.".to_owned(),
        kind: ApprovalKind::FileWrite { diff },
        change: None,
        responder,
    };
    (request, decision)
}

/// A question with two answers, and the channel its answer arrives on.
pub(crate) fn question() -> (Question, oneshot::Receiver<Option<String>>) {
    let (responder, answer) = oneshot::channel();
    let option = |label: &str, description: &str| AnswerOption {
        label: label.to_owned(),
        description: Some(description.to_owned()),
    };
    let question = Question {
        call_id: None,
        question: "Which database should the service use?".to_owned(),
        options: vec![
            option("PostgreSQL", "Runs as its own server"),
            option("SQLite", "One file, no server"),
        ],
        responder,
    };
    (question, answer)
}

/// Draws a frame, as the event loop does before it takes a key, and lets the time pass after
/// which an open sheet takes its keys.
pub(crate) fn settle(app: &mut App) {
    render(&app.state, 100, 30);
    app.state.tick += QUIET_TICKS;
}

/// Renders one frame and returns the screen as text, one line per row, trailing blanks trimmed.
pub(crate) fn render(state: &AppState, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| view::draw(frame, state)).unwrap();
    let rows = terminal
        .backend()
        .buffer()
        .content
        .chunks(usize::from(width));
    let rows: Vec<String> = rows
        .map(|row| row.iter().map(Cell::symbol).collect::<String>())
        .map(|row| row.trim_end().to_owned())
        .collect();
    rows.join("\n")
}
