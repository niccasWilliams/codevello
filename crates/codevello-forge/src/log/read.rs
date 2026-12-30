//! From the bytes of a log to its lines, as GitLab shows them.
//!
//! Terminals overwrite, colour and fold; a runner adds markers for sections and, since 18.7 by
//! default, a time and a stream in front of every line. All that goes, the text stays. What a
//! colour was is kept beside the text, as numbers, and which section a line was written in.

use super::secrets;
use codevello_core::SecretRedactor;
use regex::Regex;
use serde::Serialize;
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
    regex(r"(?:\x1b\[0K)?section_(start|end):(\d+):([\w.\-]+)(?:\[[^\]\r]*\])?(?:\r(?:\x1b\[0K)?)?")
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

/// A colour of a terminal: one of the sixteen every theme names, or one given in full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Colour {
    /// 0 to 7 are black, red, green, yellow, blue, magenta, cyan and white; 8 to 15 the bright ones.
    Named(u8),
    Rgb([u8; 3]),
}

impl Colour {
    /// One of the 256 colours of a terminal.
    fn indexed(index: u8) -> Self {
        const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        match index {
            0..=15 => Self::Named(index),
            16..=231 => {
                let cube = usize::from(index - 16);
                Self::Rgb([LEVELS[cube / 36], LEVELS[cube / 6 % 6], LEVELS[cube % 6]])
            }
            _ => Self::Rgb([8 + 10 * (index - 232); 3]),
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "the way serde asks")]
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// How a terminal would draw a piece of text.
#[allow(clippy::struct_excessive_bools, reason = "independent facts")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<Colour>,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub dim: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
}

impl Style {
    /// Takes in what follows `ESC [` and ends with `m`.
    fn apply(&mut self, codes: &str) {
        let mut codes = codes.split([';', ':']).map(|code| code.parse::<u8>().ok());
        while let Some(code) = codes.next() {
            // A code that is left out or not a number stands for the reset.
            match code.unwrap_or(0) {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.underline = false,
                code @ 30..=37 => self.fg = Some(Colour::Named(code - 30)),
                38 => self.fg = long_colour(&mut codes).or(self.fg),
                39 => self.fg = None,
                code @ 40..=47 => self.bg = Some(Colour::Named(code - 40)),
                48 => self.bg = long_colour(&mut codes).or(self.bg),
                49 => self.bg = None,
                code @ 90..=97 => self.fg = Some(Colour::Named(code - 90 + 8)),
                code @ 100..=107 => self.bg = Some(Colour::Named(code - 100 + 8)),
                _ => {}
            }
        }
    }
}

/// The colour after `38` or `48`: `5;n` is one of 256, `2;r;g;b` is given in full.
fn long_colour(codes: &mut impl Iterator<Item = Option<u8>>) -> Option<Colour> {
    match codes.next()?? {
        5 => Some(Colour::indexed(codes.next()??)),
        2 => Some(Colour::Rgb([
            codes.next()??,
            codes.next()??,
            codes.next()??,
        ])),
        _ => None,
    }
}

/// A piece of a line that is drawn in one way. `from` and `to` count UTF-16 units of the text,
/// as an editor counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Run {
    pub from: usize,
    pub to: usize,
    #[serde(flatten)]
    pub style: Style,
}

/// A section of the log as the runner marks it: one of its own, or one a script opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Marked {
    pub name: String,
    /// The number of its first line, which is its heading.
    pub first: usize,
    /// The number of its last line; `None` while it is still written.
    pub last: Option<usize>,
    pub seconds: Option<u64>,
    started: u64,
}

/// The beginning or the end of a section, with the time the runner gives it.
struct Mark {
    start: bool,
    at: u64,
    name: String,
}

#[derive(Debug, Clone)]
pub(super) struct Line {
    pub text: String,
    /// Counts from 1.
    pub number: usize,
    pub part: Part,
    /// The runner shows the command it is about to run.
    pub command: bool,
    /// How the text was coloured. Empty once the text is no longer what was written.
    pub runs: Vec<Run>,
}

/// One raw line taken apart.
struct Decoded {
    text: String,
    runs: Vec<Run>,
    command: bool,
    /// Goes on with the line before.
    append: bool,
    /// Replaces what the line before showed, because it began with a carriage return.
    overwrite: bool,
    part: Option<Part>,
    marks: Vec<Mark>,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The text of `piece` as a terminal shows it, and the pieces of it that are drawn in a way of
/// their own. `style` is what holds when it begins, and afterwards what holds at its end.
fn painted(piece: &str, style: &mut Style) -> (String, Vec<Run>) {
    let (mut text, mut runs) = (String::new(), Vec::<Run>::new());
    let mut at = 0;
    let mut write = |chunk: &str, style: Style| {
        let from = units(&text);
        text.extend(chunk.chars().filter(|c| *c == '\t' || !c.is_control()));
        let to = units(&text);
        if to == from || style == Style::default() {
            return;
        }
        match runs.last_mut() {
            Some(last) if last.to == from && last.style == style => last.to = to,
            _ => runs.push(Run { from, to, style }),
        }
    };
    for escape in ESCAPE.find_iter(piece) {
        write(&piece[at..escape.start()], *style);
        at = escape.end();
        let code = escape.as_str();
        if let Some(codes) = code
            .strip_prefix("\x1b[")
            .and_then(|code| code.strip_suffix('m'))
        {
            style.apply(codes);
        }
    }
    write(&piece[at..], *style);
    // Blanks at the end are not part of the line, whatever their colour.
    text.truncate(text.trim_end().len());
    let end = units(&text);
    runs.retain_mut(|run| {
        run.to = run.to.min(end);
        run.from < run.to
    });
    (text, runs)
}

/// `style` is how the terminal draws when the line begins, and is moved on to its end.
fn decode(raw: &[u8], style: &mut Style) -> Decoded {
    let raw = String::from_utf8_lossy(raw);
    let mut raw: Cow<str> = raw;
    let mut append = false;
    if let Some(stamp) = STAMP.captures(&raw) {
        append = &stamp[1] == "+";
        let rest = raw[stamp[0].len()..].to_owned();
        raw = Cow::Owned(rest);
    }
    let mut part = None;
    let mut marks = Vec::new();
    for marker in MARKER.captures_iter(&raw) {
        let of_section = Part::of_section(&marker[3]);
        let start = &marker[1] == "start";
        part = if start {
            of_section.or(part)
        } else {
            // What follows a script without a section of its own is no longer the script.
            of_section.map(|_| Part::Closing).or(part)
        };
        marks.push(Mark {
            start,
            at: marker[2].parse().unwrap_or(0),
            name: marker[3].to_owned(),
        });
    }
    let raw = MARKER.replace_all(&raw, "");
    let raw = raw.trim_end_matches('\r');
    // What a terminal would show last: a later part overwrites an earlier one.
    let pieces: Vec<&str> = raw.split('\r').collect();
    let says = |piece: &&str| !ESCAPE.replace_all(piece, "").trim().is_empty();
    let shown_at = pieces.iter().rposition(says);
    let shown = shown_at.map_or("", |at| pieces[at]);
    let shown = STAMP.replace(shown, "");
    let coloured = shown
        .trim_start_matches("\x1b[0;m")
        .trim_start_matches("\x1b[0K");
    let echoed = coloured.starts_with("\x1b[32;1m$ ");
    // A colour that was set in a part nobody sees holds for what comes after it all the same.
    let (mut text, mut runs) = (String::new(), Vec::new());
    for (at, piece) in pieces.iter().enumerate() {
        if Some(at) == shown_at {
            (text, runs) = painted(&shown, style);
        } else {
            painted(piece, style);
        }
    }
    Decoded {
        command: echoed || text.starts_with("$ "),
        part: part.or_else(|| Part::of_heading(&text)),
        overwrite: raw.contains('\r'),
        append,
        text,
        runs,
        marks,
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
    /// How the terminal draws at the end of the last whole line.
    style: Style,
    /// The sections that are not inside another one. Only the last can be open.
    marked: Vec<Marked>,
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
            style: Style::default(),
            marked: Vec::new(),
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

    /// The sections that are not inside another one, in order.
    pub fn marked(&self) -> &[Marked] {
        &self.marked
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
        let line = decode(&self.open, &mut self.style.clone());
        if line.text.is_empty() || line.append {
            return None;
        }
        // It could be the middle of a key.
        let (text, runs) = if self.in_key {
            ("[REDACTED]".into(), Vec::new())
        } else {
            self.kept(&line.text.clone(), line.text, line.runs)
        };
        Some(Line {
            text,
            runs,
            number: self.total + 1,
            part: line.part.unwrap_or(self.part),
            command: line.command,
        })
    }

    /// `text` as it is kept, with its colours if it is still what `written` was.
    fn kept(&self, written: &str, text: String, runs: Vec<Run>) -> (String, Vec<Run>) {
        let text = self.shortened(text);
        let runs = if text == written { runs } else { Vec::new() };
        (text, runs)
    }

    /// Notes where sections begin and end. `next` is the number of the line the marks stand in.
    fn mark(&mut self, marks: Vec<Mark>, next: usize) {
        for mark in marks {
            let open = self.marked.last().filter(|open| open.last.is_none());
            // A section of the runner is never inside another one, whatever was lost before it.
            // One that a script opens inside another is part of that one.
            if mark.start && (open.is_none() || Part::of_section(&mark.name).is_some()) {
                self.close(next - 1, None);
                self.marked.push(Marked {
                    name: mark.name,
                    first: next,
                    last: None,
                    seconds: None,
                    started: mark.at,
                });
            } else if !mark.start && open.is_some_and(|open| open.name == mark.name) {
                self.close(next - 1, Some(mark.at));
            }
        }
    }

    /// Ends the section that is open, if one is.
    fn close(&mut self, last: usize, at: Option<u64>) {
        if let Some(open) = self.marked.last_mut().filter(|open| open.last.is_none()) {
            open.last = Some(last.max(open.first));
            open.seconds = at.map(|at| at.saturating_sub(open.started));
        }
    }

    fn push(&mut self, raw: &[u8]) {
        let mut line = decode(raw, &mut self.style);
        self.part = line.part.unwrap_or(self.part);
        let joins = line.append && self.total > 0;
        self.mark(
            std::mem::take(&mut line.marks),
            self.total + usize::from(!joins),
        );
        let written = line.text.clone();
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
                // Where the colours of the two halves lie is no longer known.
                last.runs.clear();
                return;
            }
        }
        self.total += 1;
        let runs = if text == written {
            line.runs
        } else {
            Vec::new()
        };
        let (text, runs) = self.kept(&text.clone(), text, runs);
        let line = Line {
            text,
            runs,
            number: self.total,
            part: self.part,
            command: line.command,
        };
        let size = line.text.len() + LINE_OVERHEAD + line.runs.len() * size_of::<Run>();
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
            let size = old.text.len() + LINE_OVERHEAD + old.runs.len() * size_of::<Run>();
            self.tail_bytes -= size.min(self.tail_bytes);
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

    fn read(log: &str) -> Reader {
        let mut reader = Reader::new(SecretRedactor::new());
        for piece in log.as_bytes().chunks(5) {
            reader.feed(piece);
        }
        reader
    }

    #[test]
    fn colours_stay_beside_the_text_as_places_in_it() {
        let log = "\x1b[32;1m$ make\x1b[0;m\n\
                   plain \x1b[31mred \x1b[1mbold\x1b[0m end\n\
                   \x1b[38;5;208morange\x1b[0m \x1b[38;2;1;2;3mexact\x1b[0m\n\
                   \x1b[33mheld\nover\x1b[0m\n\
                   \u{e4}\x1b[4m\u{1f600}x\x1b[24m  \n";
        let reader = read(log);
        let lines = reader.lines();
        let shown: Vec<(&str, String)> = lines
            .iter()
            .map(|line| {
                let runs = serde_json::to_string(&line.runs).unwrap();
                (line.text.as_str(), runs)
            })
            .collect();
        let expected = [
            ("$ make", r#"[{"from":0,"to":6,"fg":2,"bold":true}]"#),
            (
                "plain red bold end",
                r#"[{"from":6,"to":10,"fg":1},{"from":10,"to":14,"fg":1,"bold":true}]"#,
            ),
            (
                "orange exact",
                r#"[{"from":0,"to":6,"fg":[255,135,0]},{"from":7,"to":12,"fg":[1,2,3]}]"#,
            ),
            // A colour holds until it is taken back, across lines.
            ("held", r#"[{"from":0,"to":4,"fg":3}]"#),
            ("over", r#"[{"from":0,"to":4,"fg":3}]"#),
            // Places count as an editor counts: the face takes two.
            (
                "\u{e4}\u{1f600}x",
                r#"[{"from":1,"to":4,"underline":true}]"#,
            ),
        ];
        for (shown, (text, runs)) in shown.iter().zip(expected) {
            assert_eq!((shown.0, shown.1.as_str()), (text, runs));
        }
        assert_eq!(shown.len(), expected.len());
    }

    #[test]
    fn sections_of_the_runner_are_kept_with_their_lines_and_how_long_they_took() {
        let log = "Running with gitlab-runner\n\
                   \x1b[0Ksection_start:100:prepare_executor\r\x1b[0K\x1b[36;1mPreparing\x1b[0;m\n\
                   Using image\n\
                   \x1b[0Ksection_end:103:prepare_executor\r\x1b[0K\x1b[0Ksection_start:103:step_script\r\x1b[0K\x1b[36;1mExecuting\x1b[0;m\n\
                   $ make\n\
                   \x1b[0Ksection_start:104:mine[collapsed=true]\r\x1b[0KMy own part\n\
                   inside\n\
                   \x1b[0Ksection_end:105:mine\r\x1b[0K\n\
                   still the script\n";
        let reader = read(log);
        let told: Vec<_> = reader
            .marked()
            .iter()
            .map(|one| (one.name.as_str(), one.first, one.last, one.seconds))
            .collect();
        // What a script opens inside the script is part of it, and the script is still going on.
        assert_eq!(
            told,
            [
                ("prepare_executor", 2, Some(3), Some(3)),
                ("step_script", 4, None, None)
            ]
        );
        assert_eq!(reader.total(), 9);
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
