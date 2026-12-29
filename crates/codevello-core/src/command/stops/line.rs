//! Reads a command line the way a shell does and hands each command on to be judged.
//!
//! Unlike [`super::super::words`], which refuses whatever it cannot take apart, this goes
//! through everything: what stands in a substitution is judged as a line of its own, and what a
//! variable or a substitution yields is carried along as unknown.

use super::super::Syntax;
use super::options::plain_name;
use super::programs::{is_judged, ARGUMENTS};
use super::values::GUESSED;
use super::{extent, stop, Halt, Outcome, State};
use std::collections::VecDeque;

/// How much is certain about a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Known {
    /// It is what it says.
    Exactly,
    /// One of the values a loop goes through.
    OneOf,
    /// The name of some file below a folder of the project.
    Listed,
    /// The name of any file of the project that is not hidden, so that all of them are meant.
    Whole,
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
    /// The text stands for another one that is not known, but leads nowhere either.
    pub guessed: bool,
    /// From here on the text is certain, though what stands before it may not be.
    pub tail: usize,
    /// Up to here the text is certain, if it is not all known.
    pub gap: usize,
}

/// The word with each of the values [`EACH`] stands for in it.
fn for_each(word: Word, each: &[Word]) -> Vec<Word> {
    if !word.text.contains(EACH) || each.is_empty() {
        return vec![word];
    }
    let with = |value: &Word| Word {
        text: word.text.replace(EACH, &value.text),
        guessed: word.guessed || value.guessed,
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
        self.known == Known::Exactly && !self.glob && !self.guessed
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
            guessed: false,
            tail: 0,
            gap: 0,
        }
    }
}

/// What a command reads from another one or from the line itself.
#[derive(Debug, Clone)]
pub(super) enum Feed {
    Text(String),
    /// Names of files below a folder of the project.
    Listed,
    /// Names of all files of the project that are not hidden.
    Whole,
    /// What a file holds.
    File,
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
/// Cmdlets that put a path together.
const PATH_MAKERS: &[&str] = &["join-path", "resolve-path", "rvpa", "convert-path"];
/// Stands for a script block of PowerShell, which has been judged by then.
pub(super) const BLOCK: &str = "{}";

pub(super) struct Line<'a, 's> {
    text: Vec<char>,
    at: usize,
    pub state: &'s mut State<'a>,
    word: Option<Word>,
    /// The values [`EACH`] stands for.
    each: Vec<Word>,
    /// The variable those are from.
    each_of: String,
    /// The variable of PowerShell the current pipeline is for, what stood in front of it, and
    /// whether it only puts a path together.
    assigned: Option<(String, Separator, bool)>,
    command: Command,
    /// What ended the command before.
    after: Separator,
    piped: Option<Feed>,
    open: usize,
    /// How many `case` are open, and whether the next word is one of their patterns.
    cases: usize,
    pattern: bool,
    /// What the last command prints.
    output: Feed,
}

impl<'a, 's> Line<'a, 's> {
    pub fn new(text: &str, state: &'s mut State<'a>) -> Self {
        Self {
            text: text.chars().collect(),
            at: 0,
            state,
            word: None,
            each: Vec::new(),
            each_of: String::new(),
            assigned: None,
            command: Command::default(),
            after: Separator::End,
            piped: None,
            open: 0,
            cases: 0,
            pattern: false,
            output: Feed::Unknown,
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

    /// Judges all commands, and says what the last one prints.
    pub fn run(mut self) -> Result<Feed, Halt> {
        self.state.spend(self.text.len())?;
        while let Some(c) = self.next() {
            let starts = self.word.is_none();
            match c {
                ' ' | '\t' | '\r' => self.end_word()?,
                '(' if self.is_posix() && self.opens_none()? => {}
                '\n' | '|' | '(' | ')' if self.is_posix() && self.in_pattern(c)? => {}
                '\n' => self.end(Separator::End)?,
                '#' if starts => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '<' if !self.is_posix() && self.peek() == Some('#') => {
                    while self.next().is_some_and(|c| c != '#' || !self.takes('>')) {}
                }
                ',' if !self.is_posix() => self.end_word()?,
                ';' => {
                    let mut clause = false;
                    while self.takes(';') || (self.is_posix() && self.takes('&')) {
                        clause = true;
                    }
                    self.end(Separator::End)?;
                    self.pattern = clause && self.cases > 0;
                    if self.pattern {
                        // The next clause does not know what this one has set.
                        self.state.leaves(self.state.level().saturating_sub(1));
                    }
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
                    self.state.closes();
                }
                '>' | '<' => self.redirect(c)?,
                _ => self.push(c)?,
            }
        }
        self.end(Separator::End)?;
        if self.pattern {
            return Err(Halt::Unreadable);
        }
        Ok(self.output)
    }

    /// Whether `c` belongs to the patterns of a `case`, where it separates no commands.
    fn in_pattern(&mut self, c: char) -> Result<bool, Halt> {
        self.end_word()?;
        let words = &self.command.words;
        let is = |word: &Word, text: &str| !word.quoted && word.text == text;
        if self.pattern {
            if words.first().is_some_and(|word| is(word, "esac")) {
                self.pattern = false;
                return Ok(false);
            }
        } else {
            let steers = [
                "!", "do", "elif", "else", "if", "then", "until", "while", "{",
            ];
            let begins = words
                .iter()
                .position(|word| word.quoted || !steers.contains(&word.text.as_str()));
            let head = &words[begins.unwrap_or(words.len())..];
            let is_case = head.first().is_some_and(|word| is(word, "case"))
                && head.iter().skip(1).any(|word| is(word, "in"));
            if !is_case {
                return Ok(false);
            }
            // `if` and its relatives in front of it are open as well.
            let opens = |word: &&Word| matches!(word.text.as_str(), "if" | "until" | "while" | "{");
            let before = &words[..begins.unwrap_or_default()];
            self.state.nested += 1 + before.iter().filter(opens).count();
            self.command = Command::default();
            self.cases += 1;
            self.pattern = true;
        }
        if c == ')' {
            self.command = Command::default();
            self.pattern = false;
            self.after = Separator::End;
        }
        Ok(true)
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
                let body = self.balanced(c, false)?;
                let word = self.word.as_ref().or(self.command.words.last());
                let alone = self.command.words.len() + usize::from(self.word.is_some()) == 1;
                if alone && word.is_some_and(|word| word.text.eq_ignore_ascii_case("foreach")) {
                    self.end_word()?;
                    self.goes_through(&body)?;
                }
                if !self.calls_with_path(&body)? {
                    self.substitute(&body)?;
                }
            }
            '{' if !posix => {
                let body = self.balanced(c, false)?;
                if self.after == Separator::Pipe {
                    self.state.each_item(self.piped.as_ref());
                }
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

    /// `[System.IO.File]::WriteAllText("$PWD\a.txt", …)` and `$xml.Save("…")`: the first argument is
    /// the file. Says whether the call was one of the first kind and has been judged by that.
    fn calls_with_path(&mut self, body: &str) -> Result<bool, Halt> {
        let Some(word) = &self.word else {
            return Ok(false);
        };
        let called = word.text.to_lowercase();
        let method = [
            "writealltext",
            "appendalltext",
            "writealllines",
            "appendalllines",
        ]
        .into_iter()
        .find(|name| {
            ["[system.io.file]::", "[io.file]::"].iter().any(|class| {
                called
                    .strip_suffix(name)
                    .is_some_and(|text| text.ends_with(class))
            })
        });
        let saves = called
            .strip_suffix("save")
            .is_some_and(|text| text.ends_with('.'));
        if method.is_none() && !saves {
            return Ok(false);
        }
        let first = first_argument(body);
        let words = self
            .state
            .beside(|state| Line::new(first, state).into_words());
        let file = match words.as_deref() {
            Ok([file]) if file.is_exact() => file.clone(),
            // `"$HOME\a.xml"`.
            _ if saves && self.state.leads_out(first) => {
                return stop("`Save` writes to a file outside the project");
            }
            _ => return Ok(false),
        };
        let Some(method) = method else {
            self.state.puts(&file, "Save")?;
            return Ok(false);
        };
        // The runtime has a current folder of its own, which stays where the shell was started.
        self.state.puts(&file, "WriteAllText")?;
        self.state.lies_the_same(&file)?;
        self.state.aside(body)?;
        self.state.written.push(super::Written {
            file: file.text.replace('\\', "/"),
            text: body.to_owned(),
            whole: false,
        });
        let word = self.word.get_or_insert_default();
        let start = word.text.len() - method.len();
        word.text.truncate(start.saturating_sub(2));
        self.unknown();
        Ok(true)
    }

    /// `foreach ($x in …)`: what `$x` stands for in the block behind it.
    fn goes_through(&mut self, body: &str) -> Outcome {
        let lower = body.to_ascii_lowercase();
        let Some((at, _)) = lower.match_indices(" in ").next() else {
            return Ok(());
        };
        let name = lower[..at].trim();
        let Some(name) = name
            .strip_prefix('$')
            .filter(|name| name.chars().all(is_name))
        else {
            return Ok(());
        };
        if let Some(texts) = self.state.listed_texts(&body[at + 4..]) {
            if !self.state.is_changed(name) {
                self.state.values.insert(name.to_owned(), texts);
                return Ok(());
            }
        }
        let feed = self.state.aside(&body[at + 4..])?;
        self.state.takes_from(name, &feed);
        Ok(())
    }

    fn literal(&mut self, c: char) {
        let word = self.word.get_or_insert_default();
        word.quoted = true;
        word.text.push(c);
    }

    fn unknown(&mut self) {
        let word = self.word.get_or_insert_default();
        if word.known == Known::Exactly {
            word.gap = word.text.len();
        }
        word.known = Known::No;
        word.tail = word.text.len();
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
    fn balanced(&mut self, opened: char, quoted: bool) -> Result<String, Halt> {
        let start = self.at;
        let end = extent::closing(&self.text, start, opened, quoted, self.is_posix())
            .ok_or(Halt::Unreadable)?;
        self.at = end + 1;
        self.state.spend(end - start)?;
        Ok(self.text[start..end].iter().collect())
    }

    /// What `$` begins. Text that is known is put in, everything else leaves the word unknown.
    fn dollar(&mut self, quoted: bool) -> Outcome {
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let body = self.balanced('(', quoted)?;
                self.substitute(&body)
            }
            Some('{') => {
                self.at += 1;
                let body = self.balanced('{', quoted)?;
                if let Some((name, end)) = without_ending(&body).filter(|_| self.is_posix()) {
                    let shorten = |value: Word| {
                        let text = value.text.strip_suffix(end).unwrap_or(&value.text);
                        value.with(text)
                    };
                    let values = self.state.value(name);
                    let values: Option<Vec<Word>> =
                        values.map(|values| values.into_iter().map(shorten).collect());
                    return self.insert(name, values.as_deref(), quoted);
                }
                if let Some(value) = self.state.or_default(&body) {
                    return self.insert(&body, Some(&[value]), quoted);
                }
                // `${files[@]}` and `${#files[@]}`.
                let all = body.strip_suffix("[@]").or(body.strip_suffix("[*]"));
                if let Some(name) = all.filter(|_| self.is_posix()) {
                    if name
                        .strip_prefix('#')
                        .is_some_and(|name| name.chars().all(is_name))
                    {
                        self.literal('0');
                        return Ok(());
                    }
                    if !name.is_empty() && name.chars().all(is_name) {
                        return self.variable(name, quoted);
                    }
                }
                if !body.is_empty() && body.chars().all(is_name) {
                    return self.variable(&body, quoted);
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
                self.variable(&name, quoted)
            }
            Some('?') if !self.is_posix() => {
                self.at += 1;
                self.unknown();
                Ok(())
            }
            // The number of a process or of an outcome.
            Some('#' | '?' | '$' | '!') if self.is_posix() => {
                self.at += 1;
                self.literal('0');
                Ok(())
            }
            Some(c @ ('@' | '*' | '-')) if self.is_posix() => {
                self.at += 1;
                if c == '@' && quoted {
                    let word = self.word.get_or_insert_default();
                    word.text.push_str(ARGUMENTS);
                }
                self.unknown();
                Ok(())
            }
            _ => {
                self.literal('$');
                Ok(())
            }
        }
    }

    fn variable(&mut self, name: &str, quoted: bool) -> Outcome {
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
                return Ok(());
            }
            if matches!(name.to_lowercase().as_str(), "null" | "true" | "false") {
                name.chars().for_each(|c| self.literal(c));
                return Ok(());
            }
            // `$x.Name` and `$x[0]` are something else than `$x`.
            if !quoted && matches!(self.peek(), Some('.' | '[')) && !self.names_file(name) {
                self.unknown();
                return Ok(());
            }
        }
        let values = self.state.value(name);
        self.insert(name, values.as_deref(), quoted)
    }

    /// `$_.FullName` of a listed file is that file. Goes past the property then.
    fn names_file(&mut self, name: &str) -> bool {
        let values = self.state.value(name).unwrap_or_default();
        let listed = |word: &Word| matches!(word.known, Known::Listed | Known::Whole);
        if values.is_empty() || !values.iter().all(listed) {
            return false;
        }
        let behind: String = self.text[self.at..]
            .iter()
            .skip(1)
            .take_while(|c| is_name(**c))
            .collect();
        let is_file = ["fullname", "name", "pspath"].contains(&behind.to_lowercase().as_str())
            && !matches!(
                self.text.get(self.at + 1 + behind.len()),
                Some('.' | '[' | '(')
            );
        if is_file {
            self.at += 1 + behind.len();
        }
        is_file
    }

    /// Puts what a variable can stand for into the word.
    fn insert(&mut self, name: &str, values: Option<&[Word]>, quoted: bool) -> Outcome {
        let posix = self.is_posix();
        match values {
            Some([value]) => {
                self.state.spend(value.text.len())?;
                let word = self.word.get_or_insert_default();
                word.quoted |= quoted;
                let whole = word.text.is_empty() && word.known == Known::Exactly;
                let gap = (word.known == Known::Exactly).then(|| word.text.len() + value.gap);
                for c in value.text.chars() {
                    if posix && !quoted && c.is_ascii_whitespace() {
                        self.end_word()?;
                    } else {
                        self.word.get_or_insert_default().text.push(c);
                    }
                }
                let word = self.word.get_or_insert_default();
                word.glob |= value.glob && !(quoted && posix);
                word.guessed |= value.guessed;
                if value.known != Known::Exactly {
                    // Behind another text, the name of a file is something else.
                    word.known = if whole { value.known } else { Known::No };
                    word.tail = word.text.len();
                    word.gap = gap.unwrap_or(word.gap);
                }
            }
            Some(values) if self.each.is_empty() || self.each_of == name => {
                self.each = values.to_vec();
                name.clone_into(&mut self.each_of);
                let word = self.word.get_or_insert_default();
                word.quoted |= quoted;
                word.text.push(EACH);
            }
            _ => self.unknown(),
        }
        Ok(())
    }

    /// Judges what runs inside `$(…)`, backticks or a block, and puts its result into the word
    /// where that is known.
    fn substitute(&mut self, body: &str) -> Outcome {
        if let Some(text) = self.state.yields(body) {
            let word = self.word.get_or_insert_default();
            word.quoted = true;
            word.guessed |= text == GUESSED;
            word.text.push_str(&text);
            return Ok(());
        }
        let whole = self.word.as_ref().is_none_or(|word| word.text.is_empty());
        let exact = self
            .word
            .as_ref()
            .is_none_or(|word| word.known == Known::Exactly);
        self.unknown();
        // `$((…))` calculates; only what is substituted in it runs.
        let inner = body
            .strip_prefix('(')
            .and_then(|body| body.strip_suffix(')'));
        if let Some(inner) = inner.filter(|inner| self.is_posix() && extent::calculates(inner)) {
            return self.state.expanded(inner).map(drop);
        }
        let known = match self.state.aside(body)? {
            Feed::Listed => Known::Listed,
            Feed::Whole => Known::Whole,
            Feed::Text(text)
                if exact
                    && if self.is_posix() {
                        names_folder(body, &text)
                    } else {
                        makes_path(body)
                    } =>
            {
                // `$(cd "$(dirname …)" && pwd)`.
                let word = self.word.get_or_insert_default();
                (word.known, word.quoted, word.tail) = (Known::Exactly, true, 0);
                word.text.push_str(&text);
                return Ok(());
            }
            _ => return Ok(()),
        };
        if whole {
            let word = self.word.get_or_insert_default();
            (word.known, word.tail) = (known, 0);
            word.text.push_str(BLOCK);
        }
        Ok(())
    }

    /// `name=(a b c)`, `name+=(…)`, and a bracket in the pattern of `[[ … =~ … ]]`. Says whether it
    /// was one of these.
    fn opens_none(&mut self) -> Result<bool, Halt> {
        let words = &self.command.words;
        if self.pattern {
            return Ok(false);
        }
        let is = |word: &Word, text: &str| !word.quoted && word.text == text;
        let is_test = words.iter().any(|word| is(word, "[["))
            && words.last().is_some_and(|word| is(word, "=~"));
        if is_test {
            let body = self.balanced('(', false)?;
            if body.contains(char::is_whitespace) {
                return Err(Halt::Unreadable);
            }
            self.unknown();
            return Ok(true);
        }
        let Some(word) = self.word.as_ref().filter(|word| !word.quoted) else {
            return Ok(false);
        };
        let Some(name) = word.text.strip_suffix('=') else {
            return Ok(false);
        };
        let name = name.strip_suffix('+').unwrap_or(name).to_owned();
        let declares = ["declare", "typeset", "local", "readonly", "export"];
        let may = words.is_empty() || declares.contains(&words[0].text.as_str());
        if name.is_empty() || !name.chars().all(is_name) || !may {
            return Ok(false);
        }
        let body = self.balanced('(', false)?;
        let mut values = self
            .state
            .beside(|state| Line::new(&body, state).into_words())?;
        super::all_of(&mut values);
        self.word = (!words_empty(&self.command)).then(|| Word::plain(&name));
        self.state.set(&name, values, self.after, Separator::End)?;
        Ok(true)
    }

    /// Reads all of it as words, over any number of lines.
    pub(super) fn into_words(mut self) -> Result<Vec<Word>, Halt> {
        self.state.spend(self.text.len())?;
        while let Some(c) = self.next() {
            match c {
                ' ' | '\t' | '\r' | '\n' => self.end_word()?,
                '#' if self.word.is_none() => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '(' if !self.is_posix() => self.push(c)?,
                ';' | '|' | '&' | '<' | '>' | '(' | ')' => return Err(Halt::Unreadable),
                _ => self.push(c)?,
            }
        }
        self.end_word()?;
        Ok(self.command.words)
    }

    fn open(&mut self) -> Outcome {
        if self.takes('(') {
            let start = self.at;
            if self.word.is_none() && self.command.words.is_empty() {
                let body = self.balanced('(', false).unwrap_or_default();
                if self.takes(')') && extent::calculates(&body) {
                    // A plain `sh` may know no calculation here and run it instead.
                    if looks_like_command(&body) {
                        self.state.aside(&body)?;
                    }
                    return self.state.expanded(&body).map(drop);
                }
            }
            self.at = start - 1;
        }
        self.end(Separator::Open)?;
        self.open += 1;
        self.state.opens()?;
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
        self.end_word()?;
        // `done < <(git ls-files)`.
        let mut ahead = self.at;
        while matches!(self.text.get(ahead), Some(' ' | '\t')) {
            ahead += 1;
        }
        let begins = self.text.get(ahead) == Some(&'<') && self.text.get(ahead + 1) == Some(&'(');
        if self.is_posix() && sign == '<' && ahead > self.at && begins {
            self.at = ahead + 2;
            let body = self.balanced('(', false)?;
            self.command.input = Some(self.state.aside(&body)?);
            return Ok(());
        }
        if self.is_posix() && self.takes('(') {
            let body = self.balanced('(', false)?;
            self.state.aside(&body)?;
            self.unknown();
            let words: Vec<&str> = body.split_whitespace().collect();
            if let [_, "completion", "bash" | "zsh"] = words.as_slice() {
                // Made to be read by the shell.
                self.word = Some(Word::plain(BLOCK));
            }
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
        let (end, behind) = extent::delimiter(&self.text, self.at).ok_or(Halt::Unreadable)?;
        let quoted = self.text[self.at..behind]
            .iter()
            .any(|c| matches!(c, '\'' | '"' | '\\'));
        self.at = behind;
        let body = self.document(&end, indented)?;
        let word = if quoted {
            Word::plain(&body)
        } else {
            self.state.expanded(&body)?
        };
        self.command.input = Some(self.state.hand_over(&word));
        Ok(())
    }

    /// Takes the lines of a here document out of the text; they begin behind the current line.
    fn document(&mut self, end: &str, indented: bool) -> Result<String, Halt> {
        let line = extent::line_end(&self.text, self.at).ok_or(Halt::Unreadable)?;
        let start = (line + 1).min(self.text.len());
        let mut body = String::new();
        let mut at = start;
        loop {
            // Without its last line, what follows could be commands just as well.
            let rest = self.text.get(at..).filter(|rest| !rest.is_empty());
            let rest = rest.ok_or(Halt::Unreadable)?;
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
        self.state.spend((self.text.len() - start) / 16)?;
        self.text.drain(start..at);
        Ok(body)
    }

    /// The word behind `<<<`, which has to be a single one.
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

    fn end_word(&mut self) -> Outcome {
        let Some(word) = self.word.take() else {
            return Ok(());
        };
        let each = std::mem::take(&mut self.each);
        if word.text.is_empty() && !word.quoted && word.known == Known::Exactly {
            return Ok(());
        }
        self.state.spend(each.len() * (word.text.len() + 1))?;
        for word in for_each(word, &each) {
            if self.is_posix() && word.braces {
                let texts = self.state.braces(&word.text)?;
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
        Ok(())
    }

    fn end(&mut self, separator: Separator) -> Outcome {
        self.end_word()?;
        if self.pattern {
            // Only `esac` ends the patterns of a `case` without a bracket.
            let ends = |word: &Word| !word.quoted && word.text == "esac";
            if !self.command.words.first().is_some_and(ends) {
                return Err(Halt::Unreadable);
            }
            self.pattern = false;
        }
        let mut command = std::mem::take(&mut self.command);
        let after = std::mem::replace(&mut self.after, separator);
        if let Some(name) = &command.assigns {
            let first = command.words.first().map(|word| word.text.to_lowercase());
            let makes = first.is_some_and(|name| PATH_MAKERS.contains(&name.as_str()));
            self.assigned = Some((name.clone(), after, makes));
        }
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
                let ends = |word: &Word| !word.quoted && word.text == "esac";
                self.cases -= usize::from(self.cases > 0 && command.words.iter().any(ends));
                output = self.state.judge(command, after, separator)?;
            }
        } else if command.called && separator != Separator::End {
            return Err(Halt::Unreadable);
        }
        if separator == Separator::Pipe {
            self.piped = Some(output);
        } else {
            if let Some((name, after, makes)) = self.assigned.take() {
                // `$files = Get-ChildItem src | Where-Object { … }`.
                let value = match &output {
                    Feed::Listed => Some(Word::unsure(BLOCK, Known::Listed)),
                    Feed::Whole => Some(Word::unsure(BLOCK, Known::Whole)),
                    Feed::Text(text) if makes => Some(Word::plain(text)),
                    _ => None,
                };
                if let Some(value) = value {
                    self.state.set(&name, vec![value], after, separator)?;
                }
            }
            self.output = output;
        }
        self.state.moved_on(separator);
        Ok(())
    }

    /// Reads all of it as if it stood in double quotes, except that quotes mean nothing.
    pub fn into_document(mut self) -> Result<Word, Halt> {
        self.state.spend(self.text.len())?;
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

fn words_empty(command: &Command) -> bool {
    command.words.is_empty()
}

/// Whether an expression of PowerShell is a single call that puts a path together.
fn makes_path(body: &str) -> bool {
    let name = body.split_whitespace().next().unwrap_or_default();
    PATH_MAKERS.contains(&name.to_lowercase().as_str()) && !body.contains(['|', ';', '\n', '&'])
}

/// The text up to the first comma that stands in no quotes and brackets.
fn first_argument(body: &str) -> &str {
    let (mut quote, mut depth) = (None, 0_usize);
    for (at, c) in body.char_indices() {
        match (quote, c) {
            (Some(open), _) => quote = Some(open).filter(|open| *open != c),
            (None, '\'' | '"') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => return body[..at].trim(),
            _ => {}
        }
    }
    body.trim()
}

/// Whether a substitution goes to a folder that exists and prints its name.
fn names_folder(body: &str, text: &str) -> bool {
    let body = body.trim();
    let prints = body.ends_with("&& pwd") || body.ends_with("&& pwd -P");
    body.starts_with("cd ") && prints && std::path::Path::new(text).is_dir()
}

pub(super) fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The parts of the first `{b,c}` in a word, each with all that stands around it.
fn parts(text: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut from = 0;
    loop {
        let open = from + chars[from..].iter().position(|c| *c == '{')?;
        let (mut level, mut cuts, mut close) = (0, vec![open], None);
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
        let Some(close) = close.filter(|_| cuts.len() > 1) else {
            from = open + 1;
            continue;
        };
        cuts.push(close);
        let part = |range: std::ops::Range<usize>| chars[range].iter().collect::<String>();
        let (before, behind) = (part(0..open), part(close + 1..chars.len()));
        let whole = |cut: &[usize]| format!("{before}{}{behind}", part(cut[0] + 1..cut[1]));
        return Some(cuts.windows(2).map(whole).collect());
    }
}

impl State<'_> {
    /// The words `a{b,c}` stands for in the shells that know this.
    fn braces(&self, text: &str) -> Result<Vec<String>, Halt> {
        let mut open = VecDeque::from([text.to_owned()]);
        let mut found = Vec::new();
        while let Some(text) = open.pop_front() {
            self.spend(8 + text.len() * (1 + text.matches('{').count() / 4))?;
            match parts(&text) {
                Some(parts) => parts
                    .into_iter()
                    .rev()
                    .for_each(|part| open.push_front(part)),
                None => found.push(text),
            }
        }
        Ok(found)
    }
}

/// Whether what stands in `((…))` reads like a command rather than a calculation.
fn looks_like_command(body: &str) -> bool {
    let words: Vec<&str> = body.split_whitespace().take(2).collect();
    let is_word = |word: &str| word.starts_with(|c: char| c.is_ascii_alphabetic());
    match words.as_slice() {
        [first, second] => is_judged(&plain_name(first)) || (is_word(first) && is_word(second)),
        _ => false,
    }
}
