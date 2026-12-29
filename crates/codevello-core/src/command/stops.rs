//! What the auto mode stops for: a line that publishes, throws work away, reaches for files
//! outside the project or needs the rights of an administrator.
//!
//! This is a list of what is stopped, not of what is allowed, so it leaks where a line cannot be
//! read. Three things narrow that. Shells, wrappers and substitutions are looked into. A command
//! whose own name, or whose target where that matters, is worked out while it runs is stopped.
//! And text handed to another interpreter is searched for the commands that are stopped. What a
//! program or a script of the project does is not seen here at all.

mod git;
mod line;
mod programs;
mod publish;
mod scan;

use super::{Syntax, MOVES};
use crate::policy::PolicyEngine;
use directories::BaseDirs;
use line::{is_name, Command, Feed, Known, Line, Separator, Word};
use scan::scan;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

/// Longer lines are not taken apart; here documents make long ones an everyday thing.
const MAX_CHARS: usize = 100_000;
/// How deep shells and substitutions may stand in each other.
const MAX_DEPTH: usize = 8;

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
    let command = normal(command, syntax);
    let mut state = State::new(&command, syntax, policy);
    let outcome = Line::new(&command, &mut state).run();
    match outcome.and_then(|()| state.written_and_run()) {
        Ok(()) => None,
        Err(Halt::Stop(why)) => Some(why),
        Err(Halt::Unreadable) => scan(&command),
    }
}

/// PowerShell reads typographic quotes, dashes and blanks as the plain ones.
fn normal(command: &str, syntax: Syntax) -> String {
    if syntax == Syntax::Posix {
        return command.to_owned();
    }
    let plain = |c: char| match c {
        '\u{2013}'..='\u{2015}' => '-',
        '\u{2018}'..='\u{201b}' => '\'',
        '\u{201c}'..='\u{201e}' => '"',
        c if c.is_whitespace() && c != '\n' => ' ',
        c => c,
    };
    command.chars().map(plain).collect()
}

/// Where something a command deletes, moves or writes lies.
enum Spot {
    /// In the project or in a temporary folder.
    Free,
    /// The project itself or its history.
    Project,
    Outside,
}

/// What is known at one point of a line.
#[derive(Clone)]
struct State<'a> {
    syntax: Syntax,
    policy: &'a PolicyEngine,
    /// The text this is about, to see whether a variable is set in one place only.
    source: Rc<str>,
    depth: usize,
    /// The directories a command may run in. `None` where nobody can say.
    here: Option<Vec<PathBuf>>,
    /// Every directory the shell may be in once a chain of `&&` has ended.
    been: Option<Vec<PathBuf>>,
    values: HashMap<String, Vec<Word>>,
    /// Variables set within the current chain of `&&`.
    in_chain: Vec<String>,
    /// How many `if`, loops and functions are open.
    nested: usize,
    /// Texts the line writes, prints or hands to a program.
    texts: Vec<String>,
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
            here: dirs.clone(),
            been: dirs,
            values: HashMap::new(),
            in_chain: Vec::new(),
            nested: 0,
            texts: Vec::new(),
            runs_unseen: false,
            linked_out: false,
        }
    }

    /// A line that writes text and also runs something unseen may run what it wrote.
    fn written_and_run(&self) -> Outcome {
        match scan(&self.texts.join(" ")) {
            Some(why) if self.runs_unseen => Err(Halt::Stop(why)),
            _ => Ok(()),
        }
    }

    /// Judges a line that runs beside this one, in a substitution or a block.
    fn aside(&mut self, body: &str) -> Outcome {
        self.beside(|state| Line::new(body, state).run())
    }

    /// Judges the text a shell is told to run.
    fn code(&mut self, text: &str, syntax: Syntax) -> Outcome {
        self.beside(|state| {
            state.syntax = syntax;
            state.source = text.into();
            state.values.clear();
            Line::new(text, state).run()
        })
    }

    fn beside<T>(&mut self, judge: impl FnOnce(&mut Self) -> Result<T, Halt>) -> Result<T, Halt> {
        if self.depth >= MAX_DEPTH {
            return stop("too many commands stand in each other");
        }
        let mut state = self.clone();
        state.depth += 1;
        let outcome = judge(&mut state);
        self.texts = state.texts;
        self.runs_unseen |= state.runs_unseen;
        self.linked_out |= state.linked_out;
        outcome
    }

    /// The text as it is once variables are put in; commands in it are judged.
    fn expanded(&mut self, body: &str) -> Result<Word, Halt> {
        self.beside(|state| Line::new(body, state).into_document())
    }

    /// The outcome of the few substitutions that are certain.
    fn yields(&self, body: &str) -> Option<String> {
        if self.syntax != Syntax::Posix {
            return None;
        }
        let words: Vec<&str> = body.split_whitespace().collect();
        match words.as_slice() {
            // A new name every time, in the folder for temporary files.
            ["mktemp"] | ["mktemp", "-d"] => {
                let dir = self.policy.temporary_dirs().first()?;
                Some(dir.join("mktemp.new").to_string_lossy().into_owned())
            }
            ["pwd"] => self.current(),
            ["git", "rev-parse", "--show-toplevel"] => {
                let root = self.policy.workspace_root();
                let is_top = self.is_in_project() && root.join(".git").exists();
                is_top.then(|| root.to_string_lossy().into_owned())
            }
            _ => None,
        }
    }

    fn current(&self) -> Option<String> {
        match self.here.as_deref() {
            Some([dir]) => Some(dir.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    /// The values a variable can have, if they are known.
    fn value(&self, name: &str) -> Option<Vec<Word>> {
        if self.syntax == Syntax::Posix && name == "PWD" && !self.source.contains("PWD=") {
            return self.current().map(|dir| vec![Word::plain(&dir)]);
        }
        if self.syntax == Syntax::Posix && name == "HOME" && !self.source.contains("HOME=") {
            let home = BaseDirs::new()?.home_dir().to_string_lossy().into_owned();
            return Some(vec![Word::plain(&home)]);
        }
        let name = match self.syntax {
            Syntax::Posix => name.to_owned(),
            Syntax::PowerShell => name.to_lowercase(),
        };
        self.values.get(&name).cloned()
    }

    /// Remembers the value of a variable where it is certain that it has it from here on.
    fn set(&mut self, name: &str, values: Vec<Word>, after: Separator, before: Separator) {
        if name == "IFS" {
            // Words are taken apart elsewhere from now on.
            self.source = "".into();
            self.values.clear();
        }
        if name == "CDPATH" {
            self.here = None;
            self.been = None;
        }
        self.texts
            .extend(values.iter().map(|word| word.text.clone()));
        let shared = !matches!(after, Separator::Pipe | Separator::Or | Separator::Open)
            && !matches!(
                before,
                Separator::Pipe | Separator::Or | Separator::Background | Separator::Close
            );
        let known = values.iter().all(|word| word.known == Known::Exactly);
        let once = set_once(&self.source, name, self.syntax);
        if shared && known && once && self.nested == 0 && !values.is_empty() {
            if after == Separator::And {
                self.in_chain.push(name.to_owned());
            }
            self.values.insert(name.to_owned(), values);
        } else {
            self.values.remove(name);
        }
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

    /// Takes over a text that is handed to a program.
    fn hand_over(&mut self, word: &Word) -> Feed {
        self.texts.push(word.text.clone());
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
        if self.syntax == Syntax::PowerShell {
            return self.judge_powershell(&words, command, after, before);
        }
        let (words, reversed) = self.without_keywords(&words);
        let mut rest = words;
        while let Some((first, more)) = rest.split_first() {
            if assignment(&first.text).is_none() {
                break;
            }
            rest = more;
        }
        for word in &words[..words.len() - rest.len()] {
            let Some((name, value)) = assignment(&word.text) else {
                continue;
            };
            if rest.is_empty() {
                let value = word.with(value);
                self.set(name, vec![value], after, before);
            } else {
                setting(name, value)?;
                self.texts.push(value.to_owned());
            }
        }
        if rest.is_empty() {
            return Ok(Feed::Unknown);
        }
        let certain = !reversed
            && before == Separator::And
            && !matches!(after, Separator::Or | Separator::Pipe);
        if self.moves(rest, certain, before)? {
            return Ok(Feed::Unknown);
        }
        self.declares(rest, after, before);
        self.program(rest, command.input)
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
        if is_value {
            self.texts.push(text(words));
        }
        if let Some(name) = &command.assigns {
            let value = match words {
                [value] if is_value => vec![value.clone()],
                _ => Vec::new(),
            };
            self.set(name, value, after, before);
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
        // `$x` or `(…)` alone is a value too, unless it is called.
        if first.known != Known::Exactly && !command.called {
            // Behind the brackets of `param(…)` a command may follow.
            self.behind(words)?;
            return Ok(Feed::Unknown);
        }
        if self.moves(
            words,
            before == Separator::And && after != Separator::Or,
            before,
        )? {
            return Ok(Feed::Unknown);
        }
        self.program(words, command.input)
    }

    /// Leaves out what steers a shell, and says whether the outcome is turned around by it.
    fn without_keywords<'w>(&mut self, mut words: &'w [Word]) -> (&'w [Word], bool) {
        let mut reversed = false;
        while let Some((first, rest)) = words.split_first() {
            match first.text.as_str() {
                "if" | "while" | "until" | "{" => self.nested += 1,
                "fi" | "done" | "}" => self.nested = self.nested.saturating_sub(1),
                "esac" => {
                    self.nested = self.nested.saturating_sub(1);
                }
                "then" | "else" | "elif" | "do" | "time" | "coproc" => {}
                "!" => reversed = true,
                "case" => {
                    self.nested += 1;
                    return (&[], reversed);
                }
                "for" | "select" => {
                    if let Some((name, values)) = rest.split_first() {
                        let values = match values.split_first() {
                            Some((first, values)) if first.text == "in" => values.to_vec(),
                            _ => Vec::new(),
                        };
                        self.set(&name.text, values, Separator::End, Separator::End);
                    }
                    self.nested += 1;
                    return (&[], reversed);
                }
                "function" => {
                    words = rest.get(1..).unwrap_or_default();
                    continue;
                }
                _ => break,
            }
            words = rest;
        }
        (words, reversed)
    }

    /// `export NAME=value` and its relatives.
    fn declares(&mut self, words: &[Word], after: Separator, before: Separator) {
        let names = ["export", "readonly", "declare", "typeset", "local"];
        let Some((first, rest)) = words.split_first() else {
            return;
        };
        if !names.contains(&first.text.as_str()) {
            return;
        }
        // `declare -n` makes a name stand for another variable.
        let with_options = rest.iter().any(|word| word.text.starts_with('-'));
        for word in rest {
            if let Some((name, value)) = assignment(&word.text) {
                let value = word.with(value);
                let values = if with_options {
                    Vec::new()
                } else {
                    vec![value]
                };
                self.set(name, values, after, before);
            }
        }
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
                Some(been)
            }
            _ => None,
        };
        self.here = if certain { reached } else { self.been.clone() };
        Ok(true)
    }

    /// The path a word names, seen from `dir`. `None` where that cannot be said.
    fn absolute(&self, dir: &Path, text: &str) -> Option<PathBuf> {
        if let Some(rest) = text.strip_prefix('~') {
            let home = BaseDirs::new()?.home_dir().to_path_buf();
            return match rest.trim_start_matches(['/', '\\']) {
                "" => Some(home),
                // `~name` is the home directory of somebody else.
                _ if !rest.starts_with(['/', '\\']) => None,
                rest => Some(home.join(rest)),
            };
        }
        if self.syntax == Syntax::Posix {
            return Some(dir.join(text));
        }
        let text = text.replace('\\', "/");
        let drive = text.split_once(':').map(|(drive, _)| drive);
        // `HKCU:` is no drive, and `C:x` depends on where that drive stands.
        match drive {
            None => Some(dir.join(text)),
            Some(_) if cfg!(windows) && Path::new(&text).is_absolute() => Some(text.into()),
            Some(_) => None,
        }
    }

    /// Where what `word` names lies, seen from everywhere the command may run. `follows` says
    /// whether a link at the end counts as what it leads to.
    fn spot(&self, text: &str, follows: bool) -> Spot {
        let Some(dirs) = &self.here else {
            return if text.starts_with('/') {
                self.spot_from(self.policy.workspace_root(), text, follows)
            } else {
                Spot::Outside
            };
        };
        let mut spots = dirs.iter().map(|dir| self.spot_from(dir, text, follows));
        spots
            .find(|spot| !matches!(spot, Spot::Free))
            .unwrap_or(Spot::Free)
    }

    fn spot_from(&self, dir: &Path, text: &str, follows: bool) -> Spot {
        let path = self.absolute(dir, text);
        let Some(path) = path.and_then(|path| settle(&path, follows)) else {
            return Spot::Outside;
        };
        let root = self.policy.workspace_root();
        if root.starts_with(&path) {
            return Spot::Project;
        }
        let history = |part: &std::ffi::OsStr| part.eq_ignore_ascii_case(".git");
        if let Ok(inside) = path.strip_prefix(root) {
            return if inside.iter().any(history) {
                Spot::Project
            } else {
                Spot::Free
            };
        }
        let temporary = |dir: &PathBuf| path != *dir && path.starts_with(dir);
        if self.policy.temporary_dirs().iter().any(temporary) {
            Spot::Free
        } else {
            Spot::Outside
        }
    }

    /// Stops unless what `verb` does to `word` stays in the project or a temporary folder.
    fn stays(&self, word: &Word, verb: &str, follows: bool) -> Outcome {
        if word.known == Known::Listed {
            return Ok(());
        }
        if word.known == Known::No {
            return stop(format!(
                "it cannot be told in advance what `{verb}` acts on"
            ));
        }
        if self.linked_out {
            return stop(format!("`{verb}` may follow a link out of the project"));
        }
        let outside = || {
            stop(format!(
                "`{verb}` reaches `{}`, outside the project",
                word.text
            ))
        };
        let project = || {
            stop(format!(
                "`{verb}` reaches the project itself or its history"
            ))
        };
        let text = match self.syntax {
            Syntax::Posix => word.text.clone(),
            Syntax::PowerShell => word.text.replace('\\', "/"),
        };
        if text.is_empty() {
            return Ok(());
        }
        let is_pattern = |part: &str| word.glob && part.contains(['*', '?', '[']);
        let parts: Vec<&str> = text.split('/').collect();
        let Some(first) = parts.iter().position(|part| is_pattern(part)) else {
            return match self.spot(&text, follows) {
                Spot::Free => self.protected(word),
                Spot::Project => project(),
                Spot::Outside => outside(),
            };
        };
        let (base, patterns) = parts.split_at(first);
        let base = match base {
            [] => ".".to_owned(),
            [""] => "/".to_owned(),
            base => base.join("/"),
        };
        if patterns.contains(&"..") {
            return outside();
        }
        let everything = |part: &&str| part.chars().all(|c| "*?.[]!^".contains(c));
        let all = patterns.iter().all(everything);
        match self.spot(&base, true) {
            Spot::Free => {}
            Spot::Project if all => return project(),
            // Something particular right in the project or in the folder for temporary files.
            _ if !all && self.holds_free(&base) => {}
            _ => return outside(),
        }
        if patterns.iter().any(|part| matches(part, ".git")) {
            return project();
        }
        self.protected(word)
    }

    /// Whether what lies in `base` is in the project or temporary, though `base` itself is not.
    fn holds_free(&self, base: &str) -> bool {
        matches!(self.spot(&format!("{base}/x"), true), Spot::Free)
    }

    /// Stops for a file that holds credentials, whatever is done with it.
    fn protected(&self, word: &Word) -> Outcome {
        if word.known == Known::No || word.text.contains("://") {
            return Ok(());
        }
        let refused = |text: &str| stop(format!("`{text}` may hold credentials"));
        let text = match self.syntax {
            Syntax::Posix => word.text.clone(),
            Syntax::PowerShell => word.text.replace('\\', "/"),
        };
        if self.syntax == Syntax::PowerShell && !text.starts_with('~') {
            let behind = text.split_once('~').map(|(_, behind)| behind);
            let short = behind.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
            if short && !text.starts_with("HEAD") {
                return stop(format!("`{text}` may be the short name of another file"));
            }
        }
        let root = [self.policy.workspace_root().to_path_buf()];
        let dirs = self.here.as_deref().unwrap_or(&root);
        for piece in text.split(['=', ':', ',']) {
            let piece = piece.trim_start_matches('@');
            if piece.is_empty() {
                continue;
            }
            for dir in dirs {
                let Some(path) = self.absolute(dir, piece) else {
                    continue;
                };
                let settled = settle(&path, true).unwrap_or(path);
                if self.policy.is_protected_file(&settled) {
                    return refused(piece);
                }
                if word.glob && self.matches_protected(&settled) {
                    return refused(piece);
                }
            }
        }
        Ok(())
    }

    /// Whether a pattern in the last part of a path matches a file with credentials right now.
    fn matches_protected(&self, pattern: &Path) -> bool {
        let (Some(dir), Some(name)) = (pattern.parent(), pattern.file_name()) else {
            return false;
        };
        let name = name.to_string_lossy();
        let hidden = name.starts_with('.') || self.syntax == Syntax::PowerShell;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            (hidden || !file.starts_with('.'))
                && matches(&name, &file)
                && self.policy.is_protected_file(&entry.path())
        })
    }

    /// Stops unless a command may write to the file without anybody looking.
    fn writes(&self, word: &Word, verb: &str) -> Outcome {
        self.stays(word, verb, true)?;
        for dir in self.here.iter().flatten() {
            let path = self.absolute(dir, &word.text);
            let settled = path.and_then(|path| settle(&path, true));
            if settled.is_some_and(|path| self.policy.runs_by_itself(&path)) {
                return stop(format!("other programs run `{}` on their own", word.text));
            }
        }
        Ok(())
    }

    /// Stops unless a command may put files into the folder, or replace the file, `word` names.
    fn receives(&self, word: &Word, verb: &str) -> Outcome {
        let exact = word.is_exact() && matches!(self.spot(&word.text, true), Spot::Project);
        if exact && self.holds_free(&word.text) {
            return Ok(());
        }
        self.writes(word, verb)
    }

    fn redirected(&self, file: &Word) -> Outcome {
        let device = file.text.strip_prefix("/dev/").is_some_and(|name| {
            matches!(name, "null" | "stdout" | "stderr" | "tty") || name.starts_with("fd/")
        });
        let discards = self.syntax == Syntax::PowerShell
            && matches!(file.text.to_lowercase().as_str(), "$null" | "null" | "nul");
        if file.known == Known::Exactly && (device || discards) {
            return Ok(());
        }
        self.writes(file, ">")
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
    let names_command = ["GIT_", "EDITOR", "PAGER", "COMMAND", "OPT", "ENV", "SHELL"];
    match scan(value) {
        Some(why) if names_command.iter().any(|part| name.contains(part)) => stop(why),
        _ => Ok(()),
    }
}

/// Follows the links in a path as the system would. `None` for one that leads nowhere.
fn settle(path: &Path, follows: bool) -> Option<PathBuf> {
    let mut settled = PathBuf::new();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                settled.pop();
            }
            Component::Normal(name) => {
                settled.push(name);
                let is_link = settled
                    .symlink_metadata()
                    .is_ok_and(|data| data.file_type().is_symlink());
                if is_link && (follows || parts.peek().is_some()) {
                    settled = dunce::canonicalize(&settled).ok()?;
                }
            }
            Component::RootDir | Component::Prefix(_) => settled.push(part),
        }
    }
    Some(settled)
}

/// Whether a shell pattern matches the name of a file: a dot at the start only by a dot.
fn matches(pattern: &str, name: &str) -> bool {
    let hidden = name.starts_with('.') && pattern.starts_with(['*', '?']);
    !hidden && fits(pattern, name)
}

/// Whether a pattern fits a text. A set in brackets counts as any character.
fn fits(pattern: &str, text: &str) -> bool {
    fn go(pattern: &[char], text: &[char]) -> bool {
        match (pattern, text) {
            ([], []) => true,
            (['*', rest @ ..], _) => {
                go(rest, text) || (!text.is_empty() && go(pattern, &text[1..]))
            }
            (['?', rest @ ..], [_, text @ ..]) => go(rest, text),
            (['[', rest @ ..], [c, text @ ..]) => {
                match rest.iter().skip(1).position(|c| *c == ']') {
                    Some(end) => go(&rest[end + 2..], text),
                    None => *c == '[' && go(rest, text),
                }
            }
            ([p, rest @ ..], [c, text @ ..]) => p.eq_ignore_ascii_case(c) && go(rest, text),
            _ => false,
        }
    }
    let chars = |text: &str| text.chars().collect::<Vec<char>>();
    // Many stars take long to try; such a pattern counts as one for everything.
    pattern.matches('*').count() > 6 || go(&chars(pattern), &chars(text))
}

/// Whether the text sets the variable in one place and does nothing else to it than read it.
fn set_once(source: &str, name: &str, syntax: Syntax) -> bool {
    let posix = syntax == Syntax::Posix;
    let source = if posix {
        source.to_owned()
    } else {
        source.to_lowercase()
    };
    let mut sets = 0;
    for (at, _) in source.match_indices(name) {
        let (before, behind) = (&source[..at], &source[at + name.len()..]);
        if before.ends_with(is_name) || behind.starts_with(is_name) {
            continue;
        }
        let next = behind.trim_start_matches(' ');
        if !posix {
            let assigns = next.starts_with('=') && !next.starts_with("==");
            let changes = ["+=", "-=", "++", "--", "in "];
            let reads = !changes.iter().any(|sign| next.starts_with(sign));
            match (before.ends_with('$'), assigns) {
                (true, true) => sets += 1,
                (true, false) if reads => {}
                _ => return false,
            }
            continue;
        }
        let starts = before.is_empty() || before.ends_with([' ', '\t', '\n', ';', '&', '|']);
        let reads = (before.ends_with('$'))
            || (before.ends_with("${") && behind.starts_with(['}', '%', '#']));
        let looped = before.trim_end().ends_with("for") && next.starts_with("in ");
        if (behind.starts_with('=') && !behind.starts_with("=(") && starts) || looped {
            sets += 1;
        } else if !reads {
            return false;
        }
    }
    sets == 1
}

#[cfg(test)]
mod tests;
