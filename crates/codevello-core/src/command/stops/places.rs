//! Which files a word names, and whether something may be done to them without a question.

use super::line::{Known, Word};
use super::{stop, Halt, Outcome, State};
use crate::command::Syntax;
use directories::BaseDirs;
use std::path::{Component, Path, PathBuf};

/// Where something a command deletes, moves or writes lies.
pub(super) enum Spot {
    /// In the project or in a temporary folder.
    Free,
    /// The project itself or its history.
    Project,
    Outside,
}

/// Where the files are that a command works on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// On this machine.
    Here,
    /// In a container that sees nothing of it.
    Alone,
    /// In a container that may see folders of the project.
    Shared,
    /// On another machine, where nothing may be changed.
    Away,
}

impl State<'_> {
    /// The path a word names, seen from `dir`. `None` where that cannot be said.
    pub(super) fn absolute(&self, dir: &Path, text: &str) -> Option<PathBuf> {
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
    pub(super) fn spot(&self, text: &str, follows: bool) -> Spot {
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

    pub(super) fn spot_from(&self, dir: &Path, text: &str, follows: bool) -> Spot {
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
    pub(super) fn stays(&self, word: &Word, verb: &str, follows: bool) -> Outcome {
        self.spend(16 + word.text.len())?;
        if self.place != Place::Here {
            return self.stays_there(word, verb);
        }
        let climbs = word.text.contains("..");
        if word.known == Known::Listed && !climbs {
            return Ok(());
        }
        if !matches!(word.known, Known::Exactly | Known::OneOf) {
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
        if text.is_empty() || self.is_variable(&text) {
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

    /// `Env:\X` and `Variable:x` last no longer than the shell.
    pub(super) fn is_variable(&self, text: &str) -> bool {
        let lower = text.to_lowercase();
        self.syntax == Syntax::PowerShell
            && (lower.starts_with("env:") || lower.starts_with("variable:"))
    }

    /// The same for a file in a container or on another machine.
    pub(super) fn stays_there(&self, word: &Word, verb: &str) -> Outcome {
        match self.place {
            Place::Here | Place::Alone => return Ok(()),
            Place::Away => return stop(format!("`{verb}` changes another machine")),
            Place::Shared => {}
        }
        if word.known != Known::Exactly {
            return stop(format!(
                "it cannot be told in advance what `{verb}` acts on"
            ));
        }
        // A folder right at the root may be the project itself.
        let parts: Vec<&str> = word.text.split('/').filter(|part| *part != ".").collect();
        let last = parts.iter().rposition(|part| !part.is_empty());
        let depth = last.map_or(0, |last| {
            parts[..=last].iter().filter(|p| !p.is_empty()).count()
        });
        let rooted = word.text.starts_with(['/', '~']);
        let pattern = parts.iter().position(|part| part.contains(['*', '?', '[']));
        let vague = parts.contains(&"..")
            || depth < 1 + usize::from(rooted)
            || (word.glob && pattern.is_some_and(|at| at < 1 + 2 * usize::from(rooted)));
        if vague || parts.contains(&".git") {
            return stop(format!(
                "`{verb}` may reach the project through a folder the container shares"
            ));
        }
        Ok(())
    }

    /// Whether what lies in `base` is in the project or temporary, though `base` itself is not.
    pub(super) fn holds_free(&self, base: &str) -> bool {
        matches!(self.spot(&format!("{base}/x"), true), Spot::Free)
    }

    /// Stops for a file that holds credentials, whatever is done with it.
    pub(super) fn protected(&self, word: &Word) -> Outcome {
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
            self.spend(piece.len() + dirs.len())?;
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
                if word.glob && self.matches_protected(&settled)? {
                    return refused(piece);
                }
            }
        }
        Ok(())
    }

    /// Whether a pattern in the last part of a path matches a file with credentials right now.
    pub(super) fn matches_protected(&self, pattern: &Path) -> Result<bool, Halt> {
        let (Some(dir), Some(name)) = (pattern.parent(), pattern.file_name()) else {
            return Ok(false);
        };
        let name = name.to_string_lossy();
        let hidden = name.starts_with('.') || self.syntax == Syntax::PowerShell;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(false);
        };
        for entry in entries.flatten() {
            self.spend(16 + name.len())?;
            let file = entry.file_name().to_string_lossy().into_owned();
            if (hidden || !file.starts_with('.'))
                && matches(&name, &file)
                && self.policy.is_protected_file(&entry.path())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Stops unless a command may write to the file without anybody looking.
    pub(super) fn writes(&self, word: &Word, verb: &str) -> Outcome {
        match self.place {
            Place::Alone | Place::Shared => return self.protected(word),
            // Every file that is not hidden is in the project, and `.git` is none of them.
            Place::Here if word.known == Known::Whole && !word.text.contains("..") => return Ok(()),
            _ => self.stays(word, verb, true)?,
        }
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
    pub(super) fn receives(&self, word: &Word, verb: &str) -> Outcome {
        let exact = word.is_exact() && !matches!(self.spot(&word.text, true), Spot::Free);
        let is_root = matches!(self.spot(&word.text, true), Spot::Project);
        if exact && self.holds_free(&word.text) && (is_root || self.is_temporary(&word.text)) {
            return Ok(());
        }
        self.writes(word, verb)
    }

    /// Whether `text` names a folder for temporary files itself.
    pub(super) fn is_temporary(&self, text: &str) -> bool {
        let root = [self.policy.workspace_root().to_path_buf()];
        let dirs = self.here.as_deref().unwrap_or(&root);
        dirs.iter().all(|dir| {
            let path = self.absolute(dir, text);
            let path = path.and_then(|path| settle(&path, true));
            path.is_some_and(|path| {
                path.starts_with(self.policy.workspace_root())
                    || self
                        .policy
                        .temporary_dirs()
                        .iter()
                        .any(|known| path.starts_with(known))
            })
        })
    }

    /// Stops if a path means something else in the folder of the project than in the current one.
    pub(super) fn lies_the_same(&self, word: &Word) -> Outcome {
        let root = self.policy.workspace_root().to_path_buf();
        let from_root = self.absolute(&root, &word.text);
        let same = self
            .here
            .iter()
            .flatten()
            .all(|dir| self.absolute(dir, &word.text) == from_root);
        if self.here.is_some() && same {
            return Ok(());
        }
        stop(format!(
            "it depends on the current folder where `{}` is",
            word.text
        ))
    }

    /// The same for a file named by an option, where `-` and `/dev/null` are none.
    pub(super) fn puts(&self, word: &Word, verb: &str) -> Outcome {
        let none = word.is_exact() && matches!(word.text.as_str(), "" | "-" | "/dev/null");
        if none {
            return Ok(());
        }
        self.receives(word, verb)
    }

    pub(super) fn redirected(&self, file: &Word) -> Outcome {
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

/// Follows the links in a path as the system would. `None` for one that leads nowhere.
pub(super) fn settle(path: &Path, follows: bool) -> Option<PathBuf> {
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
pub(super) fn fits(pattern: &str, text: &str) -> bool {
    #[derive(PartialEq)]
    enum Part {
        Many,
        One,
        Only(char),
    }
    let mut parts = Vec::new();
    let signs: Vec<char> = pattern.chars().collect();
    let last = signs.iter().rposition(|c| *c == ']').unwrap_or(0);
    let mut at = 0;
    while let Some(sign) = signs.get(at) {
        at += 1;
        parts.push(match sign {
            '*' => Part::Many,
            '?' => Part::One,
            '[' if last <= at => Part::Only('['),
            '[' => match signs.iter().skip(at + 1).position(|c| *c == ']') {
                Some(end) => {
                    at += end + 2;
                    Part::One
                }
                None => Part::Only('['),
            },
            sign => Part::Only(*sign),
        });
    }
    let text: Vec<char> = text.chars().collect();
    // Only the last star has to be tried again, which keeps this from growing out of hand.
    let (mut part, mut c) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while c < text.len() {
        match parts.get(part) {
            Some(Part::Many) => {
                star = Some((part + 1, c));
                part += 1;
                continue;
            }
            Some(Part::One) => {}
            Some(Part::Only(sign)) if sign.eq_ignore_ascii_case(&text[c]) => {}
            _ => {
                let Some((behind, from)) = star else {
                    return false;
                };
                star = Some((behind, from + 1));
                (part, c) = (behind, from + 1);
                continue;
            }
        }
        part += 1;
        c += 1;
    }
    parts[part..].iter().all(|part| *part == Part::Many)
}
