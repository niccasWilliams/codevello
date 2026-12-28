//! What a running command has printed so far: bounded in memory, readable at any moment and
//! never handed out with a secret in it.

use codevello_core::SecretRedactor;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Longest output a finished command reports.
pub(crate) const MAX_OUTPUT_CHARS: usize = 16_000;
/// Bytes kept from the start and from the end of each output stream while the command runs.
/// A character takes at most four bytes, so either end alone can fill the final output.
const CAPTURED_END_BYTES: usize = MAX_OUTPUT_CHARS * 4;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Stream {
    Stdout,
    Stderr,
}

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

    /// Everything printed so far without secrets, cut in the middle to `max_chars`. The end of
    /// a stream that is still open may be half a secret and is held back until it is not.
    pub fn text(&self, max_chars: usize) -> String {
        let [stdout, stderr] = {
            let streams = self.streams();
            [&streams[0], &streams[1]].map(|stream| (stream.to_text(), stream.ended))
        };
        let shown = |(text, ended): (String, bool)| {
            if ended {
                self.redactor.redact(&text)
            } else {
                self.redactor.redact_unfinished(&text)
            }
        };
        let (mut text, stderr) = (shown(stdout), shown(stderr));
        if !stderr.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str("[stderr]\n");
            text.push_str(&stderr);
        }
        truncate_middle(&text, max_chars).into_owned()
    }

    /// Reads `source` to its end. Whoever holds the other side of the pipe is never stalled
    /// by a full one, and never killed for writing to a closed one, even after [`Self::stop`].
    pub(crate) async fn read(self, stream: Stream, source: Option<impl AsyncRead + Unpin>) {
        let mut chunk = vec![0u8; 8 * 1024];
        if let Some(mut source) = source {
            while let Ok(read @ 1..) = source.read(&mut chunk).await {
                self.streams()[stream as usize].push(&chunk[..read]);
            }
        }
        self.streams()[stream as usize].ended = true;
    }

    /// Keeps nothing of what is printed from now on.
    pub(crate) fn stop(&self) {
        for stream in self.streams().iter_mut() {
            stream.stopped = true;
        }
    }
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
            output.streams()[Stream::Stdout as usize].push(&[*byte]);
            let shown = output.text(MAX_OUTPUT_CHARS);
            let expected = "über token [REDACTED]\ndone";
            assert!(expected.starts_with(&shown), "{shown}");
        }
        assert_eq!(output.text(MAX_OUTPUT_CHARS), "über token [REDACTED]\n");

        output.streams()[Stream::Stdout as usize].ended = true;
        assert_eq!(output.text(MAX_OUTPUT_CHARS), "über token [REDACTED]\ndone");
    }
}
