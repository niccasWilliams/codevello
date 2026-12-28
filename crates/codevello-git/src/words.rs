//! Small helpers for sentences.

use std::fmt::Write as _;

/// Lines of a list that are shown before it is cut.
const MAX_LISTED: usize = 8;

/// `1 commit`, `3 commits`
pub(crate) fn count(number: usize, what: &str) -> String {
    let ending = if number == 1 { "" } else { "s" };
    format!("{number} {what}{ending}")
}

/// The first few of many, one per line.
pub(crate) fn lines(all: &[String]) -> String {
    let mut shown = all.iter().take(MAX_LISTED).cloned().collect::<Vec<_>>();
    if all.len() > MAX_LISTED {
        shown.push(format!("and {} more", all.len() - MAX_LISTED));
    }
    shown.join("\n")
}

/// The first few of many as names in a sentence.
pub(crate) fn names(all: &[String]) -> String {
    let quoted = all.iter().take(MAX_LISTED).map(|name| format!("`{name}`"));
    let mut text = quoted.collect::<Vec<_>>().join(", ");
    if all.len() > MAX_LISTED {
        let _ = write!(text, " and {} more", all.len() - MAX_LISTED);
    }
    text
}

/// A command as somebody would type it.
pub(crate) fn command(arguments: &[&str]) -> String {
    let mut text = "git".to_owned();
    for one in arguments {
        text.push(' ');
        let is_plain = !one.is_empty()
            && one
                .chars()
                .all(|c| c.is_alphanumeric() || "-_./:=+@,^".contains(c));
        if is_plain {
            text.push_str(one);
        } else {
            let _ = write!(text, "'{}'", one.replace('\'', r"'\''"));
        }
    }
    text
}
