//! Renders the key screens into text and checks what a user would read on them.

use crate::app::App;
use crate::input::KEYS;
use crate::modal::QUIET_TICKS;
use crate::state::{AppState, NoticeLevel, Part, TimelineItem, ToolCard, ToolOutcome};
use crate::test_support::{approval_request, key, question, render, test_app};
use crate::text::is_unprintable;
use codevello_agent::{
    AgentEvent, ApprovalDecision, ApprovalKind, ApprovalRequest, AttachedFileInfo, Compaction,
    Question,
};
use codevello_core::{ModelProfile, PermissionMode, SeasonalEffect};
use codevello_llm::ContextWindow;
use codevello_tools::{AnswerOption, UnifiedDiff};
use crossterm::event::KeyCode;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;
use std::path::PathBuf;
use tempfile::TempDir;
use tokio::sync::oneshot;

const SIZE: (u16, u16) = (100, 30);
const SMALL: (u16, u16) = (80, 24);
const TINY: (u16, u16) = (60, 15);
const SIZES: [(u16, u16); 5] = [(20, 6), TINY, SMALL, SIZE, (120, 40)];
/// Room for every place of a hostile text at once, each on a row of its own.
const ROOMY: (u16, u16) = (160, 50);

/// What a hostile model, tool or file name would send: an escape sequence that writes the
/// clipboard, a carriage return that draws over the line, a C1 control and an override of
/// the writing direction.
const HOSTILE: &str = "x\u{1b}]52;c;eA==\u{7}\ry\u{9b}2Jz\u{202e}w";
/// [`HOSTILE`] the way every screen has to show it.
const DEFUSED: &str = "x\\u{1b}]52;c;eA==\\u{7}\\ry\\u{9b}2Jz\\u{202e}w";

async fn app() -> (App, TempDir) {
    let (mut app, dir) = test_app().await;
    // A stable path instead of the temporary directory keeps the header identical between runs.
    app.state.workspace_root = PathBuf::from("/work/acme-api");
    (app, dir)
}

fn screen(app: &App) -> String {
    render(&app.state, SIZE.0, SIZE.1)
}

fn small_screen(app: &App) -> String {
    render(&app.state, SMALL.0, SMALL.1)
}

fn roomy_screen(app: &App) -> String {
    render(&app.state, ROOMY.0, ROOMY.1)
}

fn model(app: &App) -> String {
    app.state.config.active_model_profile().1.model.clone()
}

fn tool(call_id: &str, summary: &str, outcome: Option<(&str, bool, u128)>) -> Part {
    Part::Tool(ToolCard {
        call_id: call_id.to_owned(),
        summary: summary.to_owned(),
        output: String::new(),
        outcome: outcome.map(|(result, is_error, duration_ms)| ToolOutcome {
            result: result.to_owned(),
            is_error,
            duration_ms,
            diff: None,
        }),
    })
}

fn add_conversation(state: &mut AppState) {
    let answer = "The last page was skipped.\n\n\n- `total / size` rounds down\n- use **div_ceil**";
    state.timeline.extend([
        TimelineItem::User {
            text: "Fix the off-by-one in pagination".to_owned(),
            attachments: vec![AttachedFileInfo {
                path: "src/page.rs".to_owned(),
                lines: 42,
                bytes: 900,
                image: None,
            }],
        },
        TimelineItem::Assistant(vec![
            Part::Thinking("The loop bound looks wrong.\nCheck the last page.".to_owned()),
            Part::Text("I will read the pagination helper first.".to_owned()),
            tool(
                "1",
                "Read src/page.rs",
                Some(("src/page.rs (42 lines)", false, 12)),
            ),
            tool(
                "2",
                "$ cargo test pagination",
                Some(("exit code 101", true, 1840)),
            ),
            tool("3", "Edit src/page.rs", None),
            Part::Text(answer.to_owned()),
        ]),
    ]);
}

fn request(kind: ApprovalKind) -> AgentEvent {
    let (responder, _) = oneshot::channel::<ApprovalDecision>();
    AgentEvent::ApprovalRequested(ApprovalRequest {
        call_id: "call-1".into(),
        tool_name: "run_shell".to_owned(),
        reason: "Shell commands require their own approval.".to_owned(),
        kind,
        change: None,
        responder,
    })
}

#[track_caller]
fn assert_shows(screen: &str, expected: &[&str]) {
    for text in expected {
        assert!(screen.contains(text), "missing {text:?} in:\n{screen}");
    }
}

/// `screen` shows [`HOSTILE`] in `places`, spelled out in each, and holds nothing of it raw.
/// A place that drew it unescaped would have been blanked by the last line of defence.
#[track_caller]
fn assert_defused(screen: &str, places: usize) {
    let raw = |c: char| HOSTILE.contains(c) && !c.is_ascii_graphic();
    assert!(
        !screen.contains(raw),
        "raw control characters in:\n{screen}"
    );
    assert!(
        !screen.contains('\u{fffd}'),
        "drawn unescaped in:\n{screen}"
    );
    assert_eq!(screen.matches(DEFUSED).count(), places, "in:\n{screen}");
}

/// What the rows of a sheet say between its borders, joined without their indent.
fn sheet_text(screen: &str) -> String {
    let rows = screen.lines();
    let rows = rows.filter_map(|row| row.strip_prefix("│ ")?.strip_suffix('│'));
    rows.map(str::trim).collect()
}

/// Text in a dialog keeps a column of air before the right border instead of running into it.
#[track_caller]
fn assert_clear_of_the_border(screen: &str) {
    for line in screen.lines().filter(|line| line.ends_with('│')) {
        // Only a rule may span the whole width.
        let before_border = line.chars().rev().nth(1);
        let clear = matches!(before_border, Some(' ' | '─'));
        assert!(clear, "text touches the border in:\n{screen}");
    }
}

#[tokio::test]
async fn start_screen_shows_identity_prompt_and_status() {
    let (app, _dir) = app().await;
    let screen = screen(&app);
    assert_shows(
        &screen,
        &[
            app.state.display_name(),
            "demo model",
            &model(&app),
            "/work/acme-api",
            "❯ Ask anything · / for commands · @ to attach a file · ? for help",
            "● ask · asks before changes",
            "Context ░░░░░░░░░░ 0% (0/128.0k)",
        ],
    );
    assert_eq!(screen.split('\n').count(), usize::from(SIZE.1));
}

#[tokio::test]
async fn the_first_run_explains_the_basics_until_the_first_message() {
    let (mut app, _dir) = app().await;
    let guide = [
        "▎ Get started",
        "▎ Connect a model     run `",
        " setup` in a terminal, or /config here",
        "▎ Attach a file       type @ and pick one",
        "▎ Commands and keys   type / for commands, ? for every key",
        "▎ Permission mode     Shift+Tab switches",
        "▎   read-only         Edits are refused; every shell command asks.",
        "▎   ask               Every change is shown first and needs approval.",
    ];
    assert_shows(&screen(&app), &guide);
    assert_shows(&small_screen(&app), &guide);

    add_conversation(&mut app.state);
    assert!(!screen(&app).contains("Get started"));

    let (mut app, _dir) = self::app().await;
    let connection = ModelProfile::internal_template();
    app.state
        .config
        .profiles
        .insert("work".to_owned(), connection);
    assert!(
        !screen(&app).contains("Get started"),
        "a connection exists already"
    );
}

#[tokio::test]
async fn conversation_shows_each_part_in_order_with_even_spacing() {
    let (mut app, _dir) = app().await;
    add_conversation(&mut app.state);
    app.state.busy_since = Some(0);
    app.state.tick = 25;
    app.state.activity = "Edit src/page.rs".to_owned();
    let screen = screen(&app);
    let expected = "
  ❯ Fix the off-by-one in pagination
     @src/page.rs (42 lines)

  ▸ Thinking · 2 lines  ·  Ctrl+T show

  ● I will read the pagination helper first.

  ✓ Read src/page.rs  42 lines · 12 ms
  ✗ $ cargo test pagination  failed · 1.8 s
    ⎿ exit code 101
  ⠴ Edit src/page.rs

  ● The last page was skipped.

    • total / size rounds down
    • use div_ceil
";
    assert_shows(
        &screen,
        &[expected, "✳ Edit src/page.rs  3.0 s  ·  Esc stop"],
    );

    app.state.show_thinking = true;
    assert_shows(
        &self::screen(&app),
        &[
            "▾ Thinking · 2 lines  ·  Ctrl+T hide",
            "│ Check the last page.",
        ],
    );
}

#[tokio::test]
async fn long_text_wraps_under_its_indent_and_long_tool_lines_are_cut() {
    let (mut app, _dir) = app().await;
    let sentence = "The quick brown fox jumps over the lazy dog. ".repeat(3);
    app.state.timeline.push(TimelineItem::Assistant(vec![
        tool(
            "1",
            &format!("$ {}", "x".repeat(90)),
            Some(("exit code 0", false, 5)),
        ),
        Part::Text(format!("- {sentence}")),
    ]));
    let screen = small_screen(&app);
    assert_shows(
        &screen,
        &[
            &format!("  ✓ $ {}…", "x".repeat(73)),
            "  ● • The quick brown fox jumps over the lazy dog. The quick brown fox jumps",
            "      over the lazy dog. The quick brown fox jumps over the lazy dog.",
        ],
    );
}

#[tokio::test]
async fn the_approval_sheet_sits_above_the_composer_and_leaves_the_conversation_readable() {
    let (mut app, _dir) = app().await;
    add_conversation(&mut app.state);
    let (request, _decision) = approval_request();
    app.state.apply(AgentEvent::ApprovalRequested(request));
    app.state.busy_since = Some(0);

    for screen in [screen(&app), small_screen(&app)] {
        let sheet = "
╭ Approve change · src/page.rs  +1 −1 ─";
        assert_shows(
            &screen,
            &[
                "• use div_ceil",
                sheet,
                "│ Writing requires reviewing and approving the diff.",
                "│ File src/page.rs",
                "│ @@ -1,3 +1,3 @@",
                "│  1  1   fn pages(total: usize, size: usize) -> usize {",
                "│  2    -     total / size",
                "│     2 +     total.div_ceil(size)",
                "│  3  3   }",
                "│ Y / Enter allow once  ·  N / Esc deny",
                "✢ Waiting for your approval…  0 ms\n",
                "❯ Answer the question above to continue",
            ],
        );
        assert_clear_of_the_border(&screen);
        let rows: Vec<&str> = screen.lines().collect();
        let bottom = rows.iter().position(|row| row.starts_with('╰')).unwrap();
        assert!(
            rows[bottom + 1].starts_with('─'),
            "the composer follows the sheet"
        );
        assert!(
            !screen.contains("allow this tool"),
            "ask mode asks for every edit"
        );
    }

    let (mut request, _decision) = approval_request();
    request.kind = ApprovalKind::McpWrite {
        server: "tracker".into(),
        tool: "add_note".into(),
        args_preview: "{}".into(),
    };
    app.state.apply(AgentEvent::ApprovalRequested(request));
    assert_shows(&screen(&app), &["A allow this tool for the session"]);
}

#[tokio::test]
async fn a_shell_approval_shows_the_whole_command_and_a_long_diff_scrolls() {
    let (mut app, _dir) = app().await;
    let command = format!("cargo test {}", "--feature very-long-name ".repeat(8));
    app.state.apply(request(ApprovalKind::ShellCommand {
        command: command.trim().to_owned(),
        beginning: Some("cargo test".into()),
        directory: None,
    }));
    let screen = small_screen(&app);
    assert_shows(
        &screen,
        &[
            "╭ Approve shell command ─",
            "│ $ cargo test --feature",
            "A allow it this session",
        ],
    );
    let shown = screen.matches("very-long-name").count();
    assert_eq!(shown, 8, "nothing of the command may be cut:\n{screen}");

    let old = (0..40)
        .map(|n| format!("line {n}\n"))
        .collect::<Vec<_>>()
        .concat();
    let diff = UnifiedDiff::between("notes.txt", &old, &old.replace("line", "row"));
    app.state.apply(request(ApprovalKind::FileWrite { diff }));
    assert_shows(
        &small_screen(&app),
        &[
            "74 more rows below",
            "1–8 of 82",
            "↑↓ scroll",
            "│ File notes.txt",
            "│  1    - line 0",
        ],
    );
    app.state.tick += QUIET_TICKS;
    app.on_key(key(KeyCode::PageDown)).await;
    assert_shows(&small_screen(&app), &["68 more rows below", "7–14 of 82"]);
    for _ in 0..200 {
        app.on_key(key(KeyCode::Down)).await;
    }
    assert_shows(&small_screen(&app), &["75–82 of 82", "+ row 39"]);
    app.on_key(key(KeyCode::Up)).await;
    let read = small_screen(&app);
    assert_shows(&read, &["74–81 of 82"]);
    assert!(
        !read.contains("below"),
        "the end has been on screen:\n{read}"
    );
}

#[tokio::test]
async fn an_approval_names_its_target_in_full_and_wraps_a_long_line_instead_of_cutting_it() {
    let (mut app, _dir) = app().await;
    let path = format!("src/{}target.rs", "nested/".repeat(20));
    let line = format!("let total = 1; {} // END-OF-LINE", "y".repeat(200));
    let diff = UnifiedDiff::between(&path, "old\n", &format!("{line}\n"));
    app.state
        .apply(request(ApprovalKind::FileWrite { diff: diff.clone() }));

    let sheet = screen(&app);
    let heading = sheet.lines().find(|row| row.starts_with('╭'));
    let cut = |row: &str| row.contains("Approve change · src/nested/") && row.contains('…');
    assert!(heading.is_some_and(cut), "the border has no room:\n{sheet}");
    assert!(
        sheet_text(&sheet).contains(&format!("File {path}")),
        "{sheet}"
    );
    assert_shows(
        &sheet,
        &[
            "│     1 + let total = 1; ",
            "│     ↳ yyyy",
            "// END-OF-LINE",
        ],
    );
    assert!(sheet.matches('y').count() >= 200, "{sheet}");
    assert!(!sheet.contains("below"), "all of it fits:\n{sheet}");

    // Under the tool card of the finished edit, a glance is enough.
    app.state.approval = None;
    let outcome = ToolOutcome {
        result: "target.rs (+1 -1)".to_owned(),
        is_error: false,
        duration_ms: 3,
        diff: Some(diff),
    };
    app.state
        .timeline
        .push(TimelineItem::Assistant(vec![Part::Tool(ToolCard {
            call_id: "1".to_owned(),
            summary: "Edit target.rs".to_owned(),
            output: String::new(),
            outcome: Some(outcome),
        })]));
    let preview = screen(&app);
    assert_shows(&preview, &["     1 + let total = 1; yyyy", "y…"]);
    assert!(!preview.contains("END-OF-LINE") && !preview.contains('↳'));
}

#[tokio::test]
async fn an_mcp_approval_names_server_and_tool_in_full() {
    let (mut app, _dir) = app().await;
    let (server, tool) = ("tracker-".repeat(8), "create_issue_".repeat(8));
    app.state.apply(request(ApprovalKind::McpWrite {
        server: server.clone(),
        tool: tool.clone(),
        args_preview: "{\n  \"title\": \"Pagination\"\n}".to_owned(),
    }));
    let sheet = small_screen(&app);
    assert!(sheet.contains("╭ Approve MCP call · tracker-"), "{sheet}");
    // The names take three rows: the server, then the tool over two.
    let said = sheet_text(&sheet);
    assert!(said.contains(&format!("Tool {server} ·")), "{sheet}");
    assert!(said.contains(&tool), "{sheet}");
    assert_shows(&sheet, &["│   \"title\": \"Pagination\""]);
}

#[tokio::test]
async fn control_characters_are_spelled_out_on_every_sheet() {
    let (mut app, _dir) = app().await;
    app.state.apply(request(ApprovalKind::ShellCommand {
        command: format!("echo {HOSTILE}"),
        beginning: None,
        directory: None,
    }));
    assert_defused(&roomy_screen(&app), 1);

    // The heading, the row that names the file, and the added line.
    let mut diff = UnifiedDiff::between(&format!("src/{HOSTILE}.rs"), "old\n", "new\n");
    diff.lines.last_mut().unwrap().text = HOSTILE.to_owned();
    app.state.apply(request(ApprovalKind::FileWrite { diff }));
    assert_defused(&roomy_screen(&app), 3);

    // The heading, the row that names the tool, and the arguments.
    app.state.apply(request(ApprovalKind::McpWrite {
        server: HOSTILE.to_owned(),
        tool: "write".to_owned(),
        args_preview: format!("{{\"path\": \"{HOSTILE}\"}}"),
    }));
    assert_defused(&roomy_screen(&app), 3);

    app.state.approval = None;
    let (responder, _answer) = oneshot::channel();
    let option = |label: &str, description: Option<&str>| AnswerOption {
        label: label.to_owned(),
        description: description.map(str::to_owned),
    };
    app.state.apply(AgentEvent::QuestionAsked(Question {
        call_id: None,
        question: format!("Use {HOSTILE}?"),
        options: vec![option(HOSTILE, None), option("No", Some(HOSTILE))],
        responder,
    }));
    assert_defused(&roomy_screen(&app), 3);
}

#[tokio::test]
async fn control_characters_are_spelled_out_in_the_conversation_and_below_it() {
    let (mut app, _dir) = app().await;
    app.state.show_thinking = true;
    app.state.timeline.extend([
        // The prompt and the chip of its attachment.
        TimelineItem::User {
            text: HOSTILE.to_owned(),
            attachments: vec![AttachedFileInfo {
                path: HOSTILE.to_owned(),
                lines: 1,
                bytes: 1,
                image: None,
            }],
        },
        // Thinking, text, a running tool, a failed one with its reason, a result.
        TimelineItem::Assistant(vec![
            Part::Thinking(HOSTILE.to_owned()),
            Part::Text(format!("- `{HOSTILE}`")),
            tool("1", HOSTILE, None),
            tool("2", HOSTILE, Some((HOSTILE, true, 5))),
            tool("3", "Read a.rs", Some((HOSTILE, false, 5))),
        ]),
    ]);
    // A notice's title and body, the activity line and a queued message.
    app.state.notify(NoticeLevel::Error, HOSTILE, HOSTILE);
    app.state.busy_since = Some(0);
    app.state.activity = HOSTILE.to_owned();
    app.state.queue.push(HOSTILE.to_owned());
    assert_defused(&roomy_screen(&app), 12);

    // The draft, which is sent as it was typed, and a file name in the popup.
    app.state.composer.set(HOSTILE);
    assert_eq!(app.state.composer.text, HOSTILE);
    assert_defused(&roomy_screen(&app), 13);
    app.state.workspace_files = vec![format!("src/{HOSTILE}")];
    app.state.composer.set("@src");
    assert_defused(&roomy_screen(&app), 13);
}

#[tokio::test]
async fn what_reaches_a_frame_unescaped_is_blanked_before_the_terminal_sees_it() {
    let (mut app, _dir) = app().await;
    // The joiner clings to the letter before it, so ratatui, which drops control characters and
    // what has no width, would let it through.
    app.state.config.branding.display_name = Some(format!("Acme {HOSTILE} b\u{200d}"));
    let screen = screen(&app);
    let raw = |c: char| is_unprintable(c) && c != '\n';
    assert!(!screen.contains(raw), "{screen}");
    assert_shows(&screen, &["Acme x]52;c;eA==y2Jzw \u{fffd}"]);
}

#[tokio::test]
async fn the_question_sheet_numbers_the_answers_and_the_composer_takes_a_typed_one() {
    let (mut app, _dir) = app().await;
    add_conversation(&mut app.state);
    let (asked, _answer) = question();
    app.state.apply(AgentEvent::QuestionAsked(asked));
    app.state.busy_since = Some(0);

    for screen in [screen(&app), small_screen(&app)] {
        assert_shows(
            &screen,
            &[
                "• use div_ceil",
                "\n╭ Question ─",
                "│ Which database should the service use?",
                "│   ▸ 1  PostgreSQL  Runs as its own server",
                "│     2  SQLite      One file, no server",
                "│ Number pick  ·  ↑↓ Enter choose  ·  Esc decline  ·  Type your own answer",
                "✢ Waiting for your answer…  0 ms\n",
                "❯ Pick an answer above, or type your own",
            ],
        );
        assert_clear_of_the_border(&screen);
    }

    app.state.tick += QUIET_TICKS;
    app.on_key(key(KeyCode::Down)).await;
    app.on_key(key(KeyCode::Char('n'))).await;
    assert_shows(&screen(&app), &["│   ▸ 2  SQLite", "❯ n"]);

    app.run_command("/help").await;
    let waiting = "A question is waiting · close this dialog to answer it";
    assert_shows(&screen(&app), &[waiting]);
}

#[tokio::test]
async fn a_dialog_owns_the_screen_and_announces_a_waiting_approval() {
    let (mut app, _dir) = app().await;
    add_conversation(&mut app.state);
    let (request, _decision) = approval_request();
    app.state.apply(AgentEvent::ApprovalRequested(request));
    for command in ["/config", "/model", "/mode", "/theme", "/help"] {
        app.state.modal = None;
        app.run_command(command).await;
        for screen in [screen(&app), small_screen(&app)] {
            assert!(
                !screen.contains("Fix the off"),
                "{command} lets text through:\n{screen}"
            );
            assert!(
                !screen.contains("Approve change"),
                "{command} shows the sheet too"
            );
            assert_shows(
                &screen,
                &["An approval is waiting · close this dialog to answer it"],
            );
            assert_clear_of_the_border(&screen);
        }
    }
}

#[tokio::test]
async fn slash_opens_the_command_menu() {
    let (mut app, _dir) = app().await;
    app.on_key(key(KeyCode::Char('/'))).await;
    let screen = screen(&app);
    let all = ["╭ Commands ─", "▸ /config    Open settings", "/quit", "❯ /"];
    assert_shows(&screen, &all);

    // Where they do not all fit, the title says which one is selected.
    let count = crate::commands::COMMANDS.len();
    let cramped = render(&app.state, TINY.0, TINY.1);
    assert_shows(
        &cramped,
        &[&format!("Commands · 1 of {count}"), "▸ /config"],
    );

    app.on_key(key(KeyCode::Char('t'))).await;
    let filtered = self::screen(&app);
    assert_shows(&filtered, &["╭ Commands ─", "▸ /theme"]);
    assert!(!filtered.contains("/config    Open settings"));
}

#[tokio::test]
async fn mention_opens_the_file_menu() {
    let (mut app, _dir) = app().await;
    app.state.workspace_files = vec!["Cargo.toml".to_owned(), "src/page.rs".to_owned()];
    for c in "see @pa".chars() {
        app.on_key(key(KeyCode::Char(c))).await;
    }
    let screen = screen(&app);
    assert_shows(&screen, &["Attach a file", "▸ @src/page.rs"]);
    assert!(!screen.contains("@Cargo.toml"));
}

#[tokio::test]
async fn a_long_draft_wraps_and_keeps_the_cursor_row_in_view() {
    let (mut app, _dir) = app().await;
    app.state.composer.set("word ".repeat(40).trim_end());
    let screen = small_screen(&app);
    let draft: Vec<&str> = screen.lines().filter(|row| row.contains("word")).collect();
    assert_eq!(
        draft.len(),
        3,
        "200 columns of text need three rows:\n{screen}"
    );
    assert!(draft[0].starts_with("  ❯ word") && draft[1].starts_with("    word"));
    assert!(
        draft.iter().all(|row| row.ends_with("word")),
        "no word is split"
    );

    app.state.composer.set("row\n".repeat(20));
    let screen = small_screen(&app);
    assert_eq!(
        screen.matches("    row").count(),
        5,
        "the composer stops growing:\n{screen}"
    );
    assert!(
        screen.contains("Get started"),
        "and leaves room for the conversation"
    );
}

#[tokio::test]
async fn settings_show_each_tab() {
    let (mut app, _dir) = app().await;
    app.run_command("/config").await;
    let connection = [
        "Settings",
        " 1 Connection ",
        "4 Preferences",
        "▸ Connection",
        "Base URL              local://demo",
        "API key               not needed",
        "A connection is one base URL",
        "←→ tabs  ·  Enter change  ·  n new  ·  t test  ·  e more  ·  Esc close",
    ];
    assert_shows(&screen(&app), &connection[..7]);
    assert_shows(&small_screen(&app), &connection);

    app.on_key(key(KeyCode::Tab)).await;
    assert_shows(
        &screen(&app),
        &["▸ ● ██████  ", "Seasonal effect", "App title"],
    );

    app.on_key(key(KeyCode::Char('3'))).await;
    app.state.floor.shell_commands_off = true;
    app.state.config.security.allow_shell_commands = false;
    assert_shows(
        &screen(&app),
        &[
            "▸ Default mode          ○ read-only   ● ask",
            "Confirm diffs         ○ off",
            "Shell commands        ○ off  · set by your organisation",
            "MCP audit log",
        ],
    );

    app.on_key(key(KeyCode::Char('4'))).await;
    assert_shows(
        &screen(&app),
        &[
            "Response style",
            "Knowledge folder      not set",
            "MCP servers and paths",
            "○ No MCP servers configured",
        ],
    );
}

#[tokio::test]
async fn settings_stay_usable_when_the_dialog_is_shorter_than_its_rows() {
    let (mut app, _dir) = app().await;
    app.run_command("/config").await;
    app.on_key(key(KeyCode::Char('e'))).await;
    for _ in 0..12 {
        app.on_key(key(KeyCode::Down)).await;
    }
    let screen = render(&app.state, TINY.0, TINY.1);
    assert_shows(
        &screen,
        &["▸ Data boundary", "Label in the header", "Enter change"],
    );
    assert_clear_of_the_border(&screen);
}

#[tokio::test]
async fn settings_mask_the_api_key_while_it_is_typed() {
    let (mut app, _dir) = app().await;
    app.run_command("/login").await;
    for c in "sk-secret".chars() {
        app.on_key(key(KeyCode::Char(c))).await;
    }
    let screen = screen(&app);
    assert_shows(
        &screen,
        &[
            "▸ API key               •••••••••▏",
            "Enter save  ·  Esc cancel",
        ],
    );
    assert!(!screen.contains("sk-secret"));
}

#[tokio::test]
async fn a_connection_test_shows_that_it_is_running_and_then_its_result() {
    let (mut app, _dir) = app().await;
    app.run_command("/config").await;
    app.on_key(key(KeyCode::Char('t'))).await;
    assert_shows(&screen(&app), &["⠋ Testing the connection…"]);
    app.models_answered().await;
    assert_shows(
        &screen(&app),
        &["✓ Connected · 1 model found. Pick one with /model."],
    );
}

#[tokio::test]
async fn model_picker_marks_the_active_model_and_says_what_it_waits_for() {
    let (mut app, _dir) = app().await;
    app.run_command("/model").await;
    let active = format!("▸ ● {}", model(&app));
    assert_shows(
        &screen(&app),
        &[
            "Switch model",
            &active,
            "⠋ Asking the endpoint for its models…",
            "↑↓ select  ·  Enter switch  ·  Esc close",
        ],
    );
    app.models_answered().await;
    let answered = screen(&app);
    assert_shows(&answered, &[&active]);
    assert!(!answered.contains("Asking the endpoint"));
}

#[tokio::test]
async fn mode_picker_explains_what_each_mode_does() {
    let (mut app, _dir) = app().await;
    app.run_command("/mode").await;
    assert_shows(
        &small_screen(&app),
        &[
            "Permission mode",
            "  ○ 1  read-only  Edits are refused; every shell command asks.",
            "▸ ● 2  ask        Every change is shown first and needs approval.",
            "  ○ 3  auto       Edits and commands run at once; risky steps ask.",
            "↑↓ select  ·  Enter apply  ·  Esc close",
        ],
    );
}

#[tokio::test]
async fn help_lists_every_key_and_command_from_their_tables() {
    let (mut app, _dir) = app().await;
    app.run_command("/help").await;
    let screen = render(&app.state, 120, 46);
    for binding in &KEYS {
        assert_shows(&screen, &[&binding.chord.to_string(), binding.help]);
    }
    for spec in &crate::commands::COMMANDS {
        assert_shows(&screen, &[spec.name, spec.description]);
    }
    assert_shows(
        &screen,
        &[
            "↑ / ↓         Move within the draft, or recall earlier prompts",
            "PgUp / PgDn   Scroll the conversation",
            "Y / Enter     allow once",
            "N / Esc       deny",
            "Number        pick the answer with that number",
            "Type          answer in your own words, then Enter",
            "Esc           decline to answer; the agent is told so",
        ],
    );

    let small = small_screen(&app);
    assert!(
        !small.contains("/quit"),
        "the list is longer than a small screen"
    );
    for _ in 0..40 {
        app.on_key(key(KeyCode::Down)).await;
    }
    assert_shows(
        &small_screen(&app),
        &["/quit", "Esc           decline to answer"],
    );
}

#[tokio::test]
async fn queued_messages_show_above_the_composer_and_in_the_status_bar() {
    let (mut app, _dir) = app().await;
    app.state.busy_since = Some(0);
    for message in [
        "run the tests",
        "then commit\nwith a message",
        "three",
        "four",
    ] {
        app.state.queue.push(message.to_owned());
    }
    let screen = small_screen(&app);
    assert_shows(
        &screen,
        &[
            "Working…  0 ms  ·  Esc remove the last queued message",
            "↳ queued  run the tests",
            "↳ queued  then commit",
            "↳ queued  and 2 more",
            "❯ Type the next message · Enter queues it",
            "4 queued  ·  Context",
        ],
    );
    assert!(
        !screen.contains("128.0k"),
        "a narrow status bar keeps to the percentage"
    );
}

#[tokio::test]
async fn the_status_bar_says_what_the_mode_means() {
    let (mut app, _dir) = app().await;
    app.state.mode = PermissionMode::ReadOnly;
    assert_shows(&small_screen(&app), &["● read-only · changes blocked  ·  "]);
    app.state.mode = PermissionMode::Auto;
    assert_shows(&small_screen(&app), &["● auto · asks for risky steps  ·  "]);
}

#[tokio::test]
async fn scrolling_is_bounded_and_only_the_end_follows_new_output() {
    let (mut app, _dir) = app().await;
    let reply = |n: usize| TimelineItem::Assistant(vec![Part::Text(format!("reply-{n}"))]);
    app.state.timeline.extend((0..40).map(reply));
    let bottom = screen(&app);
    assert_shows(&bottom, &["reply-39"]);
    assert!(!bottom.contains(app.state.display_name()));

    for _ in 0..50 {
        app.on_key(key(KeyCode::PageUp)).await;
    }
    assert_shows(&screen(&app), &[app.state.display_name(), "reply-0"]);
    app.on_key(key(KeyCode::PageDown)).await;
    let scrolled = screen(&app);
    assert!(
        !scrolled.contains(app.state.display_name()),
        "one page down leaves the top"
    );

    app.state.timeline.push(reply(40));
    assert_eq!(
        screen(&app),
        scrolled,
        "new output must not move a scrolled view"
    );
    app.on_key(key(KeyCode::End)).await;
    app.state.timeline.push(reply(41));
    assert_shows(&screen(&app), &["reply-41"]);
    app.on_key(key(KeyCode::Home)).await;
    assert_shows(&screen(&app), &[app.state.display_name()]);
}

#[tokio::test]
async fn a_failed_compaction_warns_and_leaves_the_queue_alone() {
    let (mut app, _dir) = app().await;
    app.state.busy_since = Some(0);
    app.state.queue.push("then run the tests".to_owned());

    let why = "The conversation was kept as it is.".to_owned();
    app.state.apply(AgentEvent::CompactionFailed(why));

    assert_eq!(app.state.queue.texts(), ["then run the tests"]);
    assert_eq!(app.state.composer.text, "");
    assert_shows(
        &screen(&app),
        &[
            "▎ History not compacted",
            "▎ The conversation was kept as it is.",
        ],
    );
}

/// One entry of a long conversation: prompts, replies with code and tool cards in turn.
fn mixed_entry(n: usize) -> TimelineItem {
    let reply = format!(
        "Step {n} rounds up:\n\n```rust\nfn pages(total: usize, size: usize) -> usize {{\n    \
         total.div_ceil(size)\n}}\n```\n\n- `total / size` rounds **down**\n- an empty list has no page"
    );
    match n % 3 {
        0 => TimelineItem::User {
            text: format!("Fix the pagination of list {n}"),
            attachments: Vec::new(),
        },
        1 => TimelineItem::Assistant(vec![Part::Text(reply)]),
        _ => TimelineItem::Assistant(vec![tool(
            &n.to_string(),
            "Read src/page.rs",
            Some(("src/page.rs (42 lines)", false, 12)),
        )]),
    }
}

/// Not a check: prints what a frame costs as the conversation grows.
/// `cargo test -p codevello-tui --release measure_frame_time -- --ignored --nocapture`
#[tokio::test]
#[ignore = "measures instead of asserting"]
async fn measure_frame_time() {
    const FRAMES: u32 = 100;
    for entries in [20, 2000] {
        let (mut app, _dir) = app().await;
        app.state.timeline.extend((0..entries).map(mixed_entry));
        // The first frame has nothing to reuse and is not what a keystroke costs.
        screen(&app);
        let started = std::time::Instant::now();
        for _ in 0..FRAMES {
            screen(&app);
        }
        let mean = started.elapsed() / FRAMES;
        println!("{entries} entries: {mean:?} per frame");
    }
}

fn frame(state: &AppState, (width, height): (u16, u16)) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| super::draw(frame, state)).unwrap();
    terminal.backend().buffer().clone()
}

/// What is on screen with the rows kept from earlier frames, colours included, is what a
/// frame laid out from nothing shows.
#[track_caller]
fn assert_same_as_fresh(app: &App, size: (u16, u16)) {
    let kept = frame(&app.state, size);
    app.state.layout.borrow_mut().clear();
    assert_eq!(kept, frame(&app.state, size));
}

#[tokio::test]
async fn a_second_frame_lays_out_only_what_can_still_change() {
    let (mut app, _dir) = app().await;
    app.state.timeline.extend((0..2000).map(mixed_entry));
    let layouts = |app: &App| app.state.layout.borrow().layouts;

    screen(&app);
    assert_eq!(layouts(&app), 2000);
    screen(&app);
    assert_eq!(layouts(&app), 2001, "only the last item");

    // A running card animates and takes its result later, wherever it is.
    app.state.timeline.extend([
        TimelineItem::Assistant(vec![tool("running", "$ cargo test", None)]),
        mixed_entry(0),
    ]);
    screen(&app);
    let before = layouts(&app);
    screen(&app);
    assert_eq!(layouts(&app), before + 2, "the running card and the last");
}

#[tokio::test]
async fn kept_rows_show_what_a_fresh_layout_shows() {
    let (mut app, _dir) = app().await;
    add_conversation(&mut app.state);
    app.state.timeline.extend((0..30).map(mixed_entry));
    add_conversation(&mut app.state);
    app.state.timeline.push(mixed_entry(0));
    frame(&app.state, SIZE);

    app.state.timeline.push(mixed_entry(1));
    assert_same_as_fresh(&app, SIZE);

    // The result of a card that is no longer at the end.
    app.state.tick += 3;
    app.state.apply(AgentEvent::ToolFinished {
        call_id: "3".to_owned(),
        tool_name: "edit_file".to_owned(),
        summary: "src/page.rs (+1 -1)".to_owned(),
        is_error: false,
        duration_ms: 3,
        output: None,
        diff: None,
        change: None,
    });
    assert_same_as_fresh(&app, SIZE);

    app.state.scroll.home();
    assert_same_as_fresh(&app, SIZE);
    app.state.scroll.page(1);
    assert_same_as_fresh(&app, SIZE);
    app.state.scroll.follow();

    assert_same_as_fresh(&app, SMALL);

    frame(&app.state, SIZE);
    let themes = app.state.themes.list();
    let other = themes.into_iter().find(|t| t.id != app.state.theme.id);
    app.state.theme = other.unwrap().clone();
    assert_same_as_fresh(&app, SIZE);

    app.state.show_thinking = !app.state.show_thinking;
    assert_same_as_fresh(&app, SIZE);

    app.state.start_over();
    app.state.timeline.extend((3..9).map(mixed_entry));
    assert_same_as_fresh(&app, SIZE);
}

#[tokio::test]
async fn a_command_shows_the_end_of_its_output_while_it_runs_and_afterwards() {
    let (mut app, _dir) = app().await;
    app.state.apply(AgentEvent::ToolStarted {
        call_id: "1".to_owned(),
        tool_name: "run_shell".to_owned(),
        summary: "$ cargo test".to_owned(),
    });
    for lines in [1, 7] {
        let printed: Vec<String> = (0..lines).map(|n| format!("test {n}\r\n")).collect();
        let output = printed.concat() + "10%\r90%\u{1b}[2J";
        let call_id = "1".to_owned();
        app.state.apply(AgentEvent::ToolOutput { call_id, output });
    }
    let running = screen(&app);
    assert_shows(&running, &["$ cargo test", "│ … 3 lines above", "│ test 3"]);
    assert_shows(&running, &["│ test 6", "│ 90%\\u{1b}[2J"]);
    assert!(!running.contains("test 2") && !running.contains("10%"));

    app.state.apply(AgentEvent::ToolFinished {
        call_id: "1".to_owned(),
        tool_name: "run_shell".to_owned(),
        summary: "exit code 1".to_owned(),
        is_error: true,
        duration_ms: 3,
        output: Some("test 0\nFAILED\n".to_owned()),
        diff: None,
        change: None,
    });
    let finished = screen(&app);
    assert_shows(&finished, &["⎿ exit code 1", "│ test 0", "│ FAILED"]);
    assert!(!finished.contains("90%"));
}

#[tokio::test]
async fn notices_show_their_title_and_body() {
    let (mut app, _dir) = app().await;
    app.state.notify(
        NoticeLevel::Error,
        "Request failed",
        "HTTP 401\nCheck the API key.",
    );
    assert_shows(
        &screen(&app),
        &["▎ Request failed", "▎ HTTP 401", "▎ Check the API key."],
    );
}

#[tokio::test]
async fn a_cut_off_answer_and_a_compaction_are_each_explained_in_a_notice() {
    let (mut app, _dir) = app().await;
    app.state
        .apply(AgentEvent::OutputTruncated { max_tokens: 8192 });
    assert_shows(
        &screen(&app),
        &[
            "▎ Answer cut off",
            "▎ The model reached its output limit of 8192 tokens, so the answer is incomplete.",
            "▎ `max_tokens` under `[profiles.demo]` in",
        ],
    );

    let done = Compaction {
        before: 24,
        after: 6,
        summarised: true,
        automatic: true,
    };
    // (what happened, the notice's one line)
    let cases = [
        (
            done,
            "▎ The context window was almost full: 24 → 6 messages, summarised by the model.",
        ),
        (
            Compaction {
                summarised: false,
                automatic: false,
                ..done
            },
            "▎ 24 → 6 messages, kept as one-line previews because the summary request failed.",
        ),
    ];
    for (done, line) in cases {
        app.state.token_usage.total_tokens = 100_000;
        app.state.apply(AgentEvent::Compacted(done));
        assert_shows(
            &screen(&app),
            &["▎ History compacted", line, "Context ░░░░░░░░░░ 0%"],
        );
    }
}

#[tokio::test]
async fn the_meter_tells_measured_estimated_and_unknown_apart() {
    let (mut app, _dir) = app().await;
    let model = app.state.config.active_model_profile().1.model.clone();
    let window = |tokens| ContextWindow {
        tokens,
        ..ContextWindow::default()
    };
    // (window, estimated, shown)
    let cases = [
        (Some(100_000), false, "50% (50.0k/100.0k)"),
        (Some(100_000), true, "~50% (~50.0k/100.0k)"),
        (None, false, "Context 50.0k tokens"),
        (None, true, "Context ~50.0k tokens"),
    ];
    for (tokens, estimated, shown) in cases {
        app.state.context_window = Some((model.clone(), window(tokens)));
        app.state.token_usage.total_tokens = 50_000;
        app.state.token_usage.estimated = estimated;
        assert_shows(&screen(&app), &[shown]);
    }
}

#[tokio::test]
async fn snow_only_falls_on_empty_cells_and_follows_the_tick() {
    let (mut app, _dir) = app().await;
    let clear = screen(&app);
    app.state.config.seasonal_effect = SeasonalEffect::Snow;
    let snowy = screen(&app);

    assert_ne!(clear, snowy);
    assert_eq!(snowy, screen(&app), "the same tick renders the same frame");
    for (before, after) in clear.lines().zip(snowy.lines()) {
        let covered = before
            .chars()
            .zip(after.chars())
            .any(|(b, a)| a != b && b != ' ');
        assert!(!covered, "a snowflake replaced text in {before:?}");
    }

    app.state.tick += 2;
    assert_ne!(snowy, screen(&app));
}

/// No size may panic, and every row must stay within the screen.
#[tokio::test]
async fn every_screen_renders_at_every_size() {
    let (mut app, _dir) = app().await;
    let check = |app: &App, name: &str| {
        for (width, height) in SIZES {
            let screen = render(&app.state, width, height);
            let rows = screen.split('\n');
            assert_eq!(
                rows.count(),
                usize::from(height),
                "{name} at {width}x{height}"
            );
        }
    };
    check(&app, "start");
    add_conversation(&mut app.state);
    app.state.busy_since = Some(0);
    app.state.queue.push("then run the tests".to_owned());
    check(&app, "conversation");
    let (request, _decision) = approval_request();
    app.state.apply(AgentEvent::ApprovalRequested(request));
    check(&app, "approval");
    app.state.approval = None;
    let (asked, _answer) = question();
    app.state.apply(AgentEvent::QuestionAsked(asked));
    check(&app, "question");
    for command in ["/config", "/model", "/mode", "/theme", "/help"] {
        app.run_command(command).await;
        check(&app, command);
    }
    app.state.modal = None;
    app.state.close_question();
    app.on_key(key(KeyCode::Char('/'))).await;
    check(&app, "command menu");
}

/// Not a check: prints the key screens for design review.
/// `cargo test -p codevello-tui print_key_screens -- --ignored --nocapture`
#[tokio::test]
#[ignore = "prints screens instead of asserting"]
async fn print_key_screens() {
    let print = |name: &str, app: &App, (width, height): (u16, u16)| {
        let screen = render(&app.state, width, height);
        println!("=== {name} · {width}x{height} ===\n{screen}\n");
    };
    let (mut app, _dir) = app().await;
    print("Start screen", &app, SIZE);
    print("Start screen", &app, SMALL);

    add_conversation(&mut app.state);
    app.state.busy_since = Some(0);
    app.state.tick = 25;
    app.state.activity = "Edit src/page.rs".to_owned();
    app.state.queue.push("then run the tests".to_owned());
    print("Conversation with a queued message", &app, SIZE);

    let (request, _decision) = approval_request();
    app.state.apply(AgentEvent::ApprovalRequested(request));
    print("Approval sheet", &app, SIZE);
    print("Approval sheet", &app, SMALL);
    print("Approval sheet", &app, TINY);
    app.state.apply(request_for_shell());
    print("Approval sheet for a shell command", &app, SIZE);
    app.state.approval = None;
    let (asked, _answer) = question();
    app.state.apply(AgentEvent::QuestionAsked(asked));
    for size in [SIZE, SMALL, TINY] {
        print("Question sheet", &app, size);
    }

    app.state.finish_turn();
    app.state.queue.drain();
    app.on_key(key(KeyCode::Char('/'))).await;
    print("Command menu", &app, SIZE);
    app.state.composer.clear();

    app.run_command("/config").await;
    print("Settings · Connection", &app, SIZE);
    for (tab, name) in [('2', "Appearance"), ('3', "Security"), ('4', "Preferences")] {
        app.on_key(key(KeyCode::Char(tab))).await;
        print(&format!("Settings · {name}"), &app, SIZE);
    }
    for (command, name) in [
        ("/model", "Model picker"),
        ("/mode", "Mode picker"),
        ("/theme", "Theme picker"),
        ("/help", "Help"),
    ] {
        app.run_command(command).await;
        print(name, &app, SIZE);
    }
    print("Help", &app, TINY);
    app.run_command("/config").await;
    print("Settings · Connection", &app, SMALL);
    print("Settings · Connection", &app, TINY);
}

fn request_for_shell() -> AgentEvent {
    request(ApprovalKind::ShellCommand {
        command: "cargo test --workspace -- --nocapture".to_owned(),
        beginning: Some("cargo test".to_owned()),
        directory: None,
    })
}
