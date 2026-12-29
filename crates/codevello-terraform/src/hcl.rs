//! Reads the language Terraform is written in, as far as it takes to know what is there.
//!
//! A file is read while somebody types in it, so nothing here fails: what makes no sense is left
//! out, the next block is read again, and [`Document::is_damaged`] says that something is missing.
//! The parsers there are for Rust refuse such a file as a whole; the tests compare with one of
//! them on files that are whole. `.tf.json` goes the same way, because its text is made of the
//! same pieces.

mod lex;

use lex::{lex, Kind, Token};
use std::ops::Range;

/// Blocks inside of each other; Terraform itself has a handful.
const MAX_BLOCKS: usize = 40;
/// Lists and objects inside of each other that are looked into.
const MAX_DEPTH: usize = 24;
const MAX_PARTS: usize = 8;
/// Tokens in the brackets of `x[…].y` that are skipped to find the rest.
const MAX_INDEX: usize = 64;

#[derive(Debug, Default)]
pub struct Document {
    pub body: Body,
    /// Something in it could not be read.
    pub is_damaged: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Body {
    pub attributes: Vec<Attribute>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub struct Attribute {
    pub name: String,
    /// Where its name begins.
    pub start: usize,
    pub value: Expression,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub kind: String,
    pub labels: Vec<String>,
    pub start: usize,
    pub body: Body,
}

#[derive(Debug, Clone)]
pub struct Expression {
    pub span: Range<usize>,
    pub value: Value,
    /// What it names, such as `var.region`; of a list or object only what is not in an entry.
    references: Vec<Reference>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Text without anything to work out in it.
    Text(String),
    /// Text with `${…}` in it, as it is written.
    Template(String),
    List(Vec<Expression>),
    Object(Vec<(String, Expression)>),
    /// Everything else: numbers, names, calls.
    Other,
}

/// `azurerm_subnet.main[0].id` as its parts, without what is in brackets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference(pub Vec<String>);

impl PartialEq for Expression {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Reference {
    pub fn parts(&self) -> Vec<&str> {
        self.0.iter().map(String::as_str).collect()
    }
}

impl Body {
    pub fn get(&self, name: &str) -> Option<&Expression> {
        self.attribute(name).map(|attribute| &attribute.value)
    }

    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|one| one.name == name)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.get(name)?.text()
    }

    pub fn is_true(&self, name: &str, source: &str) -> bool {
        self.get(name)
            .is_some_and(|value| source.get(value.span.clone()) == Some("true"))
    }

    /// The blocks called `kind`.
    pub fn blocks<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Block> {
        self.blocks.iter().filter(move |block| block.kind == kind)
    }

    /// Everything named in here, however deep.
    pub fn references(&self) -> Vec<&Reference> {
        let mut found = Vec::new();
        let mut waiting = vec![self];
        while let Some(body) = waiting.pop() {
            for attribute in &body.attributes {
                attribute.value.collect(&mut found);
            }
            waiting.extend(body.blocks.iter().map(|block| &block.body));
        }
        found
    }
}

impl Expression {
    pub fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn object(&self) -> Option<&[(String, Expression)]> {
        match &self.value {
            Value::Object(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn entry(&self, key: &str) -> Option<&Expression> {
        let entries = self.object()?.iter();
        entries.rev().find(|(name, _)| name == key).map(|(_, v)| v)
    }

    /// Where the text without its quotes stands, if it stands there letter for letter.
    pub fn inside(&self, source: &str) -> Option<Range<usize>> {
        let text = self.text()?;
        let inside = self.span.start + 1..self.span.end.checked_sub(1)?;
        (source.get(inside.clone()) == Some(text)).then_some(inside)
    }

    pub fn references(&self) -> Vec<&Reference> {
        let mut found = Vec::new();
        self.collect(&mut found);
        found
    }

    // Goes no deeper than [`MAX_DEPTH`], which the reader kept to.
    fn collect<'a>(&'a self, found: &mut Vec<&'a Reference>) {
        found.extend(&self.references);
        match &self.value {
            Value::List(items) => items.iter().for_each(|item| item.collect(found)),
            Value::Object(entries) => entries.iter().for_each(|(_, v)| v.collect(found)),
            _ => {}
        }
    }
}

/// Reads a `.tf` file, or one of the others in the same language.
pub fn parse(text: &str) -> Document {
    let (tokens, is_damaged) = lex(text);
    let mut reader = Reader {
        text,
        tokens: &tokens,
        at: 0,
        is_damaged,
    };
    let body = reader.body();
    Document {
        body,
        is_damaged: reader.is_damaged,
    }
}

/// Reads a `.tf.json` file into the blocks it stands for.
pub fn parse_json(text: &str) -> Document {
    let (tokens, is_damaged) = lex(text);
    let reader = Reader {
        text,
        tokens: &tokens,
        at: 0,
        is_damaged,
    };
    let root = reader.expression(0..tokens.len(), 0);
    let mut body = Body::default();
    let entries = root.object().unwrap_or_default();
    for (kind, value) in entries {
        let labels = match kind.as_str() {
            "resource" | "data" | "ephemeral" => 2,
            "module" | "variable" | "output" | "provider" => 1,
            _ => 0,
        };
        unfold(kind, value, labels, &[], &mut body.blocks);
    }
    let is_object = matches!(root.value, Value::Object(_));
    Document {
        body,
        is_damaged: is_damaged || !is_object || !text.trim_end().ends_with('}'),
    }
}

/// `{"azurerm_subnet": {"main": {…}}}` has the labels of a block as keys.
fn unfold(kind: &str, value: &Expression, left: usize, labels: &[&str], into: &mut Vec<Block>) {
    match &value.value {
        Value::List(items) => {
            for item in items {
                unfold(kind, item, left, labels, into);
            }
        }
        Value::Object(entries) if left > 0 => {
            for (label, value) in entries {
                let labels: Vec<&str> = labels.iter().copied().chain([label.as_str()]).collect();
                unfold(kind, value, left - 1, &labels, into);
            }
        }
        Value::Object(entries) => into.push(Block {
            kind: kind.to_owned(),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            start: value.span.start,
            body: body_of(entries),
        }),
        _ => {}
    }
}

/// Only the schema of a provider knows whether an object is a block or a value, so it is both.
fn body_of(entries: &[(String, Expression)]) -> Body {
    let mut body = Body::default();
    for (name, value) in entries {
        body.attributes.push(Attribute {
            name: name.clone(),
            start: value.span.start,
            value: value.clone(),
        });
        let labels = usize::from(name == "backend");
        unfold(name, value, labels, &[], &mut body.blocks);
    }
    body
}

struct Reader<'a> {
    text: &'a str,
    tokens: &'a [Token],
    at: usize,
    is_damaged: bool,
}

impl Reader<'_> {
    fn kind(&self, at: usize) -> Option<Kind> {
        self.tokens.get(at).map(|token| token.kind)
    }

    fn slice(&self, token: Token) -> &str {
        &self.text[token.range()]
    }

    fn body(&mut self) -> Body {
        let mut open: Vec<Block> = Vec::new();
        let mut body = Body::default();
        // Blocks deeper than the limit, which are left out.
        let mut beyond = 0usize;
        while let Some(token) = self.tokens.get(self.at).copied() {
            match token.kind {
                Kind::Newline | Kind::Comma => self.at += 1,
                Kind::Restart => {
                    self.is_damaged |= !open.is_empty();
                    beyond = 0;
                    while let Some(block) = open.pop() {
                        close(block, &mut open, &mut body);
                    }
                    self.at += 1;
                }
                Kind::Close('}') => {
                    self.at += 1;
                    if beyond > 0 {
                        beyond -= 1;
                    } else if let Some(block) = open.pop() {
                        close(block, &mut open, &mut body);
                    } else {
                        self.is_damaged = true;
                    }
                }
                Kind::Word | Kind::TextStart => {
                    let into = open.last_mut().map_or(&mut body, |block| &mut block.body);
                    match self.entry() {
                        Some(Entry::Attribute(attribute)) if beyond == 0 => {
                            into.attributes.push(attribute);
                        }
                        Some(Entry::Block(block)) if open.len() < MAX_BLOCKS => open.push(block),
                        Some(Entry::Block(_)) => {
                            self.is_damaged = true;
                            beyond += 1;
                        }
                        Some(Entry::Attribute(_)) => {}
                        None => self.skip_line(),
                    }
                }
                _ => self.skip_line(),
            }
        }
        self.is_damaged |= !open.is_empty();
        while let Some(block) = open.pop() {
            close(block, &mut open, &mut body);
        }
        body
    }

    fn skip_line(&mut self) {
        self.is_damaged = true;
        while let Some(kind) = self.kind(self.at) {
            if matches!(kind, Kind::Newline | Kind::Restart | Kind::Close('}')) {
                return;
            }
            self.at += 1;
        }
    }

    /// `name = …` or `kind "label" {`. Stays where it is if it is neither.
    fn entry(&mut self) -> Option<Entry> {
        let first = self.tokens[self.at];
        let (name, mut next) = self.name(self.at)?;
        if self.kind(next) == Some(Kind::Equals) {
            let end = self.end(next + 1, self.tokens.len());
            let value = self.expression(next + 1..end, 0);
            self.is_damaged |= value.span.is_empty();
            self.at = end;
            return Some(Entry::Attribute(Attribute {
                name,
                start: first.start,
                value,
            }));
        }
        let mut labels = Vec::new();
        while let Some((label, after)) = self.name(next) {
            labels.push(label);
            next = after;
        }
        if self.kind(next) != Some(Kind::Open('{')) {
            return None;
        }
        self.at = next + 1;
        Some(Entry::Block(Block {
            kind: name,
            labels,
            start: first.start,
            body: Body::default(),
        }))
    }

    /// A word or a quoted text at `at`, and what is behind it.
    fn name(&self, at: usize) -> Option<(String, usize)> {
        let token = *self.tokens.get(at)?;
        match token.kind {
            Kind::Word => Some((self.slice(token).to_owned(), at + 1)),
            Kind::TextStart => {
                let end = self.text_end(at);
                let Value::Text(text) = self.quoted(at..end) else {
                    return None;
                };
                Some((text, end))
            }
            _ => None,
        }
    }

    /// Behind the text that starts at `at`.
    fn text_end(&self, at: usize) -> usize {
        let mut depth = 0usize;
        for (offset, token) in self.tokens[at..].iter().enumerate() {
            match token.kind {
                Kind::TextStart => depth += 1,
                Kind::TextEnd => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return at + offset + 1;
                    }
                }
                _ => {}
            }
        }
        self.tokens.len()
    }

    /// Where the expression that starts at `at` ends: at the end of its line or entry.
    fn end(&mut self, at: usize, limit: usize) -> usize {
        let mut open = Vec::new();
        for next in at..limit {
            match self.tokens[next].kind {
                Kind::Open(sign) => open.push(sign),
                Kind::TextStart => open.push('"'),
                Kind::CodeStart => open.push('$'),
                Kind::TextEnd | Kind::CodeEnd => {
                    open.pop();
                }
                Kind::Close(sign) => {
                    let wanted = match sign {
                        '}' => '{',
                        ']' => '[',
                        _ => '(',
                    };
                    if open.last() != Some(&wanted) {
                        // Of somebody else: what was opened here is being typed.
                        self.is_damaged |= !open.is_empty();
                        return next;
                    }
                    open.pop();
                }
                Kind::Newline | Kind::Comma if open.is_empty() => return next,
                Kind::Restart => {
                    self.is_damaged |= !open.is_empty();
                    return next;
                }
                _ => {}
            }
        }
        limit
    }

    fn expression(&self, range: Range<usize>, depth: usize) -> Expression {
        let is_blank = |at: &usize| self.tokens[*at].kind == Kind::Newline;
        let start = range.clone().find(|at| !is_blank(at)).unwrap_or(range.end);
        let end = range
            .rev()
            .find(|at| !is_blank(at))
            .map_or(start, |at| at + 1);
        let tokens = start..end.max(start);
        let span = match (
            self.tokens.get(tokens.start),
            self.tokens[..tokens.end].last(),
        ) {
            (Some(first), Some(last)) if !tokens.is_empty() => first.start..last.end,
            _ => 0..0,
        };
        let value = self.value(&tokens, depth);
        let references = match value {
            Value::Text(_) | Value::List(_) | Value::Object(_) => Vec::new(),
            _ => self.references(&tokens),
        };
        Expression {
            span,
            value,
            references,
        }
    }

    fn value(&self, tokens: &Range<usize>, depth: usize) -> Value {
        let last = tokens.end.checked_sub(1).and_then(|at| self.kind(at));
        match (self.kind(tokens.start), last) {
            _ if tokens.is_empty() => Value::Other,
            (Some(Kind::TextStart), _) if self.text_end(tokens.start) == tokens.end => {
                self.quoted(tokens.clone())
            }
            _ if depth >= MAX_DEPTH => Value::Other,
            (Some(Kind::Open('[')), Some(Kind::Close(']'))) => {
                let inside = tokens.start + 1..tokens.end - 1;
                self.entries(&inside, depth)
                    .map_or(Value::Other, |entries| {
                        Value::List(entries.into_iter().map(|(_, value)| value).collect())
                    })
            }
            (Some(Kind::Open('{')), Some(Kind::Close('}'))) => {
                let inside = tokens.start + 1..tokens.end - 1;
                self.entries(&inside, depth)
                    .map_or(Value::Other, Value::Object)
            }
            _ => Value::Other,
        }
    }

    /// The entries of a list or an object, with their keys. `None` for `[for …]` and for what
    /// only begins and ends like one, such as `[1][0]`.
    fn entries(&self, inside: &Range<usize>, depth: usize) -> Option<Vec<(String, Expression)>> {
        let mut entries = Vec::new();
        let mut at = inside.start;
        while at < inside.end {
            if matches!(self.kind(at), Some(Kind::Newline | Kind::Comma)) {
                at += 1;
                continue;
            }
            let is_for = self.kind(at) == Some(Kind::Word)
                && self.slice(self.tokens[at]) == "for"
                && self.kind(at + 1) == Some(Kind::Word);
            if is_for {
                return None;
            }
            let key = self.name(at).filter(|(_, next)| {
                *next < inside.end && matches!(self.kind(*next), Some(Kind::Equals | Kind::Colon))
            });
            let start = key.as_ref().map_or(at, |(_, next)| next + 1);
            let end = self.entry_end(start, inside.end)?;
            let key = key.map(|(name, _)| name).unwrap_or_default();
            entries.push((key, self.expression(start..end, depth + 1)));
            at = end;
        }
        Some(entries)
    }

    /// Like [`Self::end`], where everything is known to be closed. `None` if it is not.
    fn entry_end(&self, start: usize, limit: usize) -> Option<usize> {
        let mut depth = 0usize;
        let tokens = self.tokens[start..limit].iter();
        for (offset, token) in tokens.enumerate() {
            match token.kind {
                Kind::Open(_) | Kind::TextStart | Kind::CodeStart => depth += 1,
                Kind::Close(_) | Kind::TextEnd | Kind::CodeEnd => depth = depth.checked_sub(1)?,
                Kind::Newline | Kind::Comma if depth == 0 => return Some(start + offset),
                _ => {}
            }
        }
        Some(limit)
    }

    /// The text from its start to its end, both in `tokens`.
    fn quoted(&self, tokens: Range<usize>) -> Value {
        let inside = tokens.start + 1..tokens.end.saturating_sub(1).max(tokens.start + 1);
        let pieces = &self.tokens[inside.start..inside.end.min(self.tokens.len())];
        let is_heredoc = self.text[self.tokens[tokens.start].range()].starts_with("<<");
        match pieces {
            [] => Value::Text(String::new()),
            [piece] if piece.kind == Kind::Piece && is_heredoc => {
                Value::Text(self.slice(*piece).to_owned())
            }
            [piece] if piece.kind == Kind::Piece => Value::Text(unescaped(self.slice(*piece))),
            [first, .., last] => Value::Template(self.text[first.start..last.end].to_owned()),
            [_] => Value::Other,
        }
    }

    fn references(&self, tokens: &Range<usize>) -> Vec<Reference> {
        let mut found = Vec::new();
        for at in tokens.clone() {
            let is_part = at > tokens.start && self.kind(at - 1) == Some(Kind::Dot);
            if self.kind(at) != Some(Kind::Word) || is_part {
                continue;
            }
            let parts = self.path(at, tokens.end);
            if parts.len() > 1 {
                found.push(Reference(parts));
            }
        }
        found
    }

    fn path(&self, start: usize, limit: usize) -> Vec<String> {
        let mut parts = vec![self.slice(self.tokens[start]).to_owned()];
        let mut at = start + 1;
        while at < limit && parts.len() < MAX_PARTS {
            match self.kind(at) {
                Some(Kind::Open('[')) => {
                    let inside = self.tokens[at..limit.min(at + MAX_INDEX)].iter();
                    let mut depth = 0usize;
                    let end = inside.enumerate().find(|(_, token)| {
                        match token.kind {
                            Kind::Open('[') => depth += 1,
                            Kind::Close(']') => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    });
                    let Some((length, _)) = end else { break };
                    at += length + 1;
                }
                Some(Kind::Dot) if at + 1 < limit => match self.kind(at + 1) {
                    Some(Kind::Word) => {
                        parts.push(self.slice(self.tokens[at + 1]).to_owned());
                        at += 2;
                    }
                    // `x.0.y`, as it was written in former times.
                    Some(Kind::Number) => at += 2,
                    _ => break,
                },
                _ => break,
            }
        }
        parts
    }
}

enum Entry {
    Attribute(Attribute),
    Block(Block),
}

fn close(block: Block, open: &mut [Block], body: &mut Body) {
    let into = open.last_mut().map_or(body, |outer| &mut outer.body);
    into.blocks.push(block);
}

fn unescaped(text: &str) -> String {
    if !text.contains(['\\', '$', '%']) {
        return text.to_owned();
    }
    let text = text.replace("$${", "${").replace("%%{", "%{");
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => plain.push('\n'),
            Some('r') => plain.push('\r'),
            Some('t') => plain.push('\t'),
            Some(sign @ ('u' | 'U')) => {
                let length = if sign == 'u' { 4 } else { 8 };
                let digits: String = chars.by_ref().take(length).collect();
                let code = u32::from_str_radix(&digits, 16).ok();
                plain.push(code.and_then(char::from_u32).unwrap_or('\u{fffd}'));
            }
            Some(other) => plain.push(other),
            None => {}
        }
    }
    plain
}

#[cfg(test)]
mod tests;
