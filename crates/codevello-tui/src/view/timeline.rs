//! The scrolling conversation: header, first-run guide, prompts, replies and notices.
//!
//! Every line is laid out to the width of the area here, so nothing is left to the terminal
//! to wrap and the scroll position can be exact. Items that cannot change any more are laid
//! out once, and only the visible rows are handed to the terminal.

use super::{diff, duration, header, key_hints, SPINNER};
use crate::layout::{LayoutCache, LayoutKey};
use crate::markdown;
use crate::modal::{describe, DEFAULT_MODES};
use crate::state::{AppState, NoticeLevel, Part, TimelineItem, ToolCard};
use crate::style::Palette;
use crate::text::{fit, hang, printable};
use codevello_agent::AttachedFileInfo;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const INDENT: &str = "    ";
const NOTICE_BAR: &str = "  ▎ ";
const GUIDE_LABEL_WIDTH: usize = 20;
/// Lines of a command's output under its card, counted from the end.
const OUTPUT_ROWS: usize = 5;

pub(super) fn draw(frame: &mut Frame, area: Rect, state: &AppState, p: &Palette) {
    let width = usize::from(area.width);
    let mut head = vec![Line::default()];
    head.extend(header::lines(state, p).map(|line| fit(line, width)));
    head.push(Line::default());
    if state.is_first_run() {
        head.extend(get_started(state, width, p));
    }

    let mut cache = state.layout.borrow_mut();
    lay_out(&mut cache, state, width, p);
    let gap = [Line::default()];
    let items = cache.items().flat_map(|lines| [lines, &gap[..]]);
    let blocks = std::iter::once(head.as_slice()).chain(items);
    let rows = blocks.clone().map(<[Line]>::len).sum();

    let top = state.scroll.resolve_rows(rows, area.height);
    let visible = window(blocks, top, usize::from(area.height));
    frame.render_widget(Paragraph::new(visible), area);
}

/// Brings `cache` up to date. The last item may still be streamed into and a running tool
/// card animates, wherever it is; those are laid out on every frame.
fn lay_out(cache: &mut LayoutCache, state: &AppState, width: usize, p: &Palette) {
    let key = LayoutKey {
        width,
        palette: *p,
        show_thinking: state.show_thinking,
    };
    cache.prepare(key, state.timeline.len());
    for (index, item) in state.timeline.iter().enumerate() {
        if cache.is_settled(index) {
            continue;
        }
        let lines = match item {
            TimelineItem::User { text, attachments } => prompt(text, attachments, width, p),
            TimelineItem::Assistant(parts) => reply(parts, state, width, p),
            TimelineItem::Notice { level, title, body } => notice(*level, title, body, width, p),
        };
        let is_last = index + 1 == state.timeline.len();
        cache.store(index, lines, !is_last && !is_running(item));
    }
}

fn is_running(item: &TimelineItem) -> bool {
    let running = |part: &Part| matches!(part, Part::Tool(card) if card.outcome.is_none());
    matches!(item, TimelineItem::Assistant(parts) if parts.iter().any(running))
}

/// Copies of the `height` rows from row `top` on, out of consecutive blocks of rows.
fn window<'a>(
    blocks: impl Iterator<Item = &'a [Line<'static>]>,
    top: usize,
    height: usize,
) -> Vec<Line<'static>> {
    let mut skip = top;
    let mut rows = Vec::with_capacity(height);
    for block in blocks {
        if rows.len() == height {
            break;
        }
        let Some(shown) = block.get(skip..) else {
            skip -= block.len();
            continue;
        };
        rows.extend(shown.iter().take(height - rows.len()).cloned());
        skip = 0;
    }
    rows
}

/// What a newcomer needs before the first message: how to connect a model and how to steer.
fn get_started(state: &AppState, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let row = |label: String, text: String| {
        let label = format!("{label:<GUIDE_LABEL_WIDTH$}").fg(p.text);
        let spans = vec![NOTICE_BAR.fg(p.border), label, text.fg(p.muted)];
        fit(Line::from(spans), width)
    };
    let app = &state.brand.app_id;
    let connect = format!("run `{app} setup` in a terminal, or /config here");
    let basics = [
        ("Connect a model", connect.as_str()),
        ("Attach a file", "type @ and pick one"),
        ("Commands and keys", "type / for commands, ? for every key"),
        ("Permission mode", "Shift+Tab switches"),
    ];

    let intro = "This is the built-in demo model. It answers offline, without an API key.";
    let mut lines = notice(NoticeLevel::Info, "Get started", intro, width, p);
    lines.push(NOTICE_BAR.fg(p.border).into());
    lines.extend(basics.map(|(label, text)| row(label.to_owned(), text.to_owned())));
    // The three modes are listed under the row that introduces them.
    lines.extend(
        DEFAULT_MODES.map(|mode| row(format!("  {}", mode.label()), describe(mode).1.to_owned())),
    );
    lines.push(Line::default());
    lines
}

fn prompt(
    text: &str,
    attachments: &[AttachedFileInfo],
    width: usize,
    p: &Palette,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (row, line) in text.lines().enumerate() {
        let lead = if row == 0 { "  ❯ " } else { INDENT };
        let line = Line::from(printable(line).into_owned().fg(p.text).bold());
        lines.extend(hang(lead.fg(p.primary).bold(), INDENT.into(), line, width));
    }
    if !attachments.is_empty() {
        let mut chips = vec![Span::raw(INDENT)];
        for file in attachments {
            let size = match &file.image {
                Some(Ok(image)) => format!("{} {}x{}", image.format, image.width, image.height),
                _ => format!("{} lines", file.lines),
            };
            let chip = format!(" @{} ({size}) ", printable(&file.path));
            chips.extend([chip.fg(p.accent).bg(p.surface), " ".into()]);
        }
        lines.push(fit(Line::from(chips), width));
    }
    lines
}

/// The parts of a reply in the order they happened. Neighbouring tool cards form one block;
/// everything else is set apart by a blank line.
fn reply(parts: &[Part], state: &AppState, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut after_tool = false;
    for part in parts {
        let block = match part {
            Part::Thinking(text) => thinking(text, state.show_thinking, width, p),
            Part::Tool(card) => tool_card(card, state.tick, width, p),
            Part::Text(text) => answer(text, width, p),
        };
        let is_tool = matches!(part, Part::Tool(_));
        let joins_tools = is_tool && after_tool;
        if block.is_empty() {
            continue;
        }
        if !lines.is_empty() && !joins_tools {
            lines.push(Line::default());
        }
        lines.extend(block);
        after_tool = is_tool;
    }
    lines
}

fn answer(text: &str, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let body = markdown::render(text, width.saturating_sub(INDENT.len()), p);
    let body = body.into_iter().enumerate().map(|(row, mut line)| {
        let lead = if row == 0 {
            "  ● ".fg(p.primary).bold()
        } else {
            INDENT.into()
        };
        line.spans.insert(0, lead);
        line
    });
    body.collect()
}

fn thinking(text: &str, expanded: bool, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let (marker, toggle) = if expanded {
        ("▾", "hide")
    } else {
        ("▸", "show")
    };
    let summary = format!("  {marker} Thinking · {} lines  ·  ", text.lines().count());
    let mut title = Line::from(summary.fg(p.muted));
    title.extend(key_hints([("Ctrl+T", p.muted, toggle)], p));
    let mut lines = vec![title];
    if expanded {
        let bar = || "  │ ".fg(p.border);
        let rows = text
            .lines()
            .map(|line| printable(line).into_owned().fg(p.muted).italic());
        lines.extend(rows.flat_map(|line| hang(bar(), bar(), line.into(), width)));
    }
    lines
}

/// One line per tool: what it does and, once finished, what came of it. A failure is
/// marked and explains itself on a second line.
fn tool_card(card: &ToolCard, tick: usize, width: usize, p: &Palette) -> Vec<Line<'static>> {
    // Both are the tool's words, or the model's about the tool.
    let summary = printable(&card.summary).into_owned();
    let Some(outcome) = &card.outcome else {
        let spinner = format!("  {} ", SPINNER[tick % SPINNER.len()]).fg(p.accent);
        let mut lines = vec![fit(Line::from(vec![spinner, summary.fg(p.text)]), width)];
        lines.extend(output_tail(&card.output, width, p));
        return lines;
    };
    let result = printable(&outcome.result);
    let took = duration(outcome.duration_ms);
    if outcome.is_error {
        let title = vec![
            "  ✗ ".fg(p.error).bold(),
            summary.fg(p.error).bold(),
            format!("  failed · {took}").fg(p.muted),
        ];
        let reason = Line::from(result.into_owned().fg(p.error));
        let mut lines = vec![fit(Line::from(title), width)];
        lines.extend(hang("    ⎿ ".fg(p.border), "      ".into(), reason, width));
        lines.extend(output_tail(&card.output, width, p));
        return lines;
    }
    let detail = match result_detail(&summary, &result) {
        "" => took,
        detail => format!("{detail} · {took}"),
    };
    let title = vec![
        "  ✓ ".fg(p.success).bold(),
        summary.fg(p.text).bold(),
        format!("  {detail}").fg(p.muted),
    ];
    let mut lines = vec![fit(Line::from(title), width)];
    lines.extend(output_tail(&card.output, width, p));
    if let Some(diff) = &outcome.diff {
        lines.extend(diff::preview(diff, width, p));
    }
    lines
}

/// The last lines a command printed, one row each, below a note of how many came before.
fn output_tail(output: &str, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let hidden = lines.len().saturating_sub(OUTPUT_ROWS);
    let note = (hidden > 0).then(|| format!("… {hidden} lines above"));
    // A progress bar redraws its line after a carriage return: only the last state counts.
    let shown = lines[hidden..].iter().map(|line| {
        let line = line.trim_end_matches('\r');
        printable(line.rsplit('\r').next().unwrap_or(line)).into_owned()
    });
    note.into_iter()
        .chain(shown)
        .map(|text| fit(vec!["    │ ".fg(p.border), text.fg(p.muted)].into(), width))
        .collect()
}

/// The result without what the summary already says: `42 lines` rather than
/// `src/a.rs (42 lines)` next to `Read src/a.rs`.
fn result_detail<'a>(summary: &str, result: &'a str) -> &'a str {
    let target = summary
        .split_once(' ')
        .map_or(summary, |(_, target)| target);
    let mut known = [summary, target].into_iter();
    let detail = known.find_map(|known| result.strip_prefix(known));
    let detail = detail.unwrap_or(result).trim();
    detail.trim_start_matches('(').trim_end_matches(')')
}

fn notice(
    level: NoticeLevel,
    title: &str,
    body: &str,
    width: usize,
    p: &Palette,
) -> Vec<Line<'static>> {
    let color = match level {
        NoticeLevel::Info => p.accent,
        NoticeLevel::Success => p.success,
        NoticeLevel::Warning => p.warning,
        NoticeLevel::Error => p.error,
    };
    let bar = || NOTICE_BAR.fg(p.border);
    // A notice often quotes an endpoint, an MCP server or a tool.
    let title = printable(title).into_owned().fg(color).bold();
    let title = vec![NOTICE_BAR.fg(color), title];
    let body = body
        .lines()
        .map(|line| printable(line).into_owned().fg(p.muted));
    let body = body.flat_map(|line| hang(bar(), bar(), line.into(), width));
    std::iter::once(Line::from(title)).chain(body).collect()
}

#[cfg(test)]
mod tests {
    use super::result_detail;

    #[test]
    fn a_result_drops_what_its_summary_already_names() {
        assert_eq!(
            result_detail("Read src/a.rs", "src/a.rs (42 lines)"),
            "42 lines"
        );
        assert_eq!(result_detail("Edit src/a.rs", "src/a.rs (+1 -1)"), "+1 -1");
        assert_eq!(result_detail("$ cargo test", "exit code 0"), "exit code 0");
        assert_eq!(result_detail("MCP docs · search", "MCP docs · search"), "");
    }
}
