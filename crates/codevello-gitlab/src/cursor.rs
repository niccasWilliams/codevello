//! What is being written at a place in a file, told from the lines around it.
//!
//! The tree of a file says little about a line that is not finished, but indentation does: it
//! names the keys a place is under even if the rest of the file is in pieces.

use crate::source::Source;
use crate::yaml::scalar::{plain_end, quoted_on_line};
use std::collections::BTreeMap;

/// Lines looked at in one direction.
const MAX_LINES: usize = 3_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slot {
    /// A key or an item of a list: nothing on the line says which yet.
    Open,
    /// Behind the colon of the last key in `path`.
    Value,
    /// Inside `!reference [ … ]`, behind these parts.
    Reference(Vec<String>),
}

#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own about the place, and any two can meet"
)]
pub struct Cursor {
    /// The keys the place is under, from the top. Lists leave no trace.
    pub path: Vec<String>,
    pub slot: Slot,
    /// What is written of the word so far.
    pub prefix: String,
    /// The part of the file a suggestion replaces.
    pub start: usize,
    pub end: usize,
    /// A blank is missing between the colon and the value.
    pub needs_blank: bool,
    /// The word already has its colon.
    pub has_colon: bool,
    /// The word is in quotes, or behind an opening one.
    pub quoted: bool,
    /// The keys beside the place, with what is written behind them on the same line.
    pub beside: BTreeMap<String, String>,
    /// The other items of a list in brackets.
    pub listed: Vec<String>,
    /// Lines of a script or another text over several lines.
    pub in_text: bool,
    /// In the header with `spec`, in front of the first `---`.
    pub in_header: bool,
}

/// A variable or input being written, wherever text may stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Insertion {
    /// `$NAME`, or `${NAME` with `braced`.
    Variable {
        start: usize,
        end: usize,
        braced: bool,
    },
    /// `$[[ inputs.name`
    Input { start: usize, end: usize },
    /// The text compared with `$CI_PIPELINE_SOURCE`.
    PipelineSource { start: usize, end: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Start {
    Dash,
    Key(String),
}

/// What begins on a line, with its column, and where the rest of the line starts.
struct Outline {
    starts: Vec<(usize, Start)>,
    tail: usize,
}

fn outline(line: &str) -> Outline {
    let mut at = line.len() - line.trim_start_matches(' ').len();
    let mut starts = Vec::new();
    while line[at..].starts_with("- ") || &line[at..] == "-" {
        starts.push((at, Start::Dash));
        let rest = &line[at + 1..];
        at = line.len() - rest.trim_start_matches(' ').len();
    }
    if let Some((key, length)) = key_on(&line[at..]) {
        starts.push((at, Start::Key(key)));
        at += length;
    }
    Outline { starts, tail: at }
}

/// The key a text starts with, and its length including the colon.
fn key_on(text: &str) -> Option<(String, usize)> {
    let first = text.chars().next()?;
    if ['"', '\''].contains(&first) {
        let (key, length) = quoted_on_line(text)?;
        let rest = &text[length..];
        let colon = rest.len() - rest.trim_start_matches(' ').len();
        let after = rest[colon..].strip_prefix(':')?;
        return (after.is_empty() || after.starts_with(' ')).then_some((key, length + colon + 1));
    }
    if ['[', '{', '#', '|', '>', '!', '&', '*'].contains(&first) {
        return None;
    }
    let colon = plain_end(text, false)?;
    let key = text[..colon].trim_end();
    (!key.is_empty()).then(|| (key.to_owned(), colon + 1))
}

/// Whether a value is the start of a text over several lines: `|`, `>-` and the like.
fn opens_text(tail: &str) -> bool {
    let tail = tail.trim();
    let mut chars = tail.split(" #").next().unwrap_or("").trim().chars();
    matches!(chars.next(), Some('|' | '>')) && chars.all(|c| "+-123456789".contains(c))
}

/// Whether the place is in a comment.
fn in_comment(before: &str) -> bool {
    let (mut quote, mut last) = (None, ' ');
    for c in before.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '#' && last == ' ' => return true,
            None if ['"', '\''].contains(&c) && " [{,(=".contains(last) => quote = Some(c),
            _ => {}
        }
        last = c;
    }
    false
}

/// Where a place stands. `None` in a comment.
pub fn cursor(source: &Source, offset: usize) -> Option<Cursor> {
    let (line_start, line) = source.line_at(offset);
    let number = source.position(offset).line;
    let column = (offset - line_start).min(line.len());
    let before = &line[..column];
    let Outline { mut starts, tail } = outline(before);
    let written = &before[tail..];
    let blanks = written.len() - written.trim_start().len();

    let mut cursor = Cursor {
        path: Vec::new(),
        slot: Slot::Open,
        prefix: String::new(),
        start: line_start + tail + blanks,
        end: offset,
        needs_blank: false,
        has_colon: false,
        quoted: false,
        beside: BTreeMap::new(),
        listed: Vec::new(),
        in_text: false,
        in_header: in_header(source, number),
    };
    if let Some((_, Start::Key(_))) = starts.last() {
        cursor.slot = Slot::Value;
        cursor.needs_blank = written.is_empty();
    }
    // The column of what is being written; a line that is empty so far has only the cursor's.
    let own_column = match cursor.slot {
        Slot::Value => starts.pop().map(|(at, key)| {
            if let Start::Key(key) = key {
                cursor.path.push(key);
            }
            at
        }),
        _ => None,
    };
    let own_column = own_column.unwrap_or(tail + blanks);
    let parents = Walk {
        source,
        number,
        starts,
    }
    .run(own_column, &mut cursor);
    if !cursor.in_text && in_comment(before) {
        return None;
    }
    cursor.path.splice(0..0, parents);
    if !cursor.in_text {
        let whole = &line[tail..];
        flow(
            &mut cursor,
            &written[blanks..],
            &whole[blanks.min(whole.len())..],
        );
        beside(source, number, own_column, &mut cursor);
    }
    Some(cursor)
}

fn in_header(source: &Source, line: usize) -> bool {
    let documents = &source.parsed.documents;
    let has_spec = documents
        .first()
        .is_some_and(|first| first.get("spec").is_some());
    let opened = |line: &usize| source.line(*line).starts_with("---");
    // One before the header opens it, the next one ends it.
    let content = (0..line).find(|&line| {
        let text = source.line(line).trim();
        !text.is_empty() && !text.starts_with('#') && !text.starts_with("---")
    });
    has_spec && !(content.unwrap_or(line)..line).any(|line| opened(&line))
}

/// Goes up from a line through everything it is under.
struct Walk<'a> {
    source: &'a Source,
    number: usize,
    /// What begins on the line itself, in front of the place.
    starts: Vec<(usize, Start)>,
}

impl Walk<'_> {
    fn run(self, column: usize, cursor: &mut Cursor) -> Vec<String> {
        let mut path = Vec::new();
        let mut column = column;
        let mut on_dash = false;
        let mut climb = |starts: Vec<(usize, Start)>, tail: &str, path: &mut Vec<String>| {
            let mut text = false;
            for (nth, (at, start)) in starts.into_iter().rev().enumerate() {
                let is_key = matches!(start, Start::Key(_));
                // A list may stand right below its key.
                if at < column || (at == column && on_dash && is_key) {
                    column = at;
                    on_dash = !is_key;
                    text |= nth == 0 && opens_text(tail);
                    if let Start::Key(key) = start {
                        path.push(key);
                    }
                }
            }
            text
        };
        climb(self.starts, "", &mut path);
        for number in (self.number.saturating_sub(MAX_LINES)..self.number).rev() {
            let line = self.source.line(number);
            let content = line.trim_start();
            if content.is_empty() || content.starts_with('#') {
                continue;
            }
            if line.starts_with("---") || line.starts_with("...") {
                break;
            }
            let Outline { starts, tail } = outline(line);
            cursor.in_text |= climb(starts, &line[tail..], &mut path);
            if line.len() == content.len() && !content.starts_with('-') {
                break;
            }
        }
        path.reverse();
        path
    }
}

/// Looks into a value in brackets or quotes, and sets the word that is being written.
fn flow(cursor: &mut Cursor, written: &str, whole: &str) {
    let base = cursor.start;
    let (tag, inner) = match written.strip_prefix("!reference") {
        Some(rest) => (true, rest.trim_start()),
        None => (false, written),
    };
    let skipped = written.len() - inner.len();
    let mut open: Vec<char> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut word = 0;
    if inner.starts_with(['[', '{']) {
        let mut quote = None;
        for (at, c) in inner.char_indices() {
            match (quote, c) {
                (Some(end), c) if c == end => quote = None,
                (None, '"' | '\'') => quote = Some(c),
                (None, '[' | '{') => {
                    if let Some((key, _)) = key_on(inner[word..at].trim_start()) {
                        cursor.path.push(key);
                    }
                    open.push(c);
                    parts.clear();
                    word = at + 1;
                }
                (None, ']' | '}') => {
                    open.pop();
                    word = at + 1;
                }
                (None, ',') => {
                    parts.push(clean(&inner[word..at]));
                    word = at + 1;
                }
                _ => {}
            }
        }
        if open.is_empty() {
            // Behind the closing bracket nothing can follow.
            cursor.in_text = true;
            return;
        }
        cursor.slot = if tag {
            Slot::Reference(parts.clone())
        } else {
            Slot::Open
        };
        cursor.needs_blank = false;
    }
    let mut start = skipped + word;
    start += written[start..].len() - written[start..].trim_start().len();
    if open.last() == Some(&'{') {
        if let Some((key, length)) = key_on(&written[start..]) {
            cursor.path.push(key);
            cursor.slot = Slot::Value;
            start += length;
            start += written[start..].len() - written[start..].trim_start().len();
        }
    }
    cursor.listed = parts;
    if written[start..].starts_with(['"', '\'']) {
        cursor.quoted = true;
        start += 1;
    }
    written[start..].clone_into(&mut cursor.prefix);
    cursor.start = base + start;
    // The rest of the word behind the place goes too.
    let rest = &whole[written.len().min(whole.len())..];
    let stops = |c: char| c.is_whitespace() || "\"'#,]}".contains(c);
    let mut length = rest.find(stops).unwrap_or(rest.len());
    let word = &rest[..length];
    if cursor.slot == Slot::Open {
        if let Some(colon) = word.find(':').filter(|&at| at + 1 == word.len()) {
            cursor.has_colon = true;
            length = colon;
        }
    }
    cursor.end += length;
}

fn clean(part: &str) -> String {
    part.trim().trim_matches(['"', '\'']).to_owned()
}

/// Collects the keys in the same mapping.
fn beside(source: &Source, number: usize, column: usize, cursor: &mut Cursor) {
    let mut visit = |line: usize, up: bool| -> bool {
        let line = source.line(line);
        let content = line.trim_start();
        if content.is_empty() || content.starts_with('#') {
            return true;
        }
        if line.starts_with("---") {
            return false;
        }
        let Outline { starts, tail } = outline(line);
        let first = line.len() - content.len();
        let key = starts.into_iter().find_map(|(at, start)| match start {
            Start::Key(key) if at == column => Some(key),
            _ => None,
        });
        // A dash further left opens or ends the item this mapping is.
        let other = first < column;
        if let Some(key) = key.filter(|_| !other || up) {
            let value = line[tail..].split(" #").next().unwrap_or("");
            cursor.beside.entry(key).or_insert_with(|| clean(value));
        }
        !other
    };
    let own = source.line(number);
    let on_dash = own.trim_start().starts_with("- ") && own.len() - own.trim_start().len() < column;
    if !on_dash {
        for line in (number.saturating_sub(MAX_LINES)..number).rev() {
            if !visit(line, true) {
                break;
            }
        }
    }
    for line in number + 1..number + MAX_LINES {
        if line > source.position(source.text.len()).line || !visit(line, false) {
            break;
        }
    }
}

/// The variable, input or pipeline source being written at `offset`, if it is one.
pub fn insertion(source: &Source, offset: usize) -> Option<Insertion> {
    let (line_start, line) = source.line_at(offset);
    let column = (offset - line_start).min(line.len());
    let (before, after) = line.split_at(column);
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    let rest = after.find(|c| !is_name(c)).unwrap_or(after.len());
    let word = before.trim_end_matches(is_name);
    let start = line_start + word.len();
    let end = offset + rest;
    if let Some(open) = word.strip_suffix('$').or_else(|| word.strip_suffix("${")) {
        if open.ends_with(['$', '\\']) {
            return None;
        }
        let braced = word.ends_with('{');
        return Some(Insertion::Variable { start, end, braced });
    }
    if let Some(at) = before
        .rfind("$[[")
        .filter(|&at| !before[at..].contains("]]"))
    {
        let name = |c: char| is_name(c) || c == '-';
        let length = after.find(|c| !name(c)).unwrap_or(after.len());
        let inner = &before[at + 3..];
        let blanks = inner.len() - inner.trim_start().len();
        let start = match inner.trim_start().strip_prefix("inputs.") {
            Some(written) if written.chars().all(name) => offset - written.len(),
            Some(_) => return None,
            None => line_start + at + 3 + blanks,
        };
        return Some(Insertion::Input {
            start,
            end: offset + length,
        });
    }
    let word = before.trim_end_matches(is_name);
    let compared = word.strip_suffix(['"', '\''])?.trim_end();
    let name = compared
        .strip_suffix("==")
        .or_else(|| compared.strip_suffix("!="))?;
    name.trim_end()
        .ends_with("CI_PIPELINE_SOURCE")
        .then_some(Insertion::PipelineSource { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::FileStore;
    use std::sync::Arc;

    /// The file and the place of the `|` in it.
    fn open(text: &str) -> (Arc<Source>, usize) {
        let at = text.find('|').unwrap();
        let mut files = FileStore::default();
        let id = files.open("x".into(), text.replacen('|', "", 1));
        (Arc::clone(files.get(id)), at)
    }

    fn describe(text: &str) -> String {
        let (source, at) = open(text);
        let Some(cursor) = cursor(&source, at) else {
            return "comment".to_owned();
        };
        let slot = match &cursor.slot {
            _ if cursor.in_text => "text".to_owned(),
            Slot::Open => "open".to_owned(),
            Slot::Value => "value".to_owned(),
            Slot::Reference(parts) => format!("reference {parts:?}"),
        };
        format!("{} {slot} {:?}", cursor.path.join("/"), cursor.prefix)
    }

    #[test]
    fn indentation_says_where_a_place_is() {
        let cases = [
            ("|", " open \"\""),
            ("a: 1\nsta|", " open \"sta\""),
            ("job:\n  |", "job open \"\""),
            (
                "job:\n  script: x\n  ext|\n  image: y\n",
                "job open \"ext\"",
            ),
            ("job:\n  stage: |", "job/stage value \"\""),
            ("job:\n  stage:|", "job/stage value \"\""),
            ("job:\n  extends: .ba|", "job/extends value \".ba\""),
            (
                "job:\n  extends:\n    - .a\n    - .b|",
                "job/extends open \".b\"",
            ),
            ("job:\n  needs:\n  - bu|", "job/needs open \"bu\""),
            ("job:\n  needs:\n  - job: bu|", "job/needs/job value \"bu\""),
            (
                "job:\n  needs:\n    - job: a\n      art|",
                "job/needs open \"art\"",
            ),
            ("job:\n  needs: [a, b|", "job/needs open \"b\""),
            ("job:\n  needs: [\"a\", \"b|\"]", "job/needs open \"b\""),
            ("job:\n  needs: [{job: b|", "job/needs/job value \"b\""),
            ("job:\n  needs: [\n    a,\n    b|", "job/needs open \"b\""),
            (
                "job:\n  rules:\n    - if: $A\n      when: ma|",
                "job/rules/when value \"ma\"",
            ),
            (
                "job:\n  script:\n    - !reference [.a, sc|",
                "job/script reference [\".a\"] \"sc\"",
            ),
            (
                "include:\n  - project: a/b\n    file: /x|",
                "include/file value \"/x\"",
            ),
            ("include:\n  local: x|", "include/local value \"x\""),
            ("a: 1 # no|te", "comment"),
            (
                "# x\nspec:\n  inputs:\n    a:\n      de|\n---\n",
                "spec/inputs/a open \"de\"",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(describe(text), expected, "{text}");
            let windows = text.replace('\n', "\r\n");
            assert_eq!(describe(&windows), expected, "{text} with CRLF");
        }
    }

    #[test]
    fn a_script_over_several_lines_is_only_text() {
        let text = "job:\n  script:\n    - >-\n      echo: x\n      key|\n  after: 1\n";
        assert_eq!(describe(text).split(' ').nth(1), Some("text"));
        assert!(describe("job:\n  script: [a, b]|").contains("text"));
    }

    #[test]
    fn a_suggestion_replaces_the_whole_word() {
        let cases = [
            ("job:\n  ext|ends: x\n", "extends", true),
            ("job:\n  extends: .b|ase # note\n", ".base", false),
            ("job:\n  needs: [\"bu|ild\", x]\n", "build", false),
            ("job:\n  stage: |\n", "", false),
        ];
        for (text, word, has_colon) in cases {
            let (source, at) = open(text);
            let cursor = cursor(&source, at).unwrap();
            assert_eq!(&source.text[cursor.start..cursor.end], word, "{text}");
            assert_eq!(cursor.has_colon, has_colon, "{text}");
        }
    }

    #[test]
    fn neighbours_are_the_keys_of_the_same_mapping() {
        let text = "include:\n  - local: no\n  - project: 'a/b' # note\n    ref: v1\n    file: |\n    inputs:\n      x: 1\n  - project: other\njob:\n";
        let (source, at) = open(text);
        let beside = cursor(&source, at).unwrap().beside;
        let keys: Vec<_> = beside
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        assert_eq!(keys, ["inputs=", "project=a/b", "ref=v1"]);
    }

    #[test]
    fn variables_are_noticed_wherever_text_stands() {
        let named = |text: &str| {
            let (source, at) = open(text);
            match insertion(&source, at) {
                Some(Insertion::Variable { start, end, braced }) => {
                    format!("variable {} {braced}", &source.text[start..end])
                }
                Some(Insertion::Input { start, end }) => {
                    format!("input {}", &source.text[start..end])
                }
                Some(Insertion::PipelineSource { start, end }) => {
                    format!("source {}", &source.text[start..end])
                }
                None => "none".to_owned(),
            }
        };
        let cases = [
            ("    - echo $CI_|", "variable CI_ false"),
            ("    - echo ${CI_|JOB}/x", "variable CI_JOB true"),
            ("    - echo $$|", "none"),
            ("  stage: $[[ inputs.st|age ]]", "input stage"),
            ("  stage: $[[ |", "input "),
            ("  stage: $[[ inputs.a ]] |", "none"),
            ("    - if: $CI_PIPELINE_SOURCE == \"me|\"", "source me"),
            ("  stage: build|", "none"),
        ];
        for (text, expected) in cases {
            assert_eq!(named(text), expected, "{text}");
        }
    }
}
