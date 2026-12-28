//! The multi-line prompt editor: text, cursor, history and what it offers to complete.

use crate::commands::{self, CommandSpec};
use crate::text::{columns, printable};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MAX_FILE_MATCHES: usize = 8;

#[derive(Default)]
pub(crate) struct Composer {
    pub text: String,
    /// Byte offset into `text`, always on a character boundary. The cursor keys move it by
    /// whole grapheme clusters.
    pub cursor: usize,
    /// Highlighted row of the completion popup. It returns to the first row whenever the
    /// text or the cursor changes, since either changes what the popup lists.
    pub selected: usize,
    history: Vec<String>,
    history_index: Option<usize>,
    /// The draft that was being typed when history recall began.
    stash: String,
}

/// What the popup above the composer offers; an empty list means no popup.
pub(crate) enum Completions<'a> {
    Commands(Vec<&'static CommandSpec>),
    Files(Vec<&'a str>),
}

impl Completions<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::Commands(specs) => specs.len(),
            Self::Files(paths) => paths.len(),
        }
    }
}

impl Composer {
    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
        self.selected = 0;
    }

    /// Inserts pasted text as one edit, with every kind of line ending as a plain newline.
    pub fn insert_str(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
        self.selected = 0;
    }

    pub fn backspace(&mut self) {
        let start = self.previous_boundary();
        self.text.drain(start..self.cursor);
        self.cursor = start;
        self.selected = 0;
    }

    pub fn move_left(&mut self) {
        self.cursor = self.previous_boundary();
        self.selected = 0;
    }

    pub fn move_right(&mut self) {
        if let Some(grapheme) = self.text[self.cursor..].graphemes(true).next() {
            self.cursor += grapheme.len();
            self.selected = 0;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.move_right();
            self.backspace();
        }
    }

    pub fn line_start(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        self.selected = 0;
    }

    pub fn line_end(&mut self) {
        let rest = self.text[self.cursor..].find('\n');
        self.cursor = rest.map_or(self.text.len(), |i| self.cursor + i);
        self.selected = 0;
    }

    /// Moves to the line above; on the first line it recalls the previous prompt instead,
    /// unless that would replace a multi-line draft.
    pub fn up(&mut self) {
        self.selected = 0;
        let (line, column) = self.line_and_column();
        if line > 0 {
            let above = self.text[..line - 1].rfind('\n').map_or(0, |i| i + 1);
            self.cursor = self.at_column(above, column);
        } else if self.history_index.is_some() || !self.text.contains('\n') {
            self.history_previous();
        }
    }

    /// Moves to the line below; on the last line it steps forward through recalled prompts.
    pub fn down(&mut self) {
        self.selected = 0;
        let (_, column) = self.line_and_column();
        match self.text[self.cursor..].find('\n') {
            Some(i) => self.cursor = self.at_column(self.cursor + i + 1, column),
            None => self.history_next(),
        }
    }

    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.selected = 0;
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    /// Empties the composer and returns its trimmed text, remembering it for recall. Of a
    /// command only the name is remembered: what was typed after it may be a key.
    pub fn submit(&mut self) -> String {
        let text = self.text.trim().to_owned();
        let recalled = match text.split_whitespace().next() {
            Some(name) if name.starts_with('/') => name,
            _ => text.as_str(),
        };
        if self.history.last().map(String::as_str) != Some(recalled) {
            self.history.push(recalled.to_owned());
        }
        self.history_index = None;
        self.stash.clear();
        self.clear();
        text
    }

    fn history_previous(&mut self) {
        let previous = match self.history_index {
            Some(index) => index.checked_sub(1),
            None => self.history.len().checked_sub(1),
        };
        if let Some(index) = previous {
            if self.history_index.is_none() {
                self.stash = std::mem::take(&mut self.text);
            }
            self.recall(Some(index));
        }
    }

    fn history_next(&mut self) {
        if let Some(index) = self.history_index {
            self.recall(Some(index + 1).filter(|&i| i < self.history.len()));
        }
    }

    /// Shows a prompt from the history, or the stashed draft once recall steps past the newest.
    fn recall(&mut self, index: Option<usize>) {
        self.history_index = index;
        let text = match index {
            Some(index) => self.history[index].clone(),
            None => std::mem::take(&mut self.stash),
        };
        self.set(text);
    }

    /// Byte ranges of the rows the text occupies when soft-wrapped at `width` columns.
    /// Rows break after a space where there is one, and every row takes at least one
    /// grapheme, however narrow it is.
    pub fn rows(&self, width: usize) -> Vec<Range<usize>> {
        let mut rows = Vec::new();
        let mut line_start = 0;
        for line in self.text.split('\n') {
            let (mut row, mut used) = (0, 0);
            for (at, grapheme) in line.grapheme_indices(true) {
                let wide = shown_columns(grapheme);
                if used + wide > width && at > row {
                    let cut = line[row..at].rfind(' ').map_or(at, |space| row + space + 1);
                    rows.push(line_start + row..line_start + cut);
                    row = cut;
                    used = shown_columns(&line[cut..at]);
                }
                used += wide;
            }
            rows.push(line_start + row..line_start + line.len());
            line_start += line.len() + 1;
        }
        rows
    }

    /// Cursor position as `(row, display column)` within [`Self::rows`] of the same width.
    pub fn cursor_position(&self, rows: &[Range<usize>]) -> (usize, usize) {
        let row = rows.iter().rposition(|row| row.start <= self.cursor);
        let row = row.unwrap_or_default();
        let start = rows.get(row).map_or(0, |row| row.start);
        (row, shown_columns(&self.text[start..self.cursor]))
    }

    pub fn completions<'a>(&self, files: &'a [String]) -> Completions<'a> {
        if self.text.starts_with('/') {
            let still_typing_name = !self.text.contains(char::is_whitespace);
            return Completions::Commands(if still_typing_name {
                commands::matching(&self.text)
            } else {
                Vec::new()
            });
        }
        let Some((_, query)) = self.mention() else {
            return Completions::Files(Vec::new());
        };
        let query = query.to_lowercase();
        Completions::Files(
            files
                .iter()
                .filter(|path| path.to_lowercase().contains(&query))
                .take(MAX_FILE_MATCHES)
                .map(String::as_str)
                .collect(),
        )
    }

    /// Replaces the `@mention` under the cursor with `path`.
    pub fn complete_mention(&mut self, path: &str) {
        if let Some((at, _)) = self.mention() {
            let mention = format!("@{path} ");
            self.text.replace_range(at..self.cursor, &mention);
            self.cursor = at + mention.len();
            self.selected = 0;
        }
    }

    /// The `@query` being typed at the cursor, as `(offset of '@', query)`.
    fn mention(&self) -> Option<(usize, &str)> {
        let before = &self.text[..self.cursor];
        let at = before.rfind('@')?;
        let starts_word = before[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let query = &before[at + 1..];
        (starts_word && !query.contains(char::is_whitespace)).then_some((at, query))
    }

    fn previous_boundary(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    /// Start of the cursor's line and how many graphemes into it the cursor is.
    fn line_and_column(&self) -> (usize, usize) {
        let line = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        (line, self.text[line..self.cursor].graphemes(true).count())
    }

    /// The offset `column` graphemes into the line starting at `line`, or the line's end.
    fn at_column(&self, line: usize, column: usize) -> usize {
        let text = self.text[line..].split('\n').next().unwrap_or_default();
        let offset = text
            .grapheme_indices(true)
            .nth(column)
            .map_or(text.len(), |(i, _)| i);
        line + offset
    }
}

/// Columns a piece of the draft takes in the input, which shows it the way
/// [`printable`] spells it. The draft itself stays as typed: that is what is sent.
fn shown_columns(text: &str) -> usize {
    columns(&printable(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composer(text: &str) -> Composer {
        let mut composer = Composer::default();
        composer.set(text);
        composer
    }

    fn files() -> Vec<String> {
        ["Cargo.toml", "src/main.rs", "src/lib.rs"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn edits_respect_multibyte_characters() {
        let mut c = composer("aä");
        c.move_left();
        assert_eq!(c.cursor, 1);
        c.insert('€');
        assert_eq!(c.text, "a€ä");
        c.backspace();
        c.backspace();
        c.backspace();
        assert_eq!((c.text.as_str(), c.cursor), ("ä", 0));
        c.move_right();
        c.move_right();
        assert_eq!(c.cursor, c.text.len());
    }

    #[test]
    fn the_cursor_steps_over_a_grapheme_as_a_whole() {
        let mut c = composer("a⚠\u{fe0f}e\u{301}");
        c.move_left();
        assert_eq!(&c.text[c.cursor..], "e\u{301}");
        c.backspace();
        assert_eq!((c.text.as_str(), c.cursor), ("ae\u{301}", 1));
        c.move_right();
        assert_eq!(c.cursor, c.text.len());
    }

    #[test]
    fn rows_and_cursor_are_measured_as_the_draft_is_shown() {
        // Six columns each: a tab shows as four spaces, an escape code as `\u{1b}`.
        for (text, rows) in [
            ("ab\tcd ef", 2),
            ("\u{1b}\u{1b}", 2),
            ("⚠\u{fe0f}⚠\u{fe0f}⚠\u{fe0f}", 1),
        ] {
            let c = composer(text);
            let laid_out = c.rows(6);
            assert_eq!(laid_out.len(), rows, "{text:?}");
            for row in &laid_out {
                assert!(shown_columns(&c.text[row.clone()]) <= 6, "{text:?}");
            }
        }
        let c = composer("\ta");
        assert_eq!(c.cursor_position(&c.rows(40)), (0, 5));
    }

    #[test]
    fn rows_end_at_a_width_nothing_fits_into() {
        let c = composer("日本 a");
        let rows = c.rows(0);
        let texts: Vec<&str> = rows.iter().map(|row| &c.text[row.clone()]).collect();
        assert_eq!(texts, ["日", "本", " ", "a"]);
    }

    #[test]
    fn cursor_position_counts_rows_and_display_width() {
        let mut c = composer("one\nzwei 日本");
        let rows = c.rows(40);
        assert_eq!(c.cursor_position(&rows), (1, 9));
        c.cursor = 2;
        assert_eq!(c.cursor_position(&rows), (0, 2));
    }

    #[test]
    fn long_lines_wrap_after_a_space_and_the_cursor_follows() {
        let mut c = composer("alpha beta gamma\nxxxxxxxxxxxx");
        let rows = c.rows(10);
        let texts: Vec<&str> = rows.iter().map(|row| &c.text[row.clone()]).collect();
        assert_eq!(texts, ["alpha ", "beta gamma", "xxxxxxxxxx", "xx"]);
        assert_eq!(c.cursor_position(&rows), (3, 2));
        c.cursor = "alpha ".len();
        assert_eq!(
            c.cursor_position(&rows),
            (1, 0),
            "a full row hands over to the next"
        );
    }

    #[test]
    fn up_and_down_move_within_a_multi_line_draft() {
        let mut c = composer("first line\nab\nthird line");
        c.up();
        assert_eq!(
            c.cursor,
            "first line\nab".len(),
            "a shorter line clamps the column"
        );
        c.up();
        assert_eq!(c.cursor, 2);
        c.up();
        assert_eq!(
            c.text, "first line\nab\nthird line",
            "a draft is never replaced"
        );
        c.down();
        c.down();
        assert_eq!(c.cursor, "first line\nab\nth".len());

        c.line_start();
        assert_eq!(c.cursor, "first line\nab\n".len());
        c.line_end();
        c.delete();
        assert_eq!(c.cursor, c.text.len());
    }

    #[test]
    fn every_cursor_move_returns_the_popup_to_its_first_row() {
        let moves: [fn(&mut Composer); 6] = [
            Composer::move_left,
            Composer::move_right,
            Composer::line_start,
            Composer::line_end,
            Composer::up,
            Composer::down,
        ];
        for (index, step) in moves.into_iter().enumerate() {
            let mut c = composer("one\ntwo\nthree");
            c.cursor = "one\nt".len();
            c.selected = 3;
            step(&mut c);
            assert_eq!(c.selected, 0, "move {index}");
        }
    }

    #[test]
    fn history_walks_back_and_returns_to_the_draft() {
        let mut c = composer("first");
        assert_eq!(c.submit(), "first");
        c.set("  second ");
        assert_eq!(c.submit(), "second");
        c.set("second");
        c.submit();

        c.set("draft");
        c.up();
        assert_eq!(c.text, "second", "a repeated prompt is remembered once");
        c.up();
        c.up();
        assert_eq!(c.text, "first");
        c.down();
        assert_eq!(c.text, "second");
        c.down();
        assert_eq!(c.text, "draft");
    }

    #[test]
    fn history_keeps_the_name_of_a_command_but_not_what_followed_it() {
        let mut c = composer("/login sk-not-for-the-history");
        assert_eq!(c.submit(), "/login sk-not-for-the-history");
        c.set("explain /login to me");
        c.submit();
        c.up();
        assert_eq!(c.text, "explain /login to me");
        c.up();
        assert_eq!(c.text, "/login");
    }

    #[test]
    fn a_paste_is_one_edit_with_plain_newlines() {
        let mut c = composer("ab");
        c.cursor = 1;
        c.insert_str("1\r\n2\r3");
        assert_eq!((c.text.as_str(), c.cursor), ("a1\n2\n3b", 6));
    }

    #[test]
    fn slash_prefix_offers_matching_commands() {
        let Completions::Commands(specs) = composer("/mo").completions(&[]) else {
            panic!("expected command completions");
        };
        let names: Vec<_> = specs.iter().map(|s| s.name).collect();
        assert_eq!(names, ["/model", "/mode"]);
        let Completions::Commands(specs) = composer("/mode").completions(&[]) else {
            panic!("expected command completions");
        };
        assert_eq!(specs[0].name, "/mode", "an exact match ranks first");
        assert_eq!(composer("/model x").completions(&[]).len(), 0);
        assert_eq!(composer("/nope").completions(&[]).len(), 0);
    }

    #[test]
    fn mention_offers_files_matching_case_insensitively() {
        let files = files();
        let Completions::Files(paths) = composer("see @SRC").completions(&files) else {
            panic!("expected file completions");
        };
        assert_eq!(paths, ["src/main.rs", "src/lib.rs"]);
        assert_eq!(composer("mail@src").completions(&files).len(), 0);
        assert_eq!(composer("@src done").completions(&files).len(), 0);
    }

    #[test]
    fn completing_a_mention_replaces_only_the_query() {
        let mut c = composer("see @ma and more");
        c.cursor = "see @ma".len();
        c.complete_mention("src/main.rs");
        assert_eq!(c.text, "see @src/main.rs  and more");
        assert_eq!(c.cursor, "see @src/main.rs ".len());
    }
}
