//! Interpreters of other languages, whose programs are searched rather than read.

use super::line::{Feed, Known, Word};
use super::options::{base_name, front, is_flag, operands, plain_name, values};
use super::programs::{is_judged, publishes};
use super::scan::{program as take_apart, Act};
use super::{databases, publish, stop, Outcome, State};
use crate::command::Syntax;

pub(super) const INTERPRETERS: &[&str] = &[
    "awk",
    "bun",
    "deno",
    "gawk",
    "groovy",
    "irb",
    "julia",
    "lua",
    "mawk",
    "nawk",
    "node",
    "nodejs",
    "osascript",
    "perl",
    "php",
    "ruby",
    "rscript",
    "scala",
    "swift",
    "tclsh",
    "ts-node",
    "tsx",
];
/// Options with which those take a program from the command line.
pub(super) const CODE_OPTIONS: &[&str] = &[
    "-c", "-e", "-E", "-r", "-p", "-pe", "-ne", "-lne", "-ane", "--eval", "--print", "eval",
];

pub(super) fn is_python(name: &str) -> bool {
    let version = name
        .strip_prefix("python")
        .or_else(|| name.strip_prefix("pypy"));
    name == "py" || version.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Options of interpreters that take a value which is no program.
#[rustfmt::skip]
const SETTINGS: &[&str] = &[
    "--env-file", "--env-file-if-exists", "--require", "-r", "--import", "--loader", "--experimental-loader",
    "--conditions", "--tsconfig", "--config", "-W", "-X", "-I", "-d", "-S",
];

/// `osascript` can make any other program do something.
pub(super) fn steers_programs(name: &str, arguments: &[Word]) -> Outcome {
    let signs = [
        "administrator privileges",
        "do shell script",
        "to delete",
        "empty trash",
        "to restart",
    ];
    let tells = |word: &Word| {
        let text = word.text.to_lowercase();
        signs.iter().any(|sign| text.contains(sign))
    };
    if name == "osascript" && arguments.iter().any(tells) {
        return stop("`osascript` steers other programs");
    }
    Ok(())
}

impl State<'_> {
    /// `python -m zipfile -e a.zip folder`.
    fn unpacks(&mut self, name: &str, words: &[Word]) -> Outcome {
        let is_module = words
            .first()
            .is_some_and(|word| matches!(word.text.as_str(), "zipfile" | "tarfile"));
        let extracts = words
            .iter()
            .any(|word| matches!(word.text.as_str(), "-e" | "--extract"));
        match words.last().filter(|_| is_module && extracts) {
            Some(folder) => self.receives(folder, name),
            None => Ok(()),
        }
    }

    /// Judges a program in another language by what it says in plain words.
    fn program_text(&mut self, name: &str, text: &str, certain: bool) -> Outcome {
        databases::loses_in_code(text).map_or(Ok(()), stop)?;
        self.spend(text.len() * 4)?;
        for act in take_apart(text, certain).or_else(stop)? {
            match act {
                Act::Shell(line) => self.code(&line, Syntax::Posix)?,
                Act::Starts(words) => {
                    let words: Vec<Word> = words.iter().map(|word| Word::plain(word)).collect();
                    self.program(&words, None)?;
                }
                Act::Deletes(path) => {
                    let path = Word::plain(&path);
                    self.protected(&path)?;
                    self.stays(&path, name, false)?;
                }
            }
        }
        Ok(())
    }

    /// A program in the line that changes files and is told behind it which.
    fn works_on_arguments(&mut self, name: &str, code: &str, behind: Option<&[Word]>) -> Outcome {
        const CHANGES: &[&str] = &[
            "'w", "\"w", "'a", "\"a", "'x", "\"x", "write", "unlink", "remove", "rename", "delete",
            "move", "copy", "rm",
        ];
        let lower = code.to_lowercase();
        if !lower.contains("argv") || !CHANGES.iter().any(|sign| lower.contains(sign)) {
            return Ok(());
        }
        for word in behind.unwrap_or_default() {
            if word.text != code && !word.text.starts_with('-') {
                self.stays(word, name, false)?;
            }
        }
        Ok(())
    }

    /// A file that is run: if this line has written it, it is judged by its text.
    fn runs_program_file(&mut self, name: &str, file: &Word) -> Outcome {
        self.not_fetched(file)?;
        let plain = |name: &str| name.trim_start_matches("./").to_owned();
        let same = |written: &super::Written| plain(&written.file) == plain(&file.text);
        let found = self
            .written
            .iter()
            .find(|written| same(written) && written.whole);
        if let Some(text) = found.map(|written| written.text.clone()) {
            self.program_text(name, &text, true)?;
            self.written.retain(|written| !same(written));
        }
        Ok(())
    }

    pub(super) fn interpreter(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let is_awk = name.ends_with("awk");
        self.runs_unseen = true;
        let mut has_program = false;
        for (at, word) in arguments.iter().enumerate() {
            let text = word.text.as_str();
            if is_python(name) && (text == "-m" || text.starts_with("-m")) && !has_program {
                // `python -m twine upload` is `twine upload`.
                let mut words: Vec<Word> = arguments[at + 1..].to_vec();
                if text.len() > 2 {
                    words.insert(0, word.with(&text[2..]));
                }
                if let Some(tool) = words.first_mut().filter(|word| word.text == "awscli") {
                    *tool = Word::plain("aws");
                }
                self.unpacks(name, &words)?;
                return self.program(&words, None).map(drop);
            }
            let takes_code = (!is_python(name) && CODE_OPTIONS.contains(&text))
                || (is_python(name) && text.starts_with('-') && text.ends_with('c'))
                || (matches!(name, "perl" | "ruby")
                    && text.starts_with('-')
                    && text.ends_with('e'));
            let attached = ["--eval=", "--print=", "-c", "-e", "-r"]
                .iter()
                .find_map(|option| text.strip_prefix(option))
                .filter(|code| !code.is_empty() && text.contains([' ', '(', ';']));
            let code = match attached {
                Some(code) => Some(word.with(code)),
                None if takes_code => arguments.get(at + 1).cloned(),
                None if is_awk && !is_flag(word) && !has_program => Some(word.clone()),
                None => None,
            };
            if let Some(code) = code {
                if code.known == Known::No && code.text.trim().is_empty() && self.texts.is_empty() {
                    return stop(format!(
                        "`{name}` runs text that comes from another command"
                    ));
                }
                self.program_text(name, &code.text, code.known == Known::Exactly)?;
                self.works_on_arguments(name, &code.text, arguments.get(at + 1..))?;
                has_program = true;
            }
        }
        if has_program && is_awk {
            // `awk -i inplace` writes to the files it reads.
            if values(arguments, "--include", "-i")
                .iter()
                .any(|word| word.text == "inplace")
            {
                for file in operands(arguments).iter().skip(2) {
                    self.writes(file, name)?;
                }
            }
            return Ok(());
        }
        if has_program {
            // `perl -pi -e … file` writes to the file.
            let in_place = |word: &Word| {
                let letters = word.text.strip_prefix('-').unwrap_or("-");
                !letters.starts_with('-') && letters.len() < 8 && letters.contains('i')
            };
            if matches!(name, "perl" | "ruby") && arguments.iter().any(in_place) {
                let last = arguments.iter().rposition(is_flag).map_or(0, |at| at + 2);
                for file in arguments.get(last..).unwrap_or_default() {
                    self.writes(file, name)?;
                }
            }
            return Ok(());
        }
        let (_, mut at) = front(arguments, &|option| SETTINGS.contains(&option));
        if name == "deno" {
            // `deno run -A x.ts`; its other commands build, check or publish.
            let verb = arguments.first().map(|word| word.text.as_str());
            match verb {
                Some("run" | "task" | "serve") => {
                    at = 1 + front(&arguments[1..], &|option| SETTINGS.contains(&option)).1;
                }
                Some("publish" | "deploy") => return stop("`deno` can publish or deploy"),
                _ => return Ok(()),
            }
        }
        match arguments.get(at) {
            Some(file) if !matches!(file.text.as_str(), "-" | "/dev/stdin" | "/dev/fd/0") => {
                if file.known == Known::No && file.text.is_empty() {
                    return stop(format!("it cannot be told in advance what `{name}` runs"));
                }
                publish::telling(base_name(&file.text))?;
                if is_judged(&plain_name(&file.text)) {
                    // `node node_modules/.bin/vercel --prod`.
                    return self.program(&arguments[at..], None).map(drop);
                }
                self.runs_program_file(name, file)?;
                publishes(name, &arguments[at + 1..])
            }
            _ => match input {
                Some(Feed::Text(text)) => {
                    self.understood = true;
                    self.program_text(name, &text.clone(), true)
                }
                // As if the file were run.
                Some(Feed::File) | None => Ok(()),
                Some(_) => stop(format!(
                    "`{name}` runs text that comes from another command"
                )),
            },
        }
    }
}
