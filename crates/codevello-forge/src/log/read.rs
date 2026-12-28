//! From the bytes of a log to its lines, as GitLab shows them.
//!
//! Terminals overwrite, colour and fold; a runner adds markers for sections and, since 18.7 by
//! default, a time and a stream in front of every line. All that goes, the text stays.

use super::secrets;
use codevello_core::SecretRedactor;
use regex::Regex;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::LazyLock;

/// Of a very long log the beginning and the end are kept.
const MAX_HEAD_BYTES: usize = 2 * 1024 * 1024;
const MAX_TAIL_BYTES: usize = 6 * 1024 * 1024;
/// A line that never ends, such as a progress bar.
const MAX_RAW_LINE: usize = 256 * 1024;
/// More of a line helps nobody; its beginning and end say most.
const MAX_LINE_CHARS: usize = 1_500;
const LINE_END_CHARS: usize = 400;
/// What a line costs besides its text.
const LINE_OVERHEAD: usize = 64;

static STAMP: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?\x00*Z [0-9a-fA-F]{2}[OE]([+ ]|$)")
});
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?:\x1b\[0K)?section_(start|end):\d+:([\w.\-]+)(?:\[[^\]\r]*\])?(?:\r(?:\x1b\[0K)?)?")
});
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)?|[()][0-9A-B]|[@-Z\\^_=>78])")
});
static KEY_START: LazyLock<Regex> =
    LazyLock::new(|| regex(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----"));
static KEY_END: LazyLock<Regex> =
    LazyLock::new(|| regex(r"-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----"));

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

/// What the runner was doing when a line was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    /// Getting the image, the sources, the cache and artifacts.
    Setup,
    Script,
    AfterScript,
    /// Uploading and cleaning up.
    Closing,
}

impl Part {
    /// Sections of the runner. Those a script opens itself belong to where they are.
    fn of_section(name: &str) -> Option<Self> {
        match name {
            "resolve_secrets" | "prepare_executor" | "prepare_script" | "get_sources"
            | "restore_cache" | "download_artifacts" => Some(Self::Setup),
            "step_script" | "build_script" | "user_script" | "release" => Some(Self::Script),
            "after_script" => Some(Self::AfterScript),
            "archive_cache"
            | "archive_cache_on_failure"
            | "upload_artifacts_on_success"
            | "upload_artifacts_on_failure"
            | "cleanup_file_variables" => Some(Self::Closing),
            _ => None,
        }
    }

    /// The headings above them, for a log whose markers were lost.
    fn of_heading(text: &str) -> Option<Self> {
        let heads = [
            ("Preparing the \"", Self::Setup),
            ("Executing \"step_script\"", Self::Script),
            ("Executing \"build_script\"", Self::Script),
            ("Running after_script", Self::AfterScript),
            ("Uploading artifacts for ", Self::Closing),
            ("Cleaning up project directory", Self::Closing),
        ];
        let mut found = heads.iter().filter(|(head, _)| text.starts_with(head));
        found.next().map(|(_, part)| *part)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Line {
    pub text: String,
    /// Counts from 1.
    pub number: usize,
    pub part: Part,
    /// The runner shows the command it is about to run.
    pub command: bool,
}

/// One raw line taken apart.
struct Decoded {
    text: String,
    command: bool,
    /// Goes on with the line before.
    append: bool,
    /// Replaces what the line before showed, because it began with a carriage return.
    overwrite: bool,
    part: Option<Part>,
}

fn decode(raw: &[u8]) -> Decoded {
    let raw = String::from_utf8_lossy(raw);
    let mut raw: Cow<str> = raw;
    let mut append = false;
    if let Some(stamp) = STAMP.captures(&raw) {
        append = &stamp[1] == "+";
        let rest = raw[stamp[0].len()..].to_owned();
        raw = Cow::Owned(rest);
    }
    let mut part = None;
    for marker in MARKER.captures_iter(&raw) {
        let of_section = Part::of_section(&marker[2]);
        part = match &marker[1] {
            "start" => of_section.or(part),
            // What follows a script without a section of its own is no longer the script.
            _ => of_section.map(|_| Part::Closing).or(part),
        };
    }
    let raw = MARKER.replace_all(&raw, "");
    let raw = raw.trim_end_matches('\r');
    // What a terminal would show last: a later part overwrites an earlier one.
    let mut parts = raw.split('\r').rev();
    let shown = parts.find(|part| !ESCAPE.replace_all(part, "").trim().is_empty());
    let shown = shown.unwrap_or_default();
    let shown = STAMP.replace(shown, "");
    let coloured = shown
        .trim_start_matches("\x1b[0;m")
        .trim_start_matches("\x1b[0K");
    let echoed = coloured.starts_with("\x1b[32;1m$ ");
    let text: String = ESCAPE
        .replace_all(&shown, "")
        .chars()
        .filter(|c| *c == '\t' || !c.is_control())
        .collect();
    let text = text.trim_end().to_owned();
    Decoded {
        command: echoed || text.starts_with("$ "),
        part: part.or_else(|| Part::of_heading(&text)),
        overwrite: raw.contains('\r'),
        append,
        text,
    }
}

#[allow(clippy::struct_excessive_bools, reason = "independent facts")]
pub(super) struct Reader {
    redactor: SecretRedactor,
    head: Vec<Line>,
    tail: VecDeque<Line>,
    head_bytes: usize,
    tail_bytes: usize,
    total: usize,
    part: Part,
    /// Inside a private key that covers several lines.
    in_key: bool,
    /// The line that has not ended yet.
    open: Vec<u8>,
    /// The rest of the open line is left out.
    skipping: bool,
    bytes: u64,
    dropped: bool,
    done: bool,
}

impl Reader {
    pub fn new(redactor: SecretRedactor) -> Self {
        Self {
            redactor,
            head: Vec::new(),
            tail: VecDeque::new(),
            head_bytes: 0,
            tail_bytes: 0,
            total: 0,
            part: Part::Setup,
            in_key: false,
            open: Vec::new(),
            skipping: false,
            bytes: 0,
            dropped: false,
            done: false,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.bytes += bytes.len() as u64;
        let mut pieces = bytes.split(|&byte| byte == b'\n').peekable();
        while let Some(piece) = pieces.next() {
            self.extend_open(piece);
            if pieces.peek().is_some() {
                let raw = std::mem::take(&mut self.open);
                self.skipping = false;
                self.push(&raw);
            }
        }
    }

    fn extend_open(&mut self, piece: &[u8]) {
        if !self.skipping {
            self.open.extend_from_slice(piece);
        }
        if self.open.len() <= MAX_RAW_LINE {
            return;
        }
        // Of a bar that is drawn over and over only the last state counts.
        match self.open.iter().rposition(|&byte| byte == b'\r') {
            Some(at) if self.open.len() - at < MAX_RAW_LINE / 2 => {
                self.open.drain(..at);
            }
            _ => {
                self.open.truncate(MAX_RAW_LINE);
                self.skipping = true;
            }
        }
    }

    /// No more comes: the log has ended.
    pub fn finish(&mut self) {
        let raw = std::mem::take(&mut self.open);
        if !raw.is_empty() {
            self.push(&raw);
        }
        self.done = true;
    }

    /// Stops before the end of the log.
    pub fn cut(&mut self) {
        self.dropped = true;
        self.finish();
    }

    pub fn is_final(&self) -> bool {
        self.done
    }

    pub fn is_whole(&self) -> bool {
        !self.dropped
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn total(&self) -> usize {
        self.total + usize::from(self.open_line().is_some())
    }

    /// All lines that are kept, in order. Between the beginning and the end some may be missing.
    pub fn lines(&self) -> Vec<Cow<'_, Line>> {
        let kept = self.head.iter().chain(&self.tail).map(Cow::Borrowed);
        kept.chain(self.open_line().map(Cow::Owned)).collect()
    }

    /// The last line while it is still being written. An empty rest is no line.
    fn open_line(&self) -> Option<Line> {
        if self.open.is_empty() {
            return None;
        }
        let line = decode(&self.open);
        (!line.text.is_empty() && !line.append).then(|| Line {
            // It could be the middle of a key.
            text: if self.in_key {
                "[REDACTED]".into()
            } else {
                self.shortened(line.text)
            },
            number: self.total + 1,
            part: line.part.unwrap_or(self.part),
            command: line.command,
        })
    }

    fn push(&mut self, raw: &[u8]) {
        let line = decode(raw);
        self.part = line.part.unwrap_or(self.part);
        let text = self.without_key(line.text);
        if line.append {
            let last = self.tail.back_mut().or(self.head.last_mut());
            if let Some(last) = last {
                if line.overwrite {
                    last.text = text;
                } else if last.text.len() < MAX_RAW_LINE {
                    last.text.push_str(&text);
                }
                last.text = shortened(&self.redactor, std::mem::take(&mut last.text));
                return;
            }
        }
        self.total += 1;
        let line = Line {
            text: self.shortened(text),
            number: self.total,
            part: self.part,
            command: line.command,
        };
        let size = line.text.len() + LINE_OVERHEAD;
        if self.tail.is_empty() && self.head_bytes + size <= MAX_HEAD_BYTES {
            self.head_bytes += size;
            self.head.push(line);
            return;
        }
        self.tail_bytes += size;
        self.tail.push_back(line);
        while self.tail_bytes > MAX_TAIL_BYTES {
            let Some(old) = self.tail.pop_front() else {
                break;
            };
            self.tail_bytes -= (old.text.len() + LINE_OVERHEAD).min(self.tail_bytes);
            self.dropped = true;
        }
    }

    fn shortened(&self, text: String) -> String {
        shortened(&self.redactor, text)
    }

    /// Hides the lines of a private key. A key whose end is missing ends with the first line that
    /// cannot be part of one, so that it does not swallow the error after it.
    fn without_key(&mut self, text: String) -> String {
        const HIDDEN: &str = "[REDACTED]";
        if let Some(start) = KEY_START.find(&text) {
            let end = KEY_END.find(&text);
            self.in_key = end.is_none();
            let after = end.map_or("", |end| &text[end.end().max(start.end())..]);
            return format!("{}{HIDDEN}{after}", &text[..start.start()]);
        }
        if !self.in_key {
            return text;
        }
        let ends = KEY_END.is_match(&text);
        let inside = |c: char| c.is_ascii_alphanumeric() || "+/= ".contains(c);
        let header = text.contains("Proc-Type:") || text.contains("DEK-Info:");
        let word = text.trim();
        let part_of_key = word.chars().all(inside) && !word.trim_end().contains(' ');
        if ends || header || part_of_key {
            self.in_key = !ends;
            return HIDDEN.to_owned();
        }
        self.in_key = false;
        text
    }
}

/// Cuts the middle out of a very long line. Redacts first, so that no half of a secret is left.
fn shortened(redactor: &SecretRedactor, text: String) -> String {
    if text.len() <= MAX_LINE_CHARS || text.chars().count() <= MAX_LINE_CHARS {
        return text;
    }
    let text = secrets::clean(redactor, &text);
    let count = text.chars().count();
    if count <= MAX_LINE_CHARS {
        return text;
    }
    let start: String = text.chars().take(MAX_LINE_CHARS - LINE_END_CHARS).collect();
    let end: String = text.chars().skip(count - LINE_END_CHARS).collect();
    format!("{start} [...] {end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(log: &str) -> Vec<String> {
        let mut reader = Reader::new(SecretRedactor::new());
        // In small pieces, as a network delivers them.
        for piece in log.as_bytes().chunks(7) {
            reader.feed(piece);
        }
        let lines = reader.lines();
        lines.iter().map(|line| line.text.clone()).collect()
    }

    #[test]
    fn colours_carriage_returns_and_markers_go() {
        let log = "\x1b[0Ksection_start:1560896352:prepare_script\r\x1b[0K\x1b[0K\x1b[36;1mPreparing environment\x1b[0;m\r\n\
                   10%\r20%\r100% done\x1b[K\r\n\
                   \x1b[32;1m$ make\x1b[0;m\n\
                   \x1b]8;;https://example.com\x07link\x1b]8;;\x07\n\
                   last";
        assert_eq!(
            texts(log),
            [
                "Preparing environment",
                "100% done",
                "$ make",
                "link",
                "last"
            ]
        );
    }

    #[test]
    fn times_of_newer_runners_go_and_parts_of_a_line_are_joined() {
        let log = "2026-03-01T10:00:00.000001Z 00O \x1b[32;1m$ make\x1b[0;m\n\
                   2026-03-01T10:00:00.000002Z 01O Compiling\n\
                   2026-03-01T10:00:00.000003Z 01O+ the rest\n\
                   2026-03-01T10:00:00.000004Z 01E error: no\n\
                   2026-03-01T10:00:00Z is a time of the program itself\n";
        assert_eq!(
            texts(log),
            [
                "$ make",
                "Compiling the rest",
                "error: no",
                "2026-03-01T10:00:00Z is a time of the program itself"
            ]
        );
    }

    #[test]
    fn a_private_key_is_hidden_whole_and_hides_nothing_else() {
        let begin = ["-----BEGIN RSA ", "PRIVATE KEY-----"].concat();
        let end = ["-----END RSA ", "PRIVATE KEY-----"].concat();
        let log =
            format!("a\n{begin}\nMIIEow\nIBAAKC==\n{end}\nb\n{begin}\nMIIEow\nerror: it broke\n");
        let hidden = "[REDACTED]";
        assert_eq!(
            texts(&log),
            [
                "a",
                hidden,
                hidden,
                hidden,
                hidden,
                "b",
                hidden,
                hidden,
                "error: it broke"
            ]
        );
    }

    #[test]
    fn a_very_long_log_keeps_its_ends_and_its_numbers() {
        let mut reader = Reader::new(SecretRedactor::new());
        let count = 120_000;
        for number in 1..=count {
            reader.feed(format!("line {number} {}\n", "x".repeat(100)).as_bytes());
        }
        let lines = reader.lines();
        assert!(!reader.is_whole());
        assert_eq!(reader.total(), count);
        assert!(lines.len() < count);
        for line in [&lines[0], &lines[lines.len() - 1]] {
            assert!(line.text.starts_with(&format!("line {} ", line.number)));
        }
    }

    #[test]
    fn a_line_without_an_end_takes_no_more_than_its_share() {
        let mut reader = Reader::new(SecretRedactor::new());
        for step in 0..200_000 {
            reader.feed(format!("\rdownloading {step}").as_bytes());
        }
        assert!(reader.open.len() <= MAX_RAW_LINE);
        reader.feed(b"\n");
        reader.feed(&vec![b'y'; 3 * MAX_RAW_LINE]);
        reader.feed(b"\nnext\n");
        let lines = reader.lines();
        assert_eq!(lines[0].text, "downloading 199999");
        assert!(lines[1].text.chars().count() < MAX_LINE_CHARS + 10);
        assert_eq!(lines[2].text, "next");
    }
}
