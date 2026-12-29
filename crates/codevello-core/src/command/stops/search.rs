//! `find`, `fd` and `sed`: tools that look for something and may act on it.

use super::line::{Feed, Known, Word};
use super::options::{operands, texts, values};
use super::places::fits;
use super::{stop, Halt, Outcome, State, Written};
use crate::command::rules::is_option;

/// What stands behind the last sign of sed's `s/…/…/`.
fn replacement_flags(command: &str) -> &str {
    let Some(rest) = command.strip_prefix('s') else {
        return "";
    };
    let sign = rest.chars().next();
    let (mut signs, mut escaped) = (0, false);
    for (at, c) in rest.char_indices() {
        if Some(c) == sign && !escaped {
            signs += 1;
        }
        escaped = c == '\\' && !escaped;
        if signs == 3 {
            return &rest[at + c.len_utf8()..];
        }
    }
    ""
}

impl State<'_> {
    /// `fd`, which leaves out what is hidden unless it is told otherwise.
    fn fd(&mut self, name: &str, arguments: &[Word]) -> Result<Feed, Halt> {
        let texts = texts(arguments);
        let runs = ["-x", "-X", "--exec", "--exec-batch"];
        let hidden = ["-H", "-u", "-uu", "-HI", "--hidden", "--unrestricted"];
        let own = texts
            .iter()
            .position(|text| runs.contains(text))
            .unwrap_or(texts.len());
        let folders = operands(&arguments[..own]);
        let stays = self.is_in_project()
            && !texts.iter().any(|text| hidden.contains(text))
            && folders
                .iter()
                .skip(1)
                .all(|word| self.stays(word, name, true).is_ok() || self.is_root(word));
        if let Some(at) = texts.iter().position(|text| runs.contains(text)) {
            let known = if stays { Known::Listed } else { Known::No };
            let listed = Word::unsure("{}", known);
            let mut command = arguments[at + 1..].to_vec();
            command.push(listed);
            self.program(&command, None)?;
        }
        Ok(if stays { Feed::Listed } else { Feed::Unknown })
    }

    pub(super) fn find(&mut self, name: &str, arguments: &[Word]) -> Result<Feed, Halt> {
        let texts = texts(arguments);
        if name != "find" {
            return self.fd(name, arguments);
        }
        let is_test = |word: &Word| word.text.starts_with(['-', '(', '!']);
        let skipped = arguments
            .iter()
            .take_while(|word| matches!(word.text.as_str(), "-L" | "-H" | "-P"))
            .count();
        let count = arguments[skipped..]
            .iter()
            .take_while(|word| !is_test(word))
            .count();
        let here = [Word::plain(".")];
        let roots = match &arguments[skipped..skipped + count] {
            [] => &here[..],
            roots => roots,
        };
        let inside = roots
            .iter()
            .all(|root| self.stays(root, name, true).is_ok());
        // Right in the project, a name has to be asked for that no file of git's has.
        let own = [
            "config", "HEAD", "index", "refs", "objects", "hooks", "logs", "main", "pack", ".git",
        ];
        let names = ["-name", "-iname", "-path", "-ipath", "-wholename"];
        let narrows = |at: usize| {
            let reversed = at > 0 && matches!(texts[at - 1], "-not" | "!");
            let pattern = texts.get(at + 1).copied().unwrap_or("*");
            let hits = |own: &str| fits(pattern, own) || fits(pattern, &format!("./.git/{own}"));
            names.contains(&texts[at]) && !reversed && !own.iter().any(|name| hits(name))
        };
        let narrowed = (0..texts.len()).any(narrows)
            && !texts.iter().any(|text| matches!(*text, "-o" | "-or" | ","));
        let project = roots
            .iter()
            .all(|root| root.is_exact() && self.holds_free(&root.text));
        let known = if inside || (narrowed && project) {
            Known::Listed
        } else {
            Known::No
        };
        let mut at = 0;
        while let Some(text) = texts.get(at) {
            match *text {
                "-delete" if known != Known::Listed => {
                    return stop("`find -delete` may reach more than files of the project");
                }
                "-exec" | "-execdir" | "-ok" | "-okdir" => {
                    let rest = &arguments[at + 1..];
                    let end = rest
                        .iter()
                        .position(|word| matches!(word.text.as_str(), ";" | "+"));
                    let command = &rest[..end.unwrap_or(rest.len())];
                    let put = |word: &Word| {
                        if word.text.starts_with("{}") && !word.text.contains("..") {
                            Word::unsure(&word.text, known)
                        } else if word.text.contains("{}") {
                            Word::unsure(&word.text, Known::No)
                        } else {
                            word.clone()
                        }
                    };
                    let command: Vec<Word> = command.iter().map(put).collect();
                    self.program(&command, None)?;
                    at += command.len();
                }
                text if text.starts_with("-fprint") || text == "-fls" => {
                    if let Some(file) = arguments.get(at + 1) {
                        self.writes(file, name)?;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        Ok(if known == Known::Listed {
            Feed::Listed
        } else {
            Feed::Unknown
        })
    }

    pub(super) fn sed(&mut self, arguments: &[Word]) -> Outcome {
        let in_place = arguments.iter().any(|word| {
            is_option(&word.text, "--in-place", None)
                || (word.text.starts_with('-')
                    && !word.text.starts_with("--")
                    && word.text.contains('i'))
        });
        let scripts = values(arguments, "--expression", "-e");
        let operands = operands(arguments);
        let with_option = !scripts.is_empty()
            || arguments
                .iter()
                .any(|word| matches!(word.text.as_str(), "-f" | "--file"));
        let first = operands
            .iter()
            .find(|word| !word.text.is_empty())
            .filter(|_| !with_option)
            .map(|word| (*word).clone());
        for script in scripts.iter().chain(&first) {
            for command in script.text.split([';', '\n', '{', '}']) {
                let command = command.trim();
                let bare = command
                    .trim_start_matches(|c: char| c.is_ascii_digit() || " ,$!~+".contains(c));
                let bare = match bare.strip_prefix('/').and_then(|rest| rest.split_once('/')) {
                    Some((_, rest)) => rest.trim_start_matches(['I', ' ', '!']),
                    None => bare,
                };
                let flags = replacement_flags(bare);
                let letters = flags.split('w').next().unwrap_or_default();
                let runs = bare == "e" || bare.starts_with("e ") || letters.contains('e');
                if runs {
                    return stop("`sed` runs a command here");
                }
                let file = bare
                    .strip_prefix("w ")
                    .or_else(|| flags.split_once("w ").map(|(_, file)| file));
                if let Some(file) = file {
                    self.writes(&Word::plain(file.trim()), "sed")?;
                }
            }
        }
        if in_place {
            let is_script = |word: &&&Word| scripts.iter().any(|script| script.text == word.text);
            let files = operands
                .iter()
                .filter(|word| !word.text.is_empty() && !is_script(word));
            let text: Vec<&str> = scripts
                .iter()
                .chain(&first)
                .map(|word| word.text.as_str())
                .collect();
            for file in files.skip(usize::from(!with_option)) {
                self.writes(file, "sed")?;
                self.written.push(Written {
                    file: file.text.clone(),
                    text: text.join(" "),
                    whole: false,
                });
            }
        }
        Ok(())
    }
}
