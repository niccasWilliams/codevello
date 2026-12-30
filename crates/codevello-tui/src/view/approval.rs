//! The approval sheet: a full-width panel directly above the composer, so the conversation
//! that led to the question stays readable.

use super::{diff, key_hints, panel, scroll_position, to_u16};
use crate::modal::Approval;
use crate::state::AppState;
use crate::style::Palette;
use crate::text::{fit, hang, printable, wrap};
use codevello_agent::{ApprovalDecision, ApprovalKind};
use codevello_core::Place;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Padding, Paragraph};
use ratatui::Frame;

/// Border, reason and key hints around the body.
const CHROME_ROWS: u16 = 4;
const MIN_BODY_ROWS: u16 = 3;
/// Rows the rest of the screen keeps: a glimpse of the conversation, the composer, the status bar.
const RESERVED_ROWS: u16 = 12;

/// Rows the sheet takes: all of its body if the screen allows, otherwise a scrolling part.
pub(super) fn height(approval: &Approval, screen: Rect, p: &Palette) -> u16 {
    let body = to_u16(body(&approval.request.kind, inner_width(screen), p).len());
    let room = screen.height.saturating_sub(RESERVED_ROWS + CHROME_ROWS);
    body.min(room.max(MIN_BODY_ROWS)) + CHROME_ROWS
}

/// The sheet's width without its border and a column of padding on either side.
fn inner_width(area: Rect) -> usize {
    usize::from(area.width.saturating_sub(4))
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    approval: &Approval,
    state: &AppState,
    p: &Palette,
) {
    approval.guard.shown(state.tick);
    let request = &approval.request;
    let lines = body(&request.kind, inner_width(area), p);
    // The border ends where the sheet does; a heading longer than that says so.
    let border = usize::from(area.width).saturating_sub(2);
    let mut block =
        panel(fit(heading(&request.kind, p), border), p.warning, p).padding(Padding::horizontal(1));
    let [reason, content, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(block.inner(area));
    let top = approval.scroll.resolve(lines.len(), content.height);
    let shown = usize::from(top) + usize::from(content.height);
    let below = lines.len().saturating_sub(shown);
    if below == 0 {
        approval.mark_read();
    }
    let position = scroll_position(top, content.height, lines.len(), p);
    let scrolls = position.is_some();
    if !approval.is_read() {
        block = block.title_bottom(unread(below, p));
    }
    block = block.title_bottom(position.unwrap_or_default());
    frame.render_widget(block, area);

    let width = usize::from(reason.width);
    let why = Line::from(printable(&request.reason).into_owned().fg(p.text));
    frame.render_widget(fit(why, width), reason);
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), content);
    frame.render_widget(fit(hints(approval, state, scrolls, p), width), footer);
}

/// What kind of thing is asked for, for the top border. The target is named here for a
/// glance only; the body names it in full.
fn heading(kind: &ApprovalKind, p: &Palette) -> Line<'static> {
    let mut heading = vec![" Approve ".fg(p.warning).bold()];
    heading.extend(match kind {
        ApprovalKind::FileWrite { diff } => {
            let mut spans = vec!["change · ".fg(p.warning).bold()];
            spans.extend(diff::title(diff, p));
            spans
        }
        ApprovalKind::ShellCommand { .. } => vec!["shell command".fg(p.warning).bold()],
        ApprovalKind::McpWrite { server, tool, .. } => {
            let call = format!("MCP call · {} · {}", printable(server), printable(tool));
            vec![call.fg(p.warning).bold()]
        }
        ApprovalKind::ReadElsewhere { place } => {
            let what = format!("reading in {} · {}", what(place), printable(&place.name()));
            vec![what.fg(p.warning).bold()]
        }
    });
    heading.push(" ".into());
    Line::from(heading)
}

fn what(place: &Place) -> &'static str {
    if place.is_repository {
        "another repository"
    } else {
        "a folder outside the project"
    }
}

/// The bottom border while part of the body has never been on screen: how much is left to
/// read before the sheet takes an approval.
fn unread(below: usize, p: &Palette) -> Line<'static> {
    let rows = if below == 1 { "row" } else { "rows" };
    let left = format!(" {below} more {rows} below ");
    Line::from(left.fg(p.warning).bold()).right_aligned()
}

/// The answers and their keys. An approval is dimmed for as long as its key would not count:
/// until the guard lets keys through and the end of the body has been on screen.
fn hints(approval: &Approval, state: &AppState, scrolls: bool, p: &Palette) -> Line<'static> {
    let takes_approval = approval.guard.is_open(state.tick) && approval.is_read();
    let choices = approval.choices(state.mode).map(|(keys, decision, label)| {
        let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
        let counts = takes_approval || decision == ApprovalDecision::Deny;
        let color = if counts {
            p.decision(decision)
        } else {
            p.border
        };
        (keys.join(" / "), color, label)
    });
    let scroll = scrolls.then(|| ("↑↓".to_owned(), p.text, "scroll".into()));
    key_hints(choices.chain(scroll), p)
}

/// What is being approved, laid out to `width`: the diff, the command or the tool call.
/// Nothing in it is cut short: what is approved must be what is shown.
fn body(kind: &ApprovalKind, width: usize, p: &Palette) -> Vec<Line<'static>> {
    match kind {
        ApprovalKind::FileWrite { diff } => {
            let mut rows = target("File", &diff.path, width, p);
            rows.extend(diff::full(diff, width, p));
            rows
        }
        ApprovalKind::ShellCommand {
            command, directory, ..
        } => {
            let place = directory.iter();
            let mut rows: Vec<_> = place.flat_map(|dir| target("In", dir, width, p)).collect();
            rows.extend(command.lines().enumerate().flat_map(|(row, line)| {
                let lead = if row == 0 { "$ " } else { "  " };
                let line = printable(line).into_owned().fg(p.warning).bold();
                hang(lead.fg(p.warning), "  ".into(), line.into(), width)
            }));
            rows
        }
        ApprovalKind::McpWrite {
            server,
            tool,
            args_preview,
        } => {
            let mut rows = target("Tool", &format!("{server} · {tool}"), width, p);
            let arguments = args_preview.lines();
            let arguments = arguments.map(|line| printable(line).into_owned().fg(p.accent));
            rows.extend(arguments.flat_map(|line| wrap(line.into(), width)));
            rows
        }
        ApprovalKind::ReadElsewhere { place } => {
            let label = if place.is_repository {
                "Repository"
            } else {
                "Folder"
            };
            let mut rows = target(label, &place.name(), width, p);
            rows.extend(target("Place", &place.root.to_string_lossy(), width, p));
            rows
        }
    }
}

/// What the call acts on, in full and wrapped. The heading on the border is cut where the
/// border ends, so it cannot be the only place that names the target.
fn target(label: &str, name: &str, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let lead = format!("{label} ").fg(p.muted);
    let rest = " ".repeat(label.len() + 1).into();
    let name = printable(name).into_owned().fg(p.text).bold();
    hang(lead, rest, name.into(), width).collect()
}
