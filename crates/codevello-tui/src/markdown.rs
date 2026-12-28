//! A line-oriented Markdown renderer that copes with partial input while a reply streams in.

use crate::style::Palette;
use crate::text::{hang, printable, wrap};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

/// What a source line is, which decides the spacing around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Blank,
    Heading,
    Paragraph,
    ListItem,
    Quote,
    Code,
    Rule,
}

/// Renders headings, fenced code, quotes, lists, rules and inline emphasis, wrapped to
/// `width`. Spacing is normalised: one blank line between blocks of different kinds, none
/// under a heading or inside a list or code block the source wrote tightly.
pub(crate) fn render(text: &str, width: usize, p: &Palette) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut previous = Kind::Blank;
    let mut in_code = false;
    for raw in text.lines() {
        // The model's words are data: nothing in them may steer the terminal.
        let raw = printable(raw);
        let (kind, rows) = block(&raw, &mut in_code, width, p);
        let gap = match (previous, kind) {
            (Kind::Blank, Kind::Blank) => continue,
            (Kind::Blank | Kind::Heading, _) | (_, Kind::Blank) => false,
            (before, after) => before != after,
        };
        if gap {
            lines.push(Line::default());
        }
        lines.extend(rows);
        previous = kind;
    }
    if previous == Kind::Blank {
        lines.pop();
    }
    lines
}

/// One source line as its kind and the rows it wraps to.
fn block(raw: &str, in_code: &mut bool, width: usize, p: &Palette) -> (Kind, Vec<Line<'static>>) {
    let line = raw.trim_start();
    let indent = &raw[..raw.len() - line.len()];
    let text = Style::new().fg(p.text);
    let prefixed = |kind, marker: String, rest: &str, body: &str, style: Style| {
        let marker = format!("{indent}{marker}").fg(p.primary);
        let rest = format!("{indent}{rest}").fg(p.primary);
        (
            kind,
            hang(marker, rest, inline(body, style, p).into(), width).collect(),
        )
    };

    if let Some(language) = line.strip_prefix("```") {
        *in_code = !*in_code;
        let language = Some(language.trim()).filter(|language| !language.is_empty());
        let fence = if *in_code {
            format!("╭─ {}", language.unwrap_or("code"))
        } else {
            "╰───".to_owned()
        };
        (Kind::Code, vec![fence.fg(p.muted).into()])
    } else if *in_code {
        let bar = || "│ ".fg(p.border);
        let code = raw.to_owned().fg(p.accent).bg(p.code_bg);
        (Kind::Code, hang(bar(), bar(), code.into(), width).collect())
    } else if line.is_empty() {
        (Kind::Blank, vec![Line::default()])
    } else if let Some((level, heading)) = heading(line) {
        let heading = match level {
            1 => heading.to_owned().fg(p.primary).bold().underlined(),
            2 => heading.to_owned().fg(p.primary).bold(),
            _ => heading.to_owned().fg(p.accent).bold(),
        };
        (Kind::Heading, wrap(heading.into(), width))
    } else if let Some(quote) = line.strip_prefix("> ") {
        let muted = Style::new().fg(p.muted);
        prefixed(Kind::Quote, "▎ ".to_owned(), "▎ ", quote, muted)
    } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        prefixed(Kind::ListItem, "• ".to_owned(), "  ", item, text)
    } else if let Some((number, item)) = numbered(line) {
        let rest = " ".repeat(number.len() + 1);
        prefixed(Kind::ListItem, format!("{number} "), &rest, item, text)
    } else if line == "---" || line == "***" {
        let rule = "─".repeat(width.min(30));
        (Kind::Rule, vec![rule.fg(p.border).into()])
    } else {
        (Kind::Paragraph, wrap(inline(raw, text, p).into(), width))
    }
}

/// `# Title` as `(1, "Title")`, for up to three levels.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    let text = line[level..].strip_prefix(' ')?;
    (1..=3).contains(&level).then_some((level, text))
}

/// `12. item` as `("12.", "item")`.
fn numbered(line: &str) -> Option<(&str, &str)> {
    let (number, item) = line.split_once(' ')?;
    let digits = number.strip_suffix(['.', ')'])?;
    let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    is_number.then_some((number, item))
}

/// Splits a line into spans for `` `code` ``, `**bold**` and `*italic*`.
fn inline(text: &str, base: Style, p: &Palette) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut rest = text;

    while let Some(c) = rest.chars().next() {
        let styled = match c {
            '`' => enclosed(rest, "`").map(|(code, tail)| {
                let style = Style::new().fg(p.accent).bg(p.code_bg);
                (Span::styled(code.to_owned(), style), tail)
            }),
            '*' => enclosed(rest, "**")
                .map(|(bold, tail)| (Span::styled(bold.to_owned(), base.bold()), tail))
                .or_else(|| {
                    // A lone `*` followed by a space is arithmetic or a bullet, not emphasis.
                    let (italic, tail) =
                        enclosed(rest, "*").filter(|(s, _)| !s.starts_with(' '))?;
                    Some((Span::styled(italic.to_owned(), base.italic()), tail))
                }),
            _ => None,
        };
        if let Some((span, tail)) = styled {
            if !plain.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut plain), base));
            }
            spans.push(span);
            rest = tail;
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        spans.push(Span::styled(plain, base));
    }
    spans
}

/// For `<delimiter>body<delimiter>tail`, returns `(body, tail)`.
fn enclosed<'a>(text: &'a str, delimiter: &str) -> Option<(&'a str, &'a str)> {
    text.strip_prefix(delimiter)?.split_once(delimiter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::palette;
    use ratatui::style::Modifier;

    fn plain(text: &str, width: usize) -> Vec<String> {
        let lines = render(text, width, &palette());
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn renders_block_elements() {
        let lines = render("# Title\n- item\n> quote\n---\nplain", 80, &palette());
        let texts: Vec<String> = lines.iter().map(ToString::to_string).collect();
        let rule = "─".repeat(30);
        assert_eq!(
            texts,
            ["Title", "• item", "", "▎ quote", "", &rule, "", "plain"]
        );
        assert!(lines[0].spans[0]
            .style
            .add_modifier
            .contains(Modifier::BOLD | Modifier::UNDERLINED));
    }

    #[test]
    fn spacing_is_one_blank_line_between_blocks_and_none_inside_a_tight_list() {
        let source = "\n\nIntro.\n\n\n\n- one\n- two\n1. three\nOutro.\n## Next\nText.\n\n";
        assert_eq!(
            plain(source, 80),
            ["Intro.", "", "• one", "• two", "1. three", "", "Outro.", "", "Next", "Text."]
        );
        assert_eq!(
            plain("- one\n\n- two", 80),
            ["• one", "", "• two"],
            "a loose list stays loose"
        );
    }

    #[test]
    fn long_lines_wrap_under_their_own_indent() {
        assert_eq!(
            plain("- alpha beta gamma\n  - nested item here", 12),
            [
                "• alpha beta ",
                "  gamma",
                "  • nested ",
                "    item ",
                "    here"
            ]
        );
        assert_eq!(plain("12. alpha beta", 10), ["12. alpha ", "    beta"]);
    }

    #[test]
    fn fences_code_and_leaves_its_markup_alone() {
        assert_eq!(
            plain(
                "Run:\n```rust\nlet a = **b**;\n\nlet c = 1;\n```\nDone.",
                80
            ),
            [
                "Run:",
                "",
                "╭─ rust",
                "│ let a = **b**;",
                "│ ",
                "│ let c = 1;",
                "╰───",
                "",
                "Done."
            ]
        );
    }

    #[test]
    fn an_unclosed_fence_keeps_streaming_as_code() {
        assert_eq!(plain("```\nfn main() {", 80), ["╭─ code", "│ fn main() {"]);
    }

    #[test]
    fn styles_inline_emphasis_without_padding_code() {
        let p = palette();
        let spans = inline("a **b** *c* `d`", Style::new(), &p);
        let texts: Vec<&str> = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(texts, ["a ", "b", " ", "c", " ", "d"]);
        assert!(spans[1].style.add_modifier.contains(Modifier::BOLD));
        assert!(spans[3].style.add_modifier.contains(Modifier::ITALIC));
        assert_eq!(spans[5].style.bg, Some(p.code_bg));
    }

    #[test]
    fn leaves_arithmetic_and_unclosed_code_untouched() {
        let spans = inline("2 * 3 * 4 and `open", Style::new(), &palette());
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].content, "2 * 3 * 4 and `open");
    }
}
