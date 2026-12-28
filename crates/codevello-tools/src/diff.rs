//! Line-based unified diffs, kept structured so the UI can colour and number them.

use similar::{ChangeTag, TextDiff};

/// Unchanged lines shown around each change.
const CONTEXT_LINES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Header,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

impl DiffLine {
    fn header(text: String) -> Self {
        Self {
            kind: DiffLineKind::Header,
            old_line: None,
            new_line: None,
            text,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UnifiedDiff {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub lines: Vec<DiffLine>,
}

impl UnifiedDiff {
    pub fn between(path: &str, old: &str, new: &str) -> Self {
        let diff = TextDiff::from_lines(old, new);
        let mut lines = vec![
            DiffLine::header(format!("--- a/{path}")),
            DiffLine::header(format!("+++ b/{path}")),
        ];

        for hunk in diff.grouped_ops(CONTEXT_LINES) {
            let (Some(first), Some(last)) = (hunk.first(), hunk.last()) else {
                continue;
            };
            let (old, new) = (
                first.old_range().start..last.old_range().end,
                first.new_range().start..last.new_range().end,
            );
            lines.push(DiffLine::header(format!(
                "@@ -{},{} +{},{} @@",
                old.start + 1,
                old.len(),
                new.start + 1,
                new.len()
            )));

            lines.extend(
                hunk.iter()
                    .flat_map(|op| diff.iter_changes(op))
                    .map(|change| {
                        let kind = match change.tag() {
                            ChangeTag::Equal => DiffLineKind::Context,
                            ChangeTag::Insert => DiffLineKind::Added,
                            ChangeTag::Delete => DiffLineKind::Removed,
                        };
                        DiffLine {
                            kind,
                            old_line: change.old_index().map(|i| i + 1),
                            new_line: change.new_index().map(|i| i + 1),
                            text: change.value().trim_end_matches(['\r', '\n']).to_string(),
                        }
                    }),
            );
        }

        let count = |kind| lines.iter().filter(|line| line.kind == kind).count();
        Self {
            path: path.to_string(),
            additions: count(DiffLineKind::Added),
            deletions: count(DiffLineKind::Removed),
            lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_changes_and_numbers_lines() {
        let diff = UnifiedDiff::between("a.txt", "one\ntwo\nthree\n", "one\n2\nthree\nfour\n");

        assert_eq!((diff.additions, diff.deletions), (2, 1));
        assert_eq!(diff.lines[2].text, "@@ -1,3 +1,4 @@");

        let removed = &diff.lines[4];
        assert_eq!(removed.kind, DiffLineKind::Removed);
        assert_eq!((removed.old_line, removed.new_line), (Some(2), None));
        assert_eq!(removed.text, "two");
    }

    #[test]
    fn identical_content_yields_only_file_headers() {
        let diff = UnifiedDiff::between("a.txt", "same\n", "same\n");
        assert_eq!(diff.lines.len(), 2);
        assert_eq!((diff.additions, diff.deletions), (0, 0));
    }
}
