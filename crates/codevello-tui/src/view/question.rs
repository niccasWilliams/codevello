//! The question sheet: what the model asks through `ask_user`, in the place and style of the
//! approval sheet. The answers are numbered; one in the user's own words goes in the composer.

use super::{key_hints, list_row, panel, to_u16};
use crate::modal::{Asking, ANSWERS};
use crate::style::Palette;
use crate::text::{fit, printable, wrap};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Padding, Paragraph};
use ratatui::Frame;

/// Border and key hints around the question and its answers.
const CHROME_ROWS: u16 = 3;
/// Rows the rest of the screen keeps: the composer, the status and activity lines, and a glimpse
/// of the conversation. Fewer than an approval leaves, because a question is short and has to
/// be read whole.
const RESERVED_ROWS: u16 = 8;

pub(super) fn height(asking: &Asking, screen: Rect, p: &Palette) -> u16 {
    let answers = to_u16(asking.question.options.len());
    let body = to_u16(body(asking, inner_width(screen), p).len());
    let room = screen.height.saturating_sub(RESERVED_ROWS + CHROME_ROWS);
    body.min(room.max(answers + 1)) + CHROME_ROWS
}

/// The sheet's width without its border and a column of padding on either side.
fn inner_width(area: Rect) -> usize {
    usize::from(area.width.saturating_sub(4))
}

pub(super) fn draw(frame: &mut Frame, area: Rect, asking: &Asking, tick: usize, p: &Palette) {
    asking.guard.shown(tick);
    let title = " Question ".fg(p.accent).bold();
    let block = panel(title, p.accent, p).padding(Padding::horizontal(1));
    let [content, footer] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(block.inner(area));
    frame.render_widget(block, area);

    let lines = body(asking, usize::from(content.width), p);
    // The answers end the body; where it does not all fit, they are what stays in view.
    let top = to_u16(lines.len()).saturating_sub(content.height);
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), content);
    let hints = ANSWERS.map(|(keys, label, _)| (keys, p.text, label));
    let hints = fit(key_hints(hints, p), usize::from(footer.width));
    frame.render_widget(hints, footer);
}

/// The question, wrapped, then one row per answer: number, label and what choosing it means.
fn body(asking: &Asking, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let question = asking.question.question.lines();
    let question = question.map(|line| printable(line).into_owned().fg(p.text).bold());
    let question = question.flat_map(|line| wrap(line.into(), width));
    // The label itself goes back to the model as the answer; only its picture is escaped.
    let labels = asking.question.options.iter();
    let labels: Vec<_> = labels.map(|option| printable(&option.label)).collect();
    let label_width = labels.iter().map(|label| label.chars().count()).max();
    let label_width = label_width.unwrap_or_default();
    let options = labels.iter().zip(&asking.question.options);
    let answers = (1..).zip(options).map(|(number, (label, option))| {
        let description = printable(option.description.as_deref().unwrap_or_default());
        let spans = vec![
            format!("{number}  ").fg(p.accent).bold(),
            format!("{label:<label_width$}").fg(p.text),
            format!("  {description}").fg(p.muted),
        ];
        fit(list_row(number == asking.selected + 1, spans, p), width)
    });
    question.chain(answers).collect()
}
