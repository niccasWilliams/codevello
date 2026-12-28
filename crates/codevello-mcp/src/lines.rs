//! Splitting an untrusted byte stream into lines of bounded length.

use crate::transport::McpError;

/// The largest message accepted from a server. Tool results of a few megabytes
/// are legitimate; without a limit one endless line would exhaust the memory.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

pub fn too_large() -> McpError {
    let limit = MAX_MESSAGE_BYTES / (1024 * 1024);
    McpError::Protocol(format!(
        "the server sent a message of more than {limit} MiB"
    ))
}

/// Collects chunks and hands out the complete lines among them.
#[derive(Default)]
pub struct LineBuffer {
    bytes: Vec<u8>,
    /// Bytes already known to hold no line break, so that a long line that
    /// arrives in many chunks is not searched from the start each time.
    searched: usize,
}

impl LineBuffer {
    pub fn extend(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
    }

    /// The next complete line, or `None` when more input is needed.
    pub fn next_line(&mut self) -> Result<Option<Vec<u8>>, McpError> {
        let unsearched = &self.bytes[self.searched..];
        if let Some(offset) = unsearched.iter().position(|&byte| byte == b'\n') {
            let end = self.searched + offset;
            self.searched = 0;
            return Ok(Some(self.bytes.drain(..=end).collect()));
        }
        if self.bytes.len() > MAX_MESSAGE_BYTES {
            *self = Self::default();
            return Err(too_large());
        }
        self.searched = self.bytes.len();
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_split_wherever_the_chunks_end() {
        let mut buffer = LineBuffer::default();
        let mut lines = Vec::new();
        for chunk in ["one\ntw", "o", "\n\nthr", "ee\nrest"] {
            buffer.extend(chunk.as_bytes());
            while let Some(line) = buffer.next_line().unwrap() {
                lines.push(String::from_utf8(line).unwrap());
            }
        }
        assert_eq!(lines, ["one\n", "two\n", "\n", "three\n"]);
    }

    #[test]
    fn an_endless_line_is_refused_and_its_memory_released() {
        let mut buffer = LineBuffer::default();
        buffer.extend(&vec![b'x'; MAX_MESSAGE_BYTES]);
        assert!(buffer.next_line().unwrap().is_none());

        buffer.extend(b"x");

        assert!(buffer.next_line().is_err());
        assert_eq!(buffer.bytes.capacity(), 0);
    }
}
