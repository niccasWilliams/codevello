//! Shells and whatever else turns a text into commands.

use super::line::{Feed, Known, Word, BLOCK};
use super::options::{is_flag, joined};
use super::{publish, stop, Outcome, Place, State};
use crate::command::Syntax;

pub(super) const SHELLS: &[&str] = &[
    "ash", "bash", "csh", "dash", "fish", "ksh", "mksh", "sh", "tcsh", "zsh",
];

impl State<'_> {
    /// Words joined to a text that a shell runs.
    pub(super) fn text_as_code(&mut self, words: &[Word], syntax: Syntax) -> Outcome {
        if words.iter().any(|word| word.known != Known::Exactly) {
            return stop("a shell runs text that is worked out while it runs");
        }
        self.code(&joined(words), syntax)
    }

    /// The same where the text runs in the shell itself, which keeps its variables.
    pub(super) fn text_as_code_here(&mut self, words: &[Word]) -> Outcome {
        if words.iter().any(|word| word.known != Known::Exactly) {
            return stop("a shell runs text that is worked out while it runs");
        }
        self.aside(&joined(words)).map(drop)
    }

    pub(super) fn sourced(&mut self, arguments: &[Word]) -> Outcome {
        match arguments.first() {
            Some(file) if file.text == BLOCK => Ok(()),
            Some(file) if file.known != Known::Exactly => {
                stop("a shell runs text that is worked out while it runs")
            }
            Some(file) => {
                publish::telling(&file.text)?;
                self.runs_file(file)
            }
            None => Ok(()),
        }
    }

    /// What a shell reads its commands from when it is given no file.
    pub(super) fn standard_input(
        &mut self,
        name: &str,
        input: Option<&Feed>,
        syntax: Syntax,
    ) -> Outcome {
        match input {
            None => Ok(()),
            Some(Feed::Text(text)) => self.code(&text.clone(), syntax),
            // As if the file were run.
            Some(Feed::File) => {
                (self.runs_unseen, self.runs_any) = (true, true);
                Ok(())
            }
            Some(_) => stop(format!(
                "`{name}` runs text that comes from another command"
            )),
        }
    }

    pub(super) fn shell(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let (mut takes_code, mut takes_input) = (false, false);
        let mut rest = arguments;
        while let Some((word, behind)) = rest.split_first() {
            let text = word.text.as_str();
            if word.known != Known::Exactly {
                return stop("a shell runs text that is worked out while it runs");
            }
            if !text.starts_with(['-', '+']) || text == "-" {
                break;
            }
            rest = behind;
            if matches!(text, "--rcfile" | "--init-file") {
                rest = behind.get(1..).unwrap_or_default();
            }
            if !text.starts_with("--") {
                takes_code |= text.contains('c') && text.starts_with('-');
                takes_input |= text.contains('s') && text.starts_with('-');
                if text.ends_with(['o', 'O']) {
                    rest = behind.get(1..).unwrap_or_default();
                }
            }
        }
        match rest.first() {
            Some(code) if takes_code => {
                self.text_as_code(std::slice::from_ref(code), Syntax::Posix)
            }
            // Behind `-s` stand only arguments for what comes in.
            Some(file)
                if !takes_input
                    && !matches!(file.text.as_str(), "-" | "/dev/stdin" | "/dev/fd/0") =>
            {
                publish::telling(&file.text)?;
                self.runs_file(file)
            }
            _ => self.standard_input(name, input, Syntax::Posix),
        }
    }

    pub(super) fn powershell(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let mut rest = arguments;
        while let Some((word, behind)) = rest.split_first() {
            let option = word.text.to_lowercase().replacen("--", "-", 1);
            let option = option.replacen('/', "-", 1);
            let Some(option) = option.strip_prefix('-').filter(|_| !word.quoted) else {
                break;
            };
            rest = behind;
            if option.is_empty() {
                break;
            }
            if option == "ec"
                || "encodedcommand".starts_with(option)
                || "encodedarguments".starts_with(option)
            {
                return stop(format!("`{name}` is given a command nobody can read"));
            }
            if "command".starts_with(option) || option == "commandwithargs" {
                return self.text_as_code(rest, Syntax::PowerShell);
            }
            if "file".starts_with(option) {
                let Some(file) = rest.first() else {
                    return Ok(());
                };
                publish::telling(&file.text)?;
                return self.runs_file(file);
            }
            let alone = [
                "noprofile",
                "nologo",
                "noninteractive",
                "noexit",
                "login",
                "mta",
                "sta",
            ];
            if !alone.iter().any(|known| known.starts_with(option)) {
                rest = rest.get(1..).unwrap_or_default();
            }
        }
        if rest.is_empty() {
            return self.standard_input(name, input, Syntax::PowerShell);
        }
        self.runs_unseen = true;
        self.text_as_code(rest, Syntax::PowerShell)
    }

    /// `iex` with a text, or with what comes in.
    pub(super) fn invoked(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        match (input, arguments) {
            (None, _) => {
                let code: Vec<Word> = arguments
                    .iter()
                    .filter(|word| word.text != "-Command")
                    .cloned()
                    .collect();
                self.text_as_code(&code, Syntax::PowerShell)
            }
            (Some(Feed::Text(text)), []) => self.code(&text.clone(), Syntax::PowerShell),
            _ => stop(format!(
                "`{name}` runs text that comes from another command"
            )),
        }
    }

    pub(super) fn command_prompt(&mut self, arguments: &[Word]) -> Outcome {
        let is_run = |word: &Word| {
            // `/K` may also be written with the sign for Kelvin, which is no letter of ASCII.
            let option = word.text.to_ascii_lowercase();
            option.starts_with("/c") || option.starts_with("/k") || option.starts_with("/r")
        };
        let Some(at) = arguments.iter().position(is_run) else {
            return Ok(());
        };
        let code: String = joined(&arguments[at..]).chars().skip(2).collect();
        // `echo %PATH%` prints a variable, which starts nothing.
        let prints = code.trim_start().to_lowercase().starts_with("echo ")
            && !code.contains(['&', '|', '<', '>', '^']);
        if prints {
            return Ok(());
        }
        if code.contains(['^', '%', '!'])
            || arguments.iter().any(|word| word.known != Known::Exactly)
        {
            return stop("`cmd` is given a command that is worked out while it runs");
        }
        self.code(code.trim(), Syntax::PowerShell)
    }

    /// What `ssh` runs on the other machine, where nothing is part of the project: only what
    /// looks at something does not ask.
    pub(super) fn remote(&mut self, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let mut at = 0;
        let mut host = false;
        // Options may stand behind the name of the machine as well.
        while let Some(word) = arguments.get(at) {
            if !is_flag(word) {
                if host {
                    break;
                }
                host = true;
                at += 1;
                continue;
            }
            if word.text.contains("ProxyCommand") || word.text.contains("LocalCommand") {
                return stop("`ssh` is told to run another program");
            }
            let takes_value =
                word.text.len() == 2 && "bcDEeFIiJLlmOopQRSWw".contains(&word.text[1..]);
            if let Some(value) = arguments.get(at + 1).filter(|_| takes_value) {
                if value.text.contains("Command") {
                    return stop("`ssh` is told to run another program");
                }
            }
            at += 1 + usize::from(takes_value);
        }
        let command = arguments.get(at..).unwrap_or_default();
        if command.is_empty() {
            return match input {
                None => Ok(()),
                Some(Feed::Text(text)) => self.elsewhere(Place::Away, |state| {
                    (state.here, state.been) = (None, None);
                    state.code(&text.clone(), Syntax::Posix)
                }),
                Some(_) => stop("`ssh` runs text that comes from elsewhere on another machine"),
            };
        }
        self.elsewhere(Place::Away, |state| {
            (state.here, state.been) = (None, None);
            state.text_as_code(command, Syntax::Posix)
        })
    }
}
