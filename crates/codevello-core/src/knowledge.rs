//! The knowledge folder: Markdown documents on ways of working that the agent reads and maintains.

use crate::brand;
use crate::policy::DOCS_ALIAS;
use directories::BaseDirs;
use regex::{Captures, Regex};
use serde::Deserialize;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Instructions at the root of the folder; loaded in full, so the index leaves the file out.
pub(crate) const TEAM_FILE: &str = "AGENTS.md";
const MAX_INDEXED_DOCS: usize = 50;
const MAX_INDEX_BYTES: usize = 4 * 1024;
const MAX_TITLE_CHARS: usize = 80;
/// How much of a document is read to find its title.
const TITLE_SCAN_BYTES: u64 = 4 * 1024;
/// Directory entries visited before the scan gives up: the setting may name a huge tree by mistake.
const MAX_VISITED_ENTRIES: usize = 5_000;

/// The folder in effect for a workspace, if it exists.
///
/// `configured` is the user's or organisation's setting, with `~` and environment variables
/// expanded. A project may supply a folder only when none is configured, so cloning a
/// repository never displaces the user's own documents.
pub fn locate(configured: Option<&str>, workspace_root: &Path) -> Option<PathBuf> {
    match configured.and_then(written) {
        Some(path) if path.is_absolute() => existing_dir(&path),
        // A relative folder is part of the repository, which is untrusted input just like the
        // project's own choice: a symlink there must not turn `@docs` into the home directory.
        Some(path) => inside(workspace_root, &path),
        None => inside(workspace_root, &project_choice(workspace_root)?),
    }
}

/// The existing folder a person named on the command line; a relative path starts at `base`.
pub fn resolve(raw: &str, base: &Path) -> Option<PathBuf> {
    existing_dir(&base.join(written(raw)?))
}

/// Whether a folder as a person writes it is the same one in every project.
pub fn is_absolute(raw: &str) -> bool {
    written(raw).is_some_and(|path| path.is_absolute())
}

/// One line on the folder in effect; one that is configured but missing has to stand out.
pub fn describe(configured: Option<&str>, workspace_root: &Path) -> String {
    match (locate(configured, workspace_root), configured) {
        (Some(dir), _) => {
            let index = KnowledgeIndex::scan(&dir);
            let more = if index.truncated { "+" } else { "" };
            format!("{}, documents: {}{more}", dir.display(), index.docs.len())
        }
        (None, Some(raw)) => format!("{raw} (not found)"),
        (None, None) => "not set".to_owned(),
    }
}

/// A path as written, with a leading `~` and `$VAR`, `${VAR}` or `%VAR%` expanded.
fn written(raw: &str) -> Option<PathBuf> {
    let raw = Some(raw.trim()).filter(|raw| !raw.is_empty())?;
    let home = BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    Some(expand(raw, |name| env::var(name).ok(), home.as_deref()))
}

/// Unknown variables stay as written, so the folder is reported as missing under that name.
fn expand(raw: &str, var: impl Fn(&str) -> Option<String>, home: Option<&Path>) -> PathBuf {
    let reference = Regex::new(r"\$\{(\w+)\}|\$(\w+)|%(\w+)%").expect("the pattern is valid");
    let expanded = reference.replace_all(raw, |found: &Captures| {
        let name = found.iter().skip(1).flatten().next();
        name.and_then(|name| var(name.as_str()))
            .unwrap_or_else(|| found[0].to_owned())
    });
    match (expanded.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(expanded.as_ref()),
    }
}

fn existing_dir(path: &Path) -> Option<PathBuf> {
    dunce::canonicalize(path).ok().filter(|dir| dir.is_dir())
}

fn inside(workspace_root: &Path, relative: &Path) -> Option<PathBuf> {
    let root = dunce::canonicalize(workspace_root).ok()?;
    existing_dir(&root.join(relative)).filter(|dir| dir.starts_with(&root))
}

/// `docs_dir` from the project file.
fn project_choice(workspace_root: &Path) -> Option<PathBuf> {
    #[derive(Deserialize)]
    struct Project {
        docs_dir: Option<PathBuf>,
    }
    let file = workspace_root.join(brand::PROJECT_DIR).join("project.toml");
    let project: Project = toml::from_str(&fs::read_to_string(file).ok()?).ok()?;
    project.docs_dir
}

/// A document's path below the folder, with forward slashes, and its first heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeDoc {
    pub path: String,
    pub title: Option<String>,
}

/// What the system prompt lists of the folder: paths and titles, never contents.
#[derive(Debug, Default)]
pub struct KnowledgeIndex {
    pub docs: Vec<KnowledgeDoc>,
    /// More documents exist than are listed.
    pub truncated: bool,
}

impl KnowledgeIndex {
    pub fn scan(root: &Path) -> Self {
        let (mut index, mut budget) = (Self::default(), MAX_VISITED_ENTRIES);
        index.collect(root, root, &mut budget);
        index
    }

    /// Walks in name order so the same folder always yields the same, stable prefix.
    fn collect(&mut self, root: &Path, dir: &Path, budget: &mut usize) {
        let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy();
            // `file_type` does not follow symlinks, so a link cannot pull in files from elsewhere.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            self.truncated |= *budget == 0;
            if self.truncated {
                return;
            }
            *budget -= 1;
            if name.starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                self.collect(root, &path, budget);
            } else if kind.is_file() && is_markdown(&path) && path != root.join(TEAM_FILE) {
                self.truncated = self.docs.len() == MAX_INDEXED_DOCS;
                if !self.truncated {
                    self.docs.push(KnowledgeDoc::read(root, &path));
                }
            }
        }
    }

    pub fn render(&self) -> String {
        let mut text = format!(
            "Documents on how work is done here, across projects. Before you act on a topic one \
             of them covers, read it with `read_file`; the file tools take `{DOCS_ALIAS}/…` paths \
             as written."
        );
        let mut cut = self.truncated;
        for doc in &self.docs {
            let title = doc.title.as_ref().map(|title| format!(": {title}"));
            let line = format!("\n- {DOCS_ALIAS}/{}{}", doc.path, title.unwrap_or_default());
            cut |= text.len() + line.len() > MAX_INDEX_BYTES;
            if cut {
                break;
            }
            text.push_str(&line);
        }
        if self.docs.is_empty() {
            text.push_str("\n(no documents yet)");
        }
        if cut {
            let _ = write!(
                text,
                "\n… more documents exist; list them with `list_files` and subpath `{DOCS_ALIAS}`."
            );
        }
        text
    }
}

impl KnowledgeDoc {
    fn read(root: &Path, path: &Path) -> Self {
        let relative = path.strip_prefix(root).unwrap_or(path);
        Self {
            path: relative.to_string_lossy().replace('\\', "/"),
            title: title(path),
        }
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// The first level-one heading near the top of the file.
fn title(path: &Path) -> Option<String> {
    let mut head = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(TITLE_SCAN_BYTES).read_to_end(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head);
    let heading = head.lines().find_map(|line| line.strip_prefix("# "))?;
    let title: String = heading
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    (!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn tree(files: &[(&str, &str)]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        dir
    }

    fn listed(index: &KnowledgeIndex) -> Vec<(&str, Option<&str>)> {
        let docs = index.docs.iter();
        docs.map(|doc| (doc.path.as_str(), doc.title.as_deref()))
            .collect()
    }

    #[test]
    fn index_lists_markdown_files_sorted_with_their_titles() {
        let dir = tree(&[
            (
                "git/workflow.md",
                "---\ntags: [git]\n---\n\n# Git workflow \n\n# Second\n",
            ),
            ("reviews.MD", "No heading here.\n## Only a subsection\n"),
            ("AGENTS.md", "# Team rules\n"),
            ("git/AGENTS.md", "# Nested, so an ordinary document\n"),
            ("notes.txt", "# Not markdown\n"),
            (".obsidian/cache.md", "# Hidden\n"),
            ("empty-title.md", "# \n"),
        ]);

        let index = KnowledgeIndex::scan(dir.path());

        assert_eq!(
            listed(&index),
            [
                ("empty-title.md", None),
                ("git/AGENTS.md", Some("Nested, so an ordinary document")),
                ("git/workflow.md", Some("Git workflow")),
                ("reviews.MD", None),
            ]
        );
        assert!(!index.truncated);
        let text = index.render();
        assert!(text.contains("\n- @docs/git/workflow.md: Git workflow\n- @docs/reviews.MD"));
        assert!(!text.contains("more documents exist"));
    }

    #[test]
    fn index_is_capped_by_count_and_bytes_and_says_so() {
        let many: Vec<(String, &str)> = (0..=MAX_INDEXED_DOCS)
            .map(|n| (format!("doc-{n:03}.md"), ""))
            .collect();
        let many: Vec<(&str, &str)> = many
            .iter()
            .map(|(path, text)| (path.as_str(), *text))
            .collect();
        let index = KnowledgeIndex::scan(tree(&many).path());
        assert_eq!(index.docs.len(), MAX_INDEXED_DOCS);
        assert!(index.truncated && index.render().contains("more documents exist"));

        let long_title = "x".repeat(MAX_TITLE_CHARS + 20);
        let wide = KnowledgeIndex {
            docs: (0..MAX_INDEXED_DOCS)
                .map(|n| KnowledgeDoc {
                    path: format!("{n}/{long_title}.md"),
                    title: Some(long_title.clone()),
                })
                .collect(),
            truncated: false,
        };
        let text = wide.render();
        assert!(text.len() <= MAX_INDEX_BYTES + 120, "{}", text.len());
        assert!(text.ends_with("subpath `@docs`."));

        let empty = KnowledgeIndex::default().render();
        assert!(empty.ends_with("(no documents yet)"), "{empty}");
    }

    #[test]
    fn titles_are_shortened_and_read_from_the_top_only() {
        let far = format!("{}\n# Too far down\n", "x".repeat(5_000));
        let dir = tree(&[
            (
                "long.md",
                &format!("# {}\n", "ä".repeat(MAX_TITLE_CHARS + 5)),
            ),
            ("far.md", &far),
        ]);
        assert_eq!(title(&dir.path().join("far.md")), None);
        let long = title(&dir.path().join("long.md")).unwrap();
        assert_eq!(long.chars().count(), MAX_TITLE_CHARS);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed_by_the_index() {
        let outside = tree(&[("secret.md", "# Secret\n")]);
        let dir = tree(&[("real.md", "# Real\n")]);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("linked")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.md"), dir.path().join("link.md"))
            .unwrap();

        assert_eq!(
            listed(&KnowledgeIndex::scan(dir.path())),
            [("real.md", Some("Real"))]
        );
    }

    #[test]
    fn paths_expand_home_and_variables() {
        let var = |name: &str| (name == "TEAM").then(|| "platform".to_owned());
        let home = Path::new("/home/dev");
        // (configured, expanded)
        let cases = [
            ("~", "/home/dev"),
            ("~/handbook", "/home/dev/handbook"),
            ("~other/handbook", "~other/handbook"),
            ("/srv/$TEAM/docs", "/srv/platform/docs"),
            ("/srv/${TEAM}-docs", "/srv/platform-docs"),
            ("/srv/%TEAM%/docs", "/srv/platform/docs"),
            ("/srv/$UNKNOWN/docs", "/srv/$UNKNOWN/docs"),
            ("docs/handbook", "docs/handbook"),
        ];
        for (raw, expected) in cases {
            assert_eq!(expand(raw, var, Some(home)), Path::new(expected), "{raw}");
        }
        assert_eq!(expand("~/x", var, None), Path::new("~/x"));
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_folder_cannot_be_a_symlink_out_of_the_workspace() {
        let outside = tree(&[("id_rsa.md", "")]);
        let workspace = tree(&[("real/a.md", "")]);
        std::os::unix::fs::symlink(outside.path(), workspace.path().join("docs")).unwrap();

        assert_eq!(locate(Some("docs"), workspace.path()), None);
        assert!(locate(Some("real"), workspace.path()).is_some());
        assert!(
            resolve("docs", workspace.path()).is_some(),
            "typed by the user"
        );
        assert_eq!(resolve("  ", workspace.path()), None);
    }

    #[test]
    fn configured_folder_wins_and_a_project_may_only_point_inside_the_workspace() {
        let outside = tree(&[("guide.md", "")]);
        let outside_path = outside.path().to_str().unwrap();
        let project = |docs_dir: &str| {
            let toml = format!("theme = \"paper\"\ndocs_dir = '{docs_dir}'\n");
            let file = format!("{}/project.toml", brand::PROJECT_DIR);
            tree(&[
                (file.as_str(), toml.as_str()),
                ("handbook/a.md", ""),
                ("file.md", ""),
            ])
        };
        // (configured, project's docs_dir, expected: "outside", a workspace-relative path or none)
        let cases = [
            (None, "handbook", Some("handbook")),
            (None, "./handbook/../handbook", Some("handbook")),
            (None, "..", None),
            (None, outside_path, None),
            (None, "missing", None),
            (None, "file.md", None),
            (Some("handbook"), "missing", Some("handbook")),
            (Some(".."), "handbook", None),
            (Some("file.md"), "handbook", None),
            (Some(outside_path), "handbook", Some("outside")),
            (Some("  "), "handbook", Some("handbook")),
            (Some("/nonexistent/folder"), "handbook", None),
        ];
        for (configured, docs_dir, expected) in cases {
            let workspace = project(docs_dir);
            let root = dunce::canonicalize(workspace.path()).unwrap();
            let expected = expected.map(|dir| match dir {
                "outside" => dunce::canonicalize(outside.path()).unwrap(),
                inside => root.join(inside),
            });
            let located = locate(configured, workspace.path());
            assert_eq!(located, expected, "{configured:?} with project {docs_dir}");
        }
    }
}
