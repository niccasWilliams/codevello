//! From text to tokens. Never fails and never goes deeper into the stack, whatever the text is.

use std::collections::HashMap;
use std::ops::Range;

/// Texts and interpolations inside of each other. Deeper, `${` is taken for text.
const MAX_MODES: usize = 64;
/// Words a block at the top of a file begins with.
const TOP: [&str; 13] = [
    "resource",
    "data",
    "module",
    "variable",
    "output",
    "provider",
    "terraform",
    "locals",
    "moved",
    "import",
    "removed",
    "check",
    "ephemeral",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    Number,
    /// `{`, `[` or `(`.
    Open(char),
    Close(char),
    Newline,
    Equals,
    Comma,
    Colon,
    Dot,
    /// A quoted text or a heredoc, up to its [`Kind::TextEnd`].
    TextStart,
    /// Text between interpolations, as it is written.
    Piece,
    CodeStart,
    CodeEnd,
    TextEnd,
    /// A new block at the top of the file: whatever is open was forgotten.
    Restart,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }
}

/// What the text is inside of.
enum Mode {
    Quote,
    /// Ends where the line with its mark begins; `after` is behind the mark.
    Heredoc {
        end: usize,
        after: usize,
    },
    /// `${…}`, with the braces opened in there.
    Code {
        braces: usize,
    },
}

struct Lexer<'a> {
    text: &'a str,
    at: usize,
    modes: Vec<Mode>,
    tokens: Vec<Token>,
    /// Lines by what stands on them, to find the end of a heredoc. Made for the first one.
    lines: Option<HashMap<&'a str, Vec<usize>>>,
    is_damaged: bool,
}

/// The tokens, and whether something was never closed.
pub(super) fn lex(text: &str) -> (Vec<Token>, bool) {
    let mut lexer = Lexer {
        text,
        at: if text.starts_with('\u{feff}') { 3 } else { 0 },
        modes: Vec::new(),
        tokens: Vec::new(),
        lines: None,
        is_damaged: false,
    };
    lexer.restart_here();
    while lexer.at < text.len() {
        match lexer.modes.last() {
            Some(Mode::Quote) => lexer.quoted(),
            Some(&Mode::Heredoc { end, after }) => lexer.heredoc(end, after),
            _ => lexer.code(),
        }
    }
    lexer.close_all();
    (lexer.tokens, lexer.is_damaged)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn push(&mut self, kind: Kind, length: usize) {
        let start = self.at;
        self.at += length;
        self.tokens.push(Token {
            kind,
            start,
            end: self.at,
        });
    }

    fn close_all(&mut self) {
        while let Some(mode) = self.modes.pop() {
            self.is_damaged = true;
            let kind = match mode {
                Mode::Code { .. } => Kind::CodeEnd,
                _ => Kind::TextEnd,
            };
            self.push(kind, 0);
        }
    }

    /// At the start of a line: a block at the top of a file begins here, so everything that is
    /// still open is something half written further up.
    fn restart_here(&mut self) {
        let rest = self.rest();
        let word = rest
            .find(|c: char| !c.is_ascii_lowercase())
            .unwrap_or(rest.len());
        if !TOP.contains(&&rest[..word]) || !rest[word..].starts_with([' ', '{', '"']) {
            return;
        }
        let line = rest[word..].lines().next().unwrap_or_default();
        if !line.contains('{') || line.trim_start().starts_with('=') {
            return;
        }
        if self
            .modes
            .iter()
            .any(|mode| matches!(mode, Mode::Heredoc { .. }))
        {
            return;
        }
        self.close_all();
        self.push(Kind::Restart, 0);
    }

    fn newline(&mut self) {
        self.push(Kind::Newline, 1);
        self.restart_here();
    }

    fn code(&mut self) {
        let rest = self.rest();
        let Some(first) = rest.chars().next() else {
            return;
        };
        match first {
            '\n' => self.newline(),
            '#' => self.at += rest.find('\n').unwrap_or(rest.len()),
            '/' if rest.starts_with("//") => self.at += rest.find('\n').unwrap_or(rest.len()),
            '/' if rest.starts_with("/*") => {
                let end = rest[2..].find("*/").map(|at| at + 4);
                self.is_damaged |= end.is_none();
                // Not closed: only this line is taken for a comment.
                self.at += end.unwrap_or_else(|| rest.find('\n').unwrap_or(rest.len()));
            }
            '"' => {
                self.push(Kind::TextStart, 1);
                self.modes.push(Mode::Quote);
            }
            '<' if rest.starts_with("<<") => self.heredoc_start(rest),
            '{' => {
                if let Some(Mode::Code { braces }) = self.modes.last_mut() {
                    *braces += 1;
                }
                self.push(Kind::Open('{'), 1);
            }
            '}' => match self.modes.last_mut() {
                Some(Mode::Code { braces: 0 }) => {
                    self.modes.pop();
                    self.push(Kind::CodeEnd, 1);
                }
                Some(Mode::Code { braces }) => {
                    *braces -= 1;
                    self.push(Kind::Close('}'), 1);
                }
                _ => self.push(Kind::Close('}'), 1),
            },
            '[' | '(' => self.push(Kind::Open(first), 1),
            ']' | ')' => self.push(Kind::Close(first), 1),
            '=' if !rest.starts_with("==") && !rest.starts_with("=>") => {
                self.push(Kind::Equals, 1);
            }
            '=' => self.push(Kind::Other, 2),
            '!' | '<' | '>' if rest[1..].starts_with('=') => self.push(Kind::Other, 2),
            ',' => self.push(Kind::Comma, 1),
            ':' => self.push(Kind::Colon, 1),
            '.' if rest.starts_with("...") => self.push(Kind::Other, 3),
            '.' => self.push(Kind::Dot, 1),
            // In JSON, the quotes inside of an interpolation are escaped.
            '\\' => {
                let next = rest[1..].chars().next().filter(|c| *c != '\n');
                self.push(Kind::Other, 1 + next.map_or(0, char::len_utf8));
            }
            _ if first.is_ascii_digit() => {
                let end = rest
                    .find(|c: char| !c.is_ascii_alphanumeric())
                    .unwrap_or(rest.len());
                let fraction = rest[end..].strip_prefix('.').map(|after| {
                    after
                        .find(|c: char| !c.is_ascii_digit())
                        .unwrap_or(after.len())
                });
                let fraction = fraction.filter(|length| *length > 0);
                self.push(Kind::Number, end + fraction.map_or(0, |length| length + 1));
            }
            _ if first.is_alphabetic() || first == '_' => {
                let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                self.push(Kind::Word, end);
            }
            _ if first.is_whitespace() => self.at += first.len_utf8(),
            _ => self.push(Kind::Other, first.len_utf8()),
        }
    }

    /// `${` or `%{` at the start of `rest`, unless it is written twice, which stands for itself.
    fn opens(&mut self) -> bool {
        let rest = self.rest();
        let before = self.text[..self.at].chars().next_back();
        let sign = rest.chars().next();
        let is_code = rest.starts_with("${") || rest.starts_with("%{");
        if !is_code || before == sign || self.modes.len() >= MAX_MODES {
            return false;
        }
        self.push(Kind::CodeStart, 2);
        self.modes.push(Mode::Code { braces: 0 });
        true
    }

    fn quoted(&mut self) {
        let start = self.at;
        while self.at < self.text.len() {
            let rest = self.rest();
            let end = rest.find(['"', '\\', '\n', '$', '%']).unwrap_or(rest.len());
            self.at += end;
            match rest[end..].chars().next() {
                Some('\\') => {
                    let next = rest[end + 1..].chars().next().filter(|c| *c != '\n');
                    self.at += 1 + next.map_or(0, char::len_utf8);
                }
                Some('$' | '%') => {
                    let here = self.at;
                    self.piece(start);
                    if self.opens() {
                        return;
                    }
                    // Only a sign: it belongs to the text around it.
                    if here > start {
                        self.tokens.pop();
                    }
                    self.at = here + 1;
                }
                Some(end) => {
                    self.piece(start);
                    self.modes.pop();
                    // A quoted text ends on its line; without a quote it is being typed.
                    let length = usize::from(end == '"');
                    self.is_damaged |= length == 0;
                    self.push(Kind::TextEnd, length);
                    return;
                }
                None => {}
            }
        }
        self.piece(start);
    }

    fn piece(&mut self, start: usize) {
        if self.at > start {
            self.tokens.push(Token {
                kind: Kind::Piece,
                start,
                end: self.at,
            });
        }
    }

    fn heredoc_start(&mut self, rest: &'a str) {
        let opening = if rest.starts_with("<<-") { 3 } else { 2 };
        let line = rest.find('\n').unwrap_or(rest.len());
        let mark = rest[opening..line].trim();
        let start = self.at + line + 1;
        let is_mark = !mark.is_empty() && mark.chars().all(is_word);
        let Some(end) = is_mark.then(|| self.line_with(mark, start)).flatten() else {
            self.is_damaged |= is_mark;
            self.push(Kind::Other, 2);
            return;
        };
        let after = self.text[end..]
            .find('\n')
            .map_or(self.text.len(), |at| end + at);
        self.push(Kind::TextStart, line + 1);
        self.modes.push(Mode::Heredoc { end, after });
    }

    /// The first line from `from` on that has nothing but `mark` on it.
    fn line_with(&mut self, mark: &str, from: usize) -> Option<usize> {
        let text = self.text;
        let lines = self.lines.get_or_insert_with(|| {
            let mut lines: HashMap<&str, Vec<usize>> = HashMap::new();
            let mut at = 0;
            for line in text.split_inclusive('\n') {
                let shown = line.trim();
                if !shown.is_empty() && shown.chars().all(is_word) {
                    lines.entry(shown).or_default().push(at);
                }
                at += line.len();
            }
            lines
        });
        let places = lines.get(mark)?;
        let next = places.partition_point(|place| *place < from);
        places.get(next).copied()
    }

    fn heredoc(&mut self, end: usize, after: usize) {
        let start = self.at;
        while self.at < end {
            let found = self.text[self.at..end].find(['$', '%']);
            self.at = found.map_or(end, |at| self.at + at);
            if self.at >= end {
                break;
            }
            let here = self.at;
            self.piece(start);
            if self.opens() {
                return;
            }
            if here > start {
                self.tokens.pop();
            }
            self.at = here + 1;
        }
        // Behind the mark if an interpolation was never closed.
        if self.at <= end {
            self.piece(start);
            self.at = after;
        }
        self.modes.pop();
        self.push(Kind::TextEnd, 0);
    }
}
