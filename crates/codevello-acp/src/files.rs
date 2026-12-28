//! Finding files to mention, for an editor that completes `@`.

use codevello_core::policy::DOCS_ALIAS;
use codevello_core::{KnowledgeIndex, PolicyEngine};
use ignore::WalkBuilder;
use std::path::Path;

/// Entries looked at before the search gives up; a huge repository must not hold up typing.
const MAX_VISITED: usize = 50_000;
pub(crate) const DEFAULT_LIMIT: usize = 30;
pub(crate) const MAX_LIMIT: usize = 200;

/// Files whose path contains every word of `query`, ignoring case: those that match in
/// their name before those that match only in a directory, shorter paths first. Like the
/// terminal's `@` list it holds the documents of the knowledge folder `docs` under their
/// alias, follows `.gitignore` and leaves out what the policy keeps from the agent, so
/// nothing is offered that could not be attached.
pub(crate) fn search(
    policy: &PolicyEngine,
    docs: Option<&Path>,
    query: &str,
    limit: usize,
) -> Vec<String> {
    let root = policy.workspace_root();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    let files = walker
        .flatten()
        .take(MAX_VISITED)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| relative(root, entry.path(), policy));
    let mut found: Vec<(bool, String)> = knowledge(docs)
        .into_iter()
        .chain(files)
        .filter_map(|path| Some((rank(&path, &words)?, path)))
        .collect();
    found.sort_by(|(a_rank, a), (b_rank, b)| (b_rank, a.len(), a).cmp(&(a_rank, b.len(), b)));
    // A workspace file is what `@docs/…` names when both exist, so one entry is enough.
    found.dedup();
    let paths = found.into_iter().map(|(_, path)| path);
    paths.take(limit.clamp(1, MAX_LIMIT)).collect()
}

/// The documents of the knowledge folder, named the way a mention reaches them.
fn knowledge(docs: Option<&Path>) -> Vec<String> {
    let alias = DOCS_ALIAS.trim_start_matches('@');
    let documents = docs.map(KnowledgeIndex::scan).unwrap_or_default().docs;
    let named = documents.iter().map(|doc| format!("{alias}/{}", doc.path));
    named.collect()
}

fn relative(root: &Path, path: &Path, policy: &PolicyEngine) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    if policy.is_protected_file(relative) {
        return None;
    }
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// Whether `path` matches every word, and if so whether its file name matches them all.
fn rank(path: &str, words: &[String]) -> Option<bool> {
    let lowered = path.to_lowercase();
    if !words.iter().all(|word| lowered.contains(word.as_str())) {
        return None;
    }
    let name = lowered.rsplit('/').next().unwrap_or(&lowered);
    Some(words.iter().all(|word| name.contains(word.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_core::PermissionMode;

    fn workspace(files: &[&str]) -> (tempfile::TempDir, PolicyEngine) {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let policy = PolicyEngine::new(dir.path().into(), PermissionMode::default(), true, true);
        (dir, policy)
    }

    #[test]
    fn names_match_before_directories_and_protected_files_are_never_offered() {
        let (_dir, policy) = workspace(&[
            "src/app/main.rs",
            "src/main/helper.rs",
            "main.rs",
            "docs/Main Page.md",
            ".env",
            ".git/config",
            "keys/server.pem",
        ]);

        let find = |query: &str, limit: usize| search(&policy, None, query, limit);

        assert_eq!(
            find("MAIN", 10),
            [
                "main.rs",
                "src/app/main.rs",
                "docs/Main Page.md",
                "src/main/helper.rs"
            ]
        );
        assert_eq!(
            find("main src", 10),
            ["src/app/main.rs", "src/main/helper.rs"]
        );
        assert_eq!(find("main", 1), ["main.rs"]);
        assert_eq!(find("env", 10), Vec::<String>::new());
        assert_eq!(find("pem", 10), Vec::<String>::new());
        assert_eq!(find("", 10).len(), 4);
    }

    #[test]
    fn knowledge_documents_are_offered_under_their_alias() {
        let (_dir, policy) = workspace(&["docs/git.md", "main.rs"]);
        let handbook = tempfile::tempdir().unwrap();
        for file in ["git.md", "review.md"] {
            std::fs::write(handbook.path().join(file), "# Title\n").unwrap();
        }

        let found = search(&policy, Some(handbook.path()), "docs", 10);

        assert_eq!(found, ["docs/git.md", "docs/review.md"]);
    }
}
