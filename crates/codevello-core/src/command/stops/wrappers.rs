//! Programs that run the command behind their options.

use super::line::{Feed, Known, Word};
use super::options::{is_flag, joined, operands, plain_name, values};
use super::programs::{is_judged, WORDLIKE};
use super::scan::scan;
use super::{stop, Halt, Outcome, State};
use crate::command::Syntax;

/// Programs that run the command behind their options.
pub(super) const WRAPPERS: &[&str] = &[
    "builtin",
    "bunx",
    "busybox",
    "caffeinate",
    "catchsegv",
    "chronic",
    "chrt",
    "command",
    "cross-env",
    "dotenv",
    "env",
    "exec",
    "gtime",
    "gtimeout",
    "ionice",
    "nice",
    "nocorrect",
    "noglob",
    "nohup",
    "npx",
    "parallel",
    "pipx",
    "pnpx",
    "setsid",
    "stdbuf",
    "taskset",
    "time",
    "timeout",
    "toybox",
    "unbuffer",
    "uvx",
    "watch",
    "winpty",
    "xargs",
];
/// Options of wrappers that stand alone, so that the next word is the command.
const ALONE: &[&str] = &[
    "--",
    "--foreground",
    "--ignore-environment",
    "--no-install",
    "--no-run-if-empty",
    "--null",
    "--preserve-status",
    "--yes",
    "-0",
    "-i",
    "-l",
    "-p",
    "-r",
    "-t",
    "-v",
    "-x",
    "-y",
];

impl State<'_> {
    /// What `parallel` runs for each word behind the `:::` in place `at`.
    fn for_items(&mut self, arguments: &[Word], at: usize) -> Result<Feed, Halt> {
        // `parallel 'gzip -k {}' ::: a b`.
        let (template, items) = arguments.split_at(at);
        let template = joined(&operands(template).into_iter().cloned().collect::<Vec<_>>());
        for item in &items[1..] {
            self.spend(template.len() + item.text.len())?;
            let line = if template.contains("{}") {
                template.replace("{}", &item.text)
            } else {
                format!("{template} {}", item.text)
            };
            if item.known != Known::Exactly {
                return stop("`parallel` runs text that is worked out while it runs");
            }
            self.code(&line, Syntax::Posix)?;
        }
        Ok(Feed::Unknown)
    }

    /// Runs the command that begins at the first word that cannot belong to an option.
    pub(super) fn wrapped(
        &mut self,
        words: &[Word],
        more: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let mut follows_option = false;
        for (at, word) in words.iter().enumerate() {
            let text = word.text.as_str();
            if is_flag(word) || text == "--" {
                // `-n1` holds its value itself.
                let open = text.len() == 2 || text.starts_with("--");
                follows_option = open && !ALONE.contains(&text) && !text.contains('=');
                continue;
            }
            let is_setting = text
                .split_once('=')
                .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(super::is_name));
            let is_number = text.starts_with(|c: char| c.is_ascii_digit());
            if is_setting || (is_number && at + 1 < words.len()) {
                follows_option = false;
                continue;
            }
            let mut command = words[at..].to_vec();
            command.extend_from_slice(more);
            if follows_option {
                // This may be the value of the option, or the command already.
                if !word.is_exact() || is_judged(&plain_name(text)) {
                    self.program(&command, input.cloned())?;
                }
                follows_option = false;
                continue;
            }
            return self.program(&command, input.cloned()).map(drop);
        }
        Ok(())
    }

    pub(super) fn wrapper(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<Feed>,
    ) -> Result<Feed, Halt> {
        let first = arguments
            .first()
            .map(|word| word.text.as_str())
            .unwrap_or_default();
        if name == "command" && matches!(first, "-v" | "-V") {
            return Ok(Feed::Unknown);
        }
        for word in arguments {
            // `env -S 'git push'`, `watch 'git push'`, `npx -c 'git push'`.
            if word.text.contains(char::is_whitespace) && word.known == Known::Exactly {
                let code = word.text.strip_prefix("-S").unwrap_or(&word.text);
                if matches!(name, "env" | "watch" | "npx" | "parallel" | "chronic") {
                    self.code(code, Syntax::Posix)?;
                }
            }
            if let Some((name, value)) = super::assignment(&word.text) {
                super::setting(name, value)?;
            }
            if name == "parallel" && word.text.contains('{') {
                scan(&word.text).map_or(Ok(()), stop)?;
            }
        }
        if name == "env" {
            for folder in values(arguments, "--chdir", "-C") {
                if !self.is_root(&folder) {
                    self.stays(&folder, "env -C", true)?;
                }
            }
        }
        if let Some(at) = arguments.iter().position(|word| word.text == ":::") {
            return self.for_items(arguments, at);
        }
        if let ("xargs", Some(Feed::Text(text))) = (name, &input) {
            if let Some(mark) = values(arguments, "--replace", "-I").first() {
                let at = arguments
                    .iter()
                    .position(|word| word.text.ends_with(&mark.text));
                let rest = &arguments[at.map_or(0, |at| at + 1)..];
                for line in text.lines() {
                    self.spend(line.len() + rest.len())?;
                    let put = |word: &Word| word.with(&word.text.replace(&mark.text, line.trim()));
                    let command: Vec<Word> = rest.iter().map(put).collect();
                    self.wrapped(&command, &[], None)?;
                }
                return Ok(Feed::Unknown);
            }
        }
        if let ("xargs" | "parallel", Some(feed)) = (name, &input) {
            // The names become the text of a shell, or the lines are the commands.
            let as_code = arguments.last().is_some_and(|word| {
                word.text.starts_with('-')
                    && !word.text.starts_with("--")
                    && word.text.ends_with('c')
            });
            if as_code || (name == "parallel" && operands(arguments).is_empty()) {
                return match feed {
                    Feed::Text(text) => self
                        .code(&text.clone(), Syntax::Posix)
                        .map(|()| Feed::Unknown),
                    _ => stop(format!(
                        "`{name}` runs text that comes from another command"
                    )),
                };
            }
        }
        let more = match (name, input) {
            ("xargs" | "parallel", Some(Feed::Text(text))) => {
                text.split_whitespace().map(Word::plain).collect()
            }
            ("xargs" | "parallel", Some(Feed::Listed)) => vec![Word::unsure("{}", Known::Listed)],
            ("xargs" | "parallel", Some(Feed::Whole)) => vec![Word::unsure("{}", Known::Whole)],
            ("xargs" | "parallel", _) => vec![Word::unsure("{}", Known::No)],
            (_, input) => {
                // What comes in belongs to the command that is wrapped.
                self.wrapped(arguments, &[], input.as_ref())?;
                return Ok(Feed::Unknown);
            }
        };
        let replaced: Vec<Word> = match more.as_slice() {
            // `xargs -I {} rm {}` puts the names in the middle.
            [name] if name.known != Known::Exactly => {
                let marks = values(arguments, "--replace", "-I");
                let mark = marks.first().map_or("{}", |mark| mark.text.as_str());
                let put = |word: &Word| match word.text.as_str() {
                    text if !mark.is_empty() && text != "-I" && text.contains(mark) => {
                        let inside = name.known != Known::No
                            && text.starts_with(mark)
                            && !text.contains("..");
                        Word::unsure(text, if inside { name.known } else { Known::No })
                    }
                    _ => word.clone(),
                };
                let start = marks.first().map_or(0, |mark| {
                    let at = arguments
                        .iter()
                        .position(|word| word.text.ends_with(&mark.text));
                    at.map_or(0, |at| at + 1)
                });
                arguments[start..].iter().map(put).collect()
            }
            _ => arguments.to_vec(),
        };
        self.wrapped(&replaced, &more, None)?;
        Ok(Feed::Unknown)
    }

    /// Looks for a command behind the words of a program that may run one.
    pub(super) fn behind(&mut self, arguments: &[Word]) -> Outcome {
        if self.searched {
            // The search further out reaches these words as well.
            return Ok(());
        }
        self.searched = true;
        let outcome = self.each_behind(arguments);
        self.searched = false;
        outcome
    }

    fn each_behind(&mut self, arguments: &[Word]) -> Outcome {
        for (at, word) in arguments.iter().enumerate() {
            let name = plain_name(&word.text);
            let found = word.is_exact()
                && at + 1 < arguments.len()
                && is_judged(&name)
                && !WORDLIKE.contains(&name.as_str());
            if found {
                self.program(&arguments[at..], None)?;
            }
        }
        Ok(())
    }
}
