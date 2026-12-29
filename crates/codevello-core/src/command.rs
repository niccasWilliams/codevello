//! Judges commands by their text, for two questions.
//!
//! [`assess`] knows everyday commands, such as `npm test`: only those can be approved by their
//! beginning, for all that begin alike. It works from a list of known tools and known uses of
//! them, and whatever is not on it, or cannot be taken apart with certainty, is no everyday one.
//!
//! [`stop`] finds what the auto mode asks about. It works the other way round, from a list of
//! what is stopped, and lets everything else run.
//!
//! Neither is a sandbox. A test run executes whatever the project contains, and nothing here
//! looks inside it.

mod rules;
mod stops;
mod words;

use crate::policy::PolicyEngine;
use std::path::{Path, PathBuf};
pub(crate) use stops::find as stop;
use words::{readable, split};

/// Longer command lines are programs of their own.
const MAX_COMMAND_CHARS: usize = 4_000;

/// The language a command line is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Syntax {
    Posix,
    PowerShell,
}

impl Syntax {
    /// That of the shell the tools run commands with, see [`crate::environment::SHELL`].
    pub const NATIVE: Self = if cfg!(windows) {
        Self::PowerShell
    } else {
        Self::Posix
    };
}

/// Stands in front of an action that writes files beyond what its tool is known for.
const WRITES: &str = ">";
/// Changing the directory, which does nothing by itself.
const MOVES: &[&str] = &["cd", "chdir", "sl", "set-location"];

/// The words that name what each command of a line does, such as `npm test`: the tool and,
/// where it has several, what it is told to do.
pub(crate) type Actions = Vec<Vec<String>>;

/// The actions of a command line made of everyday commands only, or why it is not.
pub(crate) fn assess(
    command: &str,
    syntax: Syntax,
    policy: &PolicyEngine,
) -> Result<Actions, String> {
    if command.chars().count() > MAX_COMMAND_CHARS {
        return Err("it is too long to be checked".to_owned());
    }
    let parts = split(command, syntax)?;
    if parts.is_empty() {
        return Err("it is empty".to_owned());
    }
    let mut place = rules::Place::new(syntax, policy);
    parts.iter().map(|part| place.check(part)).collect()
}

/// Tools that rewrite files of the project as their everyday use, and commands of git that do.
const FORMATS: &[&str] = &[
    "autopep8",
    "black",
    "checkout",
    "clang-format",
    "fmt",
    "format",
    "gofmt",
    "isort",
    "merge",
    "pull",
    "restore",
    "rustfmt",
    "stash",
    "switch",
];
/// Options of builders, checkers and test runners that change no file of the project.
#[rustfmt::skip]
const HARMLESS: &[&str] = &[
    "--all", "--all-features", "--all-targets", "--benches", "--bin", "--bins", "--cache", "--check",
    "--color", "--configuration", "--continue", "--dir", "--doc", "--example", "--examples", "--exact", "--ext",
    "--exclude", "--features", "--filter", "--frozen", "--grep", "--help", "--if-present", "--ignored", "--info",
    "--jobs", "--lf", "--lib", "--locked", "--max-warnings", "--maxfail", "--message-format", "--no-build",
    "--no-cov", "--no-daemon", "--no-default-features", "--no-deps", "--no-emit", "--no-fail-fast", "--no-fund",
    "--no-restore", "--nocapture", "--noEmit", "--nologo", "--offline", "--package", "--parallel", "--passWithNoTests",
    "--prefix", "--pretty", "--profile", "--project", "--quiet", "--recursive", "--release", "--reporter", "--run",
    "--runInBand", "--show-output", "--silent", "--stacktrace", "--target", "--tb", "--test", "--test-threads",
    "--testNamePattern", "--testPathPattern", "--tests", "--verbose", "--version", "--watch", "--watchAll",
    "--workspace", "--workspaces",
    "-C", "-D", "-F", "-V", "-am", "-bench", "-count", "-cover", "-g", "-h", "-j", "-k", "-m", "-n", "-p", "-pl", "-q", "-r",
    "-race", "-run", "-s", "-short", "-t", "-tags", "-timeout", "-v", "-vet", "-vv", "-x", "-version",
];
/// Words in the names of scripts that only build and check.
#[rustfmt::skip]
const HARMLESS_SCRIPTS: &[&str] = &[
    "a11y", "all", "api", "app", "audit", "bench", "browser", "build", "bundle", "check", "ci", "circular", "client",
    "compile", "coverage", "deps", "dev", "docs", "e2e", "exec", "headless", "integration", "jest", "js", "lint", "ls",
    "node", "prod", "run", "sanity", "serve", "server", "smoke", "spec", "start", "storybook", "styles", "t", "test",
    "tests", "ts", "tsc", "type", "typecheck", "types", "ui", "unit", "verify", "vitest", "watch", "web",
];

/// Says why a command may change files in a way nobody is shown, unless it is an everyday one
/// that does not. What a test or a build does inside cannot be told, but an option or a script
/// that is not known to be harmless is not taken for one.
pub(crate) fn changes_no_files(
    command: &str,
    syntax: Syntax,
    policy: &PolicyEngine,
) -> Result<(), String> {
    let actions = assess(command, syntax, policy)?;
    if actions.iter().any(|action| writes(action)) {
        return Err("it creates, moves or deletes files".to_owned());
    }
    let mut words = command.split(|c: char| c.is_whitespace() || matches!(c, ';' | ':' | '/'));
    if let Some(word) = words.find(|word| FORMATS.contains(word)) {
        return Err(format!("`{word}` rewrites files"));
    }
    for part in split(command, syntax)? {
        let words: Vec<&str> = part.words.iter().map(|word| word.text.as_str()).collect();
        let only_reads = words.first().is_some_and(|name| rules::only_reads(name));
        let unknown = |word: &&&str| {
            let name = word.split('=').next().unwrap_or(word);
            let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
            name.len() > 1 && name.starts_with('-') && !HARMLESS.contains(&name) && *name != *"--"
        };
        // `npm run tsc` is the name of a script.
        let compiles = words.contains(&"tsc") && !words.contains(&"run");
        if compiles && !words.contains(&"--noEmit") {
            return Err("`tsc` writes files unless it is told `--noEmit`".to_owned());
        }
        let corrects = |word: &&str| matches!(*word, "-x" | "-a" | "-A");
        if words.contains(&"rubocop") && words.iter().any(corrects) {
            return Err("`rubocop` rewrites files here".to_owned());
        }
        if let Some(option) = words.iter().find(unknown).filter(|_| !only_reads) {
            return Err(format!("nobody has checked what `{option}` writes"));
        }
    }
    let runners = ["bun", "just", "make", "npm", "pnpm", "task", "yarn"];
    for action in actions {
        let Some((runner, names)) = action.split_first() else {
            continue;
        };
        let mut parts = names
            .iter()
            .flat_map(|name| name.split(|c: char| !c.is_alphanumeric()));
        let unknown = parts.find(|part| !part.is_empty() && !HARMLESS_SCRIPTS.contains(part));
        if let Some(part) = unknown.filter(|_| runners.contains(&runner.as_str())) {
            return Err(format!("a script named `{part}` may rewrite files"));
        }
    }
    Ok(())
}

/// The directory a line changes to before it does anything else, if there is such a one. Where
/// it leads cannot always be told; then this says nothing rather than something wrong.
pub(crate) fn directory(command: &str, syntax: Syntax, root: &Path) -> Option<PathBuf> {
    let mut place = root.to_path_buf();
    for part in readable(command, syntax) {
        let [name, dir] = part.words.as_slice() else {
            break;
        };
        let moves = MOVES.contains(&name.text.to_lowercase().as_str());
        if !moves || part.detached || !part.redirects.is_empty() {
            break;
        }
        if dir.glob || dir.text.starts_with(['-', '~']) {
            return None;
        }
        // A `cd` that fails leaves the shell where it was.
        place = dunce::canonicalize(place.join(&dir.text)).ok()?;
        if !place.is_dir() {
            return None;
        }
    }
    (place != root).then_some(place)
}

/// What approving `command` by its beginning covers: every line made only of such actions.
/// `None` for a command that has no beginning worth approving.
pub(crate) fn beginning(actions: &Actions) -> Option<&[String]> {
    match actions.as_slice() {
        [action] if !is_free(action) && !writes(action) => Some(action),
        _ => None,
    }
}

/// Whether each action of a line is one of `approved`, and at least one is there at all.
pub(crate) fn covered(actions: &Actions, approved: &[Vec<String>]) -> bool {
    let mut counting = actions.iter().filter(|action| !is_free(action)).peekable();
    counting.peek().is_some() && counting.all(|action| approved.contains(action))
}

fn is_free(action: &[String]) -> bool {
    matches!(action, [only] if MOVES.contains(&only.as_str()))
}

fn writes(action: &[String]) -> bool {
    action.first().is_some_and(|first| first == WRITES)
}

#[cfg(test)]
mod tests;
