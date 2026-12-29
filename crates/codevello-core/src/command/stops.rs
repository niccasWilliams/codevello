//! What the auto mode stops for: a line that publishes, throws work away, reaches for files
//! outside the project or needs the rights of an administrator.
//!
//! This is a list of what is stopped, not of what is allowed, so it leaks where a line cannot be
//! read. Three things narrow that. Shells, wrappers and substitutions are looked into. A command
//! whose own name, or whose target where that matters, is worked out while it runs is stopped,
//! and so is a line that cannot be read to its end. And text handed to another interpreter is
//! searched for the commands that are stopped. What a program or a script of the project does is
//! not seen here at all.

mod containers;
mod databases;
mod extent;
mod files;
mod git;
mod languages;
mod line;
mod machines;
mod net;
mod options;
mod places;
mod programs;
mod publish;
mod requests;
mod runners;
mod scan;
mod search;
mod shells;
mod values;
mod wrappers;

use super::{Syntax, MOVES};
use crate::policy::PolicyEngine;
use line::{is_name, Command, Feed, Known, Line, Separator, Word};
use options::{base_name, operands};
use places::{settle, Place, Spot};
use scan::scan;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Longer lines are not taken apart; here documents make long ones an everyday thing.
const MAX_CHARS: usize = 100_000;
/// How deep programs, shells and substitutions may stand in each other.
const MAX_DEPTH: usize = 32;
/// How much may be looked at for one line, about the number of characters read. What a line says
/// can stand for far more than it has characters, and some of it is judged more than once.
const MAX_WORK: usize = 1_000_000;
/// Longer than this nobody waits for the answer. The work is counted, but what a file system or a
/// scanner makes of each look at a path is not.
const MAX_TIME: Duration = Duration::from_secs(3);
/// In how many folders a line may leave the shell before nobody can say where it is.
const MAX_PLACES: usize = 32;

enum Halt {
    /// The user has to be asked, for this reason.
    Stop(String),
    /// The line breaks off, or is written in a way this does not follow.
    Unreadable,
}

type Outcome = Result<(), Halt>;

fn stop<T>(why: impl Into<String>) -> Result<T, Halt> {
    Err(Halt::Stop(why.into()))
}

/// Why the auto mode has to ask before it runs `command`, if it has to.
pub(crate) fn find(command: &str, syntax: Syntax, policy: &PolicyEngine) -> Option<String> {
    if command.chars().count() > MAX_CHARS {
        return Some("it is too long to be checked".to_owned());
    }
    guarded(|| judged(command, syntax, policy))
}

/// Whatever goes wrong while a line is judged ends in a question: neither the program nor the
/// rules may give way to a line made to break them.
fn guarded(judge: impl FnOnce() -> Option<String>) -> Option<String> {
    std::panic::catch_unwind(AssertUnwindSafe(judge))
        .unwrap_or_else(|_| Some("it cannot be judged".to_owned()))
}

fn judged(command: &str, syntax: Syntax, policy: &PolicyEngine) -> Option<String> {
    let command = normal(command, syntax);
    let mut state = State::new(&command, syntax, policy);
    let outcome = Line::new(&command, &mut state).run();
    let outcome = outcome
        .and_then(|_| state.written_and_run())
        .and_then(|()| state.second_look(&command));
    match outcome {
        Ok(()) => None,
        Err(Halt::Stop(why)) => Some(why),
        Err(Halt::Unreadable) => Some(
            scan(&command)
                .unwrap_or_else(|| "it cannot be read to its end with certainty".to_owned()),
        ),
    }
}

/// PowerShell reads typographic quotes, dashes and blanks as the plain ones.
fn normal(command: &str, syntax: Syntax) -> String {
    if syntax == Syntax::Posix {
        return command.to_owned();
    }
    let command = command.replace("\r\n", "\n");
    let plain = |c: char| match c {
        '\u{2013}'..='\u{2015}' => '-',
        '\u{2018}'..='\u{201b}' => '\'',
        '\u{201c}'..='\u{201e}' => '"',
        c if c.is_whitespace() && c != '\n' => ' ',
        c => c,
    };
    command.chars().map(plain).collect()
}

/// A text a line writes to a file.
#[derive(Clone)]
struct Written {
    file: String,
    text: String,
    /// The text is all the file holds.
    whole: bool,
}

/// What is known at one point of a line.
#[derive(Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about a line"
)]
struct State<'a> {
    syntax: Syntax,
    policy: &'a PolicyEngine,
    /// The text this is about, to see whether a variable is set in one place only.
    source: Rc<str>,
    depth: usize,
    /// What is left of [`MAX_WORK`], for all states of a line together.
    work: Rc<Cell<usize>>,
    started: Instant,
    place: Place,
    /// The directories a command may run in. `None` where nobody can say.
    here: Option<Vec<PathBuf>>,
    /// Every directory the shell may be in once a chain of `&&` has ended.
    been: Option<Vec<PathBuf>>,
    values: HashMap<String, Vec<Word>>,
    /// Variables set within the current chain of `&&`.
    in_chain: Vec<String>,
    /// Variables set within brackets, conditions or loops, and how deep.
    in_nested: Vec<(usize, String)>,
    /// How many `if`, loops and functions are open.
    nested: usize,
    /// Where the shell could be at each bracket around commands that is open: behind it, it is
    /// there again.
    outer: Vec<Option<Vec<PathBuf>>>,
    /// Everything printed from here on goes to a file.
    captured: bool,
    /// Texts the line prints or hands to a program.
    texts: Vec<String>,
    /// Those handed to the command that is being read.
    handed: Vec<String>,
    written: Vec<Written>,
    /// Names of files, and of modules, that stand behind a program that may run them.
    mentioned: HashSet<String>,
    /// Names of files that a shell or the system runs.
    executed: HashSet<String>,
    /// The text handed to the command was judged as the program it is.
    understood: bool,
    /// The database a command works on is on another machine.
    far_database: bool,
    /// Something was run already that may have changed what lies where.
    ran: bool,
    /// What comes through the pipe was fetched from elsewhere.
    fetching: bool,
    /// Files that were fetched from elsewhere by this line, whose text nobody has seen.
    fetched: HashSet<String>,
    /// The words of the command are being searched for others already.
    searched: bool,
    /// A program may run any file.
    runs_any: bool,
    /// A database runs statements that are not in the line.
    fills_database: bool,
    /// The docker of another machine is used.
    other_docker: bool,
    /// Something runs whose content is not in the line.
    runs_unseen: bool,
    /// A link that leads out of the project was made.
    linked_out: bool,
}

impl<'a> State<'a> {
    fn new(source: &str, syntax: Syntax, policy: &'a PolicyEngine) -> Self {
        let dirs = Some(vec![policy.workspace_root().to_path_buf()]);
        Self {
            syntax,
            policy,
            source: source.into(),
            depth: 0,
            work: Rc::new(Cell::new(MAX_WORK)),
            started: Instant::now(),
            place: Place::Here,
            here: dirs.clone(),
            been: dirs,
            values: HashMap::new(),
            in_chain: Vec::new(),
            in_nested: Vec::new(),
            nested: 0,
            outer: Vec::new(),
            captured: false,
            texts: Vec::new(),
            handed: Vec::new(),
            written: Vec::new(),
            mentioned: HashSet::new(),
            executed: HashSet::new(),
            understood: false,
            far_database: false,
            ran: false,
            fetching: false,
            fetched: HashSet::new(),
            searched: false,
            runs_any: false,
            fills_database: false,
            other_docker: false,
            runs_unseen: false,
            linked_out: false,
        }
    }

    /// Takes note of work, and stops once it is too much: nobody writes such a line, and it
    /// must not keep the program busy.
    fn spend(&self, work: usize) -> Outcome {
        match self.work.get().checked_sub(work) {
            Some(left) if self.started.elapsed() < MAX_TIME => {
                self.work.set(left);
                Ok(())
            }
            _ => stop("it is too involved to be checked"),
        }
    }

    /// A line that writes text and also runs something unseen may run what it wrote.
    fn written_and_run(&self) -> Outcome {
        let texts = self.texts.join(" ");
        if self.fills_database {
            databases::loses(&texts).map_or(Ok(()), stop)?;
            for written in &self.written {
                databases::loses(&written.text).map_or(Ok(()), stop)?;
            }
        }
        if !self.runs_unseen {
            return Ok(());
        }
        let mentioned = |file: &str| {
            let name = base_name(file).to_lowercase();
            let stem = name.split('.').next().unwrap_or_default();
            self.mentioned.contains(&name) || self.mentioned.contains(&format!("{stem}.*"))
        };
        let mut run = String::new();
        for written in &self.written {
            let file = written.file.as_str();
            let base = base_name(file).to_lowercase();
            if is_prose(file) && !self.executed.contains(&base) && !self.mentioned.contains(&base) {
                continue;
            }
            if is_read_by_builds(file) {
                self.built(file, &written.text)?;
            } else if self.runs_any || mentioned(file) {
                run.push_str(&written.text);
                run.push(' ');
            }
        }
        scan(&texts).or_else(|| scan(&run)).map_or(Ok(()), stop)
    }

    /// What a build takes from a file it reads by its name: only the parts that are asked for.
    fn built(&self, file: &str, text: &str) -> Outcome {
        self.spend(text.len())?;
        let name = base_name(file).to_lowercase();
        let asked = |target: &str| self.mentioned.contains(&target.to_lowercase());
        let part = if name.contains("makefile") {
            asked_targets(text, &asked)
        } else if name == "package.json" {
            asked_scripts(text, &asked)
        } else if name.contains("docker") {
            // What it deletes is in the image.
            return scan::scan_commands(text).map_or(Ok(()), stop);
        } else {
            text.to_owned()
        };
        if part.len() < text.len() || name.contains("makefile") {
            // Within the project, a target such as `clean` may delete.
            let far = |word: &&str| word.starts_with(['/', '~']) || word.starts_with("..");
            let words = || part.split(|c: char| c.is_whitespace() || "\"',;&|".contains(c));
            if !(scan::deletes(&part) && words().any(|word| far(&word) || word.starts_with('$'))) {
                return scan::scan_commands(&part).map_or(Ok(()), stop);
            }
        }
        scan(&part).map_or(Ok(()), stop)
    }

    /// Judges a line that runs beside this one, in a substitution or a block, and says what the
    /// last command of it prints.
    fn aside(&mut self, body: &str) -> Result<Feed, Halt> {
        self.beside(|state| Line::new(body, state).run())
    }

    /// Judges the text a shell is told to run.
    fn code(&mut self, text: &str, syntax: Syntax) -> Outcome {
        self.beside(|state| {
            state.syntax = syntax;
            state.source = text.into();
            state.values.clear();
            Line::new(text, state).run().map(drop)
        })
    }

    fn deeper(&mut self) -> Outcome {
        if self.depth >= MAX_DEPTH {
            return stop("too many commands stand in each other");
        }
        self.depth += 1;
        Ok(())
    }

    fn beside<T>(&mut self, judge: impl FnOnce(&mut Self) -> Result<T, Halt>) -> Result<T, Halt> {
        self.spend(8 + self.values.len())?;
        // What only grows is moved back and forth, for it can be large.
        let texts = std::mem::take(&mut self.texts);
        let handed = std::mem::take(&mut self.handed);
        let written = std::mem::take(&mut self.written);
        let mentioned = std::mem::take(&mut self.mentioned);
        let mut state = self.clone();
        (state.texts, state.written, state.mentioned) = (texts, written, mentioned);
        state.searched = false;
        let outcome = state.deeper().and_then(|()| judge(&mut state));
        (self.texts, self.written, self.mentioned) = (state.texts, state.written, state.mentioned);
        self.handed = handed;
        self.runs_unseen |= state.runs_unseen;
        self.runs_any |= state.runs_any;
        self.ran |= state.ran;
        self.executed.extend(state.executed);
        self.fetched.extend(state.fetched);
        self.fills_database |= state.fills_database;
        self.linked_out |= state.linked_out;
        outcome
    }

    /// Does the same with the files of another place.
    fn elsewhere<T>(
        &mut self,
        place: Place,
        judge: impl FnOnce(&mut Self) -> Result<T, Halt>,
    ) -> Result<T, Halt> {
        self.beside(|state| {
            state.place = place;
            judge(state)
        })
    }

    /// Stops for a file that this line has fetched, which is no better than `curl … | sh`.
    fn not_fetched(&self, file: &Word) -> Outcome {
        if self.fetched.contains(base_name(&file.text)) {
            return stop(format!(
                "`{}` was fetched just now, and nobody has read it",
                file.text
            ));
        }
        Ok(())
    }

    /// Judges a file that is run: by its text if this line has written it, else not at all.
    fn runs_file(&mut self, file: &Word) -> Outcome {
        if file.known != Known::Exactly || file.glob {
            self.runs_any = true;
        }
        let plain = |name: &str| name.trim_start_matches("./").to_owned();
        let wanted = plain(&file.text);
        self.mentioned.insert(base_name(&wanted).to_lowercase());
        self.executed.insert(base_name(&wanted).to_lowercase());
        self.runs_unseen = true;
        self.not_fetched(file)?;
        let same = |written: &Written| plain(&written.file) == wanted;
        let mut found = self.written.iter().filter(|written| same(written));
        let (Some(written), None) = (found.next(), found.next()) else {
            return Ok(());
        };
        let text = written.text.clone();
        let first = text.lines().next().unwrap_or_default();
        let is_shell = !first.starts_with("#!") || first.ends_with("sh");
        if !written.whole || !is_shell {
            return Ok(());
        }
        // The script knows its own name.
        let named = file
            .text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
        let text = if named {
            ["${BASH_SOURCE[0]}", "${BASH_SOURCE}", "$BASH_SOURCE", "$0"]
                .iter()
                .fold(text, |text, sign| text.replace(sign, &file.text))
        } else {
            text
        };
        self.code(&text, Syntax::Posix)?;
        self.written.retain(|written| !same(written));
        Ok(())
    }

    /// A chain of `&&` goes on only while everything in it worked; behind it a `cd` or a
    /// variable in it may not have been reached.
    fn moved_on(&mut self, separator: Separator) {
        if separator != Separator::And {
            self.here.clone_from(&self.been);
            for name in std::mem::take(&mut self.in_chain) {
                self.values.remove(&name);
            }
        }
    }

    fn opens(&mut self) -> Outcome {
        self.spend(16)?;
        if self.outer.len() >= MAX_DEPTH {
            return stop("too many commands stand in each other");
        }
        self.outer.push(self.been.clone());
        Ok(())
    }

    fn closes(&mut self) {
        let Some(outer) = self.outer.pop() else {
            return;
        };
        self.leaves(self.level());
        self.been = match (self.been.take(), outer) {
            (Some(mut been), Some(outer)) => {
                been.extend(outer);
                been.sort();
                been.dedup();
                Some(been)
            }
            _ => None,
        };
        self.here.clone_from(&self.been);
    }

    /// Takes over a text that is handed to a program.
    fn hand_over(&mut self, word: &Word) -> Feed {
        self.handed.push(word.text.clone());
        match word.known {
            Known::Exactly => Feed::Text(word.text.clone()),
            _ => Feed::Unknown,
        }
    }

    /// Judges one command and says what it prints.
    fn judge(
        &mut self,
        mut command: Command,
        after: Separator,
        before: Separator,
    ) -> Result<Feed, Halt> {
        for file in &command.reads {
            self.protected(file)?;
        }
        for file in &command.writes {
            self.redirected(file)?;
        }
        let words = std::mem::take(&mut command.words);
        if words.is_empty() && command.assigns.is_none() {
            return Ok(Feed::Unknown);
        }
        if command.input.is_none() && !command.reads.is_empty() && !words.is_empty() {
            command.input = Some(Feed::File);
            let read = command
                .reads
                .iter()
                .filter(|_| !programs::TEXT.contains(&words[0].text.as_str()));
            let read = read.map(|file| base_name(&file.text).to_lowercase());
            self.mentioned.extend(read);
        }
        let mut texts = std::mem::take(&mut self.handed);
        let mark = self.texts.len();
        let writes = std::mem::take(&mut command.writes);
        let output = if self.syntax == Syntax::PowerShell {
            self.judge_powershell(&words, command, after, before)?
        } else {
            self.judge_posix(&words, command, after, before)?
        };
        if std::mem::take(&mut self.understood) {
            texts.clear();
        }
        texts.extend(self.texts.drain(mark..));
        let first = words.first().map(|word| word.text.to_lowercase());
        let first = first.unwrap_or_default();
        self.captured |= first == "exec" && !writes.is_empty();
        self.fetches(&first, &words, &writes, before);
        let (mut writes, mut output) = (writes, output);
        if first == "tee" {
            // `tee run.sh > /dev/null <<EOF`.
            writes.extend(operands(&words[1..]).into_iter().cloned());
            if let ([text], false) = (texts.as_slice(), words.iter().any(options::is_flag)) {
                output = Feed::Text(text.clone());
            }
        }
        if !writes.is_empty() {
            // What was written before may be copied under another name.
            let names = words
                .iter()
                .map(|word| base_name(&word.text).to_lowercase());
            self.mentioned.extend(names);
        }
        self.keeps(&first, texts, &writes, &output, before);
        Ok(output)
    }

    /// Remembers which files hold what came from elsewhere: put there by an option, by `>`, or
    /// through a pipe.
    fn fetches(&mut self, first: &str, words: &[Word], writes: &[Word], before: Separator) {
        let name = options::plain_name(first);
        let cmdlet = matches!(
            name.as_str(),
            "invoke-webrequest" | "invoke-restmethod" | "iwr" | "irm"
        );
        let comes_in = self.fetching;
        let fetching = comes_in || cmdlet || matches!(name.as_str(), "curl" | "wget");
        self.fetching = fetching && before == Separator::Pipe;
        if !fetching {
            return;
        }
        let named = |word: &&Word| comes_in && !word.text.starts_with('-');
        let passed = words.iter().skip(1).filter(named);
        let options = words.windows(2).filter(|two| {
            let option = two[0].text.to_lowercase();
            cmdlet && option.len() > 2 && "-outfile".starts_with(&option)
        });
        let files = writes
            .iter()
            .chain(passed)
            .chain(options.map(|two| &two[1]));
        let files: Vec<String> = files.map(|word| base_name(&word.text).to_owned()).collect();
        self.fetched.extend(files);
    }

    /// Remembers what becomes of the texts of a command.
    fn keeps(
        &mut self,
        program: &str,
        texts: Vec<String>,
        writes: &[Word],
        output: &Feed,
        before: Separator,
    ) {
        if texts.is_empty() {
            return;
        }
        let top = self.nested == 0 && self.outer.is_empty() && !self.captured;
        // `tee run.sh > /dev/null` writes to one file as well.
        let seen = |word: &&Word| {
            !matches!(
                word.text.as_str(),
                "/dev/null" | "/dev/stderr" | "/dev/stdout"
            )
        };
        let writes: Vec<&Word> = writes.iter().filter(seen).collect();
        match writes.as_slice() {
            [file] if file.is_exact() => {
                let known = match output {
                    Feed::Text(text) => Some(text.clone()),
                    _ => None,
                };
                self.written.push(Written {
                    file: file.text.clone(),
                    whole: known.is_some() && top,
                    text: known.unwrap_or_else(|| texts.join(" ")),
                });
            }
            // It is only shown.
            [] if top
                && self.depth == 0
                && before != Separator::Pipe
                && matches!(
                    program,
                    "echo" | "printf" | "cat" | "write-output" | "write-host"
                ) => {}
            _ => self.texts.extend(texts),
        }
    }

    fn judge_posix(
        &mut self,
        words: &[Word],
        command: Command,
        after: Separator,
        before: Separator,
    ) -> Result<Feed, Halt> {
        let (words, reversed) = self.without_keywords(words)?;
        let mut rest = words;
        while let Some((first, more)) = rest.split_first() {
            if assignment(&first.text).is_none() {
                break;
            }
            rest = more;
        }
        let (docker, mut sets_docker) = (self.other_docker, false);
        for word in &words[..words.len() - rest.len()] {
            let Some((name, value)) = assignment(&word.text) else {
                continue;
            };
            if rest.is_empty() {
                let value = word.with(value);
                self.set(name, vec![value], after, before)?;
            } else {
                setting(name, value)?;
                sets_docker |= matches!(name, "DOCKER_HOST" | "DOCKER_CONTEXT");
                self.steers(name, value)?;
                self.texts.push(value.to_owned());
            }
        }
        if rest.is_empty() {
            return Ok(Feed::Unknown);
        }
        let there = !reversed && self.is_there_now(rest, after, before);
        let certain = !reversed
            && before == Separator::And
            && !matches!(after, Separator::Or | Separator::Pipe);
        if self.moves(rest, certain || there, before)? {
            if there {
                self.been.clone_from(&self.here);
            }
            return Ok(Feed::Unknown);
        }
        self.declares(rest, after, before)?;
        self.reads_names(rest, command.input.as_ref());
        let output = self.program(rest, command.input);
        if sets_docker {
            // In front of a command, a setting is for that one only.
            self.other_docker = docker;
        }
        output
    }

    fn judge_powershell(
        &mut self,
        words: &[Word],
        command: Command,
        after: Separator,
        before: Separator,
    ) -> Result<Feed, Halt> {
        let text = |words: &[Word]| {
            let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
            texts.join(" ")
        };
        for word in words {
            scan::methods(&word.text).map_or(Ok(()), stop)?;
        }
        let is_value = words.first().is_some_and(|word| word.string) && !command.called;
        if is_value && command.assigns.is_none() {
            self.texts.push(text(words));
        }
        if let Some((first, rest)) = words.split_first().filter(|_| !is_value) {
            // `Remove-Item @options` takes its arguments from a table.
            let splats = |word: &Word| {
                let name = word.text.strip_prefix('@').filter(|_| !word.quoted);
                name.is_some_and(|name| !name.is_empty() && name.chars().all(is_name))
            };
            let name = options::plain_name(&first.text);
            let judged = programs::is_judged(&name) || files::WRITERS.contains(&name.as_str());
            // What a request is given is looked up there.
            let judged = judged && !requests::is_known(&name);
            if judged && rest.iter().any(splats) {
                return stop(format!(
                    "it cannot be told in advance what `{name}` acts on"
                ));
            }
        }
        if let Some(name) = &command.assigns {
            let value = match words {
                [value] if is_value => vec![value.clone()],
                // `'bin', 'obj'`.
                [_, _, ..]
                    if is_value && words.iter().all(|word| word.string && word.is_exact()) =>
                {
                    words.to_vec()
                }
                _ => Vec::new(),
            };
            self.set(name, value, after, before)?;
        }
        let Some(first) = words.first() else {
            return Ok(Feed::Unknown);
        };
        if is_value {
            let known = words.iter().all(|word| word.known == Known::Exactly);
            return Ok(if known {
                Feed::Text(text(words))
            } else {
                Feed::Unknown
            });
        }
        // `[Console]::OutputEncoding = …`; what it calls has been looked at.
        if first.text.starts_with('[') && first.text.contains(']') && !command.called {
            return Ok(Feed::Unknown);
        }
        // `$x` or `(…)` alone is a value too, unless it is called.
        if first.known != Known::Exactly && !command.called {
            // Behind the brackets of `param(…)` a command may follow.
            self.behind(words)?;
            return Ok(match (first.known, words.len()) {
                (Known::Listed, 1) => Feed::Listed,
                (Known::Whole, 1) => Feed::Whole,
                _ => Feed::Unknown,
            });
        }
        let there = self.is_there_now(words, after, before);
        let certain = before == Separator::And && after != Separator::Or;
        if self.moves(words, certain || there, before)? {
            if there {
                self.been.clone_from(&self.here);
            }
            return Ok(Feed::Unknown);
        }
        self.program(words, command.input)
    }

    /// Leaves out what steers a shell, and says whether the outcome is turned around by it.
    fn without_keywords<'w>(&mut self, mut words: &'w [Word]) -> Result<(&'w [Word], bool), Halt> {
        let mut reversed = false;
        while let Some((first, rest)) = words.split_first() {
            match first.text.as_str() {
                "while" | "until" => {
                    self.begins_loop()?;
                    self.nested += 1;
                }
                "if" | "{" => self.nested += 1,
                "fi" | "done" | "}" | "esac" => {
                    self.nested = self.nested.saturating_sub(1);
                    self.leaves(self.level());
                }
                "else" | "elif" => self.leaves(self.level().saturating_sub(1)),
                "then" | "do" | "time" | "coproc" => {}
                "!" => reversed = true,
                "case" => {
                    self.nested += 1;
                    return Ok((&[], reversed));
                }
                "for" | "select" => {
                    self.begins_loop()?;
                    if let Some((name, values)) = rest.split_first() {
                        let mut values = match values.split_first() {
                            Some((first, values)) if first.text == "in" => values.to_vec(),
                            _ => Vec::new(),
                        };
                        all_of(&mut values);
                        self.set(&name.text, values, Separator::End, Separator::End)?;
                    }
                    self.nested += 1;
                    return Ok((&[], reversed));
                }
                "function" => {
                    words = rest.get(1..).unwrap_or_default();
                    continue;
                }
                _ => break,
            }
            words = rest;
        }
        Ok((words, reversed))
    }

    /// `… | while read -r f`: each time the name of one of the files that come in.
    fn reads_names(&mut self, words: &[Word], input: Option<&Feed>) {
        let fills = matches!(words.first(), Some(word) if matches!(word.text.as_str(), "mapfile" | "readarray"));
        let known = match input {
            Some(Feed::Listed) => Known::Listed,
            Some(Feed::Whole) => Known::Whole,
            _ => {
                // Some other text from here on.
                if let [first, .., name] = words {
                    if first.text == "read" || fills {
                        self.values.remove(&name.text);
                    }
                }
                return;
            }
        };
        let [first, .., name] = words else {
            return;
        };
        let set = format!("{}=", name.text);
        let once = !self.source.contains(&set) || self.sets_in_turn(&name.text);
        if (first.text == "read" || fills) && once && name.text.chars().all(is_name) {
            let word = Word::unsure("{}", known);
            self.values.insert(name.text.clone(), vec![word]);
            if self.level() > 0 {
                self.in_nested.push((self.level(), name.text.clone()));
            }
        }
    }

    /// `export NAME=value` and its relatives.
    fn declares(&mut self, words: &[Word], after: Separator, before: Separator) -> Outcome {
        let names = ["export", "readonly", "declare", "typeset", "local"];
        let Some((first, rest)) = words.split_first() else {
            return Ok(());
        };
        if !names.contains(&first.text.as_str()) {
            return Ok(());
        }
        // `declare -n` makes a name stand for another variable.
        let with_options = rest.iter().any(|word| word.text.starts_with('-'));
        for word in rest {
            if let Some((name, value)) = assignment(&word.text) {
                let value = word.with(value);
                let values = if with_options {
                    Vec::new()
                } else {
                    vec![value.clone()]
                };
                self.steers(name, value.text.as_str())?;
                self.set(name, values, after, before)?;
            }
        }
        Ok(())
    }

    /// Whether a `cd` in the first place succeeds because the folder exists, so that what follows
    /// it runs there even without `&&`.
    fn is_there_now(&self, words: &[Word], after: Separator, before: Separator) -> bool {
        let first = !self.ran && self.nested == 0;
        let follows = matches!(after, Separator::End | Separator::Open);
        let [_, folder] = words else {
            return false;
        };
        let here = self.here.iter().flatten();
        first
            && follows
            && before == Separator::End
            && folder.is_exact()
            && self.here.is_some()
            && here.into_iter().all(|dir| {
                self.absolute(dir, &folder.text)
                    .is_some_and(|path| path.is_dir())
            })
    }

    /// Follows a change of directory. `certain` says that what comes next runs only if it worked.
    fn moves(&mut self, words: &[Word], certain: bool, before: Separator) -> Result<bool, Halt> {
        let name = words[0].text.to_lowercase();
        let known = MOVES.contains(&name.as_str())
            || matches!(
                name.as_str(),
                "pushd" | "popd" | "push-location" | "pop-location"
            );
        if !known {
            return Ok(false);
        }
        if before == Separator::Open {
            return stop(format!("`{name}` is given another meaning"));
        }
        let mut targets = words[1..]
            .iter()
            .filter(|word| !matches!(word.text.as_str(), "-P" | "-L" | "--" | "-Path"));
        let target = match (targets.next(), name.as_str()) {
            (_, "popd" | "pop-location") => None,
            (Some(word), _) if word.is_exact() && !word.text.starts_with('-') => {
                Some(word.text.clone())
            }
            (Some(_), _) => None,
            (None, _) => Some("~".to_owned()),
        };
        let reached = target.and_then(|target| {
            let from = self.here.as_ref()?;
            from.iter()
                .map(|dir| settle(&self.absolute(dir, &target)?, true))
                .collect::<Option<Vec<PathBuf>>>()
        });
        self.been = match (self.been.take(), &reached) {
            (Some(mut been), Some(reached)) => {
                been.extend(reached.iter().cloned());
                been.sort();
                been.dedup();
                self.spend(been.len())?;
                (been.len() <= MAX_PLACES).then_some(been)
            }
            _ => None,
        };
        self.here = if certain { reached } else { self.been.clone() };
        Ok(true)
    }
}

/// In a list, the word for each value of another list says no less than one that is written down.
fn all_of(values: &mut [Word]) {
    for word in values.iter_mut().filter(|word| word.known == Known::OneOf) {
        word.known = Known::Exactly;
    }
}

/// `NAME=value`, also with `+=`.
fn assignment(text: &str) -> Option<(&str, &str)> {
    let (name, value) = text.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    let starts = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    (starts && name.chars().all(is_name)).then_some((name, value))
}

/// Stops for a setting in front of a command that names something for it to run.
fn setting(name: &str, value: &str) -> Outcome {
    if name.starts_with("GIT_CONFIG") {
        return stop(format!("`{name}` can change what git does"));
    }
    if name == "DOCKER_HOST" {
        return Ok(());
    }
    let names_command = ["GIT_", "EDITOR", "PAGER", "COMMAND", "OPT", "ENV", "SHELL"];
    match scan(value) {
        Some(why) if names_command.iter().any(|part| name.contains(part)) => stop(why),
        _ => Ok(()),
    }
}

/// Text for people, which no program runs because it is told its name.
fn is_prose(file: &str) -> bool {
    let name = base_name(file).to_lowercase();
    [".md", ".mdx", ".txt", ".rst", ".adoc"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// The recipes of the targets somebody asks for, with those they need. Without one, the first.
fn asked_targets(text: &str, asked: &dyn Fn(&str) -> bool) -> String {
    let mut rules: Vec<(Vec<&str>, Vec<&str>, String)> = Vec::new();
    let mut out = String::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, _, recipe)) = rules.last_mut() {
                recipe.push_str(line);
                recipe.push('\n');
            }
            continue;
        }
        match line.split_once(':') {
            Some((names, needs)) if !line.starts_with('#') && !needs.starts_with('=') => {
                if line.starts_with(".PHONY") {
                    continue;
                }
                let needs = needs.split_once(';').map_or(needs, |(needs, recipe)| {
                    out.push_str(recipe);
                    needs
                });
                rules.push((
                    names.split_whitespace().collect(),
                    needs.split_whitespace().collect(),
                    String::new(),
                ));
            }
            // Variables, and what the shell is asked for them.
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let mut wanted: Vec<&str> = rules
        .iter()
        .flat_map(|(names, ..)| names.iter().copied())
        .filter(|name| asked(name))
        .collect();
    if wanted.is_empty() {
        wanted.extend(
            rules
                .first()
                .iter()
                .flat_map(|(names, ..)| names.iter().copied()),
        );
    }
    let mut taken = vec![false; rules.len()];
    while let Some(name) = wanted.pop() {
        for ((names, needs, recipe), taken) in rules.iter().zip(&mut taken) {
            let is_it = names.contains(&name) || names.iter().any(|name| name.contains('%'));
            if is_it && !*taken {
                *taken = true;
                out.push_str(recipe);
                wanted.extend(needs);
            }
        }
    }
    out
}

/// The scripts of a `package.json` that somebody asks for, with those they name, and those that
/// run on their own.
fn asked_scripts(text: &str, asked: &dyn Fn(&str) -> bool) -> String {
    let own = [
        "preinstall",
        "install",
        "postinstall",
        "prepare",
        "prepublish",
        "pretest",
        "test",
        "posttest",
    ];
    let mut rest: Vec<(&str, &str)> = Vec::new();
    let mut out = String::new();
    for part in text.split(['\n', ',', '{']) {
        let name = part.trim_start_matches(|c: char| c.is_whitespace() || c == '"');
        let name = name.split('"').next().unwrap_or_default();
        let around = name
            .strip_prefix("pre")
            .or_else(|| name.strip_prefix("post"));
        // The rest of a script that holds a comma has no name of its own.
        if own.contains(&name) || asked(name) || around.is_some_and(asked) || !part.contains("\":")
        {
            out.push_str(part);
            out.push('\n');
        } else {
            rest.push((name, part));
        }
    }
    // `"x": "npm run y"`. Each round takes at least one more, and a few are enough.
    for _ in 0..8 {
        let words: HashSet<String> = out
            .split(|c: char| c.is_whitespace() || "\"',;&|()".contains(c))
            .map(str::to_owned)
            .collect();
        let (taken, left): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|(name, _)| words.contains(*name));
        rest = left;
        if taken.is_empty() {
            return out;
        }
        for (_, part) in taken {
            out.push_str(part);
            out.push('\n');
        }
    }
    text.to_owned()
}

/// Files a build reads by their name, without anybody saying so.
fn is_read_by_builds(file: &str) -> bool {
    let name = base_name(file).to_lowercase();
    let names = [
        "build.gradle",
        "build.rs",
        "cargo.toml",
        "composer.json",
        "conftest.py",
        "deno.json",
        "dockerfile",
        "gemfile",
        "gnumakefile",
        "gruntfile",
        "gulpfile",
        "jakefile",
        "justfile",
        "makefile",
        "noxfile.py",
        "package.json",
        "pom.xml",
        "pyproject.toml",
        "rakefile",
        "settings.gradle",
        "setup.cfg",
        "setup.py",
        "tasks.py",
        "taskfile",
        "tox.ini",
        "turbo.json",
        "vagrantfile",
        "wscript",
    ];
    let is_config = name.contains(".config.") || name.contains("compose");
    is_config || names.iter().any(|known| name.starts_with(known))
}

#[cfg(test)]
mod tests;
