//! Finds the text an edit replaces, and says what is close when it is not there.
//!
//! Only an exact match is ever replaced. The one thing that may differ is how lines end,
//! because a model writes `\n` whatever the file uses.

use codevello_core::REDACTED;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

/// Matches of an ambiguous text that are listed by line.
const MAX_LISTED_MATCHES: usize = 10;
/// Lines of the wanted text that are compared, and lines of the file that are shown.
const MAX_COMPARED_LINES: usize = 60;
const MAX_SHOWN_LINES: usize = 12;
const MAX_SHOWN_CHARS: usize = 300;
/// Share of the words two lines must have in common, in percent, to be called similar.
const MIN_SIMILAR_PERCENT: usize = 50;
/// A shorter replacement is found in most files by chance.
const MIN_TELLING_CHARS: usize = 12;

/// A text with `\n` line ends that still knows where each byte was.
pub(crate) struct Lines {
    text: String,
    /// Where in `text` the `\n` stand that had a `\r` in front.
    crlf: Vec<usize>,
}

/// What looking for a text came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The bytes of the original it takes up.
    Once(Range<usize>),
    /// The lines it starts in, the first few of them, and how often it is there.
    Often(Vec<usize>, usize),
    Never,
}

impl Lines {
    pub fn of(original: &str) -> Self {
        let mut lines = Self {
            text: String::with_capacity(original.len()),
            crlf: Vec::new(),
        };
        let mut parts = original.split("\r\n");
        lines.text.push_str(parts.next().unwrap_or_default());
        for part in parts {
            lines.crlf.push(lines.text.len());
            lines.text.push('\n');
            lines.text.push_str(part);
        }
        lines
    }

    pub fn find(&self, wanted: &str) -> Found {
        let wanted = wanted.replace("\r\n", "\n");
        if wanted.is_empty() {
            return Found::Never;
        }
        let mut starts = self.text.match_indices(&wanted).map(|(at, _)| at);
        let first: Vec<usize> = starts.by_ref().take(MAX_LISTED_MATCHES).collect();
        let count = first.len() + starts.count();
        match (first.first(), count) {
            (Some(&at), 1) => Found::Once(self.original(at)..self.original(at + wanted.len())),
            (Some(_), _) => {
                let lines = first.iter().map(|&at| self.line_of(at));
                Found::Often(lines.collect(), count)
            }
            (None, _) => Found::Never,
        }
    }

    fn original(&self, at: usize) -> usize {
        at + self.crlf.partition_point(|&end| end < at)
    }

    fn line_of(&self, at: usize) -> usize {
        self.text[..at].matches('\n').count() + 1
    }

    /// Whether new lines in this file end with `\r\n`.
    pub fn mostly_crlf(&self) -> bool {
        self.crlf.len() * 2 > self.text.matches('\n').count()
    }

    /// Tells a model why `wanted` is not here and what is, so that its next try can match.
    pub fn explain_missing(&self, wanted: &str, replacement: &str) -> String {
        let wanted = wanted.replace("\r\n", "\n");
        if wanted.is_empty() {
            return "It is empty: name the text to replace, or use `write_file`.".to_owned();
        }
        if has_line_numbers(&wanted) {
            return "It starts with the line numbers `read_file` puts in front; leave them out."
                .to_owned();
        }
        // The closest lines would be shown with the value hidden, and be copied again.
        let mut hidden = wanted.lines().filter(|line| line.contains(REDACTED));
        if hidden.any(|line| !self.text.contains(line.trim())) {
            return format!(
                "`{REDACTED}` is not in the file: it is what a hidden value looks like to you. \
                 Leave that line out of `old_text` and `new_text`, and change the lines around it."
            );
        }
        let mut hint = self
            .already_there(replacement)
            .map_or_else(String::new, |line| {
                format!("`new_text` is already there, in line {line}: this change may be done. ")
            });
        let Some(place) = self.closest(&wanted) else {
            hint.push_str("Nothing in the file resembles it; read the file again.");
            return hint;
        };
        let lines: Vec<&str> = self.text.lines().collect();
        let shown = place.lines.start..place.lines.end.min(place.lines.start + MAX_SHOWN_LINES);
        let _ = write!(
            hint,
            "Closest are lines {}-{}{}:",
            place.lines.start + 1,
            place.lines.end,
            place.difference
        );
        for index in shown {
            let line: String = lines[index].chars().take(MAX_SHOWN_CHARS).collect();
            let _ = write!(hint, "\n{}\t{line}", index + 1);
        }
        hint.push_str("\nCopy `old_text` from there, without the line numbers.");
        hint
    }

    fn already_there(&self, replacement: &str) -> Option<usize> {
        let replacement = replacement.replace("\r\n", "\n");
        let telling = replacement.trim().chars().count() >= MIN_TELLING_CHARS;
        let at = telling.then(|| self.text.find(&replacement)).flatten()?;
        Some(self.line_of(at))
    }

    fn closest(&self, wanted: &str) -> Option<Place> {
        let wanted: Vec<&str> = wanted.trim_matches('\n').lines().collect();
        let wanted = &wanted[..wanted.len().min(MAX_COMPARED_LINES)];
        let file: Vec<&str> = self.text.lines().collect();
        let window = |start: usize| start..(start + wanted.len()).min(file.len());

        // The place where most lines are the same but for spacing and typography.
        let keys = |lines: &[&str]| -> Vec<Option<u64>> { lines.iter().map(|l| key(l)).collect() };
        let (wanted_keys, file_keys) = (keys(wanted), keys(&file));
        let needed = wanted_keys.iter().flatten().count();
        let same = |start: usize| {
            let pairs = file_keys[start..].iter().zip(&wanted_keys);
            pairs.filter(|(a, b)| a.is_some() && a == b).count()
        };
        // `rev`, because `max_by_key` keeps the last of equals and the first is wanted.
        let best = (0..file.len()).rev().max_by_key(|&start| same(start))?;
        let score = same(best);
        if score > 0 {
            let spacing_only = || {
                let pairs = file[window(best)].iter().zip(wanted);
                pairs.into_iter().all(|(a, b)| words(a).eq(words(b)))
            };
            let difference = match score {
                _ if score < needed => "",
                _ if spacing_only() => ", where only spaces, tabs or blank lines differ",
                _ => ", where only quotes, dashes or other special characters differ",
            };
            return Some(Place {
                lines: window(best),
                difference,
            });
        }

        // Otherwise a line that shares most words with the longest one.
        let (offset, longest) = (wanted.iter().enumerate()).max_by_key(|(_, line)| line.len())?;
        let similar = |line: &str| similarity(line, longest);
        let best = (0..file.len()).rev().max_by_key(|&at| similar(file[at]))?;
        (similar(file[best]) >= MIN_SIMILAR_PERCENT).then(|| Place {
            lines: window(best.saturating_sub(offset)),
            difference: "",
        })
    }
}

struct Place {
    lines: Range<usize>,
    difference: &'static str,
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split_whitespace()
}

/// What a line comes down to without spacing and typography; `None` for a blank one.
fn key(line: &str) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    let mut any = false;
    for c in line.chars().filter(|c| !c.is_whitespace()) {
        any = true;
        plain(c).hash(&mut hasher);
    }
    any.then(|| hasher.finish())
}

/// The ASCII character a model tends to write for a typographic one, or the reverse.
fn plain(c: char) -> char {
    match c {
        '\u{2018}'..='\u{201b}' => '\'',
        '\u{201c}'..='\u{201f}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        other => other,
    }
}

/// Words two lines have in common, in percent of the longer one.
fn similarity(line: &str, wanted: &str) -> usize {
    let split = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (mut line, wanted) = (split(line), split(wanted));
    let longer = line.len().max(wanted.len());
    let mut common: usize = 0;
    for word in &wanted {
        if let Some(at) = line.iter().position(|other| other == word) {
            line.swap_remove(at);
            common += 1;
        }
    }
    (common * 100).checked_div(longer).unwrap_or(0)
}

/// Whether every line starts like one `read_file` returned: a number and a tab or a bar.
fn has_line_numbers(text: &str) -> bool {
    let numbered = |line: &str| {
        let line = line.trim_start();
        let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
        rest.len() < line.len() && (rest.starts_with('\t') || rest.starts_with(" | "))
    };
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    lines.next().is_some_and(numbered) && lines.all(numbered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_is_found_across_any_mix_of_line_ends() {
        // (file, wanted, what is replaced)
        let cases = [
            ("a\r\nb\r\nc", "a\nb", Some("a\r\nb")),
            ("a\nb\r\nc\n", "a\nb\nc", Some("a\nb\r\nc")),
            ("a\r\nb\nc", "\nb\n", Some("\r\nb\n")),
            ("a\nb\n", "a\r\nb", Some("a\nb")),
            ("ä\r\nö\r\nü", "ö\nü", Some("ö\r\nü")),
            ("a\r\nb", "b", Some("b")),
            ("a\r\nb", "a", Some("a")),
            ("a b", "a  b", None),
            ("a", "", None),
        ];
        for (file, wanted, replaced) in cases {
            let found = match Lines::of(file).find(wanted) {
                Found::Once(range) => Some(&file[range]),
                Found::Never => None,
                Found::Often(..) => panic!("{file:?}: {wanted:?} is there more than once"),
            };
            assert_eq!(found, replaced, "{file:?}: {wanted:?}");
        }
    }

    #[test]
    fn several_matches_are_listed_by_line() {
        let found = Lines::of("x\r\ny\r\nx\r\n").find("x");
        assert_eq!(found, Found::Often(vec![1, 3], 2));
        let many = "x\n".repeat(30);
        let Found::Often(lines, 30) = Lines::of(&many).find("x") else {
            panic!("expected 30 matches");
        };
        assert_eq!(lines.len(), MAX_LISTED_MATCHES);
    }

    #[test]
    fn a_missing_text_is_explained_with_what_is_there_instead() {
        let file = "fn one() {\n    let name = \"a\";\n}\n\nfn two() {\n\tlet total = 1;\n}\n// don\u{2019}t\n";
        // (wanted, replacement, what the hint says)
        let cases = [
            (
                "fn two() {\n  let total = 1;",
                "z",
                "lines 5-6, where only spaces",
            ),
            ("// don't", "z", "lines 8-8, where only quotes"),
            (
                "fn two() {\n    let sum = 1;",
                "z",
                "lines 5-6:\n5\tfn two() {\n6\t\tlet total = 1;",
            ),
            ("let name = \"b\";", "z", "lines 2-2:\n2\t    let name"),
            ("1\tfn one() {", "z", "line numbers"),
            ("    1 | fn one() {", "z", "line numbers"),
            (
                "something else entirely",
                "z",
                "Nothing in the file resembles it",
            ),
            (
                "let total = 0;",
                "let total = 1;",
                "already there, in line 6",
            ),
            ("", "z", "It is empty"),
        ];
        for (wanted, replacement, says) in cases {
            let hint = Lines::of(file).explain_missing(wanted, replacement);
            assert!(hint.contains(says), "{wanted:?}: {hint}");
        }
    }

    #[test]
    fn a_hint_stays_short() {
        let file = format!("start\n{}", format!("{}\n", "word ".repeat(500)).repeat(50));
        let hint = Lines::of(&file).explain_missing(&file.replace("start", "begin"), "");
        assert!(hint.len() < 5_000, "{} bytes", hint.len());
    }
}
