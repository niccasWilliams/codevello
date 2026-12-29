//! Finds where a bracket closes that a shell opened.
//!
//! Counting brackets is not enough: one in a quote, a comment or a here document closes nothing,
//! and neither does the one behind the pattern of a `case`. Whatever cannot be followed to its
//! end has none, and then the user is asked.

/// Deeper than anybody writes.
const MAX_DEPTH: usize = 64;

/// Where the bracket stands that closes `opened`, which was read right before `at`. `quoted`
/// says that it was opened within double quotes.
pub(super) fn closing(
    text: &[char],
    at: usize,
    opened: char,
    quoted: bool,
    posix: bool,
) -> Option<usize> {
    let mut walk = Walk { text, at, depth: 0 };
    match (posix, opened) {
        (true, '(') => (walk.commands(false)? == End::Bracket).then_some(())?,
        (true, _) => walk.braces(quoted)?,
        (false, _) => walk.block(opened)?,
    }
    Some(walk.at - 1)
}

/// Where the line ends that `at` stands in, for the here documents that begin behind it.
pub(super) fn line_end(text: &[char], at: usize) -> Option<usize> {
    let mut walk = Walk { text, at, depth: 0 };
    while let Some(c) = walk.peek() {
        match c {
            '\n' => return Some(walk.at),
            '#' if walk.begins_word() => walk.comment(),
            _ => {
                walk.at += 1;
                walk.passes(c)?;
            }
        }
    }
    Some(text.len())
}

/// Whether what stands in `((…))` can be a calculation: its brackets match, so that the two at
/// the end belong together.
pub(super) fn calculates(body: &str) -> bool {
    let mut open = 0_usize;
    for c in body.chars() {
        match c {
            '(' => open += 1,
            ')' if open == 0 => return false,
            ')' => open -= 1,
            _ => {}
        }
    }
    open == 0
}

/// The word that ends a here document, as it is written. `None` for one no shell would take
/// literally in the same way.
pub(super) fn delimiter(text: &[char], at: usize) -> Option<(String, usize)> {
    let mut walk = Walk { text, at, depth: 0 };
    while matches!(walk.peek(), Some(' ' | '\t')) {
        walk.at += 1;
    }
    let (from, mut word) = (walk.at, String::new());
    while let Some(c) = walk.peek().filter(|c| !is_meta(*c)) {
        walk.at += 1;
        match c {
            '$' | '`' => return None,
            '\\' => word.extend(walk.next()),
            '\'' | '"' => loop {
                match walk.next()? {
                    end if end == c => break,
                    '\n' => return None,
                    other => word.push(other),
                }
            },
            _ => word.push(c),
        }
    }
    (walk.at > from).then_some((word, walk.at))
}

fn is_meta(c: char) -> bool {
    c.is_ascii_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')')
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Bracket,
    /// `;;`
    Clause,
    /// `esac`
    Case,
}

struct Walk<'t> {
    text: &'t [char],
    at: usize,
    depth: usize,
}

impl Walk<'_> {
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

    fn begins_word(&self) -> bool {
        let before = self.at.checked_sub(1).and_then(|at| self.text.get(at));
        before.is_none_or(|c| is_meta(*c))
    }

    fn comment(&mut self) {
        while self.peek().is_some_and(|c| c != '\n') {
            self.at += 1;
        }
    }

    /// Goes past all that `c`, which was just read, begins. Says whether it began something.
    fn passes(&mut self, c: char) -> Option<bool> {
        match c {
            '\\' => self.at += 1,
            '\'' => self.until('\'')?,
            '"' => self.double()?,
            '`' => self.backtick()?,
            '$' => self.dollar(false)?,
            _ => return Some(false),
        }
        Some(true)
    }

    fn until(&mut self, end: char) -> Option<()> {
        while self.next()? != end {}
        Some(())
    }

    fn double(&mut self) -> Option<()> {
        loop {
            match self.next()? {
                '"' => return Some(()),
                '\\' => self.at += 1,
                '`' => self.backtick()?,
                '$' => self.dollar(true)?,
                _ => {}
            }
        }
    }

    fn backtick(&mut self) -> Option<()> {
        loop {
            match self.next()? {
                '`' => return Some(()),
                '\\' => self.at += 1,
                _ => {}
            }
        }
    }

    fn dollar(&mut self, quoted: bool) -> Option<()> {
        match self.peek() {
            Some('(') => {
                self.at += 1;
                self.group()
            }
            Some('{') => {
                self.at += 1;
                self.braces(quoted)
            }
            Some('\'') if !quoted => {
                self.at += 1;
                loop {
                    match self.next()? {
                        '\'' => return Some(()),
                        '\\' => self.at += 1,
                        _ => {}
                    }
                }
            }
            _ => Some(()),
        }
    }

    fn braces(&mut self, quoted: bool) -> Option<()> {
        self.deeper()?;
        loop {
            match self.next()? {
                '}' => break,
                '\'' if quoted => {}
                c => drop(self.passes(c)?),
            }
        }
        self.depth -= 1;
        Some(())
    }

    fn deeper(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())
    }

    /// What stands behind a `(`: commands, or a calculation if there is a second one.
    fn group(&mut self) -> Option<()> {
        let start = self.at;
        if self.takes('(') {
            if self.calculation().is_some() {
                return Some(());
            }
            self.at = start;
        }
        (self.commands(false)? == End::Bracket).then_some(())
    }

    fn calculation(&mut self) -> Option<()> {
        self.deeper()?;
        let mut open = 2;
        while open > 0 {
            match self.next()? {
                // Between the last two brackets nothing may stand.
                ')' if open == 2 => {
                    self.depth -= 1;
                    return self.takes(')').then_some(());
                }
                ')' => open -= 1,
                '(' => open += 1,
                c => drop(self.passes(c)?),
            }
        }
        None
    }

    /// Goes through commands to the bracket that closes them, or to the end of a clause.
    fn commands(&mut self, clause: bool) -> Option<End> {
        self.deeper()?;
        let mut documents: Vec<(String, bool)> = Vec::new();
        // The letters of the current word, as long as none of it is quoted.
        let mut word = String::new();
        let mut plain = true;
        let mut first = true;
        let end = loop {
            let c = self.peek()?;
            let starts = word.is_empty() && plain;
            if is_meta(c) {
                if first && plain && word == "case" {
                    self.case()?;
                } else if first && plain && word == "esac" && clause {
                    break End::Case;
                }
                if !starts {
                    first = first && plain && leads_on(&word);
                }
                word.clear();
                plain = true;
                if self.peek() != Some(c) {
                    continue;
                }
            }
            if c == '#' && starts {
                self.comment();
                continue;
            }
            self.at += 1;
            match c {
                '\n' => {
                    for (end, indented) in documents.drain(..) {
                        self.document(&end, indented)?;
                    }
                    first = true;
                }
                ';' => {
                    first = true;
                    if self.takes(';') || self.takes('&') {
                        self.takes('&');
                        if clause {
                            break End::Clause;
                        }
                    }
                }
                '|' | '&' => first = true,
                '(' => {
                    self.group()?;
                    first = true;
                }
                ')' => break End::Bracket,
                '<' if self.takes('<') => {
                    if !self.takes('<') {
                        let indented = self.takes('-');
                        let (end, behind) = delimiter(self.text, self.at)?;
                        self.at = behind;
                        documents.push((end, indented));
                    }
                }
                _ if is_meta(c) => {}
                _ => {
                    if self.passes(c)? {
                        plain = false;
                    } else {
                        word.push(c);
                    }
                }
            }
        };
        self.depth -= 1;
        (end != End::Bracket || !clause).then_some(end)
    }

    fn document(&mut self, end: &str, indented: bool) -> Option<()> {
        loop {
            let rest = self.text.get(self.at..).filter(|rest| !rest.is_empty())?;
            let length = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
            let line: String = rest[..length].iter().collect();
            self.at = (self.at + length + 1).min(self.text.len());
            let line = if indented {
                line.trim_start_matches('\t')
            } else {
                &line
            };
            if line == end {
                return Some(());
            }
        }
    }

    /// What stands behind `case`, up to its `esac`.
    fn case(&mut self) -> Option<()> {
        self.word()?;
        (self.word()? == "in").then_some(())?;
        loop {
            self.blanks();
            let start = self.at;
            if !self.takes('(') {
                if self.word()? == "esac" {
                    return Some(());
                }
                self.at = start;
            }
            loop {
                match self.next()? {
                    ')' => break,
                    c => drop(self.passes(c)?),
                }
            }
            if self.commands(true)? == End::Case {
                return Some(());
            }
        }
    }

    fn blanks(&mut self) {
        loop {
            match self.peek() {
                Some('#') if self.begins_word() => self.comment(),
                Some(c) if c.is_ascii_whitespace() => self.at += 1,
                _ => return,
            }
        }
    }

    fn word(&mut self) -> Option<String> {
        self.blanks();
        let start = self.at;
        while let Some(c) = self.peek().filter(|c| !is_meta(*c)) {
            self.at += 1;
            self.passes(c)?;
        }
        let end = self.at.min(self.text.len());
        (end > start).then(|| self.text[start..end].iter().collect())
    }

    /// The same for PowerShell, where a bracket within a comment or a text closes nothing.
    fn block(&mut self, opened: char) -> Option<()> {
        self.deeper()?;
        let closes = if opened == '(' { ')' } else { '}' };
        let mut open = 1;
        while open > 0 {
            let starts = self.begins_block_word();
            match self.next()? {
                '`' => self.at += 1,
                '#' if starts => self.comment(),
                '<' if self.takes('#') => while self.next()? != '#' || !self.takes('>') {},
                '@' if matches!(self.peek(), Some('\'' | '"')) => {
                    let quote = self.next()?;
                    while self.next()? != '\n'
                        || self.peek() != Some(quote)
                        || self.text.get(self.at + 1) != Some(&'@')
                    {}
                    self.at += 2;
                }
                '\'' => self.until('\'')?,
                '"' => self.block_text()?,
                c if c == opened => open += 1,
                c if c == closes => open -= 1,
                _ => {}
            }
        }
        self.depth -= 1;
        Some(())
    }

    fn begins_block_word(&self) -> bool {
        let before = self.at.checked_sub(1).and_then(|at| self.text.get(at));
        before.is_none_or(|c| c.is_whitespace() || "(){};|,&".contains(*c))
    }

    fn block_text(&mut self) -> Option<()> {
        loop {
            match self.next()? {
                '"' if !self.takes('"') => return Some(()),
                '`' => self.at += 1,
                '$' if self.takes('(') => self.block('(')?,
                _ => {}
            }
        }
    }
}

/// Words behind which another command begins.
fn leads_on(word: &str) -> bool {
    let words = [
        "!", "coproc", "do", "elif", "else", "if", "then", "time", "until", "while", "{",
    ];
    words.contains(&word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_close_where_the_shell_closes_them() {
        // (text behind the bracket, what stands in it)
        let cases = [
            ("echo a) b", Some("echo a")),
            ("echo ')' \")\" \\)) b", Some("echo ')' \")\" \\)")),
            ("a # it's )\n) b", Some("a # it's )\n")),
            (
                "cat <<'E'\nit's :)\nE\n) b",
                Some("cat <<'E'\nit's :)\nE\n"),
            ),
            ("cat <<-E\n\t)\n\tE\n) b", Some("cat <<-E\n\t)\n\tE\n")),
            ("cat <<E; ls\n)\nE\n) b", Some("cat <<E; ls\n)\nE\n")),
            ("grep -c case x) b", Some("grep -c case x")),
            (
                "case x in a) y;; (b|c) z;; esac) b",
                Some("case x in a) y;; (b|c) z;; esac"),
            ),
            ("case x in a) y\nesac) b", Some("case x in a) y\nesac")),
            ("case x in esac) b", Some("case x in esac")),
            (
                "if a; then case \"$(b)\" in *) c;; esac; fi) b",
                Some("if a; then case \"$(b)\" in *) c;; esac; fi"),
            ),
            (
                "echo $((1 << 2)) $( (a) )) b",
                Some("echo $((1 << 2)) $( (a) )"),
            ),
            ("echo \"${x:-it's)}\") b", Some("echo \"${x:-it's)}\"")),
            ("echo ${x:-')'}) b", Some("echo ${x:-')'}")),
            ("echo `echo \\`)`) b", Some("echo `echo \\`)`")),
            ("cat <<E\n)", None),
            ("cat <<$X\n$X\n) b", None),
            ("case x in a) b", None),
            ("echo '", None),
        ];
        for (text, body) in cases {
            let chars: Vec<char> = text.chars().collect();
            let found = closing(&chars, 0, '(', false, true);
            let found = found.map(|end| chars[..end].iter().collect::<String>());
            assert_eq!(found.as_deref(), body, "{text:?}");
        }
    }

    #[test]
    fn blocks_close_where_powershell_closes_them() {
        let cases = [
            ("a # don't }\n} b", Some("a # don't }\n")),
            ("a <# } #> } b", Some("a <# } #> ")),
            ("a '}' \"}\" `} } b", Some("a '}' \"}\" `} ")),
            ("a @'\n}'\n'@ } b", Some("a @'\n}'\n'@ ")),
            ("a \"$(b \"}\")\" } b", Some("a \"$(b \"}\")\" ")),
            ("a '", None),
        ];
        for (text, body) in cases {
            let chars: Vec<char> = text.chars().collect();
            let found = closing(&chars, 0, '{', false, false);
            let found = found.map(|end| chars[..end].iter().collect::<String>());
            assert_eq!(found.as_deref(), body, "{text:?}");
        }
    }
}
