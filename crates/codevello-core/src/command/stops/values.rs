//! What variables and substitutions stand for, as far as that can be told from the line.

use super::line::{is_name, Feed, Known, Line, Separator, Word};
use super::{stop, Halt, Outcome, State};
use crate::command::Syntax;
use directories::BaseDirs;

impl State<'_> {
    /// The text as it is once variables are put in; commands in it are judged.
    pub(super) fn expanded(&mut self, body: &str) -> Result<Word, Halt> {
        self.beside(|state| Line::new(body, state).into_document())
    }

    /// The outcome of the few substitutions that are certain, or certain enough: a time or a
    /// number leads nowhere, whichever it is.
    pub(super) fn yields(&self, body: &str) -> Option<String> {
        if self.syntax != Syntax::Posix {
            return None;
        }
        let words: Vec<&str> = body.split_whitespace().collect();
        let plain = |text: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
        };
        match words.as_slice() {
            // A new name every time, in the folder for temporary files.
            ["mktemp", options @ ..] => {
                let named = options.iter().find(|word| !word.starts_with('-'));
                let known =
                    |word: &&str| !word.starts_with('-') || matches!(*word, "-d" | "-t" | "-u");
                let name = named.copied().unwrap_or("mktemp.new");
                if !options.iter().all(known) || !plain(name) {
                    return None;
                }
                if name.contains('/') || (named.is_some() && !options.contains(&"-t")) {
                    return Some(name.to_owned());
                }
                let dir = self.policy.temporary_dirs().first()?;
                Some(dir.join(name).to_string_lossy().into_owned())
            }
            ["pwd"] => self.current(),
            ["git", "rev-parse", "--show-toplevel"] => {
                let root = self.policy.workspace_root();
                let is_top = self.is_in_project() && root.join(".git").exists();
                is_top.then(|| root.to_string_lossy().into_owned())
            }
            ["git", "rev-parse", "HEAD"] | ["git", "rev-parse", "--short", "HEAD"] => {
                Some("0a1b2c3".to_owned())
            }
            ["date", options @ .., format] => {
                let format = format.trim_matches(['"', '\'']).strip_prefix('+')?;
                let mut options = options.iter();
                let harmless = |c: char| c.is_ascii_alphanumeric() || "%._:-".contains(c);
                // These print a slash or a blank.
                let breaks = ["%D", "%c", "%n", "%t", "%x"];
                let fits = options.all(|word| matches!(*word, "-u" | "--utc"))
                    && format.chars().all(harmless)
                    && !breaks.iter().any(|sign| format.contains(sign));
                fits.then(|| format.replace('%', ""))
            }
            ["seq", numbers @ ..]
                if !numbers.is_empty()
                    && numbers
                        .iter()
                        .all(|word| word.chars().all(|c| c.is_ascii_digit())) =>
            {
                Some("1".to_owned())
            }
            ["npm", "bin"] => Some("node_modules/.bin".to_owned()),
            // These print settings for the shell and are made to be run.
            ["direnv", "hook" | "export", _]
            | ["ssh-agent", "-s"]
            | ["brew", "shellenv"]
            | ["pyenv" | "rbenv", "init", _]
            | ["mise", "activate", _]
            | ["conda", "shell.bash", "hook"]
            | ["minikube", "docker-env"] => Some(String::new()),
            _ => None,
        }
    }

    pub(super) fn current(&self) -> Option<String> {
        match self.here.as_deref() {
            Some([dir]) => Some(dir.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    /// The values a variable can have, if they are known.
    pub(super) fn value(&self, name: &str) -> Option<Vec<Word>> {
        if self.syntax == Syntax::Posix && name == "PWD" && !self.source.contains("PWD=") {
            return self.current().map(|dir| vec![Word::plain(&dir)]);
        }
        if self.syntax == Syntax::Posix && name == "HOME" && !self.source.contains("HOME=") {
            let home = BaseDirs::new()?.home_dir().to_string_lossy().into_owned();
            return Some(vec![Word::plain(&home)]);
        }
        if self.syntax == Syntax::PowerShell && name.eq_ignore_ascii_case("pwd") {
            let source = self.source.to_lowercase();
            let set = source.contains("$pwd=") || source.contains("$pwd =");
            let here = self.current().filter(|_| !set);
            return here.map(|dir| vec![Word::plain(&dir)]);
        }
        if self.syntax == Syntax::Posix && name == "RANDOM" && !self.source.contains("RANDOM=") {
            return Some(vec![Word::plain("0")]);
        }
        let name = match self.syntax {
            Syntax::Posix => name.to_owned(),
            Syntax::PowerShell => name.to_lowercase(),
        };
        self.values.get(&name).cloned()
    }

    /// Lets a variable of PowerShell stand for each file that comes from `feed`, or for
    /// something unknown.
    pub(super) fn takes_from(&mut self, name: &str, feed: &Feed) {
        let known = match feed {
            Feed::Listed => Some(Known::Listed),
            Feed::Whole => Some(Known::Whole),
            _ => None,
        };
        let source = self.source.to_lowercase();
        let set = [
            format!("${name}="),
            format!("${name} ="),
            format!("${name}+"),
        ];
        let set = set.iter().any(|sign| source.contains(sign.as_str()));
        match known.filter(|_| !set) {
            Some(known) => {
                let word = Word::unsure("{}", known);
                self.values.insert(name.to_owned(), vec![word]);
            }
            None => drop(self.values.remove(name)),
        }
    }

    /// `$_` in a block that is run for everything that comes in.
    pub(super) fn each_item(&mut self, feed: Option<&Feed>) {
        self.takes_from("_", feed.unwrap_or(&Feed::Unknown));
    }

    /// Remembers the value of a variable where it is certain that it has it from here on.
    pub(super) fn set(
        &mut self,
        name: &str,
        values: Vec<Word>,
        after: Separator,
        before: Separator,
    ) -> Outcome {
        self.spend(self.source.len() / 32)?;
        for word in &values {
            self.steers(name, &word.text)?;
        }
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
        let sure = |word: &Word| !matches!(word.known, Known::No | Known::OneOf);
        let known = values.iter().all(sure);
        let once = set_once(&self.source, name, self.syntax);
        if shared && known && once && self.nested == 0 && !values.is_empty() {
            if after == Separator::And {
                self.in_chain.push(name.to_owned());
            }
            self.values.insert(name.to_owned(), values);
        } else {
            self.values.remove(name);
        }
        Ok(())
    }

    /// Takes note of a setting that turns a tool to something else than this project.
    pub(super) fn steers(&mut self, name: &str, value: &str) -> Outcome {
        match name {
            "DOCKER_HOST" | "DOCKER_CONTEXT" => {
                self.other_docker |= !value.starts_with("unix://") && value != "default";
                Ok(())
            }
            "GIT_DIR" | "GIT_WORK_TREE" | "GIT_INDEX_FILE" | "GIT_OBJECT_DIRECTORY"
                if !matches!(value, "" | "." | ".git" | "./.git") =>
            {
                stop(format!("`{name}` turns git to another project"))
            }
            _ => Ok(()),
        }
    }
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
