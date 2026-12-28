//! What stands on the right of a colon: plain, quoted and block text, and lists in brackets.

use super::{
    to_isize, Arc, Entry, IssueKind, Key, Map, MapBuilder, Node, Parser, Scalar, Style, Value,
    MAX_NODES,
};

const BLANKS: [char; 2] = [' ', '\t'];
/// Longer quoted text than this is one whose closing quote is missing.
const MAX_QUOTED_LINES: usize = 2_000;

/// Where the colon stands that makes the start of a line a key, if there is one before the
/// comment.
pub(crate) fn plain_end(line: &str, in_flow: bool) -> Option<usize> {
    let bytes = line.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        let blank_next = bytes.get(at + 1).is_none_or(|next| b" \t".contains(next));
        match byte {
            b':' if blank_next => return Some(at),
            b':' if in_flow && b",[]{}".contains(&bytes[at + 1]) => return Some(at),
            b'#' if at > 0 && b" \t".contains(&bytes[at - 1]) => return None,
            _ => {}
        }
    }
    None
}

/// Plain text without the comment behind it.
fn without_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let comment = (1..bytes.len()).find(|&at| bytes[at] == b'#' && b" \t".contains(&bytes[at - 1]));
    line[..comment.unwrap_or(line.len())].trim_end()
}

/// Quoted text that ends on its line, with its length including the quotes.
pub(crate) fn quoted_on_line(line: &str) -> Option<(String, usize)> {
    let quote = line.chars().next()?;
    let length = quoted_length(line, quote)?;
    Some((unquote(&line[1..length - 1], quote), length))
}

fn quoted_length(text: &str, quote: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = u8::try_from(quote).ok()?;
    let mut at = 1;
    while at < bytes.len() {
        if bytes[at] == b'\\' && quote == b'"' {
            at += 1;
        } else if bytes[at] == quote {
            if quote == b'\'' && bytes.get(at + 1) == Some(&quote) {
                at += 1;
            } else {
                return Some(at + 1);
            }
        }
        at += 1;
    }
    None
}

/// Undoes the escapes and joins the lines the way YAML does: a break is a blank, an empty line
/// a break.
fn unquote(inner: &str, quote: char) -> String {
    let mut text = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    // What may not be trimmed away before a line break, because it was written as an escape.
    let mut kept = 0;
    while let Some(c) = chars.next() {
        match c {
            '\'' if quote == '\'' => {
                chars.next();
                text.push('\'');
            }
            '\\' if quote == '"' => {
                if let Some('\n' | '\r') = chars.peek() {
                    while chars.next_if(|c| c.is_whitespace()).is_some() {}
                } else {
                    escape(&mut chars, &mut text);
                }
                kept = text.len();
            }
            '\n' | '\r' => {
                let trimmed = text.trim_end_matches(BLANKS).len().max(kept);
                text.truncate(trimmed);
                let mut breaks = usize::from(c == '\n');
                while let Some(blank) = chars.next_if(|c| c.is_whitespace()) {
                    breaks += usize::from(blank == '\n');
                }
                if breaks > 1 {
                    text.extend(std::iter::repeat_n('\n', breaks - 1));
                } else {
                    text.push(' ');
                }
                kept = text.len();
            }
            _ => text.push(c),
        }
    }
    text
}

fn escape(chars: &mut std::iter::Peekable<std::str::Chars>, text: &mut String) {
    let Some(c) = chars.next() else { return };
    let digits = match c {
        'x' => 2,
        'u' => 4,
        'U' => 8,
        _ => 0,
    };
    if digits > 0 {
        let code: String = (0..digits)
            .map_while(|_| chars.next_if(char::is_ascii_hexdigit))
            .collect();
        let code = u32::from_str_radix(&code, 16).ok().and_then(char::from_u32);
        text.push(code.unwrap_or(char::REPLACEMENT_CHARACTER));
        return;
    }
    text.push(match c {
        '0' => '\0',
        'a' => '\u{7}',
        'b' => '\u{8}',
        't' => '\t',
        'n' => '\n',
        'v' => '\u{b}',
        'f' => '\u{c}',
        'r' => '\r',
        'e' => '\u{1b}',
        '_' => '\u{a0}',
        'N' => '\u{85}',
        'L' => '\u{2028}',
        'P' => '\u{2029}',
        other => other,
    });
}

/// `|` or `>` with what may follow it: how line breaks at the end are kept, and the indentation.
struct Header {
    folded: bool,
    chomp: Option<char>,
    indent: Option<usize>,
}

fn header(line: &str) -> Option<Header> {
    let mut chars = without_comment(line).chars();
    let folded = match chars.next()? {
        '|' => false,
        '>' => true,
        _ => return None,
    };
    let (mut chomp, mut indent) = (None, None);
    for c in chars {
        match c {
            '+' | '-' if chomp.is_none() => chomp = Some(c),
            '1'..='9' if indent.is_none() => indent = c.to_digit(10).map(|digit| digit as usize),
            _ => return None,
        }
    }
    Some(Header {
        folded,
        chomp,
        indent,
    })
}

impl Parser<'_> {
    /// The value at `at` of the current line, which may go on over the following ones.
    pub(super) fn inline(&mut self, at: usize, parent: isize) -> Arc<Node> {
        let end = self.lines[self.line].end;
        let rest = &self.text[at..end];
        if rest.starts_with(['[', '{', '"', '\'', '*']) {
            let mut flow = Flow {
                at,
                line: self.line,
                parent,
            };
            let node = self.flow_node(&mut flow);
            self.line = flow.line + 1;
            return node;
        }
        match header(rest) {
            Some(header) => self.block_text(at, parent, &header),
            None => self.plain(at, parent),
        }
    }

    fn scalar(&self, text: String, style: Style, start: usize, end: usize) -> Arc<Node> {
        Arc::new(Node {
            value: Value::Scalar(Scalar { text, style }),
            span: self.span(start, end),
            tag: None,
        })
    }

    fn plain(&mut self, at: usize, parent: isize) -> Arc<Node> {
        let line = self.lines[self.line];
        let first = without_comment(&self.text[at..line.end]);
        let mut text = first.to_owned();
        let mut end = at + first.len();
        let commented = end < self.text[..line.end].trim_end().len();
        self.line += 1;
        let mut empty = 0;
        while !commented && self.line < self.limit {
            let line = self.lines[self.line];
            if line.first == line.end {
                empty += 1;
                self.line += 1;
                continue;
            }
            // A key further right would be an error in the middle of text: it is one being typed.
            if self.indent(self.line) <= parent
                || self.is_blank(self.line)
                || self.key(line.first).is_some()
            {
                break;
            }
            let written = &self.text[line.first..line.end];
            let more = without_comment(written);
            if empty > 0 {
                text.extend(std::iter::repeat_n('\n', empty));
            } else {
                text.push(' ');
            }
            text.push_str(more);
            end = line.first + more.len();
            empty = 0;
            self.line += 1;
            if more.len() < written.trim_end().len() {
                break;
            }
        }
        self.scalar(text, Style::Plain, at, end)
    }

    fn block_text(&mut self, at: usize, parent: isize, header: &Header) -> Arc<Node> {
        let mut end = self.lines[self.line].end;
        self.line += 1;
        let from = self.line;
        let filled = (from..self.limit).find(|&line| {
            let line = self.lines[line];
            line.first < line.end
        });
        let indent = match (header.indent, filled) {
            (Some(more), _) => usize::try_from(parent.max(0)).unwrap_or(0) + more,
            (None, Some(line)) if self.indent(line) > parent => self.lines[line].indent(),
            _ => usize::MAX,
        };
        let mut lines: Vec<&str> = Vec::new();
        while self.line < self.limit {
            let line = self.lines[self.line];
            let whole = &self.text[line.start..line.end];
            if line.first == line.end {
                lines.push(whole.get(indent..).unwrap_or(""));
            } else if line.indent() >= indent {
                lines.push(&whole[indent..]);
                end = line.end;
            } else {
                break;
            }
            self.line += 1;
        }
        let trailing = lines
            .iter()
            .rev()
            .take_while(|line| line.is_empty())
            .count();
        let body = &lines[..lines.len() - trailing];
        let mut text = if header.folded {
            fold(body)
        } else {
            body.join("\n")
        };
        match header.chomp {
            Some('-') => {}
            Some('+') => {
                let kept = trailing + usize::from(!body.is_empty());
                text.extend(std::iter::repeat_n('\n', kept));
            }
            _ if body.is_empty() => {}
            _ => text.push('\n'),
        }
        self.scalar(text, Style::Block, at, end)
    }
}

/// Joins the lines of `>`: one break becomes a blank, except around lines that are indented.
fn fold(lines: &[&str]) -> String {
    let mut text = String::new();
    let mut empty = 0;
    let mut before: Option<bool> = None;
    for line in lines {
        if line.is_empty() {
            empty += 1;
            continue;
        }
        let further = line.starts_with(BLANKS);
        match before {
            None => text.extend(std::iter::repeat_n('\n', empty)),
            Some(was_further) if further || was_further => {
                text.extend(std::iter::repeat_n('\n', empty + 1));
            }
            Some(_) if empty > 0 => text.extend(std::iter::repeat_n('\n', empty)),
            Some(_) => text.push(' '),
        }
        text.push_str(line);
        before = Some(further);
        empty = 0;
    }
    text
}

/// The place in a value with brackets or quotes, which may span lines.
struct Flow {
    at: usize,
    line: usize,
    parent: isize,
}

impl Parser<'_> {
    /// Whether the value may go on in the next line. One that is not closed must not swallow
    /// the keys that follow it.
    fn flow_goes_on(&self, flow: &Flow) -> bool {
        let next = flow.line + 1;
        if next >= self.limit {
            return false;
        }
        let line = self.lines[next];
        let closes = self.text[line.first..line.end].starts_with([']', '}']);
        line.first == line.end || to_isize(line.indent()) > flow.parent || closes
    }

    /// Moves past blanks, comments and line breaks. False where the value ends unfinished.
    fn flow_skip(&self, flow: &mut Flow) -> bool {
        loop {
            let end = self.lines[flow.line].end;
            let rest = &self.text[flow.at..end];
            flow.at += rest.len() - rest.trim_start_matches(BLANKS).len();
            if flow.at < end && !self.text[flow.at..].starts_with('#') {
                return true;
            }
            if !self.flow_goes_on(flow) {
                flow.at = end;
                return false;
            }
            flow.line += 1;
            flow.at = self.lines[flow.line].first;
        }
    }

    fn flow_node(&mut self, flow: &mut Flow) -> Arc<Node> {
        let start = flow.at;
        if !self.flow_skip(flow) || !self.room(start) {
            flow.at = self.lines[flow.line].end;
            return Arc::new(Node::null(self.span(start, start)));
        }
        let start = flow.at;
        let end = self.lines[flow.line].end;
        let rest = &self.text[start..end];
        let word_end = |rest: &str| {
            rest.find(|c: char| c.is_whitespace() || ",[]{}".contains(c))
                .unwrap_or(rest.len())
        };
        self.depth += 1;
        let node = match rest.as_bytes()[0] {
            b'[' => self.flow_seq(flow),
            b'{' => self.flow_map(flow),
            quote @ (b'"' | b'\'') => self.flow_quoted(flow, char::from(quote)),
            b'!' => {
                let tag = &rest[..word_end(rest)];
                flow.at += tag.len();
                let node = self.flow_node(flow);
                Arc::new(Node {
                    tag: Some(Arc::from(tag)),
                    span: self.span(start, node.span.end.max(start + tag.len())),
                    ..Node::clone(&node)
                })
            }
            b'&' => {
                let name = &rest[1..word_end(rest).max(1)];
                flow.at += name.len() + 1;
                let node = self.flow_node(flow);
                self.anchors.insert(name.to_owned(), node.clone());
                node
            }
            b'*' => {
                let name = &rest[1..word_end(rest).max(1)];
                flow.at += name.len() + 1;
                self.alias(name, start)
            }
            _ => self.flow_plain(flow),
        };
        self.depth -= 1;
        node
    }

    fn alias(&mut self, name: &str, start: usize) -> Arc<Node> {
        if let Some(node) = self.anchors.get(name) {
            return node.clone();
        }
        let end = start + name.len() + 1;
        self.issue(start, end, IssueKind::UnknownAlias(name.to_owned()));
        Arc::new(Node::null(self.span(start, end)))
    }

    fn flow_quoted(&mut self, flow: &mut Flow, quote: char) -> Arc<Node> {
        let start = flow.at;
        let line_end = self.lines[flow.line].end;
        if let Some((text, length)) = quoted_on_line(&self.text[start..line_end]) {
            flow.at += length;
            return self.scalar(text, Style::Quoted, start, flow.at);
        }
        let mut last = Flow { ..*flow };
        while self.flow_goes_on(&last) && last.line - flow.line < MAX_QUOTED_LINES {
            last.line += 1;
        }
        let extent = &self.text[start..self.lines[last.line].end];
        if let Some(length) = quoted_length(extent, quote) {
            flow.at = start + length;
            while self.lines[flow.line].end < flow.at {
                flow.line += 1;
            }
            let text = unquote(&self.text[start + 1..flow.at - 1], quote);
            return self.scalar(text, Style::Quoted, start, flow.at);
        }
        // Never closed: the text ends where the line does.
        self.issue(start, line_end, IssueKind::Unclosed);
        flow.at = line_end;
        let text = self.text[start + 1..line_end].to_owned();
        self.scalar(text, Style::Quoted, start, line_end)
    }

    fn flow_plain(&mut self, flow: &mut Flow) -> Arc<Node> {
        let start = flow.at;
        let mut end = start;
        let mut text = String::new();
        loop {
            let rest = &self.text[flow.at..self.lines[flow.line].end];
            let stop = rest.find([',', '[', ']', '{', '}']).unwrap_or(rest.len());
            let stop = plain_end(rest, true).map_or(stop, |colon| colon.min(stop));
            let part = without_comment(&rest[..stop]);
            if !part.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
                end = flow.at + part.len();
            }
            flow.at += part.len();
            let line = flow.line;
            // Goes on only over a line break; anything else ends the text.
            if stop < rest.len() || !self.flow_skip(flow) || flow.line == line {
                break;
            }
            if self.text[flow.at..].starts_with([',', ']', '}', ':', '"', '\'']) {
                break;
            }
        }
        if end == start {
            // A character that starts nothing here; passed over, or this would never end.
            let skipped = self.text[flow.at..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
            if !self.text[flow.at..].starts_with([',', ']', '}', ':']) {
                flow.at += skipped;
            }
            return Arc::new(Node::null(self.span(start, start)));
        }
        self.scalar(text, Style::Plain, start, end)
    }

    fn flow_seq(&mut self, flow: &mut Flow) -> Arc<Node> {
        let start = flow.at;
        flow.at += 1;
        let mut items = Vec::new();
        let mut closed = false;
        while self.nodes < MAX_NODES && self.flow_skip(flow) {
            match self.text.as_bytes()[flow.at] {
                b']' => {
                    flow.at += 1;
                    closed = true;
                    break;
                }
                b',' | b'}' => flow.at += 1,
                _ => {
                    let item = self.flow_node(flow);
                    let item = if self.flow_colon(flow) {
                        self.flow_pair(&item, flow)
                    } else {
                        item
                    };
                    items.push(item);
                }
            }
        }
        if !closed {
            self.issue(start, start + 1, IssueKind::Unclosed);
        }
        Arc::new(Node {
            value: Value::Seq(items),
            span: self.span(start, flow.at),
            tag: None,
        })
    }

    /// Moves past the colon of `key: value` inside brackets, if there is one.
    fn flow_colon(&self, flow: &mut Flow) -> bool {
        let mut ahead = Flow { ..*flow };
        if !self.flow_skip(&mut ahead) || !self.text[ahead.at..].starts_with(':') {
            return false;
        }
        *flow = ahead;
        flow.at += 1;
        true
    }

    /// `[a: b]` is a list with one small mapping.
    fn flow_pair(&mut self, key: &Node, flow: &mut Flow) -> Arc<Node> {
        let value = self.flow_value(flow);
        let span = self.span(key.span.start, value.span.end);
        let entry = Entry {
            key: key.text().unwrap_or_default().to_owned(),
            key_span: key.span,
            value,
        };
        Arc::new(Node {
            value: Value::Map(Map(vec![entry])),
            span,
            tag: None,
        })
    }

    fn flow_value(&mut self, flow: &mut Flow) -> Arc<Node> {
        let start = flow.at;
        let empty = !self.flow_skip(flow) || self.text[flow.at..].starts_with([',', ']', '}']);
        if empty {
            return Arc::new(Node::null(self.span(start, start)));
        }
        self.flow_node(flow)
    }

    fn flow_map(&mut self, flow: &mut Flow) -> Arc<Node> {
        let start = flow.at;
        flow.at += 1;
        let mut entries = MapBuilder::default();
        let mut closed = false;
        while self.nodes < MAX_NODES && self.flow_skip(flow) {
            match self.text.as_bytes()[flow.at] {
                b'}' => {
                    flow.at += 1;
                    closed = true;
                    break;
                }
                b',' | b']' | b':' => flow.at += 1,
                _ => {
                    let key = self.flow_node(flow);
                    let value = if self.flow_colon(flow) {
                        self.flow_value(flow)
                    } else {
                        Arc::new(Node::null(self.span(key.span.end, key.span.end)))
                    };
                    if let Some(text) = key.text() {
                        let key = Key {
                            text: text.to_owned(),
                            span: key.span,
                            after: key.span.end,
                        };
                        entries.set(key, value);
                    }
                }
            }
        }
        if !closed {
            self.issue(start, start + 1, IssueKind::Unclosed);
        }
        Arc::new(Node {
            value: Value::Map(Map(entries.entries)),
            span: self.span(start, flow.at),
            tag: None,
        })
    }
}
