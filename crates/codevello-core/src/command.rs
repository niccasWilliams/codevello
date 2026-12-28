//! Tells everyday commands from those a person should see first, by the text of the command.
//!
//! This is no sandbox. A test run executes whatever the project contains, and nothing here
//! looks inside it. What it does is keep the auto mode from running a command that reaches
//! beyond the project, cannot be undone or cannot be read for certain. It works from a list
//! of known tools and known uses of them: whatever is not on it, or cannot be taken apart
//! with certainty, counts as risky.

mod rules;
mod words;

use crate::policy::PolicyEngine;
use std::path::{Path, PathBuf};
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
