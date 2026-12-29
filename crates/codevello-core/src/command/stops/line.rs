//! Reads a command line the way a shell does and hands each command on to be judged.
//!
//! Unlike [`super::super::words`], which refuses whatever it cannot take apart, this goes
//! through everything: what stands in a substitution is judged as a line of its own, and what a
//! variable or a substitution yields is carried along as unknown.

use super::super::Syntax;
use super::{Halt, Outcome, State};

/// How much is certain about a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Known {
    /// It is what it says.
    Exactly,
    /// One of the values a loop goes through.
    OneOf,
    /// The name of some file below a folder of the project.
    Listed,
    /// A variable or another command decides.
    No,
}

#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about how it is written"
)]
pub(super) struct Word {
    pub text: String,
    pub known: Known,
    /// It holds a `*`, `?` or `[` that the shell or a cmdlet expands.
    pub glob: bool,
    /// Something in it was quoted, so an empty text is still a word.
    pub quoted: bool,
    /// It begins with a quote, which makes it a value in PowerShell.
    pub string: bool,
    /// It holds a `{` outside quotes.
    braces: bool,
}

/// The word with each of the values [`EACH`] stands for in it.
fn for_each(word: Word, each: &[Word]) -> Vec<Word> {
    if !word.text.contains(EACH) || each.is_empty() {
        return vec![word];
    }
    let with = |value: &Word| Word {
        text: word.text.replace(EACH, &value.text),
        glob: word.glob || value.glob,
        known: if word.known == Known::Exactly && value.known == Known::Exactly {
            Known::OneOf
        } else {
            Known::No
        },
        ..word.clone()
    };
    each.iter().map(with).collect()
}

/// The parts of `f%.ts`, which is the value of `f` without that ending.
fn without_ending(body: &str) -> Option<(&str, &str)> {
    let (name, end) = body.split_once('%')?;
    let plain = end
        .strip_prefix('.')?
        .chars()
        .all(|c| c.is_ascii_alphanumeric());
    (plain && !name.is_empty() && name.chars().all(is_name)).then_some((name, end))
}

impl Word {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..Self::default()
        }
    }

    pub fn unsure(text: &str, known: Known) -> Self {
        Self {
            known,
            ..Self::plain(text)
        }
    }

    /// The same word with another text, as sure or unsure as before.
    pub fn with(&self, text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..self.clone()
        }
    }

    /// Whether the text is all there is to know.
    pub fn is_exact(&self) -> bool {
        self.known == Known::Exactly && !self.glob
    }
}

impl Default for Word {
    fn default() -> Self {
        Self {
            text: String::new(),
            known: Known::Exactly,
            glob: false,
            quoted: false,
            string: false,
            braces: false,
        }
    }
}

/// What a command reads from another one or from the line itself.
#[derive(Debug, Clone)]
pub(super) enum Feed {
    Text(String),
    /// Names of files below a folder of the project.
    Listed,
    Unknown,
}

/// What stands between two commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Separator {
    End,
    Background,
    And,
    Or,
    Pipe,
    Open,
    Close,
}

#[derive(Debug, Default)]
pub(super) struct Command {
    pub words: Vec<Word>,
    pub writes: Vec<Word>,
    pub reads: Vec<Word>,
    pub input: Option<Feed>,
    /// PowerShell's `&` or `.` in front: what follows is run, also if it is quoted.
    pub called: bool,
    /// The variable PowerShell puts the result into.
    pub assigns: Option<String>,
}

impl Command {
    fn is_empty(&self) -> bool {
        self.words.is_empty() && self.writes.is_empty() && self.reads.is_empty()
    }
}

/// Stands in a word for the values of a loop until the word is complete.
const EACH: char = '\u{1}';
/// Stands for a script block of PowerShell, which has been judged by then.
pub(super) const BLOCK: &str = "{}";

pub(super) struct Line<'a, 's> {
    text: Vec<char>,
    at: usize,
    pub state: &'s mut State<'a>,
    word: Option<Word>,
    /// The values [`EACH`] stands for.
    each: Vec<Word>,
    command: Command,
    /// What ended the command before.
    after: Separator,
    piped: Option<Feed>,
    open: usize,
}

impl<'a, 's> Line<'a, 's> {
    pub fn new(text: &str, state: &'s mut State<'a>) -> Self {
        Self {
            text: text.chars().collect(),
            at: 0,
            state,
            word: None,
            each: Vec::new(),
            command: Command::default(),
            after: Separator::End,
            piped: None,
            open: 0,
        }
    }

    fn is_posix(&self) -> bool {
        self.state.syntax == Syntax::Posix
    }

    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn takes(&mut self, wanted: char) -> bool {
        let there = self.peek() == Some(wanted);
        self.at += usize::from(there);
        there
    }

    pub fn run(mut self) -> Outcome {
        while let Some(c) = self.next() {
            let starts = self.word.is_none();
            match c {
                ' ' | '\t' | '\r' => self.end_word(),
                '\n' => self.end(Separator::End)?,
                '#' if starts => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '<' if !self.is_posix() && self.peek() == Some('#') => {
                    while self.next().is_some_and(|c| c != '#' || !self.takes('>')) {}
                }
                ',' if !self.is_posix() => self.end_word(),
                ';' => {
                    while self.takes(';') || (self.is_posix() && self.takes('&')) {}
                    self.end(Separator::End)?;
                }
                '|' if self.takes('|') => self.end(Separator::Or)?,
                '|' => {
                    self.takes('&');
                    self.end(Separator::Pipe)?;
                }
                '&' if self.takes('&') => self.end(Separator::And)?,
                '&' if self.is_posix() && self.peek() == Some('>') => {
                    self.at += 1;
                    self.redirect('>')?;
                }
                '&' if !self.is_posix() && starts && self.command.words.is_empty() => {
                    self.command.called = true;
                }
                '&' => self.end(Separator::Background)?,
                '(' if self.is_posix() => self.open()?,
                ')' => {
                    self.end(Separator::Close)?;
                    self.open = self.open.saturating_sub(1);
                }
                '>' | '<' => self.redirect(c)?,
                _ => self.push(c)?,
            }
        }
        self.end(Separator::End)
    }

    /// Adds one character, or all that a quote or a `$` begins, to the current word.
    fn push(&mut self, c: char) -> Outcome {
        let posix = self.is_posix();
        match c {
            '\\' if posix => match self.next() {
                Some('\n') | None => {}
                Some(c) => self.literal(c),
            },
            '`' if posix => {
                let body = self.until_backtick()?;
                self.substitute(&body)?;
            }
            '`' => match self.next() {
                Some('\n') | None => {}
                Some(c) => self.word.get_or_insert_default().text.push(c),
            },
            '\'' => self.single_quoted()?,
            '"' => self.double_quoted()?,
            '$' => self.dollar(false)?,
            '@' if !posix && matches!(self.peek(), Some('\'' | '"')) => self.here_string()?,
            '@' if !posix && matches!(self.peek(), Some('(' | '{')) => {}
            '(' if !posix => {
                let body = self.balanced(c)?;
                self.substitute(&body)?;
            }
            '{' if !posix => {
                let body = self.balanced(c)?;
                self.state.aside(&body)?;
                self.word.get_or_insert_default().text.push_str(BLOCK);
            }
            _ => {
                let word = self.word.get_or_insert_default();
                word.glob |= matches!(c, '*' | '?' | '[');
                word.braces |= c == '{';
                word.text.push(c);
            }
        }
        Ok(())
    }

    fn literal(&mut self, c: char) {
        let word = self.word.get_or_insert_default();
        word.quoted = true;
        word.text.push(c);
    }

    fn unknown(&mut self) {
        self.word.get_or_insert_default().known = Known::No;
    }

    /// Begins a quoted text, which may be any part of a word.
    fn quote(&mut self) {
        let string = self.word.is_none();
        let word = self.word.get_or_insert_default();
        word.string |= string;
        word.quoted = true;
    }

    fn single_quoted(&mut self) -> Outcome {
        self.quote();
        loop {
            match self.next() {
                None => return Err(Halt::Unreadable),
                Some('\'') if !self.is_posix() && self.takes('\'') => self.literal('\''),
                Some('\'') => break,
                Some(c) => self.literal(c),
            }
        }
        self.expands_when_quoted();
        Ok(())
    }

    fn double_quoted(&mut self) -> Outcome {
        self.quote();
        let posix = self.is_posix();
        loop {
            match self.next() {
                None => return Err(Halt::Unreadable),
                Some('"') if !posix && self.takes('"') => self.literal('"'),
                Some('"') => break,
                Some(c) => self.quoted_char(c)?,
            }
        }
        self.expands_when_quoted();
        Ok(())
    }

    /// A cmdlet expands wildcards in quotes as well.
    fn expands_when_quoted(&mut self) {
        let posix = self.is_posix();
        if let (false, Some(word)) = (posix, &mut self.word) {
            word.glob |= word.text.contains(['*', '?']);
        }
    }

    /// One character inside double quotes or of a here document.
    fn quoted_char(&mut self, c: char) -> Outcome {
        let posix = self.is_posix();
        match c {
            '$' => self.dollar(true)?,
            '`' if posix => {
                let body = self.until_backtick()?;
                self.substitute(&body)?;
            }
            '\\' if posix => match self.peek() {
                Some(c @ ('$' | '`' | '"' | '\\')) => {
                    self.at += 1;
                    self.literal(c);
                }
                Some('\n') => self.at += 1,
                _ => self.literal('\\'),
            },
            '`' => {
                if let Some(c) = self.next() {
                    self.literal(c);
                }
            }
            _ => self.literal(c),
        }
        Ok(())
    }

    /// `@'…'@` and `@"…"@`.
    fn here_string(&mut self) -> Outcome {
        let quote = self.next().ok_or(Halt::Unreadable)?;
        self.quote();
        loop {
            match self.next() {
                None => return Err(Halt::Unreadable),
                Some('\n') if self.peek() == Some(quote) && self.is_at(1, '@') => {
                    self.at += 2;
                    return Ok(());
                }
                Some(c) if quote == '"' => self.quoted_char(c)?,
                Some(c) => self.literal(c),
            }
        }
    }

    fn is_at(&self, ahead: usize, wanted: char) -> bool {
        self.text.get(self.at + ahead) == Some(&wanted)
    }

    fn until_backtick(&mut self) -> Result<String, Halt> {
        let mut body = String::new();
        loop {
            match self.next() {
                None => return Err(Halt::Unreadable),
                Some('`') => return Ok(body),
                Some('\\') if matches!(self.peek(), Some('`' | '\\' | '$')) => {
                    body.extend(self.next());
                }
                Some(c) => body.push(c),
            }
        }
    }

    /// The text up to the bracket that closes the one just read.
    fn balanced(&mut self, opened: char) -> Result<String, Halt> {
        let closes = if opened == '(' { ')' } else { '}' };
        let start = self.at;
        let mut depth = 1;
        while let Some(c) = self.next() {
            match c {
                '\\' if self.is_posix() => self.at += 1,
                '`' if !self.is_posix() => self.at += 1,
                '\'' | '"' => self.skip_quoted(c),
                _ if c == opened => depth += 1,
                _ if c == closes => {
                    depth -= 1;
                    if depth == 0 {
                        let body: String = self.text[start..self.at - 1].iter().collect();
                        // A bracket behind the pattern of a `case` closes nothing.
                        let mut words = body.split(|c: char| !c.is_ascii_alphanumeric());
                        return if words.any(|word| word == "case") {
                            Err(Halt::Unreadable)
                        } else {
                            Ok(body)
                        };
                    }
                }
                _ => {}
            }
        }
        Err(Halt::Unreadable)
    }

    fn skip_quoted(&mut self, quote: char) {
        let escape = if self.is_posix() { '\\' } else { '`' };
        while let Some(c) = self.next() {
            if c == quote {
                return;
            }
            self.at += usize::from(quote == '"' && c == escape);
        }
    }

    /// What `$` begins. Text that is known is put in, everything else leaves the word unknown.
    fn dollar(&mut self, quoted: bool) -> Outcome {
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let body = self.balanced('(')?;
                self.substitute(&body)
            }
            Some('{') => {
                self.at += 1;
                let body = self.balanced('{')?;
                if let Some((name, end)) = without_ending(&body).filter(|_| self.is_posix()) {
                    let shorten = |value: Word| {
                        let text = value.text.strip_suffix(end).unwrap_or(&value.text);
                        value.with(text)
                    };
                    let values = self.state.value(name);
                    let values: Option<Vec<Word>> =
                        values.map(|values| values.into_iter().map(shorten).collect());
                    self.insert(values.as_deref(), quoted);
                    return Ok(());
                }
                if !body.is_empty() && body.chars().all(is_name) {
                    self.variable(&body, quoted);
                    return Ok(());
                }
                self.unknown();
                self.state.expanded(&body).map(drop)
            }
            Some('\'') if self.is_posix() && !quoted => {
                // `$'\x67'` is written to be read by nobody.
                let start = self.at + 1;
                self.at = start;
                while let Some(c) = self.next() {
                    match c {
                        '\'' => break,
                        '\\' => self.at += 1,
                        _ => {}
                    }
                }
                let end = self.at.min(self.text.len()).saturating_sub(1).max(start);
                let body = &self.text[start.min(end)..end];
                let hides = body.contains(&'\\');
                for at in start.min(end)..end {
                    self.literal(self.text[at]);
                }
                if hides {
                    self.unknown();
                }
                Ok(())
            }
            Some('"') if self.is_posix() && !quoted => Ok(()),
            Some(c) if is_name(c) || (!self.is_posix() && c == ':') => {
                let digit = c.is_ascii_digit();
                let mut name = String::new();
                while let Some(c) = self.peek() {
                    let more = is_name(c) || (!self.is_posix() && !quoted && c == ':');
                    if !more || (digit && !name.is_empty()) {
                        break;
                    }
                    self.at += 1;
                    name.push(c);
                }
                self.variable(&name, quoted);
                Ok(())
            }
            Some('?') if !self.is_posix() => {
                self.at += 1;
                self.unknown();
                Ok(())
            }
            Some('@' | '*' | '#' | '?' | '$' | '!' | '-') if self.is_posix() => {
                self.at += 1;
                self.unknown();
                Ok(())
            }
            _ => {
                self.literal('$');
                Ok(())
            }
        }
    }

    fn variable(&mut self, name: &str, quoted: bool) {
        let posix = self.is_posix();
        if !posix {
            let assigns = !quoted && self.word.is_none() && self.command.words.is_empty();
            let mut ahead = self.at;
            while self.text.get(ahead) == Some(&' ') {
                ahead += 1;
            }
            let sign = self.text.get(ahead) == Some(&'=') && self.text.get(ahead + 1) != Some(&'=');
            if assigns && sign {
                self.at = ahead + 1;
                self.command.assigns = Some(name.to_lowercase());
                return;
            }
            if matches!(name.to_lowercase().as_str(), "null" | "true" | "false") {
                name.chars().for_each(|c| self.literal(c));
                return;
            }
            // `$x.Name` and `$x[0]` are something else than `$x`.
            if !quoted && matches!(self.peek(), Some('.' | '[')) {
                self.unknown();
                return;
            }
        }
        let values = self.state.value(name);
        self.insert(values.as_deref(), quoted);
    }

    /// Puts what a variable can stand for into the word.
    fn insert(&mut self, values: Option<&[Word]>, quoted: bool) {
        let posix = self.is_posix();
        match values {
            Some([value]) => {
                self.word.get_or_insert_default().quoted |= quoted;
                for c in value.text.chars() {
                    if posix && !quoted && c.is_ascii_whitespace() {
                        self.end_word();
                    } else {
                        self.word.get_or_insert_default().text.push(c);
                    }
                }
                let word = self.word.get_or_insert_default();
                word.glob |= value.glob && !(quoted && posix);
                if value.known != Known::Exactly {
                    word.known = value.known;
                }
            }
            Some(values) if self.each.is_empty() => {
                self.each = values.to_vec();
                let word = self.word.get_or_insert_default();
                word.quoted |= quoted;
                word.text.push(EACH);
            }
            _ => self.unknown(),
        }
    }

    /// Judges what runs inside `$(…)`, backticks or a block, and puts its result into the word
    /// where that is known.
    fn substitute(&mut self, body: &str) -> Outcome {
        if let Some(text) = self.state.yields(body) {
            let word = self.word.get_or_insert_default();
            word.quoted = true;
            word.text.push_str(&text);
            return Ok(());
        }
        self.unknown();
        // `$((…))` calculates; only what is substituted in it runs.
        if self.is_posix() && body.starts_with('(') && body.ends_with(')') {
            return self.state.expanded(body).map(drop);
        }
        self.state.aside(body)
    }

    fn open(&mut self) -> Outcome {
        if self.takes('(') {
            if self.word.is_none() && self.command.words.is_empty() {
                let body = self.balanced('(')?;
                self.takes(')');
                return self.state.expanded(&body).map(drop);
            }
            self.at -= 1;
        }
        self.end(Separator::Open)?;
        self.open += 1;
        Ok(())
    }

    /// `sign` has been read; what follows it says which kind it is.
    fn redirect(&mut self, sign: char) -> Outcome {
        // Digits right in front name the stream; `*` does in PowerShell.
        let is_stream = |word: &Word| {
            !word.quoted && (word.text.chars().all(|c| c.is_ascii_digit()) || word.text == "*")
        };
        if self.word.as_ref().is_some_and(is_stream) {
            self.word = None;
        }
        self.end_word();
        if self.is_posix() && self.takes('(') {
            let body = self.balanced('(')?;
            self.state.aside(&body)?;
            self.unknown();
            return Ok(());
        }
        if sign == '<' && self.takes('<') {
            return self.handed_over();
        }
        let writes = sign == '>' || self.takes('>');
        if sign == '>' {
            let _ = self.takes('>') || self.takes('|');
        }
        let copies = self.takes('&');
        let targets = self.targets()?;
        let stream = |text: &str| {
            let digits = text.trim_end_matches('-');
            digits.chars().all(|c| c.is_ascii_digit())
        };
        let is_stream = |target: &Word| target.known == Known::Exactly && stream(&target.text);
        if copies && targets.iter().all(is_stream) {
            return Ok(());
        }
        if writes {
            self.command.writes.extend(targets);
        } else {
            self.command.reads.extend(targets);
        }
        Ok(())
    }

    /// `<<END … END` and `<<< text`.
    fn handed_over(&mut self) -> Outcome {
        if self.takes('<') {
            let word = self.target()?;
            self.command.input = Some(self.state.hand_over(&word));
            return Ok(());
        }
        let indented = self.takes('-');
        let end = self.target()?;
        let body = self.document(&end.text, indented);
        let word = if end.quoted {
            Word::plain(&body)
        } else {
            self.state.expanded(&body)?
        };
        self.command.input = Some(self.state.hand_over(&word));
        Ok(())
    }

    /// Takes the lines of a here document out of the text; they begin behind the current line.
    fn document(&mut self, end: &str, indented: bool) -> String {
        let here = self.at;
        while let Some(c) = self.next() {
            match c {
                '\n' => break,
                '\\' => self.at += 1,
                '\'' | '"' => self.skip_quoted(c),
                _ => {}
            }
        }
        let start = self.at.min(self.text.len());
        let mut body = String::new();
        let mut at = start;
        while at < self.text.len() {
            let rest = &self.text[at..];
            let length = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
            let line: String = rest[..length].iter().collect();
            at = (at + length + 1).min(self.text.len());
            let line = if indented {
                line.trim_start_matches('\t')
            } else {
                &line
            };
            if line == end {
                break;
            }
            body.push_str(line);
            body.push('\n');
        }
        self.text.drain(start..at);
        self.at = here;
        body
    }

    /// The word behind `<<` or `<<<`, which has to be a single one.
    fn target(&mut self) -> Result<Word, Halt> {
        let mut targets = self.targets()?;
        match targets.pop() {
            Some(target) if targets.is_empty() => Ok(target),
            _ => Err(Halt::Unreadable),
        }
    }

    /// The word right behind a redirection sign, once for each value of a loop.
    fn targets(&mut self) -> Result<Vec<Word>, Halt> {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
        while let Some(c) = self.peek() {
            if matches!(
                c,
                ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '<' | '>' | '(' | ')'
            ) {
                break;
            }
            self.at += 1;
            self.push(c)?;
        }
        let mut word = self.word.take().ok_or(Halt::Unreadable)?;
        if word.braces {
            word.known = Known::No;
        }
        let each = std::mem::take(&mut self.each);
        Ok(for_each(word, &each))
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else {
            return;
        };
        let each = std::mem::take(&mut self.each);
        if word.text.is_empty() && !word.quoted && word.known == Known::Exactly {
            return;
        }
        for word in for_each(word, &each) {
            if self.is_posix() && word.braces {
                let texts = braces(&word.text, 0);
                self.command
                    .words
                    .extend(texts.into_iter().map(|text| Word {
                        text,
                        ..word.clone()
                    }));
            } else {
                self.command.words.push(word);
            }
        }
    }

    fn end(&mut self, separator: Separator) -> Outcome {
        self.end_word();
        let mut command = std::mem::take(&mut self.command);
        let after = std::mem::replace(&mut self.after, separator);
        let piped = self.piped.take();
        let mut output = Feed::Unknown;
        if !command.is_empty() {
            if after == Separator::Pipe && command.input.is_none() {
                command.input = Some(piped.unwrap_or(Feed::Unknown));
            }
            // `pattern)` of a `case` is no command.
            let pattern =
                separator == Separator::Close && self.open == 0 && command.words.len() == 1;
            if !pattern {
                output = self.state.judge(command, after, separator)?;
            }
        } else if command.called && separator != Separator::End {
            return Err(Halt::Unreadable);
        }
        if separator == Separator::Pipe {
            self.piped = Some(output);
        }
        self.state.moved_on(separator);
        Ok(())
    }

    /// Reads all of it as if it stood in double quotes, except that quotes mean nothing.
    pub fn into_document(mut self) -> Result<Word, Halt> {
        self.word = Some(Word::default());
        while let Some(c) = self.next() {
            self.quoted_char(c)?;
        }
        let mut word = self.word.take().unwrap_or_default();
        if word.text.contains(EACH) {
            word.known = Known::No;
        }
        Ok(word)
    }
}

pub(super) fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The words `a{b,c}` stands for in the shells that know this.
fn braces(text: &str, depth: usize) -> Vec<String> {
    let whole = || vec![text.to_owned()];
    let chars: Vec<char> = text.chars().collect();
    let Some(open) = chars.iter().position(|c| *c == '{') else {
        return whole();
    };
    let (mut level, mut cuts) = (0, vec![open]);
    let mut close = None;
    for (at, c) in chars.iter().enumerate().skip(open) {
        match c {
            '{' => level += 1,
            '}' => level -= 1,
            ',' if level == 1 => cuts.push(at),
            _ => {}
        }
        if level == 0 {
            close = Some(at);
            break;
        }
    }
    let Some(close) = close.filter(|_| cuts.len() > 1 && depth < 4) else {
        return whole();
    };
    cuts.push(close);
    let part = |range: std::ops::Range<usize>| chars[range].iter().collect::<String>();
    let (before, behind) = (part(0..open), part(close + 1..chars.len()));
    cuts.windows(2)
        .map(|cut| format!("{before}{}{behind}", part(cut[0] + 1..cut[1])))
        .flat_map(|text| braces(&text, depth + 1))
        .collect()
}
