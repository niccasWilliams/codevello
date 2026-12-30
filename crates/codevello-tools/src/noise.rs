//! What a command prints for the eye of somebody who watches it: colours, bars that are drawn
//! again and again, a line for every test that passed. In a conversation every request would
//! carry it along.

use crate::output::STDERR;
use std::borrow::Cow;

const ESCAPE: char = '\u{1b}';
/// Fewer lines without news are not worth a note in their place.
const MIN_RUN_LINES: usize = 5;

/// `text` without the sequences that colour it or move the cursor. While more may follow, one that
/// is not complete yet is held back with everything behind it.
pub(crate) fn without_escapes(text: &str, ended: bool) -> Cow<'_, str> {
    let Some(mut at) = text.find(ESCAPE) else {
        return Cow::Borrowed(text);
    };
    let (mut kept, mut rest) = (String::with_capacity(text.len()), text);
    loop {
        kept.push_str(&rest[..at]);
        rest = &rest[at..];
        match sequence(rest) {
            Some(length) => rest = &rest[length..],
            None if ended => rest = &rest[ESCAPE.len_utf8()..],
            None => break,
        }
        let Some(next) = rest.find(ESCAPE) else {
            kept.push_str(rest);
            break;
        };
        at = next;
    }
    Cow::Owned(kept)
}

/// The bytes of the sequence `text` starts with, `None` if its end is missing. One that is none
/// counts with its first character, so that nothing readable goes with it.
fn sequence(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().skip(1);
    let (_, kind) = chars.next()?;
    match kind {
        '[' => {
            let (at, end) = chars.find(|(_, c)| !(' '..='?').contains(c))?;
            Some(if ('@'..='~').contains(&end) {
                at + 1
            } else {
                1
            })
        }
        // A title or a link, up to a bell or `ESC \`.
        ']' => {
            let (at, end) = chars.find(|(_, c)| ['\u{7}', ESCAPE, '\n'].contains(c))?;
            match end {
                '\u{7}' => Some(at + 1),
                '\n' => Some(1),
                _ if text[at..].starts_with("\u{1b}\\") => Some(at + 2),
                _ if text.len() == at + 1 => None,
                _ => Some(1),
            }
        }
        '(' | ')' => chars.next().map(|(at, c)| at + c.len_utf8()),
        ' '..='~' => Some(2),
        _ => Some(1),
    }
}

/// `text` without the earlier states of a line that was drawn over, and with a note in place of
/// many lines in a row that only say that all is well. What failed is never among them.
pub(crate) fn condensed(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut run = Run::default();
    for line in text.split_inclusive('\n') {
        let line = last_drawn(line);
        if is_no_news(&line, !run.lines.is_empty()) {
            run.lines.push(line);
        } else {
            run.end(&mut kept, line == STDERR);
            kept.push_str(&line);
        }
    }
    run.end(&mut kept, true);
    kept
}

/// Lines in a row that are no news.
#[derive(Default)]
struct Run<'a> {
    lines: Vec<Cow<'a, str>>,
    /// A note has said what is missing and how to get it.
    explained: bool,
}

impl Run<'_> {
    /// Writes the lines to `kept`, or a note about them. Where a stream ends, the last one says
    /// how far a command came that was stopped.
    fn end(&mut self, kept: &mut String, at_the_end: bool) {
        let told = |line: &Cow<str>| !line.trim().is_empty();
        let last = self.lines.iter().rposition(told).filter(|_| at_the_end);
        let left_out = last.unwrap_or(self.lines.len());
        if left_out > MIN_RUN_LINES {
            self.lines.drain(..left_out);
            let note = if std::mem::replace(&mut self.explained, true) {
                format!("[{left_out} more such lines left out]\n")
            } else {
                format!(
                    "[{left_out} lines of passed tests or progress left out; send the output to \
                     a file to read them]\n"
                )
            };
            kept.push_str(&note);
        }
        kept.extend(self.lines.drain(..));
    }
}

/// Whether a line only says that a test passed or that work goes on. Some are no news only if one
/// `follows` such a line.
fn is_no_news(line: &str, follows: bool) -> bool {
    let line = line.trim();
    if line.is_empty() {
        return follows;
    }
    let starts = |starts: &[&str]| starts.iter().any(|start| line.starts_with(start));
    let numbered = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
    // Rust, where a crate without tests has a result as well; pytest -v; Go; Node, Jest, Vitest.
    let passed = line.starts_with("test ") && line.ends_with(" ... ok")
        || line.strip_prefix("running ").is_some_and(numbered) && line.contains(" test")
        // With some filtered out it is news: the filter may have met none.
        || line.starts_with("test result: ok. 0 passed; 0 failed; 0 ignored;")
            && line.contains(" 0 filtered out")
        || line
            .split_once(" PASSED")
            .is_some_and(|(test, rest)| test.contains("::") && is_share(rest))
        || starts(&["=== RUN ", "=== PAUSE ", "=== CONT ", "--- PASS: "])
        || starts(&["✓ ", "✔ ", "√ "]);
    // The Test Anything Protocol, where one that is skipped is `ok` too.
    let tap = line.strip_prefix("ok ").is_some_and(numbered) && !line.contains(" # ")
        || line.starts_with("# Subtest: ")
        || follows && (["---", "..."].contains(&line) || starts(&["duration_ms: ", "type: '"]));
    let mut words = line.split(' ');
    // Cargo; Terraform.
    let builds = matches!(
        words.next(),
        Some("Compiling" | "Checking" | "Downloaded" | "Fresh")
    ) && words
        .nth(1)
        .and_then(|v| v.strip_prefix('v'))
        .is_some_and(numbered)
        || line.starts_with("Running ") && line.contains(".rs (") && line.ends_with(')')
        || line.starts_with("Doc-tests ");
    let waits = line.contains(": Refreshing state... [id=")
        || line.contains(": Still ") && line.ends_with(" elapsed]");
    passed || tap || builds || waits
}

/// Nothing, or how much is done, as in ` [ 45%]`.
fn is_share(text: &str) -> bool {
    text.chars()
        .all(|c| " [%]".contains(c) || c.is_ascii_digit())
}

/// A line without its states before the last, where they differ in numbers and bars only. Others
/// stay: they may be lines of their own that end in an unusual way.
fn last_drawn(line: &str) -> Cow<'_, str> {
    let text = line.trim_end_matches(['\n', '\r']);
    if !text.contains('\r') {
        return Cow::Borrowed(line);
    }
    let says = |state: &str| -> String {
        let said = state.chars().filter(|c| c.is_alphabetic() || *c == '%');
        said.collect()
    };
    let states: Vec<(&str, String)> = text.split('\r').map(|s| (s, says(s))).collect();
    let mut kept = Vec::new();
    for (at, (state, said)) in states.iter().enumerate() {
        let next = states.get(at + 1).map(|(_, said)| said);
        if said.is_empty() || next != Some(said) {
            kept.push(*state);
        }
    }
    Cow::Owned(kept.join("\r") + &line[text.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_and_nothing_readable_goes_with_them() {
        let cases = [
            ("\u{1b}[32m+\u{1b}[0m bucket\u{1b}[K", "+ bucket"),
            (
                "\u{1b}]0;title\u{7}a\u{1b}]8;;https://x\u{1b}\\link",
                "alink",
            ),
            ("\u{1b}(Bplain \u{1b}=x", "plain x"),
            // Broken ones.
            ("\u{1b}]no end\nnext", "]no end\nnext"),
            ("\u{1b}[3ünext", "[3ünext"),
            ("\u{1b}ünext", "ünext"),
            ("end\u{1b}[3", "end[3"),
        ];
        for (printed, expected) in cases {
            assert_eq!(without_escapes(printed, true), expected, "{printed:?}");
        }
    }

    #[test]
    fn a_sequence_in_pieces_is_held_back_until_it_is_whole() {
        let printed = "a\u{1b}[1;32mb\u{1b}]0;t\u{1b}\\c\u{1b}(Bd";
        for (end, _) in printed.char_indices() {
            let shown = without_escapes(&printed[..end], false);
            assert!("abcd".starts_with(&*shown), "{shown:?}");
        }
    }

    #[test]
    fn a_bar_that_is_drawn_again_stays_in_its_last_state() {
        let cases = [
            (
                "\r 1% of 9M\r 50% of 9M\r100% of 9M\nnext\n",
                "\r100% of 9M\nnext\n",
            ),
            // What says something else, and what is only a strange end of a line.
            (
                "error: no space\r 9% done\r10% done",
                "error: no space\r10% done",
            ),
            ("1\r2\r3", "1\r2\r3"),
            ("12\r\n12\r\n", "12\r\n12\r\n"),
        ];
        for (printed, expected) in cases {
            assert_eq!(condensed(printed), expected, "{printed:?}");
        }
    }

    #[test]
    fn passed_tests_become_a_note_and_failures_stay() {
        let formats: [fn(usize) -> String; 9] = [
            |n| format!("test a::case_{n} ... ok\n"),
            |n| format!("tests/test_a.py::test_{n} PASSED [ {n}%]\n"),
            |n| format!("=== RUN   Test{n}\n--- PASS: Test{n} (0.00s)\n"),
            |n| format!("  ✓ case {n} (2 ms)\n"),
            |n| format!("# Subtest: {n}\nok {n} - {n}\n  ---\n  duration_ms: 1\n  ...\n"),
            |n| format!("   Compiling dep-{n} v1.0.{n}\n"),
            |n| format!("     Running tests/t{n}.rs (target/debug/deps/t{n})\n"),
            |_| {
                "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 filtered out\n\n".into()
            },
            |n| format!("aws_x.a: Still creating... [{n}0s elapsed]\n"),
        ];
        for format in formats {
            let many: String = (0..40).map(format).collect();
            let failure = "test a::broken ... FAILED\nnot ok 7 - b\n  ---\n  error: 'x'\n  ...\n";
            let shown = condensed(&format!("{many}{failure}{many}error: 1 failed\n{many}"));
            let count = many.lines().count();
            let told = shown.split_once(failure).unwrap();
            assert!(
                told.0.starts_with(&format!("[{count} lines of ")),
                "{shown}"
            );
            let after = format!("[{count} more such lines left out]\nerror: 1 failed\n[");
            assert!(told.1.starts_with(&after), "{shown}");
            let last = many.trim_end().lines().last().unwrap();
            assert!(shown.trim_end().ends_with(last), "{shown}");
        }
    }

    #[test]
    fn a_stopped_command_shows_how_far_it_came_on_both_streams() {
        let many = "test t8 ... ok\n".repeat(9);
        let shown = condensed(&format!("{many}{STDERR}{many}"));
        assert_eq!(shown.matches("\ntest t8 ... ok\n").count(), 2, "{shown}");
    }

    #[test]
    fn few_lines_and_those_that_tell_something_stay() {
        let few = "test a ... ok\n".repeat(MIN_RUN_LINES);
        assert_eq!(condensed(&few), few);
        for line in [
            "ok 3 - later # SKIP no network\n",
            "test a ... ignored\n",
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out\n",
            "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured\n",
            "src/a.rs:3: test ok\n",
            "The upload PASSED 3 checks\n",
            "Compiling is slow\n",
            "---\n",
        ] {
            let many = line.repeat(40);
            assert_eq!(condensed(&many), many);
        }
    }
}
