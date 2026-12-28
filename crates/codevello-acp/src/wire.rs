//! Lines of bounded length from the editor, and lines to it.

use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// The largest message accepted from, or sent to, the editor. A prompt may carry the text of
/// a few attached files; without a limit one endless line would exhaust the memory.
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

const READ_CHUNK: usize = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Message(Vec<u8>),
    /// A line longer than [`MAX_MESSAGE_BYTES`], dropped up to its line break.
    TooLong,
}

/// Splits the input into lines without ever holding more than one message and a chunk.
pub(crate) struct FrameReader<R> {
    input: R,
    held: Vec<u8>,
    /// Bytes of `held` already known to contain no line break.
    searched: usize,
    /// Inside a line that was too long: everything up to its end is dropped.
    discarding: bool,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub(crate) fn new(input: R) -> Self {
        Self {
            input,
            held: Vec::new(),
            searched: 0,
            discarding: false,
        }
    }

    /// The next line without its line break; `None` once the input has ended. What the
    /// editor wrote last without ending the line was never a message and is dropped.
    pub(crate) async fn next(&mut self) -> io::Result<Option<Frame>> {
        loop {
            if let Some(frame) = self.take_line() {
                return Ok(Some(frame));
            }
            if self.input.read_buf(&mut self.held).await? == 0 {
                return Ok(None);
            }
        }
    }

    fn take_line(&mut self) -> Option<Frame> {
        let unsearched = self.held.get(self.searched..).unwrap_or_default();
        let Some(offset) = unsearched.iter().position(|&byte| byte == b'\n') else {
            if self.held.len() > MAX_MESSAGE_BYTES || self.discarding {
                self.held = Vec::new();
                self.discarding = true;
            }
            self.searched = self.held.len();
            self.held.reserve(READ_CHUNK);
            return None;
        };
        let end = self.searched + offset;
        let mut line: Vec<u8> = self.held.drain(..=end).collect();
        self.searched = 0;
        if std::mem::take(&mut self.discarding) || line.len() > MAX_MESSAGE_BYTES {
            return Some(Frame::TooLong);
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Some(Frame::Message(line))
    }
}

/// Writes each message as one line. Ends when every sender is gone or the editor stopped
/// reading; nothing else in the process may write to the same output.
pub(crate) async fn write_lines<W: AsyncWrite + Unpin>(
    mut output: W,
    mut messages: mpsc::Receiver<String>,
) {
    while let Some(mut message) = messages.recv().await {
        message.push('\n');
        let written = output.write_all(message.as_bytes()).await;
        if written.is_err() || output.flush().await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn frames(chunks: &[&[u8]]) -> Vec<Frame> {
        let (mut editor, agent) = tokio::io::duplex(64);
        let chunks: Vec<Vec<u8>> = chunks.iter().map(|chunk| chunk.to_vec()).collect();
        let writing = tokio::spawn(async move {
            for chunk in chunks {
                editor.write_all(&chunk).await.unwrap();
            }
        });
        let mut reader = FrameReader::new(agent);
        let mut read = Vec::new();
        while let Some(frame) = reader.next().await.unwrap() {
            read.push(frame);
        }
        writing.await.unwrap();
        read
    }

    fn message(text: &str) -> Frame {
        Frame::Message(text.as_bytes().to_vec())
    }

    #[tokio::test]
    async fn lines_are_split_wherever_the_chunks_end_and_lose_their_line_break() {
        let read = frames(&[b"{\"a\":1}\n{\"b\"", b":2}\r\n\n{\"unfinished\"", b":3}"]).await;

        assert_eq!(
            read,
            [message("{\"a\":1}"), message("{\"b\":2}"), message("")]
        );
    }

    #[tokio::test]
    async fn a_line_that_is_too_long_is_dropped_and_the_next_one_is_read() {
        let long = vec![b'x'; MAX_MESSAGE_BYTES + 1];

        let read = frames(&[&long, &long, b"\n{\"next\":true}\n"]).await;

        assert_eq!(read, [Frame::TooLong, message("{\"next\":true}")]);
    }

    #[tokio::test]
    async fn every_message_is_written_as_one_line() {
        let (agent, mut editor) = tokio::io::duplex(64);
        let (sender, messages) = mpsc::channel(4);
        let writing = tokio::spawn(write_lines(agent, messages));
        sender.send("{\"a\":1}".to_owned()).await.unwrap();
        sender.send("{\"b\":2}".to_owned()).await.unwrap();
        drop(sender);
        writing.await.unwrap();

        let mut written = String::new();
        editor.read_to_string(&mut written).await.unwrap();

        assert_eq!(written, "{\"a\":1}\n{\"b\":2}\n");
    }
}
