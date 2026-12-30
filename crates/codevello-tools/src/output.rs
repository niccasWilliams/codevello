//! What a running command has printed so far: bounded in memory, readable at any moment and
//! never handed out with a secret in it.

use crate::noise::{condensed, without_escapes};
use codevello_core::SecretRedactor;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Longest output a finished command reports.
pub(crate) const MAX_OUTPUT_CHARS: usize = 16_000;
/// Stands between what a command printed on its two streams.
pub(crate) const STDERR: &str = "[stderr]\n";
/// Bytes kept from the start and from the end of each output stream while the command runs.
/// A character takes at most four bytes, so either end alone can fill the final output.
const CAPTURED_END_BYTES: usize = MAX_OUTPUT_CHARS * 4;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Stream {
    Stdout,
    Stderr,
}

/// How much of each stream somebody has seen, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Seen([usize; 2]);

/// The output of one command. Clones share it: one side fills it, the other reads along.
#[derive(Clone)]
pub struct CommandOutput {
    redactor: SecretRedactor,
    streams: Arc<Mutex<[Captured; 2]>>,
}

impl CommandOutput {
    pub fn new(redactor: SecretRedactor) -> Self {
        Self {
            redactor,
            streams: Arc::default(),
        }
    }

    fn streams(&self) -> MutexGuard<'_, [Captured; 2]> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes printed so far, which tells whether there is anything new to show.
    pub fn bytes(&self) -> usize {
        self.streams().iter().map(Captured::bytes).sum()
    }

    /// Everything printed so far without secrets and without what is only for the eye, cut in the
    /// middle to `max_chars`. The end of a stream that is still open may be half a secret and is
    /// held back until it is not.
    pub fn text(&self, max_chars: usize) -> String {
        let streams = {
            let streams = self.streams();
            [&streams[0], &streams[1]].map(|stream| (stream.to_text(), stream.ended))
        };
        let shown = streams.map(|(text, ended)| self.shown(&text, ended));
        truncate_middle(&condensed(&joined(shown)), max_chars).into_owned()
    }

    fn shown(&self, text: &str, ended: bool) -> String {
        // First, or a colour in the middle of a secret would hide it from the redactor.
        let text = without_escapes(text, ended);
        if ended {
            self.redactor.redact(&text)
        } else {
            self.redactor.redact_unfinished(&text)
        }
    }

    /// Like [`Self::text`], but only what came after `seen`, and how far that goes.
    pub(crate) fn since(&self, seen: Seen, max_chars: usize) -> (String, Seen) {
        let (kept, now) = {
            let streams = self.streams();
            let kept = [&streams[0], &streams[1]].map(|s| (s.latest(), s.bytes(), s.ended));
            let now = Seen([kept[0].1, kept[1].1]);
            (kept, now)
        };
        let mut news = [String::new(), String::new()];
        for (at, (bytes, total, ended)) in kept.into_iter().enumerate() {
            let start = total - bytes.len();
            let known = seen.0[at].saturating_sub(start).min(bytes.len());
            // Both are cleaned from the same beginning on: cut first, a secret that lies across
            // the cut would show in part. What was held back the last time is new.
            let before = self.shown(&String::from_utf8_lossy(&bytes[..known]), false);
            let all = self.shown(&String::from_utf8_lossy(&bytes), ended);
            let known = if known == 0 { 0 } else { before.len() };
            let new = all.get(known..).unwrap_or(&all);
            if start > seen.0[at] && !new.is_empty() {
                let missed = start - seen.0[at];
                news[at] = format!("… {missed} bytes omitted …\n");
            }
            news[at].push_str(new);
        }
        (
            truncate_middle(&condensed(&joined(news)), max_chars).into_owned(),
            now,
        )
    }

    /// The last line with something on it, of the stream that printed last.
    pub(crate) fn last_line(&self, max_chars: usize) -> Option<String> {
        let (bytes, ended) = {
            let streams = self.streams();
            let stream = streams.iter().max_by_key(|stream| stream.turn)?;
            (stream.latest(), stream.ended)
        };
        let text = self.shown(&String::from_utf8_lossy(&bytes), ended);
        let mut lines = text.rsplit(['\n', '\r']).map(plain);
        let line = lines.find(|line| !line.trim().is_empty())?;
        Some(line.trim().chars().take(max_chars).collect())
    }

    /// Reads `source` to its end. Whoever holds the other side of the pipe is never stalled
    /// by a full one, and never killed for writing to a closed one, even after [`Self::stop`].
    pub(crate) async fn read(self, stream: Stream, source: Option<impl AsyncRead + Unpin>) {
        let mut chunk = vec![0u8; 8 * 1024];
        if let Some(mut source) = source {
            while let Ok(read @ 1..) = source.read(&mut chunk).await {
                self.push(stream, &chunk[..read]);
            }
        }
        self.streams()[stream as usize].ended = true;
    }

    fn push(&self, stream: Stream, chunk: &[u8]) {
        let mut streams = self.streams();
        let turn = streams.iter().map(|stream| stream.turn).max();
        let stream = &mut streams[stream as usize];
        stream.push(chunk);
        stream.turn = turn.unwrap_or(0) + 1;
    }

    /// Adds what the program itself has to say in place of a command that never ran.
    pub(crate) fn say(&self, text: &str) {
        self.streams()[Stream::Stdout as usize].stopped = false;
        self.push(Stream::Stdout, text.as_bytes());
    }

    /// Keeps nothing of what is printed from now on.
    pub(crate) fn stop(&self) {
        for stream in self.streams().iter_mut() {
            stream.stopped = true;
        }
    }
}

fn joined([mut text, stderr]: [String; 2]) -> String {
    if !stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(STDERR);
        text.push_str(&stderr);
    }
    text
}

/// A line without what would move the cursor.
fn plain(line: &str) -> String {
    let shown = line.chars().filter(|c| *c == '\t' || !c.is_control());
    shown.collect()
}

/// The two ends of a stream: a command that prints without limit must not take the memory of
/// the machine with it.
#[derive(Default)]
struct Captured {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    dropped: usize,
    /// Nothing can follow any more.
    ended: bool,
    /// What follows is of no interest.
    stopped: bool,
    /// Counts what was printed on both streams, to tell which came last.
    turn: u64,
}

impl Captured {
    fn bytes(&self) -> usize {
        self.head.len() + self.tail.len() + self.dropped
    }

    fn push(&mut self, chunk: &[u8]) {
        if self.stopped {
            return;
        }
        let room = CAPTURED_END_BYTES - self.head.len();
        let (start, rest) = chunk.split_at(room.min(chunk.len()));
        self.head.extend_from_slice(start);
        self.tail.extend(rest);
        let excess = self.tail.len().saturating_sub(CAPTURED_END_BYTES);
        self.tail.drain(..excess);
        self.dropped += excess;
    }

    /// The longest part without a gap that reaches to the end.
    fn latest(&self) -> Vec<u8> {
        let head: &[u8] = if self.dropped == 0 { &self.head } else { &[] };
        // Behind a gap it starts with a whole line, not with the second half of a secret.
        let cut = if self.dropped == 0 {
            0
        } else {
            self.tail
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(0, |at| at + 1)
        };
        head.iter()
            .chain(self.tail.iter().skip(cut))
            .copied()
            .collect()
    }

    fn to_text(&self) -> String {
        let mut bytes = self.head.clone();
        if self.dropped > 0 {
            bytes.extend_from_slice(format!("\n… {} bytes omitted …\n", self.dropped).as_bytes());
        }
        bytes.extend(&self.tail);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Keeps the start and the end of `text` when it exceeds `max_chars`. A quarter comes from
/// the start: failures usually show at the end.
pub fn truncate_middle(text: &str, max_chars: usize) -> Cow<'_, str> {
    let total = text.chars().count();
    if total <= max_chars {
        return Cow::Borrowed(text);
    }
    let head = max_chars / 4;
    let byte_at = |chars: usize| {
        text.char_indices()
            .nth(chars)
            .map_or(text.len(), |(i, _)| i)
    };
    let (head_end, tail_start) = (byte_at(head), byte_at(total - (max_chars - head)));
    Cow::Owned(format!(
        "{}\n… {} characters omitted …\n{}",
        &text[..head_end],
        total - max_chars,
        &text[tail_start..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_keeps_its_start_and_end() {
        let text = format!("start{}end", "ä".repeat(MAX_OUTPUT_CHARS));
        let truncated = truncate_middle(&text, MAX_OUTPUT_CHARS);

        assert!(truncated.starts_with("startä"));
        assert!(truncated.ends_with("äend"));
        assert!(truncated.contains("… 8 characters omitted …"));
        assert_eq!(truncate_middle("short", MAX_OUTPUT_CHARS), "short");
    }

    #[test]
    fn a_stream_without_end_is_kept_by_its_two_ends() {
        let mut kept = Captured::default();
        kept.push(b"start ");
        for _ in 0..CAPTURED_END_BYTES {
            kept.push(b"filler ");
        }
        kept.push(b" end");

        assert!(kept.head.len() + kept.tail.len() <= 2 * CAPTURED_END_BYTES);
        assert_eq!(kept.bytes(), 6 + 7 * CAPTURED_END_BYTES + 4);
        let text = kept.to_text();
        assert!(text.starts_with("start filler") && text.ends_with("filler  end"));
        assert!(text.contains(" bytes omitted …"));
    }

    #[test]
    fn a_secret_that_arrives_in_pieces_is_never_shown_in_part() {
        // Assembled here so that no secret scanner takes the sample for a real key.
        let key = ["ghp_", "abcdefghijkl", "mnopqrstuvwx"].concat();
        let printed = format!("über token {key}\ndone");
        let output = CommandOutput::new(SecretRedactor::new());

        for byte in printed.as_bytes() {
            output.push(Stream::Stdout, &[*byte]);
            let shown = output.text(MAX_OUTPUT_CHARS);
            let expected = "über token [REDACTED]\ndone";
            assert!(expected.starts_with(&shown), "{shown}");
        }
        assert_eq!(output.text(MAX_OUTPUT_CHARS), "über token [REDACTED]\n");

        output.streams()[Stream::Stdout as usize].ended = true;
        assert_eq!(output.text(MAX_OUTPUT_CHARS), "über token [REDACTED]\ndone");
    }

    #[test]
    fn a_coloured_secret_is_hidden_and_a_failure_between_many_passed_tests_is_not_cut_away() {
        let key = ["ghp_", "abcdefghijkl", "\u{1b}[0m", "mnopqrstuvwx"].concat();
        let passed = |from: usize| -> String {
            let tests = from..from + 1_000;
            let lines = tests.map(|n| format!("test case_{n} ... \u{1b}[32mok\u{1b}[0m\n"));
            lines.collect()
        };
        let printed = format!("{key}\n{}test bad ... FAILED\n{}", passed(0), passed(1_000));
        assert!(printed.len() > 3 * MAX_OUTPUT_CHARS);
        let output = CommandOutput::new(SecretRedactor::new());
        output.push(Stream::Stdout, printed.as_bytes());
        output.streams()[Stream::Stdout as usize].ended = true;

        let told = output.text(MAX_OUTPUT_CHARS);
        assert!(told.starts_with("[REDACTED]\n["), "{told}");
        assert!(told.contains("\ntest bad ... FAILED\n"), "{told}");
        assert!(told.ends_with("test case_1999 ... ok\n"), "{told}");
        assert!(told.len() < 1_000, "{told}");
        assert_eq!(output.since(Seen::default(), MAX_OUTPUT_CHARS).0, told);
    }

    #[test]
    fn what_is_new_adds_up_to_everything_and_never_shows_a_secret() {
        let key = ["ghp_", "abcdefghijkl", "mnopqrstuvwx"].concat();
        let printed = format!("\u{1b}[1müber\u{1b}[0m token {key}\nnext line\ndone");
        let expected = "über token [REDACTED]\nnext line\ndone";
        for step in 1..printed.len() {
            let output = CommandOutput::new(SecretRedactor::new());
            let (mut seen, mut told) = (Seen::default(), String::new());
            for chunk in printed.as_bytes().chunks(step) {
                output.push(Stream::Stdout, chunk);
                let (news, now) = output.since(seen, MAX_OUTPUT_CHARS);
                told.push_str(&news);
                seen = now;
            }
            output.streams()[Stream::Stdout as usize].ended = true;
            told.push_str(&output.since(seen, MAX_OUTPUT_CHARS).0);
            assert_eq!(told, expected, "in steps of {step}");
        }
    }

    #[test]
    fn what_was_missed_is_counted_and_both_streams_are_followed() {
        let output = CommandOutput::new(SecretRedactor::new());
        output.push(Stream::Stdout, b"one\n");
        output.push(Stream::Stderr, b"careful\n");
        let (news, seen) = output.since(Seen::default(), 1_000);
        assert_eq!(news, "one\n[stderr]\ncareful\n");
        assert_eq!(output.since(seen, 1_000).0, "");
        assert_eq!(output.last_line(100).as_deref(), Some("careful"));

        for _ in 0..CAPTURED_END_BYTES {
            output.push(Stream::Stdout, b"filler\n");
        }
        output.push(Stream::Stdout, b"\x1b[32m two \x1b[0m\r\n\n");
        let (news, _) = output.since(seen, 1_000);
        assert!(news.starts_with("… ") && news.contains(" bytes omitted …"));
        assert!(!news.contains("one") && news.contains(" two "), "{news}");
        assert_eq!(output.last_line(100).as_deref(), Some("two"));
        assert_eq!(output.last_line(2).as_deref(), Some("tw"));
    }
}
