//! What a file or a pasted piece of data is, and how much of a text goes along.

use crate::META_PREFIX;
use codevello_agent::MAX_HANDED_OVER_BYTES;
use codevello_core::{image, ImageFormat, SecretRedactor};
use codevello_forge::log::{self, Facts, JobLog};
use codevello_forge::RunState;
use serde_json::{json, Value};
use std::fmt::Write as _;

/// Up to this length a text goes along whole. The agent reads the rest by itself, if it may.
pub(crate) const MAX_TEXT_CHARS: usize = 48_000;
/// All texts of a prompt together.
pub(crate) const MAX_PROMPT_CHARS: usize = 200_000;
/// Less than this says too little about a text to be worth sending.
const MIN_TEXT_CHARS: usize = 1_000;
/// How much of a file is looked at to tell text from other data.
const SAMPLE_BYTES: usize = 64 * 1024;

const PDF: &str = "PDF files cannot be read yet. Copy the text you need into the message, or \
    attach a picture of the page";
const OFFICE: &str = "Office files cannot be read yet. Save it as text, CSV or Markdown, or copy \
    what you need into the message";
const ARCHIVE: &str = "archives cannot be read. Unpack it and attach the files you need";
const OTHER_IMAGE: &str = "models do not take images of this format. Save it as PNG, JPEG, WebP \
    or GIF";
const BINARY: &str = "it is neither text nor an image, so there is nothing to show the model";

/// What a prompt may carry, with the limits an editor can keep to before it sends anything.
pub(crate) fn capabilities() -> Value {
    let formats = [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Webp,
        ImageFormat::Gif,
    ];
    json!({
        "image": true,
        "audio": false,
        "embeddedContext": true,
        "_meta": {
            format!("{META_PREFIX}images"): {
                "mimeTypes": formats.map(ImageFormat::media_type),
                "maxCount": image::MAX_IMAGES,
                "maxBytes": image::MAX_IMAGE_BYTES,
                "maxTotalBytes": image::MAX_MESSAGE_IMAGE_BYTES,
                "maxSide": image::MAX_IMAGE_SIDE,
                "suggestedSide": image::SUGGESTED_IMAGE_SIDE,
            },
            format!("{META_PREFIX}files"): {
                "maxBytes": MAX_HANDED_OVER_BYTES,
                "maxChars": MAX_TEXT_CHARS,
                "maxTotalChars": MAX_PROMPT_CHARS,
            },
        },
    })
}

/// What bytes hold, whatever their name or the claimed type says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Image,
    Text(String),
    /// Nothing a model gets to see, and what the user can do instead.
    Unreadable(&'static str),
}

impl Content {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        if ImageFormat::of(bytes).is_some() {
            return Self::Image;
        }
        if let Some(why) = unreadable(bytes) {
            return Self::Unreadable(why);
        }
        text(bytes).map_or(Self::Unreadable(BINARY), Self::Text)
    }
}

fn unreadable(bytes: &[u8]) -> Option<&'static str> {
    // Zip files name what they contain in clear; the parts of an Office file are always there.
    let contains = |name: &[u8]| {
        let sample = &bytes[..bytes.len().min(SAMPLE_BYTES)];
        sample.windows(name.len()).any(|part| part == name)
    };
    let starts = |marks: &[&[u8]]| marks.iter().any(|mark| bytes.starts_with(mark));
    if starts(&[b"%PDF-"]) {
        Some(PDF)
    } else if starts(&[b"\xD0\xCF\x11\xE0"]) {
        Some(OFFICE)
    } else if starts(&[b"PK\x03\x04"]) {
        let office: [&[u8]; 3] = [b"[Content_Types].xml", b"_rels/", b"opendocument"];
        let is_office = office.iter().any(|name| contains(name));
        Some(if is_office { OFFICE } else { ARCHIVE })
    } else if starts(&[b"\x1F\x8B", b"7z\xBC\xAF", b"Rar!", b"\xFD7zXZ", b"BZh"]) {
        Some(ARCHIVE)
    } else if starts(&[b"BM", b"II*\0", b"MM\0*"]) && bytes.contains(&0)
        || bytes.get(4..8) == Some(b"ftyp")
    {
        Some(OTHER_IMAGE)
    } else {
        None
    }
}

/// UTF-8, UTF-16 with its mark as Windows writes it, or else Latin-1, as many spreadsheets
/// still export; `None` for anything with the bytes of other data in it.
fn text(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| unit(*pair))
            .collect();
        String::from_utf16(&units).ok()
    };
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return utf16(rest, u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.contains(&0) {
        return None;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    // Colours of a terminal, form feeds and the like occur in logs; these occur in data.
    let is_data = |byte: &&u8| matches!(byte, 1..=6 | 14..=26 | 28..=31 | 0x7F..=0x9F);
    let odd = bytes.iter().filter(is_data).count();
    (odd * 100 <= bytes.len()).then(|| bytes.iter().map(|byte| char::from(*byte)).collect())
}

/// A text as it goes to the model.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fitted {
    pub text: String,
    /// What was left out, in a sentence for the user.
    pub cut: Option<String>,
}

/// Where a text comes from, for the note on how to read on in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    pub name: &'a str,
    /// The number of its first line.
    pub first_line: usize,
    /// The agent may read the file by itself.
    pub readable: bool,
}

/// Shortens a text to `room` characters: a log to what matters in it, any other to its first
/// lines. The model is told which lines it sees. `None` if there is too little room.
pub(crate) fn fit(source: Source, text: String, room: usize) -> Option<Fitted> {
    let room = room.min(MAX_TEXT_CHARS);
    if text.len() <= room || text.chars().count() <= room {
        return Some(Fitted { text, cut: None });
    }
    if room < MIN_TEXT_CHARS {
        return None;
    }
    let (total, shown, body) = if is_log(source.name) {
        reduced_log(source, &text, room)
    } else {
        first_lines(source, &text, room)
    };
    let more = if source.readable {
        "Read other lines with read_file and its start_line."
    } else {
        "You cannot read the rest yourself: ask the user to attach the lines you need."
    };
    Some(Fitted {
        text: format!("[Shortened: the text has {total} lines. {shown} {more}]\n{body}"),
        cut: Some(format!("it has {total} lines. {shown}")),
    })
}

fn is_log(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.split('.').skip(1).any(|part| part == "log")
}

fn first_lines(source: Source, text: &str, room: usize) -> (usize, String, String) {
    let total = text.lines().count();
    let mut left = room;
    let mut end = 0;
    let mut lines = 0;
    for line in text.split_inclusive('\n') {
        let length = line.chars().count();
        if length > left {
            break;
        }
        (left, end, lines) = (left - length, end + line.len(), lines + 1);
    }
    if lines == 0 {
        // One endless line, as in JSON written for machines.
        let body: String = text.chars().take(room).collect();
        let at = source.first_line;
        let shown = format!("Only the first {room} characters of line {at} are included.");
        return (total, shown, body);
    }
    let (from, to) = (source.first_line, source.first_line + lines - 1);
    let shown = format!("Lines {from} to {to} are included.");
    (total, shown, text[..end].to_owned())
}

fn reduced_log(source: Source, text: &str, room: usize) -> (usize, String, String) {
    // What a file says about itself goes in place of what a server knows about its job.
    let facts = Facts {
        state: RunState::Failed,
        failure: None,
        tags: Vec::new(),
    };
    let reduced = log::reduce(0, text.as_bytes(), &facts, &SecretRedactor::new());
    let (lines, body) = sections(&reduced, source.first_line, room);
    let shown =
        format!("{lines} of them are included: errors with what surrounds them, and the end.");
    (reduced.total_lines, shown, body)
}

fn sections(log: &JobLog, first_line: usize, room: usize) -> (usize, String) {
    let mut body = String::new();
    let mut left = room;
    let mut included = 0;
    for section in &log.sections {
        let from = first_line + section.first_line - 1;
        let _ = writeln!(body, "[{}, from line {from}]", section.title);
        for line in &section.lines {
            let length = line.chars().count() + 1;
            if length > left {
                return (included, body);
            }
            left -= length;
            included += 1;
            body.push_str(line);
            body.push('\n');
        }
    }
    (included, body)
}

/// The lines `first` to `last` of a text, counted from 1.
pub(crate) fn lines_of(text: &str, first: usize, last: usize) -> String {
    let lines = text.split_inclusive('\n').skip(first.max(1) - 1);
    lines.take(last.saturating_sub(first) + 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_counts_and_not_a_name() {
        let text = |text: &str| Content::Text(text.to_owned());
        // (bytes, what they are)
        let cases: [(&[u8], Content); 15] = [
            (b"GIF89a\x08\0\x08\0", Content::Image),
            (b"<svg xmlns=\"x\"/>", text("<svg xmlns=\"x\"/>")),
            (b"a;b\r\n1;2\r\n", text("a;b\r\n1;2\r\n")),
            (b"\xEF\xBB\xBFa,b", text("a,b")),
            (b"\xFF\xFEa\0\n\0", text("a\n")),
            (b"\xFE\xFF\0a\0\n", text("a\n")),
            (b"Stra\xDFe;1\n", text("Straße;1\n")),
            (b"", text("")),
            (b"%PDF-1.7\n", Content::Unreadable(PDF)),
            (
                b"PK\x03\x04..[Content_Types].xml",
                Content::Unreadable(OFFICE),
            ),
            (b"PK\x03\x04..readme.txt", Content::Unreadable(ARCHIVE)),
            (b"\xD0\xCF\x11\xE0", Content::Unreadable(OFFICE)),
            (b"\0\0\0\x18ftypheic", Content::Unreadable(OTHER_IMAGE)),
            (b"\x7FELF\x02\x01\0", Content::Unreadable(BINARY)),
            (b"\x01\x02\x03\xFF\xFE\x90", Content::Unreadable(BINARY)),
        ];
        for (bytes, content) in cases {
            assert_eq!(Content::of(bytes), content, "{bytes:?}");
        }
    }

    fn source(name: &str, readable: bool) -> Source<'_> {
        Source {
            name,
            first_line: 1,
            readable,
        }
    }

    #[test]
    fn a_text_that_fits_stays_as_it_is_and_a_longer_one_names_its_lines() {
        let whole = fit(source("a.csv", true), "a\nb\n".into(), 9_000).unwrap();
        assert_eq!((whole.text.as_str(), whole.cut), ("a\nb\n", None));

        let long = "0123456789abcde\n".repeat(1_000);
        let selection = Source {
            first_line: 101,
            ..source("a.csv", true)
        };
        let cut = fit(selection, long.clone(), 1_600).unwrap();
        let said = "the text has 1000 lines. Lines 101 to 200 are included.";
        assert!(cut
            .text
            .starts_with(&format!("[Shortened: {said} Read other lines")));
        assert_eq!(cut.text.lines().count(), 101);
        assert!(cut.cut.unwrap().contains("Lines 101 to 200"));

        let outside = fit(source("a.csv", false), long.clone(), 1_600).unwrap();
        assert!(outside.text.contains("ask the user"), "{}", outside.text);
        assert_eq!(fit(source("a.csv", true), long, 500), None);

        let endless = "ß".repeat(100_000);
        let cut = fit(source("a.json", true), endless, usize::MAX).unwrap();
        assert!(cut.text.contains("first 48000 characters of line 1"));
    }

    #[test]
    fn a_long_log_is_reduced_to_what_matters() {
        let mut log = String::new();
        for n in 1..=20_000 {
            if n == 7_000 {
                log.push_str("Error: the widget is missing\n");
            }
            let _ = writeln!(log, "step {n} went well");
        }
        for name in ["build.log", "server.log.1"] {
            let fitted = fit(source(name, false), log.clone(), MAX_TEXT_CHARS).unwrap();
            assert!(fitted.text.len() < 20_000, "{}", fitted.text.len());
            assert!(fitted.text.contains("the text has 20001 lines"));
            assert!(fitted.text.contains("Error: the widget is missing"));
            assert!(fitted.text.contains("step 20000 went well"));
        }
    }

    #[test]
    fn a_range_of_lines_is_taken_from_a_text() {
        let text = "a\nb\nc";
        let cases = [
            ((1, 1), "a\n"),
            ((2, 9), "b\nc"),
            ((0, 1), "a\nb\n"),
            ((7, 9), ""),
        ];
        for ((first, last), lines) in cases {
            assert_eq!(lines_of(text, first, last), lines, "{first} {last}");
        }
    }
}
