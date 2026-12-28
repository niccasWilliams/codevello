//! Unified diffs: in full for an approval, or as a short preview under a tool card.

use crate::style::Palette;
use crate::text::{columns, fit, hang, printable};
use codevello_tools::{DiffLineKind, UnifiedDiff};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

const PREVIEW_ROWS: usize = 10;
const PREVIEW_INDENT: &str = "    ";
const MIN_NUMBER_WIDTH: usize = 2;
/// Stands where the line numbers would, on the rows a long line wraps onto.
const WRAPPED: &str = "↳ ";

/// A diff line as its gutter of old and new line numbers and what stands behind it.
type Row = (Span<'static>, Span<'static>);

/// The file and how much of it changes, e.g. `src/page.rs  +1 −1`.
pub(super) fn title(diff: &UnifiedDiff, p: &Palette) -> Vec<Span<'static>> {
    vec![
        printable(&diff.path).into_owned().fg(p.text).bold(),
        format!("  +{}", diff.additions).fg(p.diff_add),
        format!(" −{}", diff.deletions).fg(p.diff_remove),
    ]
}

/// The lines of a diff. Whoever shows one names the file, so of the headers only the hunk
/// ranges remain, kept quiet and without a gutter.
fn rows<'a>(diff: &'a UnifiedDiff, p: &'a Palette) -> impl Iterator<Item = Row> + 'a {
    let numbers = diff.lines.iter();
    let highest = numbers.filter_map(|line| line.old_line.max(line.new_line));
    let digits = highest.max().map_or(0, |n| n.to_string().len());
    let digits = digits.max(MIN_NUMBER_WIDTH);
    let number =
        move |n: Option<usize>| n.map_or_else(|| " ".repeat(digits), |n| format!("{n:>digits$}"));

    diff.lines.iter().filter_map(move |line| {
        let text = printable(&line.text);
        let (sign, style) = match line.kind {
            DiffLineKind::Header if !line.text.starts_with("@@") => return None,
            DiffLineKind::Header => return Some((Span::default(), text.into_owned().fg(p.border))),
            DiffLineKind::Context => (' ', Style::new().fg(p.muted)),
            DiffLineKind::Added => ('+', Style::new().fg(p.diff_add).bg(p.diff_add_bg)),
            DiffLineKind::Removed => ('-', Style::new().fg(p.diff_remove).bg(p.diff_remove_bg)),
        };
        let gutter = format!("{} {} ", number(line.old_line), number(line.new_line));
        let text = Span::styled(format!("{sign} {text}"), style);
        Some((gutter.fg(p.border), text))
    })
}

/// The whole diff, for an approval. A line longer than the sheet wraps behind the gutter
/// instead of being cut, so nothing that is approved lies beyond the edge.
pub(super) fn full(diff: &UnifiedDiff, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let wrapped = |(gutter, text): Row| {
        let room = columns(&gutter.content);
        let mark = if room == 0 { "" } else { WRAPPED };
        let rest = format!("{mark:>room$}").fg(p.border);
        hang(gutter, rest, text.into(), width)
    };
    rows(diff, p).flat_map(wrapped).collect()
}

/// The first rows of a diff, indented under the tool card that made the change. It is a
/// glance at what was approved in full, so long rows are cut.
pub(super) fn preview(diff: &UnifiedDiff, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let room = width.saturating_sub(PREVIEW_INDENT.len());
    let cut = |(gutter, text): Row| fit(Line::from(vec![gutter, text]), room);
    let mut rows: Vec<Line> = rows(diff, p).map(cut).collect();
    let hidden = rows.len().saturating_sub(PREVIEW_ROWS);
    rows.truncate(PREVIEW_ROWS);
    for row in &mut rows {
        row.spans.insert(0, PREVIEW_INDENT.into());
    }
    if hidden > 0 {
        let more = format!("{PREVIEW_INDENT}… {hidden} more diff lines");
        rows.push(more.fg(p.muted).into());
    }
    rows
}
