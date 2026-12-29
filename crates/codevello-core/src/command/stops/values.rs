//! What variables and substitutions stand for, as far as that can be told from the line.

use super::line::{is_name, Feed, Known, Line, Separator, Word, BLOCK};
use super::{stop, Halt, Outcome, State};
use crate::command::Syntax;
use directories::BaseDirs;

/// Stands for the last part of some path.
pub(super) const GUESSED: &str = "some-name";

/// Whether a substitution holds one command and no other substitution.
fn is_plain(body: &str) -> bool {
    !body.contains("$(") && !body.contains(['`', ';', '|', '&', '\n', '<', '>'])
}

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
        // Without a script, this one is empty, and the folder the current one.
        if matches!(
            words.as_slice(),
            [
                "dirname",
                "\"${BASH_SOURCE[0]}\"" | "\"${BASH_SOURCE}\"" | "\"$BASH_SOURCE\""
            ]
        ) {
            return Some(".".to_owned());
        }
        if let ["dirname", file] = words.as_slice() {
            // The name of a script that is being looked into.
            let file = file.trim_matches('"');
            let plain = |c: char| c.is_ascii_alphanumeric() || "/._-".contains(c);
            if !file.starts_with('-') && !file.is_empty() && file.chars().all(plain) {
                let folder = file.trim_end_matches('/').rsplit_once('/');
                return Some(
                    folder
                        .map_or(
                            ".",
                            |(folder, _)| if folder.is_empty() { "/" } else { folder },
                        )
                        .to_owned(),
                );
            }
        }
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
            ["basename", ..] if is_plain(body) => Some(GUESSED.to_owned()),
            ["npm", "bin"] => Some("node_modules/.bin".to_owned()),
            // These print settings for the shell and are made to be run.
            ["direnv", "hook" | "export", _]
            | ["fnm", "env", ..]
            | ["ssh-agent", "-s"]
            | ["brew", "shellenv"]
            | ["pyenv" | "rbenv", "init", _]
            | ["mise", "activate", _]
            | ["conda", "shell.bash", "hook"]
            | ["minikube", "docker-env"] => Some(String::new()),
            _ => None,
        }
    }

    /// The value of a variable that is set nowhere, for `${NAME:-default}`: the shell gets the
    /// same environment as this program.
    pub(super) fn or_default(&self, body: &str) -> Option<Word> {
        let (name, default) = body.split_once(":-").or_else(|| body.split_once('-'))?;
        let plain = |c: char| c.is_ascii_alphanumeric() || "._/-".contains(c);
        let usable = !name.is_empty() && name.chars().all(is_name) && default.chars().all(plain);
        // Whatever names it without a `$` may set it.
        let named = |(at, _): (usize, &str)| {
            let (before, behind) = (&self.source[..at], &self.source[at + name.len()..]);
            let whole = !before.ends_with(is_name) && !behind.starts_with(is_name);
            whole && !behind.starts_with('=') && !before.ends_with('$') && !before.ends_with("${")
        };
        if self.syntax != Syntax::Posix
            || !usable
            || default.is_empty()
            || std::env::var_os(name).is_some()
            || self.values.contains_key(name)
            || self.source.contains(&format!("{name}:="))
            || self.source.match_indices(name).any(named)
        {
            return None;
        }
        // `NAME="${NAME:-default}"` is the only place that may set it.
        let set = self.source.matches(&format!("{name}=")).count();
        let itself = self.source.contains(&format!("{name}=\"${{{body}}}\""))
            || self.source.contains(&format!("{name}=${{{body}}}"));
        (set == 0 || (set == 1 && itself)).then(|| Word::plain(default))
    }

    /// A folder made by `mktemp` that a function uses which stands in front of it.
    fn made_later(&self, name: &str) -> Option<Vec<Word>> {
        let made = ["", "\""].iter().any(|quote| {
            ["$(mktemp -d)", "$(mktemp)"].iter().any(|made| {
                self.source
                    .contains(&format!("{name}={quote}{made}{quote}"))
            })
        });
        // Should the function run before, the name is empty, and `/` behind it the disk.
        let below = [
            format!("${name}/"),
            format!("{{{name}}}/"),
            format!("{name}\"/"),
        ];
        let safe = self.nested > 0
            && made
            && !below.iter().any(|sign| self.source.contains(sign.as_str()))
            && set_once(&self.source, name, self.syntax);
        safe.then(|| vec![Word::plain(&self.temporary())])
    }

    fn temporary(&self) -> String {
        let dir = self.policy.temporary_dirs().first();
        let dir = dir.cloned().unwrap_or_else(std::env::temp_dir);
        dir.join("tmp.x").to_string_lossy().into_owned()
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
        if self.syntax == Syntax::PowerShell {
            // The whole text is looked through below.
            self.spend(self.source.len() / 8).ok()?;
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
        if self.syntax == Syntax::PowerShell && self.is_block(&name) {
            return Some(vec![Word::plain(BLOCK)]);
        }
        if self.syntax == Syntax::PowerShell && self.is_new_folder(&name) {
            return Some(vec![Word::plain(&self.temporary())]);
        }
        let found = self.values.get(&name).cloned();
        found.or_else(|| self.made_later(&name))
    }

    /// `$tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())`: some new name among the
    /// temporary files.
    fn is_new_folder(&self, name: &str) -> bool {
        let source = self.source.to_lowercase();
        let made = [
            "([system.io.path]::gettemppath())",
            "([io.path]::gettemppath())",
            "$env:temp",
        ]
        .iter()
        .any(|dir| {
            [
                "([guid]::newguid())",
                "([guid]::newguid().tostring())",
                "([system.guid]::newguid())",
            ]
            .iter()
            .any(|new| {
                let set = format!("${name} = join-path {dir} {new}");
                let end = source.find(&set).map(|at| &source[at + set.len()..]);
                end.is_some_and(|end| end.is_empty() || end.starts_with(['\n', ';']))
            })
        });
        made && set_once(&self.source, name, self.syntax)
    }

    /// Whether a function takes a script block under this name, which was judged where it stands.
    fn is_block(&self, name: &str) -> bool {
        let source = self.source.to_lowercase();
        source.contains(&format!("[scriptblock]${name}"))
            && !source.contains(&format!("${name} ="))
            && !source.contains(&format!("${name}="))
    }

    /// The texts of `'a', 'b'`, or of the variable that holds them.
    pub(super) fn listed_texts(&self, body: &str) -> Option<Vec<Word>> {
        let body = body.trim();
        if let Some(name) = body
            .strip_prefix('$')
            .filter(|name| name.chars().all(is_name))
        {
            return self.values.get(&name.to_lowercase()).cloned();
        }
        let body = body
            .strip_prefix("@(")
            .and_then(|body| body.strip_suffix(')'))
            .unwrap_or(body);
        let text = |part: &str| {
            let part = part.trim();
            let quote = part.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
            let text = part.strip_prefix(quote)?.strip_suffix(quote)?;
            let plain = !text.contains(['\'', '"', '$', '`']);
            plain.then(|| Word::plain(text))
        };
        body.split(',').map(text).collect()
    }

    /// Whether the text sets a variable of PowerShell somewhere else than in one place.
    pub(super) fn is_changed(&self, name: &str) -> bool {
        let source = self.source.to_lowercase();
        [
            format!("${name}="),
            format!("${name} ="),
            format!("${name}+"),
            format!("${name} +"),
        ]
        .iter()
        .any(|sign| source.contains(sign.as_str()))
    }

    /// Forgets the variables that were set further in than `level`: whether that was reached,
    /// nobody can say from here on.
    pub(super) fn leaves(&mut self, level: usize) {
        while let Some((_, name)) = self.in_nested.pop_if(|(at, _)| *at > level) {
            self.values.remove(&name);
        }
    }

    /// How deep in brackets, conditions and loops the line is.
    pub(super) fn level(&self) -> usize {
        self.nested + self.outer.len()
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
        self.spend(self.source.len() / 12)?;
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
        let texts: Vec<String> = values.iter().map(|word| word.text.clone()).collect();
        let shared = !matches!(after, Separator::Pipe | Separator::Or | Separator::Open)
            && !matches!(
                before,
                Separator::Pipe | Separator::Or | Separator::Background | Separator::Close
            );
        let sure = |word: &Word| !matches!(word.known, Known::No | Known::OneOf);
        let known = values.iter().all(sure);
        let once = match times_set(&self.source, name, self.syntax) {
            Some(0) | None => false,
            Some(1) => true,
            Some(_) => after != Separator::Background && self.runs_downwards(),
        };
        if shared && known && once && !values.is_empty() {
            if after == Separator::And {
                self.in_chain.push(name.to_owned());
            }
            if self.level() > 0 {
                self.in_nested.push((self.level(), name.to_owned()));
            }
            // Wherever it is put in, it is judged there.
            self.values.insert(name.to_owned(), values);
        } else {
            self.texts.extend(texts);
            self.values.remove(name);
        }
        Ok(())
    }

    /// Whether a variable that is set several times holds what it was given last. That can be told
    /// where a text runs from top to bottom: without functions, and as long as a loop forgets such
    /// variables where it begins.
    pub(super) fn sets_in_turn(&self, name: &str) -> bool {
        self.runs_downwards()
            && times_set(&self.source, name, self.syntax).is_some_and(|times| times > 0)
    }

    fn runs_downwards(&self) -> bool {
        let jumps = ["function ", "trap ", "eval ", "coproc"];
        // `name() {`, and not `name() =>` of some other language.
        let defines = |(at, sign): (usize, &str)| {
            self.source[at + sign.len()..]
                .trim_start()
                .starts_with(['{', '('])
        };
        self.syntax == Syntax::Posix
            && !jumps.iter().any(|sign| self.source.contains(sign))
            && !self.source.match_indices("()").any(defines)
    }

    /// At the beginning of a loop: a value from further down may come around.
    pub(super) fn begins_loop(&mut self) -> Outcome {
        self.spend(self.values.len() * self.source.len() / 32)?;
        let (source, syntax) = (&self.source, self.syntax);
        self.values
            .retain(|name, _| times_set(source, name, syntax) == Some(1));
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
    times_set(source, name, syntax) == Some(1)
}

/// How often the text sets a variable. `None` if something else may be done to it.
fn times_set(source: &str, name: &str, syntax: Syntax) -> Option<usize> {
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
        // `Set-Content` beside `$content`.
        if !posix && before.ends_with('-') {
            continue;
        }
        if !posix {
            let assigns = next.starts_with('=') && !next.starts_with("==");
            let changes = ["+=", "-=", "++", "--", "in "];
            let reads = !changes.iter().any(|sign| next.starts_with(sign));
            match (before.ends_with('$'), assigns) {
                (true, true) => sets += 1,
                (true, false) if reads => {}
                _ => return None,
            }
            continue;
        }
        let starts = before.is_empty() || before.ends_with([' ', '\t', '\n', ';', '&', '|']);
        let reads = (before.ends_with('$'))
            || (before.ends_with("${")
                && behind.starts_with(['}', '%', '#', '[', ':'])
                && !behind.starts_with(":="))
            || before.ends_with("${#");
        // The option of a program, as in `rm -f`, or part of a path.
        let part = [" -", "/", "."].iter().any(|end| before.ends_with(end));
        if part && !behind.starts_with('=') {
            continue;
        }
        // `(f=>f.name)` of JavaScript.
        if before.ends_with('(') && behind.starts_with("=>") {
            continue;
        }
        let begins = before.char_indices().rev().take(120).last();
        let near = &before[begins.map_or(0, |(at, _)| at)..];
        let command = near.rsplit(['\n', ';', '|', '&']).next().unwrap_or(near);
        if command.contains("read ") && behind.starts_with([';', '\n', ' ']) {
            sets += 1;
            continue;
        }
        let looped = before.trim_end().ends_with("for") && next.starts_with("in ");
        if (behind.starts_with('=') && starts) || looped {
            sets += 1;
        } else if !reads {
            return None;
        }
    }
    Some(sets)
}
