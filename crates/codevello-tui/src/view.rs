//! Rendering: a pure projection of [`AppState`] onto a frame, one submodule per screen area.

mod approval;
mod composer;
mod diff;
mod header;
mod modal;
mod question;
mod settings;
mod timeline;

use crate::state::AppState;
use crate::style::Palette;
use crate::text::{has_unprintable, printable};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Margin, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Wrap};
use ratatui::Frame;
use std::fmt::Display;
use std::path::Path;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SNOWFLAKES: [&str; 5] = ["·", "⋆", "❄", "·", "·"];
const MAX_POPUP_HEIGHT: u16 = 14;
const DIALOG_WIDTH: u16 = 96;
const MAX_QUEUE_ROWS: u16 = 3;
const MAX_COMPOSER_HEIGHT: u16 = 8;

/// What a cell shows in place of a character the terminal must not be sent.
const UNPRINTABLE: &str = "\u{fffd}";

pub(crate) fn draw(frame: &mut Frame, state: &AppState) {
    draw_screen(frame, state);
    blank_unprintable(frame.buffer_mut());
}

/// The last line of defence behind [`printable`]: whatever drew it, no cell leaves a frame
/// with something in it that the terminal would act on. Text that is escaped before it is
/// laid out stays readable; what only this catches loses the character.
fn blank_unprintable(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        if has_unprintable(cell.symbol()) {
            cell.set_symbol(UNPRINTABLE);
        }
    }
}

fn draw_screen(frame: &mut Frame, state: &AppState) {
    let p = Palette::from(&state.theme);
    let area = frame.area();
    frame.render_widget(Block::new().bg(p.bg), area);
    // A dialog gets the whole screen, so nothing half-covered shows around it.
    if let Some(modal) = &state.modal {
        return modal::draw(frame, area, state, modal, &p);
    }

    let completions = state.completions();
    let popup_height = match (&state.approval, &state.question, completions.len()) {
        (Some(approval), ..) => approval::height(approval, area, &p),
        (None, Some(asking), _) => question::height(asking, area, &p),
        (None, None, 0) => 0,
        (None, None, rows) => to_u16(rows + 2).min(MAX_POPUP_HEIGHT),
    };
    let draft_rows = state.composer.rows(composer::text_width(area.width));
    let [timeline, activity, queue, popup, composer, status] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(u16::from(state.is_busy())),
        Constraint::Length(to_u16(state.queue.len()).min(MAX_QUEUE_ROWS)),
        Constraint::Length(popup_height),
        Constraint::Length(to_u16(draft_rows.len() + 2).min(MAX_COMPOSER_HEIGHT)),
        Constraint::Length(1),
    ])
    .areas(area);

    timeline::draw(frame, timeline, state, &p);
    if state.snow_active() {
        draw_snow(frame, timeline, state.tick, &p);
    }
    if state.is_busy() {
        composer::draw_activity(frame, activity, state, &p);
    }
    composer::draw_queue(frame, queue, state, &p);
    match (&state.approval, &state.question) {
        (Some(approval), _) => approval::draw(frame, popup, approval, state, &p),
        (None, Some(asking)) => question::draw(frame, popup, asking, state.tick, &p),
        (None, None) => {
            let selected = state.composer.selected;
            composer::draw_completions(frame, popup, &completions, selected, &p);
        }
    }
    composer::draw_input(frame, composer, state, &draft_rows, &p);
    composer::draw_status_bar(frame, status, state, &p);
}

/// Snowflakes drift only over empty background cells, so text is never obscured.
fn draw_snow(frame: &mut Frame, area: Rect, tick: usize, p: &Palette) {
    if area.width < 20 || area.height < 6 {
        return;
    }
    let (width, height) = (usize::from(area.width), usize::from(area.height));
    for flake in 0..(width / 6).clamp(8, 26) {
        let seed = flake * 97 + 13;
        let slowdown = 2 - flake % 2;
        let row = (tick / slowdown + seed) % height;
        let sway = (tick / 8 + flake) % 3;
        let column = (seed * 31 % width + sway).saturating_sub(1).min(width - 1);
        let position = (area.x + to_u16(column), area.y + to_u16(row));

        if let Some(cell) = frame.buffer_mut().cell_mut(position) {
            if cell.symbol() == " " && cell.bg == p.bg {
                let symbol = SNOWFLAKES[flake % SNOWFLAKES.len()];
                cell.set_symbol(symbol);
                cell.set_fg(if symbol == "❄" { p.border } else { p.muted });
            }
        }
    }
}

/// Frames a dialog of at most `height` rows, centred on the otherwise empty screen, and
/// returns its inside. An approval or question waiting behind the dialog is announced on its
/// border.
fn open_dialog(
    frame: &mut Frame,
    area: Rect,
    height: u16,
    title: &str,
    state: &AppState,
    p: &Palette,
) -> Rect {
    let [rows] = Layout::vertical([Constraint::Max(height)])
        .flex(Flex::Center)
        .areas(area);
    let [dialog] = Layout::horizontal([Constraint::Max(DIALOG_WIDTH)])
        .flex(Flex::Center)
        .areas(rows);
    let mut block = panel(format!(" {title} ").fg(p.primary).bold(), p.primary, p);
    if state.is_asking() {
        let what = if state.approval.is_some() {
            "An approval"
        } else {
            "A question"
        };
        let waiting = format!(" {what} is waiting · close this dialog to answer it ");
        block = block.title_bottom(Line::from(waiting.fg(p.warning)).right_aligned());
    }
    let inner = block.inner(dialog);
    frame.render_widget(block, dialog);
    inner
}

fn panel(title: impl Into<Line<'static>>, border: Color, p: &Palette) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title(title)
        .bg(p.surface)
}

/// A list row: selection marker, then `spans`, on the row background.
fn list_row(selected: bool, mut spans: Vec<Span<'static>>, p: &Palette) -> Line<'static> {
    let marker = if selected { "  ▸ " } else { "    " };
    spans.insert(0, marker.fg(p.primary));
    Line::from(spans).bg(p.row_bg(selected))
}

/// Key hints in the one form every footer uses: `Enter save  ·  Esc close`.
fn key_hints<K: Into<String>, L: Display>(
    hints: impl IntoIterator<Item = (K, Color, L)>,
    p: &Palette,
) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, color, label)) in hints.into_iter().enumerate() {
        if index > 0 {
            spans.push("  ·  ".fg(p.border));
        }
        spans.extend([key.into().fg(color).bold(), format!(" {label}").fg(p.muted)]);
    }
    Line::from(spans)
}

/// Which rows of a scrolling view are showing, for its bottom border: ` 1–8 of 81 `.
/// `None` when everything fits.
fn scroll_position(top: u16, viewport: u16, rows: usize, p: &Palette) -> Option<Line<'static>> {
    let last = usize::from(top + viewport).min(rows);
    let position = format!(" {}–{last} of {rows} ", top + 1);
    (rows > usize::from(viewport)).then(|| Line::from(position.fg(p.muted)).right_aligned())
}

/// Wrapped text, inset to line up with list rows.
fn wrapped<'a>(text: impl Into<Text<'a>>) -> Paragraph<'a> {
    let inset = Block::new().padding(Padding::horizontal(2));
    Paragraph::new(text).wrap(Wrap { trim: true }).block(inset)
}

/// The feedback line of a dialog: a spinner while `pending`, else the outcome if there is one.
fn feedback(
    pending: Option<&str>,
    outcome: Option<Result<&str, &str>>,
    tick: usize,
    p: &Palette,
) -> Option<Line<'static>> {
    if let Some(pending) = pending {
        let spinner = SPINNER[tick % SPINNER.len()];
        return Some(format!("{spinner} {pending}").fg(p.accent).into());
    }
    // An outcome may quote what an endpoint answered.
    Some(match outcome? {
        Ok(message) => format!("✓ {}", printable(message)).fg(p.success).into(),
        Err(message) => format!("✗ {}", printable(message)).fg(p.error).into(),
    })
}

/// The row of a dialog that holds its notes and key hints, lined up with the list rows.
fn footer_area(row: Rect) -> Rect {
    row.inner(Margin::new(2, 0))
}

fn dot(on: bool) -> &'static str {
    if on {
        "● "
    } else {
        "○ "
    }
}

/// Durations as shown on tool cards and the activity line: `840 ms`, then `1.2 s`.
fn duration(millis: u128) -> String {
    match millis {
        0..1000 => format!("{millis} ms"),
        _ => format!("{}.{} s", millis / 1000, millis % 1000 / 100),
    }
}

/// Shortens a path inside the home directory to `~/…`.
fn home_relative(path: &Path) -> String {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests;
