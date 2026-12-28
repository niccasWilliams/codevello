//! Reads YAML that is still being typed.
//!
//! A pipeline file is invalid most of the time somebody works on it, and that is exactly when
//! help is wanted. So this reader never fails: a line that makes no sense yet is left out, noted
//! in [`Parsed::issues`], and everything around it keeps its place. For a valid file the result
//! is the one of a strict parser; `tests/yaml_reference.rs` compares the two.
//!
//! Files come from other people's repositories, so depth, node count and the copies made by
//! aliases are limited. An alias shares its node instead of copying it.

use std::collections::HashMap;
use std::sync::Arc;

pub(crate) mod scalar;

/// Deeper nesting than this is no pipeline.
const MAX_DEPTH: usize = 64;
/// More nodes than any real file has; beyond it the rest of the file is ignored.
const MAX_NODES: usize = 200_000;
/// How far a line that is no key yet looks for one that says what it stands among.
const LOOK_AHEAD: usize = 400;

/// Names a file in the [`FileStore`](crate::source::FileStore).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FileId(pub usize);

/// A piece of a file, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset <= self.end
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub value: Value,
    pub span: Span,
    /// The tag as written, such as `!reference`.
    pub tag: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Scalar(Scalar),
    Seq(Vec<Arc<Node>>),
    Map(Map),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scalar {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Plain,
    Quoted,
    Block,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    pub key_span: Span,
    pub value: Arc<Node>,
}

/// A mapping in the order it was written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Map(pub Vec<Entry>);

impl Map {
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.0.iter().find(|entry| entry.key == key)
    }

    pub fn get(&self, key: &str) -> Option<&Arc<Node>> {
        self.entry(key).map(|entry| &entry.value)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Entry> {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a Map {
    type Item = &'a Entry;
    type IntoIter = std::slice::Iter<'a, Entry>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl Node {
    pub fn null(span: Span) -> Self {
        Self {
            value: Value::Null,
            span,
            tag: None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Scalar(scalar) => Some(&scalar.text),
            _ => None,
        }
    }

    pub fn map(&self) -> Option<&Map> {
        match &self.value {
            Value::Map(map) => Some(map),
            _ => None,
        }
    }

    pub fn seq(&self) -> Option<&[Arc<Node>]> {
        match &self.value {
            Value::Seq(items) => Some(items),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Arc<Node>> {
        self.map()?.get(key)
    }

    /// Nothing written, or `null` in one of its spellings.
    pub fn is_null(&self) -> bool {
        match &self.value {
            Value::Null => true,
            Value::Scalar(Scalar {
                text,
                style: Style::Plain,
            }) => matches!(text.as_str(), "" | "~" | "null" | "Null" | "NULL"),
            _ => false,
        }
    }

    /// The items of a list, or the node itself where GitLab takes one value for a list of one.
    pub fn items(self: &Arc<Self>) -> Vec<&Arc<Node>> {
        match &self.value {
            Value::Seq(items) => items.iter().collect(),
            Value::Null => Vec::new(),
            _ => vec![self],
        }
    }

    /// The path of `!reference [job, key, …]`.
    pub fn reference(&self) -> Option<Vec<&str>> {
        if self.tag.as_deref() != Some("!reference") {
            return None;
        }
        self.seq()?.iter().map(|item| item.text()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub span: Span,
    pub kind: IssueKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueKind {
    /// A line that fits nowhere; usually one that is being typed.
    Stray,
    /// A quote or bracket that is never closed.
    Unclosed,
    /// The same key twice in one mapping. The last one counts; this is the span of the first.
    Duplicate { key: String, again: Span },
    /// `*name` without a `&name` before it.
    UnknownAlias(String),
    /// The file is larger or deeper than this reader goes.
    TooLarge,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    /// The documents of the file; a header with `spec` is the first of two.
    pub documents: Vec<Arc<Node>>,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, Copy)]
struct Line {
    start: usize,
    /// Where the content starts.
    first: usize,
    /// Where the line ends, without its line break.
    end: usize,
}

impl Line {
    fn indent(&self) -> usize {
        self.first - self.start
    }
}

pub fn parse(text: &str, file: FileId) -> Parsed {
    let mut parser = Parser {
        text,
        file,
        lines: split(text),
        line: 0,
        limit: 0,
        depth: 0,
        nodes: 0,
        anchors: HashMap::new(),
        issues: Vec::new(),
    };
    let documents = parser.documents();
    let mut issues = parser.issues;
    issues.sort_by_key(|issue| issue.span.start);
    Parsed { documents, issues }
}

fn split(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    // A byte order mark is no content.
    let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    while start <= text.len() {
        let rest = &text[start..];
        let length = rest.find('\n').unwrap_or(rest.len());
        let line = rest[..length].strip_suffix('\r').unwrap_or(&rest[..length]);
        let blanks = line.len() - line.trim_start_matches([' ', '\t']).len();
        lines.push(Line {
            start,
            first: start + blanks,
            end: start + line.len(),
        });
        start += length + 1;
    }
    lines
}

/// A key with the place its value may start.
struct Key {
    text: String,
    span: Span,
    after: usize,
}

struct Parser<'a> {
    text: &'a str,
    file: FileId,
    lines: Vec<Line>,
    /// The line being read.
    line: usize,
    /// Where the lines of the current document end.
    limit: usize,
    depth: usize,
    nodes: usize,
    anchors: HashMap<String, Arc<Node>>,
    issues: Vec<Issue>,
}

impl Parser<'_> {
    fn documents(&mut self) -> Vec<Arc<Node>> {
        let mut documents = Vec::new();
        let mut from = 0;
        let mut opened = false;
        while from < self.lines.len() {
            let marker = (from..self.lines.len()).find(|&line| self.marker(line));
            let until = marker.unwrap_or(self.lines.len());
            self.line = from;
            self.limit = until;
            let content = self.content_line().is_some();
            // What no `---` opens is a document only if there is something.
            if content || opened || (documents.is_empty() && marker.is_none()) {
                self.anchors.clear();
                let start = self.lines[from.min(self.lines.len() - 1)].start;
                let root = self.block(-1, false);
                documents
                    .push(root.unwrap_or_else(|| Arc::new(Node::null(self.span(start, start)))));
                // Whatever stopped the reader early, the rest of the document is not lost silently.
                while let Some(line) = self.content_line() {
                    self.stray(line);
                }
            }
            opened = marker.is_some_and(|line| self.whole(line).starts_with('-'));
            from = until + 1;
        }
        documents
    }

    fn marker(&self, line: usize) -> bool {
        let text = self.whole(line);
        let rest = text
            .strip_prefix("---")
            .or_else(|| text.strip_prefix("..."));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    }

    fn whole(&self, line: usize) -> &str {
        let line = self.lines[line];
        &self.text[line.start..line.end]
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span {
            file: self.file,
            start,
            end: end.max(start),
        }
    }

    fn issue(&mut self, start: usize, end: usize, kind: IssueKind) {
        let span = self.span(start, end);
        self.issues.push(Issue { span, kind });
    }

    /// Notes that `line` fits nowhere, and goes on with the next one.
    fn stray(&mut self, line: usize) {
        let Line { first, end, .. } = self.lines[line];
        self.issue(first, end, IssueKind::Stray);
        self.line = line + 1;
    }

    fn is_blank(&self, line: usize) -> bool {
        let Line { first, end, .. } = self.lines[line];
        first == end || self.text[first..end].starts_with('#')
    }

    /// Moves to the next line with content, if the document has one.
    fn content_line(&mut self) -> Option<usize> {
        while self.line < self.limit && self.is_blank(self.line) {
            self.line += 1;
        }
        (self.line < self.limit).then_some(self.line)
    }

    fn column(&self, at: usize) -> isize {
        to_isize(at - self.lines[self.line].start)
    }

    fn indent(&self, line: usize) -> isize {
        to_isize(self.lines[line].indent())
    }

    fn is_dash(&self, at: usize) -> bool {
        let rest = &self.text[at..self.lines[self.line].end];
        rest.strip_prefix('-')
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    }

    /// Counts a node and says whether there is room for it.
    fn room(&mut self, at: usize) -> bool {
        self.nodes += 1;
        if self.nodes == MAX_NODES || self.depth == MAX_DEPTH {
            self.issue(at, at, IssueKind::TooLarge);
        }
        if self.nodes >= MAX_NODES {
            self.line = self.limit;
        }
        self.nodes < MAX_NODES && self.depth < MAX_DEPTH
    }

    /// The node on the following lines, as long as they are indented by more than `parent`. A
    /// list may stand as far left as the key it belongs to.
    fn block(&mut self, parent: isize, list_beside_key: bool) -> Option<Arc<Node>> {
        let line = self.content_line()?;
        let first = self.lines[line].first;
        let indent = self.indent(line);
        let beside = list_beside_key && indent == parent && self.is_dash(first);
        (indent > parent || beside).then(|| self.node_at(first, parent))
    }

    /// The node that starts at `at` on the current line. Leaves `line` behind its last line.
    fn node_at(&mut self, at: usize, parent: isize) -> Arc<Node> {
        if !self.room(at) {
            self.line += 1;
            return Arc::new(Node::null(self.span(at, at)));
        }
        self.depth += 1;
        let node = if self.is_dash(at) {
            self.seq(at)
        } else if self.key(at).is_some() || self.stands_among_keys(at) {
            self.map(at)
        } else {
            self.value(at, parent, false)
        };
        self.depth -= 1;
        node
    }

    /// Whether a line without a colon is a key being typed: one follows in the same column.
    fn stands_among_keys(&mut self, at: usize) -> bool {
        if self.text[at..].starts_with(['[', '{', '"', '\'', '|', '>', '&', '*', '!']) {
            return false;
        }
        let column = self.column(at);
        let from = self.line + 1;
        let here = self.line;
        let mut found = false;
        for line in from..self.limit.min(from + LOOK_AHEAD) {
            if self.is_blank(line) {
                continue;
            }
            if self.indent(line) < column {
                break;
            }
            if self.indent(line) == column {
                self.line = line;
                if self.key(self.lines[line].first).is_some() {
                    found = true;
                    break;
                }
            }
        }
        self.line = here;
        found
    }

    fn seq(&mut self, at: usize) -> Arc<Node> {
        let column = self.column(at);
        let mut items = Vec::new();
        let mut dash = at;
        let mut end;
        loop {
            let line = self.lines[self.line];
            let rest = &self.text[dash + 1..line.end];
            let content = dash + 1 + (rest.len() - rest.trim_start_matches([' ', '\t']).len());
            let item = if content == line.end || self.text[content..].starts_with('#') {
                self.line += 1;
                self.block(column, false)
                    .unwrap_or_else(|| Arc::new(Node::null(self.span(dash + 1, dash + 1))))
            } else {
                self.node_at(content, column)
            };
            end = item.span.end.max(dash + 1);
            items.push(item);
            match self.next_in(column) {
                Some(next) if self.is_dash(next) => dash = next,
                _ => break,
            }
        }
        Arc::new(Node {
            value: Value::Seq(items),
            span: self.span(at, end),
            tag: None,
        })
    }

    /// Where the next line of a block in `column` starts. Lines further right belong to nothing.
    fn next_in(&mut self, column: isize) -> Option<usize> {
        loop {
            let line = self.content_line()?;
            match self.indent(line).cmp(&column) {
                std::cmp::Ordering::Less => return None,
                std::cmp::Ordering::Equal => return Some(self.lines[line].first),
                std::cmp::Ordering::Greater => self.stray(line),
            }
        }
    }

    fn map(&mut self, at: usize) -> Arc<Node> {
        let column = self.column(at);
        let mut entries = MapBuilder::default();
        let mut merges: Vec<Arc<Node>> = Vec::new();
        let mut end = at;
        let mut place = at;
        loop {
            if let Some(key) = self.key(place) {
                end = key.after;
                let value = self.value(key.after, column, true);
                end = end.max(value.span.end);
                if key.text == "<<" {
                    merges.push(value);
                } else if let Some((first, again)) = entries.set(key, value) {
                    self.issues.push(Issue {
                        span: first.key_span,
                        kind: IssueKind::Duplicate {
                            key: first.key,
                            again,
                        },
                    });
                }
            } else {
                self.stray(self.line);
            }
            match self.next_in(column) {
                Some(next) if self.nodes < MAX_NODES => place = next,
                _ => break,
            }
        }
        for merge in merges {
            self.merge_into(&mut entries, &merge);
        }
        Arc::new(Node {
            value: Value::Map(Map(entries.entries)),
            span: self.span(at, end),
            tag: None,
        })
    }

    /// `<<: *name` and `<<: [*one, *two]`: adds what is not there yet.
    fn merge_into(&mut self, entries: &mut MapBuilder, merge: &Arc<Node>) {
        for source in merge.items() {
            let Some(map) = source.map() else { continue };
            self.nodes += map.0.len();
            if self.nodes >= MAX_NODES {
                return;
            }
            for entry in map {
                if !entries.places.contains_key(&entry.key) {
                    entries.push(entry.clone());
                }
            }
        }
    }

    /// The key at `at` of the current line, if what stands there is one.
    fn key(&self, at: usize) -> Option<Key> {
        let end = self.lines[self.line].end;
        let line = &self.text[at..end];
        let first = line.chars().next()?;
        let (text, length) = match first {
            '"' | '\'' => {
                let (text, length) = scalar::quoted_on_line(line)?;
                let rest = &line[length..];
                let gap = rest.len() - rest.trim_start_matches(' ').len();
                (text, (length, length + gap))
            }
            '[' | ']' | '{' | '}' | '#' | '|' | '>' | '@' | '`' | '%' | ',' | '&' | '*' | '!' => {
                return None
            }
            _ => {
                let colon = scalar::plain_end(line, false)?;
                let text = line[..colon].trim_end();
                (text.to_owned(), (text.len(), colon))
            }
        };
        let (written, colon) = length;
        let after = line[colon..].strip_prefix(':')?;
        let is_key = after.is_empty() || after.starts_with([' ', '\t']);
        (is_key && written > 0).then(|| Key {
            text,
            span: self.span(at, at + written),
            after: at + colon + 1,
        })
    }

    /// The value behind a key, or one that stands by itself: tag, anchor, then the value on
    /// this line or on the following ones.
    fn value(&mut self, from: usize, parent: isize, list_beside_key: bool) -> Arc<Node> {
        let end = self.lines[self.line].end;
        let mut at = from;
        let (mut tag, mut anchor) = (None, None);
        loop {
            let rest = &self.text[at..end];
            at += rest.len() - rest.trim_start_matches([' ', '\t']).len();
            let rest = &self.text[at..end];
            let word = &rest[..rest.find([' ', '\t']).unwrap_or(rest.len())];
            if word.starts_with('!') {
                tag = Some((Arc::<str>::from(word), at));
            } else if word.len() > 1 && word.starts_with('&') {
                anchor = Some(word[1..].to_owned());
            } else {
                break;
            }
            at += word.len();
        }
        let node = if at == end || self.text[at..end].starts_with('#') {
            self.line += 1;
            let none = self.span(from, from);
            self.block(parent, list_beside_key)
                .unwrap_or_else(|| Arc::new(Node::null(none)))
        } else {
            self.inline(at, parent)
        };
        let node = match tag {
            Some((tag, start)) => Arc::new(Node {
                span: self.span(start, node.span.end.max(start + tag.len())),
                tag: Some(tag),
                ..Node::clone(&node)
            }),
            None => node,
        };
        if let Some(anchor) = anchor {
            self.anchors.insert(anchor, node.clone());
        }
        node
    }
}

/// Collects the entries of a mapping; of two with the same key the later one counts.
#[derive(Default)]
struct MapBuilder {
    entries: Vec<Entry>,
    places: HashMap<String, usize>,
}

impl MapBuilder {
    fn push(&mut self, entry: Entry) {
        self.places.insert(entry.key.clone(), self.entries.len());
        self.entries.push(entry);
    }

    /// Returns the entry this one replaces, with the place of the new key.
    fn set(&mut self, key: Key, value: Arc<Node>) -> Option<(Entry, Span)> {
        let entry = Entry {
            key: key.text,
            key_span: key.span,
            value,
        };
        if let Some(&place) = self.places.get(&entry.key) {
            let old = std::mem::replace(&mut self.entries[place], entry);
            return Some((old, key.span));
        }
        self.push(entry);
        None
    }
}

fn to_isize(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

#[cfg(test)]
mod tests;
