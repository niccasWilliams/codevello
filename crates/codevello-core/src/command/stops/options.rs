//! Takes the arguments of a program apart: which word is an option, which its value, which
//! neither.

use super::line::Word;

pub(super) fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|word| word.text.as_str()).collect()
}

pub(super) fn joined(words: &[Word]) -> String {
    texts(words).join(" ")
}

pub(super) fn is_flag(word: &Word) -> bool {
    word.text.starts_with('-') && word.text.len() > 1
}

/// The words that are no options, in their order. Behind `--` every word is one.
pub(super) fn operands(words: &[Word]) -> Vec<&Word> {
    let mut plain = false;
    let mut found = Vec::new();
    for word in words {
        if !plain && word.text == "--" {
            plain = true;
        } else if plain || !is_flag(word) {
            found.push(word);
        }
    }
    found
}

/// What stands behind an option of a program whose options are not known, or right at its end.
pub(super) fn values(words: &[Word], long: &str, short: &str) -> Vec<Word> {
    let mut found = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let text = word.text.as_str();
        if text == long || (!short.is_empty() && text == short) {
            found.extend(words.get(at + 1).cloned());
        } else if let Some(value) = text
            .strip_prefix(long)
            .and_then(|text| text.strip_prefix('='))
        {
            found.push(word.with(value));
        } else if let Some(value) = text.strip_prefix(short).filter(|_| !short.is_empty()) {
            if !text.starts_with("--") {
                found.push(word.with(value));
            }
        }
    }
    found
}

/// Which options of a program take a value that stands in the next word.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    /// The short ones, which may stand behind others in one word, as in `-fsSLo file`.
    pub letters: &'static str,
    pub longs: &'static [&'static str],
}

/// The arguments of a program whose [`Shape`] is known.
#[derive(Default)]
pub(super) struct Read {
    options: Vec<(String, Option<Word>)>,
    pub operands: Vec<Word>,
}

impl Read {
    /// The values of an option by any of its names. Long ones may be shortened.
    pub fn values(&self, names: &[&str]) -> Vec<Word> {
        self.named(names)
            .filter_map(|(_, value)| value.clone())
            .collect()
    }

    pub fn has(&self, names: &[&str]) -> bool {
        self.named(names).next().is_some()
    }

    fn named<'r>(
        &'r self,
        names: &'r [&str],
    ) -> impl Iterator<Item = &'r (String, Option<Word>)> + 'r {
        self.options
            .iter()
            .filter(|(given, _)| names.iter().any(|name| is_same(name, given)))
    }
}

fn is_same(name: &str, given: &str) -> bool {
    name == given || (given.starts_with("--") && given.len() > 4 && name.starts_with(given))
}

/// Takes all arguments apart, options behind the operands included.
pub(super) fn read(words: &[Word], shape: Shape) -> Read {
    let mut found = Read::default();
    let mut at = 0;
    while let Some(word) = words.get(at) {
        if word.text == "--" {
            found.operands.extend_from_slice(&words[at + 1..]);
            break;
        }
        if is_flag(word) {
            at += option(words, at, &mut found.options, &|name| {
                shape.longs.iter().any(|long| is_same(long, name))
                    || name
                        .strip_prefix('-')
                        .is_some_and(|letter| letter.len() == 1 && shape.letters.contains(letter))
            });
        } else {
            found.operands.push(word.clone());
            at += 1;
        }
    }
    found
}

/// Takes only the options in front of the first operand, and says where that stands.
pub(super) fn front(words: &[Word], takes_value: &dyn Fn(&str) -> bool) -> (Read, usize) {
    let mut found = Read::default();
    let mut at = 0;
    while let Some(word) = words.get(at).filter(|word| is_flag(word)) {
        if word.text == "--" {
            at += 1;
            break;
        }
        at += option(words, at, &mut found.options, takes_value);
    }
    (found, at.min(words.len()))
}

/// Reads the option at `at`, with its value, and says how many words that were.
fn option(
    words: &[Word],
    at: usize,
    found: &mut Vec<(String, Option<Word>)>,
    takes_value: &dyn Fn(&str) -> bool,
) -> usize {
    let word = &words[at];
    let next = || words.get(at + 1).cloned();
    if word.text.starts_with("--") {
        if let Some((name, value)) = word.text.split_once('=') {
            found.push((name.to_owned(), Some(word.with(value))));
            return 1;
        }
        let takes = takes_value(&word.text);
        found.push((word.text.clone(), next().filter(|_| takes)));
        return 1 + usize::from(takes);
    }
    for (index, letter) in word.text.char_indices().skip(1) {
        let name = format!("-{letter}");
        if takes_value(&name) {
            let rest = &word.text[index + letter.len_utf8()..];
            let attached = rest.strip_prefix('=').unwrap_or(rest);
            if rest.is_empty() {
                found.push((name, next()));
                return 2;
            }
            found.push((name, Some(word.with(attached))));
            return 1;
        }
        found.push((name, None));
    }
    1
}

/// Options that stand alone wherever they are known.
const COMMON: &[&str] = &[
    "--debug",
    "--help",
    "--json",
    "--quiet",
    "--silent",
    "--verbose",
    "--version",
    "--yes",
    "-h",
    "-q",
    "-v",
    "-y",
];

/// Where the command of a tool may stand that comes behind options of the tool itself. That is
/// more than one place where nobody knows whether an option takes the next word as its value.
pub(super) fn commands(words: &[Word], shape: Shape, alone: &[&str]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let text = word.text.as_str();
        if text == "--" {
            found.extend((at + 1 < words.len()).then_some(at + 1));
            break;
        }
        if !is_flag(word) {
            found.push(at);
            break;
        }
        let letter = text.strip_prefix('-').filter(|rest| rest.len() == 1);
        at += 1;
        if text.contains('=') || alone.contains(&text) || COMMON.contains(&text) {
            continue;
        }
        if shape.longs.contains(&text) || letter.is_some_and(|c| shape.letters.contains(c)) {
            at += 1;
            continue;
        }
        let unclear = letter.is_some() || text.starts_with("--");
        if unclear && words.get(at).is_some_and(|word| !is_flag(word)) {
            found.push(at);
            at += 1;
        }
    }
    found
}

/// The words for the program itself: `--` ends them, but only once a command was named.
pub(super) fn before_dashes(words: &[Word]) -> &[Word] {
    let named = words.iter().position(|word| !is_flag(word));
    let ends = named.and_then(|named| {
        let behind = words[named..].iter().position(|word| word.text == "--");
        behind.map(|at| named + at)
    });
    &words[..ends.unwrap_or(words.len())]
}

/// Whether the tool is told to show what it would do, and to do nothing.
pub(super) fn rehearses(words: &[Word]) -> bool {
    let mut told = before_dashes(words)
        .iter()
        .filter(|word| word.text.contains("dry-run"));
    told.next().is_some_and(|word| word.text == "--dry-run") && told.next().is_none()
}

/// The last part of a path, whichever way it is written.
pub(super) fn base_name(text: &str) -> &str {
    text.rsplit(['/', '\\']).next().unwrap_or(text)
}

/// The plain name of a program: without its folder, ending and version.
pub(super) fn plain_name(text: &str) -> String {
    let mut name = base_name(text).to_lowercase();
    for ending in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(short) = name.strip_suffix(ending) {
            name = short.to_owned();
        }
    }
    // `npx vercel@latest`.
    if let Some((before, _)) = name
        .split_once('@')
        .filter(|(before, _)| !before.is_empty())
    {
        name = before.to_owned();
    }
    name
}
