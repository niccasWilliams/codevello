//! Takes a command line apart into its commands and their words, exactly as the shell would.
//! Whatever the shell would replace, expand or run on the side is refused instead.

use super::Syntax;
use std::iter::Peekable;
use std::str::Chars;

/// One command between two separators.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Part {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
    /// A `|` or `||` ends it: what follows does not go on from where this one leaves the shell.
    pub detached: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Word {
    pub text: String,
    /// It holds a `*`, `?` or `[` outside quotes, which the shell or a cmdlet expands.
    pub glob: bool,
    /// Something was quoted, so an empty text is still a word and digits are no descriptor.
    quoted: bool,
}

/// A file the shell opens for a command.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Redirect {
    From(Word),
    To(Word),
}

type Refusal = String;

fn hides(what: &str) -> Refusal {
    format!("{what} hides what it will do")
}

pub(super) fn split(command: &str, syntax: Syntax) -> Result<Vec<Part>, Refusal> {
    let (parts, outcome) = read(command, syntax);
    outcome.map(|()| parts)
}

/// The commands a line begins with, up to the first thing that cannot be taken apart.
pub(super) fn readable(command: &str, syntax: Syntax) -> Vec<Part> {
    read(command, syntax).0
}

fn read(command: &str, syntax: Syntax) -> (Vec<Part>, Result<(), Refusal>) {
    let odd = |c: char| {
        let control = c.is_control() && !matches!(c, '\n' | '\t' | '\r');
        control || (c.is_whitespace() && !c.is_ascii()) || is_invisible(c)
    };
    if command.chars().any(odd) {
        return (Vec::new(), Err(hides("an invisible character")));
    }
    // PowerShell reads typographic quotes and dashes as the plain ones.
    let typographic = |c: char| matches!(c, '\u{2013}'..='\u{2015}' | '\u{2018}'..='\u{201f}');
    if syntax == Syntax::PowerShell && command.chars().any(typographic) {
        return (Vec::new(), Err(hides("a typographic quote or dash")));
    }
    let mut splitter = Splitter {
        syntax,
        rest: command.chars().peekable(),
        parts: Vec::new(),
        part: Part::default(),
        word: None,
        joined: false,
    };
    let outcome = splitter.run();
    (splitter.parts, outcome)
}

/// Characters that take no room on screen or turn the reading direction around.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
    )
}

struct Splitter<'a> {
    syntax: Syntax,
    rest: Peekable<Chars<'a>>,
    parts: Vec<Part>,
    part: Part,
    word: Option<Word>,
    /// The last separator needs another command behind it.
    joined: bool,
}

impl Splitter<'_> {
    fn run(&mut self) -> Result<(), Refusal> {
        while let Some(c) = self.rest.next() {
            match c {
                ' ' | '\t' => self.end_word(),
                '\r' if self.syntax == Syntax::PowerShell => self.end_word(),
                '\n' => {
                    self.end_word();
                    if !self.part_is_empty() {
                        self.end_part(false)?;
                    }
                }
                ';' => self.end_part(false)?,
                '|' if self.syntax == Syntax::Posix && self.takes('|') => self.detach()?,
                '|' if !matches!(self.rest.peek(), Some('|' | '&')) => self.detach()?,
                '&' if self.syntax == Syntax::Posix && self.takes('&') => self.end_part(true)?,
                '&' if self.syntax == Syntax::Posix => {
                    return Err("it goes on in the background with `&`".to_owned())
                }
                '>' | '<' => self.redirect(c)?,
                _ => self.push(c)?,
            }
        }
        self.end_word();
        if self.part_is_empty() {
            return if self.joined {
                Err(unfinished())
            } else {
                Ok(())
            };
        }
        self.end_part(false)
    }

    fn takes(&mut self, wanted: char) -> bool {
        self.rest.next_if_eq(&wanted).is_some()
    }

    fn part_is_empty(&self) -> bool {
        self.word.is_none() && self.part == Part::default()
    }

    fn end_word(&mut self) {
        self.part.words.extend(self.word.take());
    }

    fn end_part(&mut self, joins: bool) -> Result<(), Refusal> {
        self.end_word();
        if self.part.words.is_empty() {
            return Err(unfinished());
        }
        self.parts.push(std::mem::take(&mut self.part));
        self.joined = joins;
        Ok(())
    }

    fn detach(&mut self) -> Result<(), Refusal> {
        self.part.detached = true;
        self.end_part(true)
    }

    /// Adds one character of a command line, or a whole quoted text, to the current word.
    fn push(&mut self, c: char) -> Result<(), Refusal> {
        let starts = self.word.is_none();
        match (c, self.syntax) {
            ('$' | '`' | '(' | ')' | '{' | '}' | '|' | '&', _) => {
                return Err(hides(&format!("`{c}`")));
            }
            ('#', _) | ('!', Syntax::Posix) | ('@', Syntax::PowerShell) if starts => {
                return Err(hides(&format!("`{c}` at the start of a word")));
            }
            ('\'' | '"', Syntax::Posix) => return self.quoted(c),
            ('\'' | '"', Syntax::PowerShell) => return self.quoted_whole(c),
            ('\\', Syntax::Posix) => {
                let Some(next) = self.rest.next().filter(|next| *next != '\n') else {
                    return Err(hides("a `\\` at the end of a line"));
                };
                let word = self.word.get_or_insert_default();
                word.text.push(next);
                word.quoted = true;
                return Ok(());
            }
            _ => {}
        }
        let word = self.word.get_or_insert_default();
        word.glob |= matches!(c, '*' | '?' | '[');
        word.text.push(c);
        Ok(())
    }

    /// A quoted text of a POSIX shell, which may be any part of a word.
    fn quoted(&mut self, quote: char) -> Result<(), Refusal> {
        let word = self.word.get_or_insert_default();
        word.quoted = true;
        loop {
            match self.rest.next() {
                None => return Err(unfinished()),
                Some(c) if c == quote => return Ok(()),
                Some(c @ ('$' | '`')) if quote == '"' => return Err(hides(&format!("`{c}`"))),
                Some('\\') if quote == '"' => match self.rest.peek() {
                    Some('$' | '`' | '"' | '\\') => word.text.extend(self.rest.next()),
                    Some('\n') => return Err(hides("a `\\` at the end of a line")),
                    _ => word.text.push('\\'),
                },
                Some(c) => word.text.push(c),
            }
        }
    }

    /// A quoted text of PowerShell. Only one that makes up a whole word is taken: how the rest
    /// is put together, and handed on to a program, depends on the version.
    fn quoted_whole(&mut self, quote: char) -> Result<(), Refusal> {
        let mut text = String::new();
        loop {
            match self.rest.next() {
                None => return Err(unfinished()),
                Some(c) if c == quote => break,
                Some(c @ ('$' | '`')) if quote == '"' => return Err(hides(&format!("`{c}`"))),
                Some(c) => text.push(c),
            }
        }
        let ends = |c: &char| matches!(c, ' ' | '\t' | '\r' | '\n' | ';' | '|');
        let whole = self.word.is_none() && self.rest.peek().is_none_or(ends);
        if !whole || text.contains('"') || text.ends_with('\\') {
            return Err(hides("a quote inside a word"));
        }
        self.word = Some(Word {
            // A cmdlet expands wildcards in quotes as well.
            glob: text.contains(['*', '?', '[']),
            text,
            quoted: true,
        });
        Ok(())
    }

    fn redirect(&mut self, sign: char) -> Result<(), Refusal> {
        // Digits right in front name the stream; `*` does in PowerShell.
        let is_stream = |word: &Word| {
            let digits = word.text.chars().all(|c| c.is_ascii_digit());
            !word.quoted && (digits || (word.text == "*" && self.syntax == Syntax::PowerShell))
        };
        if self.word.as_ref().is_some_and(is_stream) {
            self.word = None;
        }
        self.end_word();
        if sign == '<' {
            if self.syntax == Syntax::PowerShell
                || matches!(self.rest.peek(), Some('<' | '&' | '>'))
            {
                return Err(hides("text handed over with `<`"));
            }
            let from = self.target()?;
            self.part.redirects.push(Redirect::From(from));
            return Ok(());
        }
        let _ = self.takes('>') || self.takes('|');
        if self.takes('&') {
            // `2>&1`: one stream goes where another one does.
            let target = self.target()?;
            let known = !target.quoted && matches!(target.text.as_str(), "1" | "2");
            return if known {
                Ok(())
            } else {
                Err(hides("a redirection"))
            };
        }
        if self.syntax == Syntax::PowerShell && self.discards() {
            return Ok(());
        }
        let to = self.target()?;
        self.part.redirects.push(Redirect::To(to));
        Ok(())
    }

    /// Whether PowerShell's `$null` follows, which it then skips.
    fn discards(&mut self) -> bool {
        let mut ahead = self.rest.clone();
        while ahead.next_if_eq(&' ').is_some() {}
        let null = "$null".chars().all(|c| ahead.next_if_eq(&c).is_some());
        let ends = ahead
            .peek()
            .is_none_or(|c| matches!(c, ' ' | '\n' | '\r' | ';' | '|'));
        if null && ends {
            self.rest = ahead;
        }
        null && ends
    }

    /// The word right behind a redirection sign.
    fn target(&mut self) -> Result<Word, Refusal> {
        while self.rest.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        while let Some(c) = self.rest.peek().copied() {
            if matches!(c, ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '<' | '>') {
                break;
            }
            self.rest.next();
            self.push(c)?;
        }
        self.word.take().ok_or_else(unfinished)
    }
}

fn unfinished() -> Refusal {
    "it is not a complete command line".to_owned()
}
