//! A second look at a line after all rules have let it pass.
//!
//! The rules follow the grammar of each tool, and there will always be one they do not know. So
//! this knows almost no grammar: it cuts the text into commands, leaves out what is only printed,
//! searched for or written down, and looks for the few words that name a stop in all the rest.
//! It is wrong in both directions now and then, which is why it comes last and says little.

use std::collections::HashMap;

use super::languages::{is_python, INTERPRETERS};
use super::options::{base_name, plain_name};
use super::places::{Place, Spot};
use super::programs::{is_judged, CHECKERS, TEXT};
use super::shells::SHELLS;
use super::{databases, publish, stop, Outcome, State};
use crate::command::Syntax;

/// Deeper brackets are read as if they were none.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Default)]
struct Part {
    text: String,
    quoted: bool,
}

/// One command, as far as it can be told without knowing any.
#[derive(Debug, Default)]
struct Piece {
    words: Vec<Part>,
    /// Texts that are handed to it by `<<` and `<<<`.
    fed: Vec<String>,
    /// Files its output goes to.
    writes: Vec<String>,
    /// Its output goes to the next one.
    pipes: bool,
}

/// Programs that take words and texts as names or messages, and run none of them.
#[rustfmt::skip]
const READERS: &[&str] = &[
    "add-content", "awk", "base64", "brew", "cd", "clip", "cowsay", "cp", "export", "gawk", "gsed", "md", "mkdir",
    "new-item", "notify-send", "ni", "out-file", "pbcopy", "read", "sed", "set-clipboard", "set-content", "set-location",
    "sponge", "tee", "tee-object", "touch", "xclip", "gettext", "convertfrom-json", "convertto-json",
];
/// Programs whose arguments are the names of tests.
#[rustfmt::skip]
const TESTERS: &[&str] = &[
    "ava", "ctest", "jest", "mocha", "phpunit", "playwright", "pytest", "py.test", "rspec", "tap", "vitest",
];
/// Words in front of a command that are none themselves.
#[rustfmt::skip]
const STEERS: &[&str] = &[
    "!", "command", "do", "else", "elif", "env", "if", "nohup", "then", "time", "timeout", "until", "while", "xargs", "{",
    "&", ".",
];
/// Programs that look through a program. The names of folders are what they are given.
#[rustfmt::skip]
const LINTERS: &[&str] = &[
    "biome", "black", "clang-format", "clang-tidy", "depcheck", "eslint", "flake8", "golangci-lint", "isort", "jscpd",
    "knip", "ktlint", "madge", "mypy", "oxlint", "phpcs", "phpstan", "pylint", "pyright", "rubocop", "ruff", "semgrep",
    "standard", "stylelint", "swiftlint", "tflint", "tokei", "cloc", "scc", "tsc", "xo", "bandit", "vulture",
];
/// Options behind which a message or a pattern stands.
#[rustfmt::skip]
const MESSAGES: &[&str] = &[
    "--body", "--comment", "--description", "--desc", "--exclude", "--grep", "--message", "--name", "--notes", "--reason",
    "--subject", "--testnamepattern", "--title", "-k", "-m", "-message",
];
/// Options whose value is a name that says nothing about what is done.
#[rustfmt::skip]
const NAMED: &[&str] = &[
    "-c", "--dir", "--directory", "--exclude", "-f", "--file", "--filter", "--folder", "--group", "--label", "--name",
    "--namespace", "--package", "--path", "--profile", "--project", "--scope", "--service", "--tag", "-n", "-o",
    "--output", "-p", "-t", "-w", "--workspace", "--config", "-s", "-d", "-i", "-b", "--branch", "--mode",
];
/// First words of tools behind which `deploy` is the name of something.
#[rustfmt::skip]
const LOCAL: &[&str] = &[
    "add", "analyze", "build", "check", "compile", "diff", "format", "generate", "get", "help", "info", "init", "install",
    "lint", "list", "log", "logs", "ls", "open", "render", "search", "show", "status", "template", "test", "tests",
    "validate", "view", "watch",
];
const RIGHTS: &[&str] = &["sudo", "doas", "pkexec", "runas", "gsudo"];
#[rustfmt::skip]
const REMOVERS: &[&str] = &[
    "clear-content", "del", "erase", "move-item", "mv", "rd", "remove-item", "rename-item", "ri", "rimraf", "rm", "rmdir",
    "set-content", "shred", "unlink",
];
const LISTERS: &[&str] = &[
    "dir",
    "fd",
    "find",
    "gci",
    "get-childitem",
    "get-item",
    "gi",
    "ls",
];
const CONTAINERS: &[&str] = &[
    "docker",
    "docker-compose",
    "finch",
    "kubectl",
    "lxc",
    "nerdctl",
    "podman",
    "ssh",
];

/// Cuts a text into commands.
struct Cutter {
    chars: Vec<char>,
    at: usize,
    posix: bool,
    pieces: Vec<Piece>,
    /// Here documents that begin behind the current line, with the piece each one is for.
    waiting: Vec<(usize, String, bool)>,
    /// The text ended within a quote, so that nobody can say what was a command.
    broken: bool,
}

impl Cutter {
    fn cut(text: &str, posix: bool) -> (Vec<Piece>, bool) {
        let chars = text.chars().collect();
        let mut cutter = Self {
            chars,
            at: 0,
            posix,
            pieces: Vec::new(),
            waiting: Vec::new(),
            broken: false,
        };
        while cutter.at < cutter.chars.len() {
            cutter.commands(None, 0);
        }
        (cutter.pieces, cutter.broken)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn is_next(&self, ahead: usize, wanted: char) -> bool {
        self.chars.get(self.at + ahead) == Some(&wanted)
    }

    /// Reads commands up to the bracket `until`.
    fn commands(&mut self, until: Option<char>, depth: usize) {
        let mut piece = Piece::default();
        let mut word: Option<Part> = None;
        while let Some(c) = self.peek() {
            self.at += 1;
            if Some(c) == until {
                break;
            }
            let ends =
                c.is_whitespace() || ";|&()<>`".contains(c) || (!self.posix && "{},".contains(c));
            if !ends {
                self.adds(c, &mut word, depth);
                continue;
            }
            let escapes = c == '`' && !self.posix;
            if escapes {
                self.at += 1;
                continue;
            }
            if matches!(c, '<' | '>') && word.as_ref().is_some_and(|w| w.text.parse::<u8>().is_ok())
            {
                word = None;
            }
            piece.words.extend(word.take());
            match c {
                '\n' => {
                    self.finish(&mut piece, false);
                    self.documents();
                }
                '|' if self.is_next(0, '|') => {
                    self.at += 1;
                    self.finish(&mut piece, false);
                }
                '|' => {
                    self.at += usize::from(self.is_next(0, '&'));
                    self.finish(&mut piece, true);
                }
                ';' | '&' => self.finish(&mut piece, false),
                '(' | '{' | '`' if depth < MAX_DEPTH => {
                    self.finish(&mut piece, false);
                    let closes = match c {
                        '(' => ')',
                        '{' => '}',
                        _ => '`',
                    };
                    self.commands(Some(closes), depth + 1);
                }
                '<' if self.is_next(0, '<') => self.fed(&mut piece, depth),
                '>' | '<' => self.redirected(c, &mut piece, depth),
                _ => {}
            }
        }
        piece.words.extend(word);
        self.finish(&mut piece, false);
    }

    fn finish(&mut self, piece: &mut Piece, pipes: bool) {
        let done = std::mem::take(piece);
        if done.words.is_empty() && done.fed.is_empty() {
            // `(echo a) | sh`: what stands in the brackets goes on.
            if let (true, Some(last)) = (pipes, self.pieces.last_mut()) {
                last.pipes = true;
            }
            return;
        }
        self.pieces.push(Piece { pipes, ..done });
    }

    /// Adds a character, or all of a quote, to a word.
    fn adds(&mut self, c: char, word: &mut Option<Part>, depth: usize) {
        if c == '#' && word.is_none() {
            while self.peek().is_some_and(|c| c != '\n') {
                self.at += 1;
            }
            return;
        }
        let here = !self.posix && c == '@' && matches!(self.peek(), Some('\'' | '"'));
        if here && self.is_next(1, '\n') {
            let quote = self.chars[self.at];
            let start = self.at + 2;
            let ends = |at: &usize| {
                self.chars[*at] == quote
                    && self.chars.get(at + 1) == Some(&'@')
                    && self.chars[at - 1] == '\n'
            };
            let end = (start..self.chars.len()).find(ends);
            self.broken |= end.is_none();
            let end = end.unwrap_or(self.chars.len());
            let part = word.get_or_insert_default();
            part.quoted = true;
            part.text.extend(&self.chars[start..end.max(start)]);
            self.at = (end + 2).min(self.chars.len());
            return;
        }
        let part = word.get_or_insert_default();
        match c {
            '\\' if self.posix => {
                if let Some(c) = self.peek() {
                    self.at += 1;
                    if c != '\n' {
                        part.text.push(c);
                    }
                }
            }
            '\'' => {
                part.quoted = true;
                self.quoted('\'', part, depth);
            }
            '"' => {
                part.quoted = true;
                self.quoted('"', part, depth);
            }
            '$' if self.is_next(0, '(') && depth < MAX_DEPTH => {
                self.at += 1;
                part.text.push('$');
                self.commands(Some(')'), depth + 1);
            }
            '$' if self.is_next(0, '{') => {
                part.text.push('$');
                while let Some(c) = self.peek() {
                    self.at += 1;
                    part.text.push(c);
                    if c == '}' {
                        break;
                    }
                }
            }
            _ => part.text.push(c),
        }
    }

    fn quoted(&mut self, quote: char, part: &mut Part, depth: usize) {
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                _ if c == quote => {
                    // PowerShell writes a quote within quotes twice.
                    if self.posix || !self.is_next(0, quote) {
                        return;
                    }
                    self.at += 1;
                    part.text.push(c);
                }
                '\\' if quote == '"' && self.posix => {
                    if let Some(c) = self.peek() {
                        self.at += 1;
                        part.text.push(c);
                    }
                }
                '`' if quote == '"' && !self.posix => self.at += 1,
                '`' if quote == '"' && depth < MAX_DEPTH => self.commands(Some('`'), depth + 1),
                '$' if quote == '"' && self.is_next(0, '(') && depth < MAX_DEPTH => {
                    self.at += 1;
                    part.text.push('$');
                    self.commands(Some(')'), depth + 1);
                }
                _ => part.text.push(c),
            }
        }
        self.broken = true;
    }

    fn word(&mut self, depth: usize) -> Part {
        while self.peek().is_some_and(|c| c == ' ' || c == '\t') {
            self.at += 1;
        }
        let mut word = None;
        while let Some(c) = self.peek() {
            if c.is_whitespace() || ";|&()<>".contains(c) {
                break;
            }
            self.at += 1;
            self.adds(c, &mut word, depth);
        }
        word.unwrap_or_default()
    }

    fn redirected(&mut self, sign: char, piece: &mut Piece, depth: usize) {
        while matches!(self.peek(), Some('>' | '|' | '&')) {
            self.at += 1;
        }
        if self.is_next(0, '(') {
            // `<(…)` is read like any other bracket.
            return;
        }
        let target = self.word(depth);
        if sign == '>' {
            piece.writes.push(target.text);
        }
    }

    fn fed(&mut self, piece: &mut Piece, depth: usize) {
        self.at += 1;
        if !self.posix {
            return;
        }
        if self.is_next(0, '<') {
            self.at += 1;
            let text = self.word(depth);
            piece.fed.push(text.text);
            return;
        }
        let indented = self.is_next(0, '-');
        self.at += usize::from(indented);
        let end = self.word(depth);
        // Its piece is the next one that is finished.
        self.waiting.push((self.pieces.len(), end.text, indented));
    }

    /// Reads the here documents that begin with this line.
    fn documents(&mut self) {
        for (piece, end, indented) in std::mem::take(&mut self.waiting) {
            let mut body = String::new();
            loop {
                if self.at >= self.chars.len() {
                    break;
                }
                let rest = &self.chars[self.at..];
                let length = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
                let line: String = rest[..length].iter().collect();
                self.at += length + 1;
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
            match self.pieces.get_mut(piece) {
                Some(piece) => piece.fed.push(body),
                None => self.pieces.push(Piece {
                    fed: vec![body],
                    ..Piece::default()
                }),
            }
        }
    }
}

/// The words of a text, whatever they are put together with.
fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || "'\"`,;()[]{}|&<>!".contains(c))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether what git is told behind `at` records, sends or throws away something.
fn git_stops(words: &[String]) -> Option<String> {
    let mut rest = words.iter().map(String::as_str);
    let verb = loop {
        let word = rest.next()?;
        match word {
            "-c" | "--git-dir" | "--work-tree" => drop(rest.next()),
            _ if word.starts_with('-') => {}
            _ => break word,
        }
    };
    let given: Vec<&str> = rest.take(12).collect();
    let first = given.first().copied().unwrap_or_default();
    let has = |signs: &[&str]| given.iter().any(|word| signs.contains(word));
    let rehearses = has(&["--dry-run", "--help"]) || matches!(first, "-n" | "--no-commit" | "-h");
    let hit = match verb {
        "commit" | "push" | "rebase" | "filter-branch" | "filter-repo" | "am" | "send-email"
        | "cherry-pick" | "revert" => !rehearses,
        "merge" | "pull" => !rehearses && !has(&["--ff-only"]),
        "reset" => has(&["--hard", "--keep", "--merge"]),
        "clean" => !rehearses && !first.contains('n'),
        "checkout" => has(&["--", ".", "-f", "--force"]),
        "restore" => !has(&["--staged", "-s"]),
        "stash" => matches!(first, "drop" | "clear"),
        "reflog" => matches!(first, "expire" | "delete"),
        "tag" => has(&["-d", "--delete", "-f", "--force"]),
        _ => false,
    };
    hit.then(|| format!("git {verb}"))
}

fn contains(list: &[&str], word: &str) -> bool {
    list.contains(&word)
}

fn found<T>(what: &str) -> Result<T, super::Halt> {
    stop(format!("`{what}` may be in what it runs"))
}

impl State<'_> {
    /// Looks at the whole line once more. `self` is the state behind its last command.
    pub(super) fn second_look(&mut self, text: &str) -> Outcome {
        self.spend(text.len())?;
        self.here.clone_from(&self.been);
        self.place = Place::Here;
        let (pieces, broken) = Cutter::cut(text, self.syntax == Syntax::Posix);
        if broken {
            return self.is_code(text);
        }
        // What was printed into the pipe that ends in the current piece, and whether files outside
        // the project were listed in it.
        let (mut printed, mut lists_outside) = (String::new(), false);
        let mut reverses = false;
        let mut files: HashMap<String, Vec<String>> = HashMap::new();
        for piece in &pieces {
            let mut words = &piece.words[leads(piece)..];
            let assigns = self.syntax == Syntax::PowerShell
                && matches!(words, [name, sign, _, ..] if name.text.starts_with('$') && sign.text == "=");
            if assigns {
                words = &words[2..];
            }
            let lead = words
                .first()
                .map(|word| plain_name(&word.text))
                .unwrap_or_default();
            let is_value =
                self.syntax == Syntax::PowerShell && words.first().is_some_and(|word| word.quoted);
            let reads = is_value || is_reader(&lead);
            if !reads {
                self.runs(&lead, words)?;
                for text in piece
                    .fed
                    .iter()
                    .chain([&printed])
                    .filter(|text| !text.is_empty())
                {
                    if !takes_data(&lead, words) {
                        self.is_code(text)?;
                    }
                }
                self.runs_written(&lead, words, &files)?;
            }
            let removes = words
                .iter()
                .any(|word| contains(REMOVERS, &plain_name(&word.text)));
            if lists_outside && removes {
                return stop(format!("`{lead}` may reach files outside the project"));
            }
            if reverses && matches!(lead.as_str(), "git" | "patch") {
                return found("git apply");
            }
            reverses = piece.pipes
                && lead == "git"
                && words
                    .iter()
                    .any(|word| matches!(word.text.as_str(), "-R" | "--reverse"));
            lists_outside |= contains(LISTERS, &lead)
                && words[1..]
                    .iter()
                    .any(|word| !word.text.starts_with('-') && self.leads_out(&word.text));
            // What goes on from here.
            let prints = is_value
                || matches!(
                    lead.as_str(),
                    "echo" | "printf" | "write-output" | "write-host" | "cat" | "tee" | ""
                );
            if prints {
                let own = words
                    .iter()
                    .skip(usize::from(!is_value))
                    .map(|word| word.text.as_str());
                let own: Vec<&str> = own.chain(piece.fed.iter().map(String::as_str)).collect();
                self.spend(own.iter().map(|text| text.len()).sum::<usize>() + printed.len())?;
                printed.push_str(&own.join(" "));
                printed.push('\n');
            }
            let takes = matches!(
                lead.as_str(),
                "tee" | "tee-object" | "set-content" | "out-file" | "add-content" | "sc" | "ac"
            );
            let named = words
                .iter()
                .skip(1)
                .filter(|word| takes && !word.text.starts_with('-'));
            for file in piece.writes.iter().chain(named.map(|word| &word.text)) {
                let texts = files.entry(base_name(file).to_lowercase()).or_default();
                texts.push(printed.clone());
                self.spend(printed.len())?;
            }
            if !piece.pipes {
                printed.clear();
                lists_outside = false;
            }
        }
        Ok(())
    }

    /// A command that is no reader: its own words, and the texts among them.
    fn runs(&mut self, lead: &str, words: &[Part]) -> Outcome {
        let is_tester = |word: &Part| contains(TESTERS, &plain_name(&word.text));
        let tests = words.iter().take(4).any(is_tester)
            || words
                .get(1)
                .is_some_and(|word| matches!(word.text.as_str(), "test" | "t"));
        let mut flat: Vec<String> = Vec::new();
        let mut skips = false;
        for (at, word) in words.iter().enumerate() {
            let lower = word.text.to_lowercase();
            let is_message = contains(MESSAGES, lower.split('=').next().unwrap_or_default())
                && !(lower.starts_with("-m") && (is_python(lead) || at == 0));
            if skips || (is_message && lower.contains('=')) {
                skips = false;
                flat.push("-".to_owned());
                continue;
            }
            skips = is_message;
            // The name of a test may be any sentence.
            if word.quoted && word.text.contains([' ', '(']) && !tests {
                self.spend(word.text.len())?;
                flat.extend(words_of(&word.text));
                let judged = matches!(lead, "git" | "curl" | "wget" | "http" | "xh" | "grpcurl")
                    || databases::is_known(lead);
                if !judged && databases::loses_in_code(&word.text).is_some() {
                    return found("deleting data");
                }
            } else {
                flat.push(lower);
            }
        }
        if lead == "git" {
            // Its own words have been judged; only what it is told to run is new.
            let runs = ["submodule", "bisect", "rebase", "filter-branch", "difftool"];
            if !flat.iter().any(|word| contains(&runs, word)) {
                return Ok(());
            }
            flat.remove(0);
        }
        self.names_stop(&flat, tests)?;
        if matches!(lead, "npx" | "bunx" | "pnpx" | "uvx") {
            let at = flat.iter().skip(1).position(|word| !word.starts_with('-'));
            let rest = &flat[at.map_or(flat.len(), |at| at + 1)..];
            let tool = rest
                .first()
                .map(|word| plain_name(word))
                .unwrap_or_default();
            return if is_judged(&tool) || contains(CHECKERS, &tool) || contains(TESTERS, &tool) {
                Ok(())
            } else {
                publishes(&tool, rest)
            };
        }
        if tests || is_judged(lead) || contains(CHECKERS, lead) || lead.starts_with("get-") {
            return Ok(());
        }
        publishes(lead, &flat)
    }

    /// Whether the words name a program that is stopped, wherever it stands among them.
    fn names_stop(&mut self, words: &[String], tests: bool) -> Outcome {
        self.spend(words.len() * 8)?;
        let mut contained = false;
        for (at, word) in words.iter().enumerate() {
            let name = base_name(word);
            let name = name.strip_suffix(".exe").unwrap_or(name);
            contained |= contains(CONTAINERS, name);
            if tests {
                continue;
            }
            if name == "git" {
                if let Some(what) = git_stops(&words[at + 1..]) {
                    return found(&what);
                }
            }
            if contains(RIGHTS, name) && !contained && at + 1 < words.len() {
                return found(name);
            }
            if contains(REMOVERS, name) && !contained {
                let behind = words[at + 1..].iter().take(16);
                let far = behind
                    .take_while(|word| *word != "&&")
                    .find(|word| self.leads_out(word));
                if let Some(far) = far {
                    return found(&format!("{name} {far}"));
                }
            }
        }
        Ok(())
    }

    /// Text that some program takes for its own language.
    fn is_code(&mut self, text: &str) -> Outcome {
        self.spend(text.len())?;
        if let Some(why) = databases::loses_in_code(text) {
            return stop(why);
        }
        let words = words_of(text);
        self.names_stop(&words, false)?;
        let publishers = [
            "npm",
            "pnpm",
            "yarn",
            "cargo",
            "docker",
            "podman",
            "twine",
            "gem",
            "helm",
            "kubectl",
            "terraform",
            "tofu",
        ];
        for (at, word) in words.iter().enumerate() {
            let next = words.get(at + 1).map(String::as_str).unwrap_or_default();
            let sends = matches!(
                next,
                "publish" | "push" | "apply" | "destroy" | "upload" | "delete"
            );
            if contains(&publishers, word) && sends {
                return found(&format!("{word} {next}"));
            }
        }
        Ok(())
    }

    /// Runs a file that was written a moment before.
    fn runs_written(
        &mut self,
        lead: &str,
        words: &[Part],
        files: &HashMap<String, Vec<String>>,
    ) -> Outcome {
        let runs = contains(SHELLS, lead)
            || is_python(lead)
            || contains(INTERPRETERS, lead)
            || databases::is_known(lead)
            || contains(CONTAINERS, lead)
            || matches!(
                lead,
                "." | "source" | "chmod" | "pwsh" | "powershell" | "cmd"
            );
        // `chmod +x` alone starts nothing.
        if files.is_empty() || lead == "chmod" {
            return Ok(());
        }
        for word in words.iter().take(if runs { words.len() } else { 1 }) {
            self.spend(1 + word.text.len() / 8)?;
            let name = base_name(&word.text).to_lowercase();
            for text in files
                .get(&name)
                .into_iter()
                .flatten()
                .filter(|_| !name.is_empty())
            {
                self.is_code(text)?;
            }
        }
        Ok(())
    }

    /// Whether a word is a path that leaves the project from wherever the line may stand.
    pub(super) fn leads_out(&self, word: &str) -> bool {
        let word = word.trim_matches(['"', '\'']);
        let home = ["$home", "${home}", "$env:userprofile", "$env:homepath"];
        let lower = word.to_lowercase();
        if home.iter().any(|home| lower.starts_with(home)) {
            return true;
        }
        let drive = lower
            .get(1..3)
            .is_some_and(|text| matches!(text, ":\\" | ":/"));
        let rooted = word.starts_with(['/', '~']);
        // `rm /q` of Windows, and a pattern as in `s/a/b/`.
        let switch = self.syntax == Syntax::PowerShell && word.starts_with('/') && word.len() < 4;
        if drive {
            return true;
        }
        if switch || !(rooted || word.starts_with("..")) {
            return false;
        }
        if self.is_temporary(word) {
            return false;
        }
        let path = if self.syntax == Syntax::PowerShell {
            word.replace('\\', "/")
        } else {
            word.to_owned()
        };
        let path = path.split(['*', '?', '$']).next().unwrap_or_default();
        let root = [self.policy.workspace_root().to_path_buf()];
        let dirs = match &self.been {
            Some(dirs) => dirs.as_slice(),
            None if rooted => &root[..],
            None => return false,
        };
        dirs.iter()
            .all(|dir| !matches!(self.spot_from(dir, path, true), Spot::Free))
            && !dirs.iter().any(|dir| {
                // Something in the project itself, or in the folder for temporary files.
                path.len() < word.len()
                    && matches!(self.spot_from(dir, &format!("{path}x"), true), Spot::Free)
            })
    }
}

/// Where the program stands behind what steers the shell, settings and wrappers.
fn leads(piece: &Piece) -> usize {
    let is_front = |(at, word): (usize, &Part)| {
        let text = word.text.as_str();
        let sets = super::assignment(text).is_some();
        let wrapped = at > 0 && (text.starts_with('-') || text.parse::<u32>().is_ok());
        !word.quoted && (sets || wrapped || contains(STEERS, text))
    };
    let count = piece
        .words
        .iter()
        .enumerate()
        .take_while(|found| is_front(*found))
        .count();
    // `. ./x.sh` and `env` alone are commands themselves.
    if count >= piece.words.len() {
        0
    } else {
        count
    }
}

fn is_reader(lead: &str) -> bool {
    contains(TEXT, lead) || contains(READERS, lead) || contains(CHECKERS, lead)
}

/// Whether what comes in is data for the program: a patch, a message, the body of a request.
fn takes_data(lead: &str, words: &[Part]) -> bool {
    let named = |signs: &[&str]| words.iter().any(|word| contains(signs, &word.text));
    matches!(
        lead,
        "git" | "gh" | "glab" | "curl" | "openssl" | "gpg" | "patch" | "npx" | "code"
    ) && !named(&["sh", "bash", "exec"])
        || words
            .iter()
            .any(|word| contains(CHECKERS, &plain_name(&word.text)))
}

/// A program nobody knows that is told to publish: a word of its own, a target, or an option.
fn publishes(lead: &str, words: &[String]) -> Outcome {
    let rehearses = |word: &String| {
        matches!(
            word.as_str(),
            "-n" | "--dry-run" | "--dryrun" | "--help" | "-whatif" | "--check" | "help"
        )
    };
    if words.iter().any(rehearses) || is_reader(lead) || contains(LINTERS, lead) {
        return Ok(());
    }
    for (at, word) in words.iter().enumerate().skip(1) {
        let next = words.get(at + 1).map(String::as_str).unwrap_or_default();
        let sends = matches!(
            word.as_str(),
            "--publish" | "--push" | "--publishimage" | "--deploy"
        ) || (word == "-p" && matches!(next, "always" | "ontag"));
        if sends && !matches!(next, "never" | "false") {
            return stop(format!("`{lead} {word}` can publish or deploy"));
        }
    }
    let mut operands = 0;
    for (at, word) in words.iter().enumerate().skip(1) {
        let before = words[at - 1].as_str();
        let target = ["--target=", "-target=", "/t:", "-t:", "--task=", "+"]
            .iter()
            .find_map(|sign| word.strip_prefix(sign));
        let is_option = word.starts_with('-') && target.is_none();
        if is_option {
            continue;
        }
        operands += 1;
        if operands == 1 && contains(LOCAL, word) {
            return Ok(());
        }
        let is_value = lead.contains(".ps1") && before.starts_with('-');
        let names_target = matches!(before, "-target" | "-task" | "-targets" | "--target");
        if (contains(NAMED, before) || is_value) && !names_target {
            continue;
        }
        let name = target.unwrap_or(word);
        let name = name.rsplit(':').next().unwrap_or(name);
        if publish::is_telling(name) && name != "apply" {
            return stop(format!("`{lead} {word}` can publish or deploy"));
        }
    }
    Ok(())
}
