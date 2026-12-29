//! The bottom of the screen: activity line, queued messages, completion popup, prompt
//! input and status bar.

use super::{duration, key_hints, list_row, panel, to_u16};
use crate::commands::CommandSpec;
use crate::composer::Completions;
use crate::modal::describe;
use crate::state::AppState;
use crate::style::Palette;
use crate::text::{fit, line_columns, printable};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::ops::Range;

const ACTIVITY_SPARKS: [&str; 8] = ["✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳"];
const PROMPT: &str = "  ❯ ";
const INDENT: &str = "    ";
const METER_CELLS: usize = 10;
/// Below this width the status bar drops the token counts and keeps the percentage.
const ROOMY_WIDTH: u16 = 100;

/// Columns a row of the draft may fill: the area without the prompt and a cell for the cursor.
pub(super) fn text_width(area_width: u16) -> usize {
    usize::from(area_width).saturating_sub(PROMPT.chars().count() + 1)
}

pub(super) fn draw_activity(frame: &mut Frame, area: Rect, state: &AppState, p: &Palette) {
    let spark = ACTIVITY_SPARKS[state.tick % ACTIVITY_SPARKS.len()];
    let activity = match state.activity.as_str() {
        "" => "Working…",
        activity => activity,
    };
    let cancel = if state.queue.is_empty() {
        "stop"
    } else {
        "remove the last queued message"
    };
    let elapsed = duration(state.elapsed().as_millis());
    let mut tail = Line::from(format!("  {elapsed}").fg(p.muted));
    // While an approval or a question is open, Esc answers it; its own footer says so.
    if !state.is_asking() {
        tail.push_span("  ·  ".fg(p.border));
        tail.extend(key_hints([("Esc", p.text, cancel)], p));
    }

    // The activity names the tool at work in the tool's own words.
    let head = vec![
        format!("  {spark} ").fg(p.primary).bold(),
        printable(activity).into_owned().fg(p.accent),
    ];
    let room = usize::from(area.width).saturating_sub(line_columns(&tail));
    let mut line = fit(Line::from(head), room);
    line.extend(tail);
    frame.render_widget(line, area);
}

/// Messages waiting for the running turn, oldest first; the last row sums up what does not fit.
pub(super) fn draw_queue(frame: &mut Frame, area: Rect, state: &AppState, p: &Palette) {
    let rows = usize::from(area.height);
    let hidden = state.queue.len().saturating_sub(rows);
    let lines = state
        .queue
        .texts()
        .into_iter()
        .take(rows)
        .enumerate()
        .map(|(row, message)| {
            let text = if hidden > 0 && row + 1 == rows {
                format!("and {} more", hidden + 1)
            } else {
                printable(message.lines().next().unwrap_or_default()).into_owned()
            };
            let spans = vec!["  ↳ queued  ".fg(p.accent), text.fg(p.muted)];
            fit(Line::from(spans), usize::from(area.width))
        });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
}

pub(super) fn draw_completions(
    frame: &mut Frame,
    area: Rect,
    completions: &Completions,
    selected: usize,
    p: &Palette,
) {
    let (title, rows): (_, Vec<_>) = match completions {
        Completions::Commands(specs) => {
            let row = |spec: &&CommandSpec| {
                let name = format!("{:<11}", spec.name).fg(p.text).bold();
                vec![name, spec.description.fg(p.muted)]
            };
            ("Commands", specs.iter().map(row).collect())
        }
        Completions::Files(paths) => {
            let row = |path: &&str| vec!["@".fg(p.accent), printable(path).into_owned().fg(p.text)];
            ("Attach a file", paths.iter().map(row).collect())
        }
    };
    if rows.is_empty() {
        return;
    }

    let visible = usize::from(area.height.saturating_sub(2)).max(1);
    let first = (selected + 1).saturating_sub(visible);
    let title = if rows.len() > visible {
        format!(" {title} · {} of {} ", selected + 1, rows.len())
    } else {
        format!(" {title} ")
    };
    let width = usize::from(area.width.saturating_sub(3));
    let rows: Vec<Line> = rows
        .into_iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .map(|(index, spans)| fit(list_row(index == selected, spans, p), width))
        .collect();
    let block = panel(title.fg(p.muted), p.border, p);
    frame.render_widget(Paragraph::new(rows).block(block), area);
}

/// The draft between two rules, soft-wrapped into `rows` and scrolled to keep the cursor in view.
pub(super) fn draw_input(
    frame: &mut Frame,
    area: Rect,
    state: &AppState,
    rows: &[Range<usize>],
    p: &Palette,
) {
    let rule_color = if state.is_busy() { p.accent } else { p.border };
    let rule = "─".repeat(usize::from(area.width)).fg(rule_color);
    let [top, input, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(&rule, top);
    frame.render_widget(&rule, bottom);

    let text = &state.composer.text;
    let lead = |row: usize| {
        let lead = if row == 0 { PROMPT } else { INDENT };
        lead.fg(p.primary).bold()
    };
    let lines: Vec<Line> = if text.is_empty() {
        let hint = match (state.is_asking(), state.is_busy()) {
            (true, _) if state.question.is_some() => "Pick an answer above, or type your own",
            (true, _) => "Answer the question above to continue",
            (false, true) => "Type the next message · Enter queues it",
            (false, false) => "Ask anything · / for commands · @ to attach a file · ? for help",
        };
        vec![Line::from(vec![lead(0), hint.fg(p.muted)])]
    } else {
        let rows = rows.iter().enumerate();
        rows.map(|(row, range)| {
            let shown = printable(&text[range.clone()]).into_owned();
            Line::from(vec![lead(row), shown.fg(p.text)])
        })
        .collect()
    };

    let (row, column) = state.composer.cursor_position(rows);
    let (row, column) = (to_u16(row), to_u16(column + PROMPT.chars().count()));
    let scroll = row.saturating_sub(input.height.saturating_sub(1));
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), input);
    if state.approval.is_none() {
        let x = column.min(input.width.saturating_sub(1));
        frame.set_cursor_position((input.x + x, input.y + row - scroll));
    }
}

/// Left: the mode and what it means, then the model. Right: queued messages and the context
/// meter. The right side keeps its width; the left is cut to what remains.
pub(super) fn draw_status_bar(frame: &mut Frame, area: Rect, state: &AppState, p: &Palette) {
    let (_, profile) = state.config.active_model_profile();
    let mode_color = p.mode(state.mode);
    let separator = || "  ·  ".fg(p.border);

    let left = vec![
        "  ● ".fg(mode_color),
        state.mode.label().fg(mode_color).bold(),
        format!(" · {}", describe(state.mode).0).fg(p.muted),
        separator(),
        profile.model.clone().fg(p.text),
    ];
    let mut right = vec!["  ".into()];
    let running = state.background.running();
    if running > 0 {
        right.extend([
            format!("{running} in the background").fg(p.accent),
            separator(),
        ]);
    }
    if !state.queue.is_empty() {
        right.extend([
            format!("{} queued", state.queue.len()).fg(p.accent),
            separator(),
        ]);
    }
    right.extend(meter(state, p, area.width >= ROOMY_WIDTH));
    right.push("  ".into());

    let right = Line::from(right);
    let [left_area, right_area] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(to_u16(right.width())),
    ])
    .areas(area);
    frame.render_widget(
        fit(Line::from(left), usize::from(left_area.width)),
        left_area,
    );
    frame.render_widget(right, right_area);
}

/// How full the context is. Counts the endpoint did not report are marked with `~`, and without
/// a known window there is no share to show.
fn meter(state: &AppState, p: &Palette, roomy: bool) -> Vec<Span<'static>> {
    let used = state.token_usage.total_tokens;
    let about = if state.token_usage.estimated { "~" } else { "" };
    let label = "Context ".fg(p.muted);
    let Some(window) = state.window().tokens.filter(|window| *window > 0) else {
        let used = format!("{about}{} tokens", tokens(used));
        return vec![label, used.fg(p.muted)];
    };
    let percent = (used.saturating_mul(100) / window).min(100);
    let filled = (percent + 5) / METER_CELLS;
    let color = match percent {
        80.. => p.error,
        55.. => p.warning,
        _ => p.primary,
    };
    let mut meter = vec![
        label,
        "▓".repeat(filled).fg(color),
        "░".repeat(METER_CELLS - filled).fg(p.border),
        format!(" {about}{percent}%").fg(p.muted),
    ];
    if roomy {
        let counts = format!(" ({about}{}/{})", tokens(used), tokens(window));
        meter.push(counts.fg(p.muted));
    }
    meter
}

/// Token counts in the short form used by the context meter, e.g. `12.3k`.
fn tokens(count: usize) -> String {
    match count {
        1_000_000.. => format!("{}.{}M", count / 1_000_000, count % 1_000_000 / 100_000),
        1_000.. => format!("{}.{}k", count / 1_000, count % 1_000 / 100),
        _ => count.to_string(),
    }
}
