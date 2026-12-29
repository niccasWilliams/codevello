//! The words all answers share. Their shapes are those of `editors/vscode/src/shared/workbench.ts`.

use codevello_gitlab::text::is_hidden;
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// How sure a statement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Certainty {
    /// Confirmed by a person.
    Stated,
    /// Written in a file.
    Read,
    /// A conclusion.
    Guessed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RepositoryKind {
    Application,
    Library,
    Component,
    Infrastructure,
    Unknown,
}

/// A place in a file; `line` counts from one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

impl Place {
    pub fn new(path: &Path, line: Option<usize>) -> Self {
        let path = path.to_string_lossy().into_owned();
        Self { path, line }
    }

    /// `path` inside the repository at `root`, with `/` between its parts.
    pub fn inside(root: &Path, path: &str, line: usize) -> Self {
        Self::new(&join(root, path), Some(line))
    }
}

pub(crate) fn join(root: &Path, path: &str) -> std::path::PathBuf {
    path.split('/')
        .fold(root.to_owned(), |to, part| to.join(part))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// Names the kind of finding.
    pub id: &'static str,
    pub severity: Severity,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// An action that settles it, as `actions/preview` takes it, with a `label`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Value>,
}

impl Finding {
    pub fn new(id: &'static str, severity: Severity, text: String) -> Self {
        Self {
            id,
            severity,
            text,
            place: None,
            fix: None,
        }
    }

    #[must_use]
    pub fn at(mut self, place: Place) -> Self {
        self.place = Some(place);
        self
    }
}

/// The most urgent first; among equals what can be settled with a click.
pub(crate) fn sort_findings(findings: &mut Vec<Finding>, limit: usize) {
    findings.sort_by_key(|finding| (finding.severity, finding.fix.is_none()));
    let mut seen = std::collections::HashSet::new();
    findings.retain(|finding| {
        let place = finding.place.as_ref();
        seen.insert((
            finding.text.clone(),
            place.map(|place| (place.path.clone(), place.line)),
        ))
    });
    findings.truncate(limit);
}

/// Text from a file for one line on a screen: no credential, no line break, nothing that
/// cannot be seen, no endless length.
pub(crate) fn tidy(text: &str, limit: usize) -> String {
    // First, because a token with something unseen in it is not recognised.
    let seen = text.chars().filter(|c| !is_hidden(*c));
    let text = codevello_gitlab::view::redacted(&seen.collect::<String>());
    let mut words = String::new();
    for word in text.split_whitespace() {
        if !words.is_empty() {
            words.push(' ');
        }
        words.extend(word.chars().filter(|c| !c.is_control()));
        if words.len() > limit * 4 {
            break;
        }
    }
    if words.chars().count() > limit {
        words = words.chars().take(limit).collect();
        words.push('…');
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_seen_is_not_there() {
        let text = "a\u{202e}b\n\u{e0041}\u{200b}c\u{1b}[1m";
        assert_eq!(tidy(text, 50), "ab c[1m");
        let split = "glpat-invented\u{200b}0123456789abc";
        assert!(!tidy(split, 50).contains("invented"));
    }
}
