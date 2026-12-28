//! Incremental decoder for `text/event-stream` response bodies.

use crate::http::Http;
use crate::types::LlmError;
use std::collections::VecDeque;

/// Splits a byte stream into the payloads of its `data:` lines.
///
/// Each `data:` line counts as one event. Model APIs put a whole JSON document on a
/// single line, and gateways that re-frame the stream do not reliably keep the blank
/// line that separates events in the specification.
#[derive(Default)]
pub(crate) struct SseDecoder {
    /// Bytes of a line that has not ended yet. Kept raw because a chunk boundary may
    /// fall inside a multi-byte character.
    partial: Vec<u8>,
}

impl SseDecoder {
    /// Appends `chunk` and returns the payloads of every line it completed.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        self.partial.extend_from_slice(chunk);
        let Some(end) = self.partial.iter().rposition(|&byte| byte == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.partial.drain(..=end).collect();
        let lines = complete.split(|&byte| byte == b'\n');
        lines.filter_map(payload).collect()
    }

    /// The payload of a last line that the server did not terminate.
    pub(crate) fn finish(&mut self) -> Option<String> {
        payload(&std::mem::take(&mut self.partial))
    }
}

fn payload(line: &[u8]) -> Option<String> {
    let data = String::from_utf8_lossy(line.strip_prefix(b"data:")?);
    let data = data.trim();
    (!data.is_empty()).then(|| data.to_owned())
}

/// The `data:` payloads of a streaming HTTP response, in order.
pub(crate) struct EventStream<'a> {
    http: &'a Http,
    body: reqwest::Response,
    decoder: SseDecoder,
    ready: VecDeque<String>,
    /// Whether the body has yielded any event so far.
    started: bool,
}

impl<'a> EventStream<'a> {
    pub(crate) fn new(http: &'a Http, body: reqwest::Response) -> Self {
        Self {
            http,
            body,
            decoder: SseDecoder::default(),
            ready: VecDeque::new(),
            started: false,
        }
    }

    pub(crate) async fn next(&mut self) -> Result<Option<String>, LlmError> {
        while self.ready.is_empty() {
            let chunk = self.body.chunk().await;
            let Some(chunk) = chunk.map_err(|e| self.http.transport_error(e))? else {
                self.ready.extend(self.decoder.finish());
                break;
            };
            self.ready.extend(self.decoder.feed(&chunk));
        }
        // No model API answers with an empty stream, but a wrong URL easily does.
        if self.ready.is_empty() && !self.started {
            let hint = "`base_url` may point at something other than the model API";
            let message = format!("the response contained no events; {hint}");
            return Err(LlmError::Parse(message));
        }
        self.started = true;
        Ok(self.ready.pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = concat!(
        ": keep-alive\r\n",
        "event: message\r\n",
        "data: {\"text\":\"Grüße 👋\"}\r\n",
        "\r\n",
        "data:{\"no\":\"space\"}\n",
        "data:\n",
        "id: 7\n",
        "retry: 100\n",
        "data: [DONE]\n",
        "\n",
        "data: unterminated",
    );
    const PAYLOADS: [&str; 4] = [
        "{\"text\":\"Grüße 👋\"}",
        "{\"no\":\"space\"}",
        "[DONE]",
        "unterminated",
    ];

    fn decode<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> Vec<String> {
        let mut decoder = SseDecoder::default();
        let mut payloads = Vec::new();
        for chunk in chunks {
            payloads.extend(decoder.feed(chunk));
        }
        payloads.extend(decoder.finish());
        payloads
    }

    #[test]
    fn decodes_a_stream_delivered_in_one_piece() {
        assert_eq!(decode([STREAM.as_bytes()]), PAYLOADS);
    }

    #[test]
    fn decodes_identically_at_every_chunk_boundary() {
        let bytes = STREAM.as_bytes();
        for split in 0..=bytes.len() {
            let (head, tail) = bytes.split_at(split);
            assert_eq!(decode([head, tail]), PAYLOADS, "split at byte {split}");
        }
    }

    #[test]
    fn decodes_a_stream_delivered_byte_by_byte() {
        assert_eq!(decode(STREAM.as_bytes().chunks(1)), PAYLOADS);
    }

    #[test]
    fn ignores_everything_that_is_not_a_data_line() {
        let noise = b": ping\n\nevent: ping\nretry: 5\n\n".as_slice();
        assert_eq!(decode([noise]), [""; 0]);
    }

    #[test]
    fn replaces_invalid_utf8_instead_of_dropping_the_event() {
        assert_eq!(decode([b"data: a\xFFb\n".as_slice()]), ["a\u{FFFD}b"]);
    }
}
