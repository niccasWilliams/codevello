//! What the model has last seen of each file. Whoever replaces a whole file writes what he
//! remembers of it, so a part he never read, or a change somebody else made meanwhile, such as
//! another chat, would go without a word.

use codevello_tools::{is_shown_whole, FileChange};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(crate) struct SeenFiles(Mutex<HashMap<PathBuf, Seen>>);

/// A range of lines from the first to the last, counted from 1.
type Lines = (usize, usize);

struct Seen {
    /// Of the whole text, whatever part of it was shown.
    text: u64,
    /// In order, with a gap between any two.
    lines: Vec<Lines>,
}

impl Seen {
    fn is_of(&self, text: &str) -> bool {
        self.text == fingerprint(text)
    }

    /// The first lines of `text` that were not shown.
    fn gap(&self, text: &str) -> Option<Lines> {
        let (total, mut next) = (text.lines().count(), 1);
        for (from, to) in &self.lines {
            if *from > next {
                return Some((next, from - 1));
            }
            next = to + 1;
        }
        (next <= total).then_some((next, total))
    }
}

fn fingerprint(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn joined(mut lines: Vec<Lines>) -> Vec<Lines> {
    lines.retain(|(from, to)| from <= to);
    lines.sort_unstable();
    let mut joined: Vec<Lines> = Vec::new();
    for (from, to) in lines {
        match joined.last_mut() {
            Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
            _ => joined.push((from, to)),
        }
    }
    joined
}

/// Where the `known` lines of a file are after a change at one place in it. What was written
/// there is known, unless it took the place of something that was not.
fn moved(known: &[Lines], before: &str, after: &str) -> Vec<Lines> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let pairs = old.iter().zip(&new);
    let above = pairs.take_while(|(old, new)| old == new).count();
    let rest = old[above..].iter().rev().zip(new[above..].iter().rev());
    let below = rest.take_while(|(old, new)| old == new).count();
    let (old_end, new_end) = (old.len() - below, new.len() - below);

    let holds = |(from, to): &Lines| *from <= above + 1 && *to >= old_end;
    let mut lines = Vec::new();
    if above == old_end || known.iter().any(holds) {
        lines.push((above + 1, new_end));
    }
    for (from, to) in known {
        lines.push((*from, *to.min(&above)));
        if *to > old_end {
            let from = from.max(&(old_end + 1)) - old_end + new_end;
            lines.push((from, to - old_end + new_end));
        }
    }
    joined(lines)
}

impl SeenFiles {
    fn all(&self) -> MutexGuard<'_, HashMap<PathBuf, Seen>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that these `lines` of a file that holds `text` were shown, along with those that
    /// were shown of it before.
    pub(crate) fn note(&self, path: &Path, text: &str, lines: &[Lines]) {
        if lines.is_empty() {
            return;
        }
        let mut all = self.all();
        let before = all.get(path).filter(|seen| seen.is_of(text));
        let before = before.map_or(&[][..], |seen| &seen.lines);
        let seen = Seen {
            text: fingerprint(text),
            lines: joined([before, lines].concat()),
        };
        all.insert(path.to_owned(), seen);
    }

    pub(crate) fn note_all(&self, path: &Path, text: &str) {
        self.note(path, text, &[(1, text.lines().count().max(1))]);
    }

    pub(crate) fn clear(&self) {
        self.all().clear();
    }

    /// Why a file may not be replaced as a whole, for the model.
    pub(crate) fn objection(&self, change: &FileChange) -> Option<String> {
        let before = change.before.as_deref().filter(|text| !text.is_empty())?;
        let all = self.all();
        let Some(seen) = all.get(&change.absolute_path) else {
            return Some(
                "exists already and you have not read it in this chat, so it was not replaced. \
                 Read it first and keep what is to stay, or change only a place in it with \
                 `edit_file`."
                    .to_owned(),
            );
        };
        if !seen.is_of(before) {
            return Some(
                "was changed since you last saw it, so it was not replaced. Read it again and \
                 keep what is new in it."
                    .to_owned(),
            );
        }
        let (from, to) = seen.gap(before)?;
        let missing = before.lines().skip(from - 1).take(to + 1 - from);
        // Reading it again would show no more of it.
        if let Some(at) = missing.clone().position(|line| !is_shown_whole(line)) {
            let line = from + at;
            return Some(format!(
                "was not replaced: line {line} is too long to be shown to you whole, and the \
                 rest of it would be lost. Change only the places you mean with `edit_file`."
            ));
        }
        let lines = if from == to {
            format!("line {from}")
        } else {
            format!("lines {from} to {to}")
        };
        Some(format!(
            "was not replaced, because you have not read all of it: {lines} would be lost \
             unseen. Read on with start_line={from}, or change only the places you mean with \
             `edit_file`."
        ))
    }

    /// Notes a change that was made. Where the rest of the file was not known before, it still
    /// is not, unless the change replaced all of it.
    pub(crate) fn changed(&self, change: &FileChange, replaced: bool) {
        let (path, after) = (&change.absolute_path, &change.after);
        let Some(before) = change.before.as_deref().filter(|_| !replaced) else {
            return self.note_all(path, after);
        };
        let mut all = self.all();
        if let Some(seen) = all.get_mut(path).filter(|seen| seen.is_of(before)) {
            seen.lines = moved(&seen.lines, before, after);
            seen.text = fingerprint(after);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(before: Option<&str>, after: &str) -> FileChange {
        FileChange {
            absolute_path: PathBuf::from("a.txt"),
            before: before.map(str::to_owned),
            after: after.to_owned(),
        }
    }

    #[test]
    fn a_file_is_replaced_only_as_it_was_seen() {
        let (seen, path) = (SeenFiles::default(), Path::new("a.txt"));
        assert!(seen.objection(&change(None, "x")).is_none());
        assert!(seen.objection(&change(Some(""), "x")).is_none());
        assert!(seen.objection(&change(Some("one"), "x")).is_some());

        seen.note_all(path, "one");
        assert!(seen.objection(&change(Some("one"), "x")).is_none());
        assert!(seen.objection(&change(Some("one, two"), "x")).is_some());
        // A place in it was changed, and what somebody else wrote beside it was never seen.
        seen.changed(&change(Some("one, two"), "1, two"), false);
        assert!(seen.objection(&change(Some("1, two"), "x")).is_some());
        seen.changed(&change(Some("1, two"), "1"), true);
        seen.changed(&change(Some("1"), "2"), false);
        assert!(seen.objection(&change(Some("2"), "x")).is_none());
    }

    #[test]
    fn what_was_shown_of_an_older_text_does_not_count() {
        let (seen, path) = (SeenFiles::default(), Path::new("a.txt"));
        seen.note(path, "a\nb\n", &[(1, 1)]);
        seen.note(path, "a\nc\n", &[(2, 2)]);
        let told = seen.objection(&change(Some("a\nc\n"), "x")).unwrap();
        assert!(told.contains("line 1 would"), "{told}");
        seen.note(path, "a\nc\n", &[(1, 1)]);
        assert!(seen.objection(&change(Some("a\nc\n"), "x")).is_none());
    }

    #[test]
    fn known_lines_move_with_a_change() {
        let before = "1\n2\n3\n4\n5\n6\n";
        let cases: [(&[Lines], &str, &[Lines]); 7] = [
            // One line became two.
            (&[(1, 3)], "1\ntwo\n2\n3\n4\n5\n6\n", &[(1, 4)]),
            (
                &[(1, 2), (5, 6)],
                "1\nx\ny\n3\n4\n5\n6\n",
                &[(1, 3), (6, 7)],
            ),
            // A place in a line that was never shown.
            (&[(1, 2), (5, 6)], "1\n2\n3\nx\n5\n6\n", &[(1, 2), (5, 6)]),
            (&[(1, 3)], "1\n2\nx\n5\n6\n", &[(1, 2)]),
            // Lines are gone, and the last ones.
            (&[(1, 6)], "1\n5\n6\n", &[(1, 3)]),
            (&[(4, 6)], "1\n2\n3\n", &[]),
            (&[(1, 6)], "", &[]),
        ];
        for (known, after, expected) in cases {
            assert_eq!(moved(known, before, after), expected, "{known:?} {after:?}");
        }
    }
}
