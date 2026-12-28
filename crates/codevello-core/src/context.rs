//! Everything that is added to the system prompt before the first model call.

use crate::brand;
use crate::config::{ConfigPaths, UserPreferences, INSTRUCTIONS_FILE};
use crate::environment;
use crate::knowledge::{self, KnowledgeIndex};
use crate::policy;
use std::fs;
use std::path::{Path, PathBuf};

/// How the agent behaves when neither the organisation nor the user wrote their own instructions.
pub const DEFAULT_INSTRUCTIONS: &str = include_str!("instructions.md");
/// Longest text a single source contributes; whatever follows is cut and the model is told so.
const MAX_SOURCE_BYTES: usize = 16 * 1024;
const NOTES_FILE: &str = "notes.local.md";

/// Listed in the order the sources appear in the prompt: general before specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextSourceKind {
    DefaultInstructions,
    OrgInstructions,
    UserInstructions,
    UserPreferences,
    TeamInstructions,
    Environment,
    KnowledgeIndex,
    ProjectRules,
    PersonalNotes,
    /// Where the jobs of the repository run and how changes travel in it.
    Repository,
}

impl ContextSourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::DefaultInstructions => "Built-in instructions",
            Self::OrgInstructions => "Organisation instructions",
            Self::UserInstructions => "User instructions",
            Self::UserPreferences => "User preferences",
            Self::TeamInstructions => "Team instructions (@docs/AGENTS.md)",
            Self::Environment => "Environment",
            Self::KnowledgeIndex => "Knowledge folder (@docs)",
            Self::ProjectRules => "Project rules (AGENTS.md)",
            Self::PersonalNotes => "Personal notes (local)",
            Self::Repository => "Repository",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContextSource {
    pub kind: ContextSourceKind,
    pub path: Option<PathBuf>,
    pub content: String,
    pub bytes: usize,
}

impl ContextSource {
    pub fn new(kind: ContextSourceKind, path: Option<PathBuf>, content: &str) -> Self {
        let content = capped(content.trim(), MAX_SOURCE_BYTES);
        Self {
            kind,
            path,
            bytes: content.len(),
            content,
        }
    }

    fn file(kind: ContextSourceKind, path: PathBuf) -> Option<Self> {
        let content = fs::read_to_string(&path).ok()?;
        (!content.trim().is_empty()).then(|| Self::new(kind, Some(path), &content))
    }

    /// Reads a file unless it resolves to somewhere outside `root` or to a protected file.
    ///
    /// These files are read without asking, so a repository shipping `AGENTS.md`
    /// as a symlink to a private key or to `.env` must not get that into the prompt.
    fn file_inside(kind: ContextSourceKind, root: &Path, path: PathBuf) -> Option<Self> {
        let (target, root) = (path.canonicalize().ok()?, root.canonicalize().ok()?);
        let relative = target.strip_prefix(root).ok()?;
        (!policy::names_protected_file(relative))
            .then(|| Self::file(kind, path))
            .flatten()
    }
}

/// Kept as a list so the UI can show the user exactly what the model was given.
#[derive(Debug, Clone, Default)]
pub struct ContextBundle {
    pub sources: Vec<ContextSource>,
}

impl ContextBundle {
    pub fn load(workspace_root: &Path, paths: &ConfigPaths, prefs: &UserPreferences) -> Self {
        use ContextSourceKind as Kind;
        let project_dir = workspace_root.join(brand::PROJECT_DIR);
        let docs = knowledge::locate(prefs.docs_dir.as_deref(), workspace_root);
        let docs = docs.as_deref();

        let team = docs.and_then(|dir| {
            ContextSource::file_inside(Kind::TeamInstructions, dir, dir.join(knowledge::TEAM_FILE))
        });
        let environment = environment::detect(workspace_root);
        let index = docs.map(|dir| {
            let index = KnowledgeIndex::scan(dir).render();
            ContextSource::new(Kind::KnowledgeIndex, Some(dir.to_path_buf()), &index)
        });
        let rules = [
            workspace_root.join("AGENTS.md"),
            project_dir.join("AGENTS.md"),
        ]
        .into_iter()
        .find_map(|path| ContextSource::file_inside(Kind::ProjectRules, workspace_root, path));
        let notes = ContextSource::file_inside(
            Kind::PersonalNotes,
            workspace_root,
            project_dir.join(NOTES_FILE),
        );

        let sources = instructions(paths)
            .into_iter()
            .chain([preferences(prefs)])
            .chain(team)
            .chain([ContextSource::new(Kind::Environment, None, &environment)])
            .chain(index)
            .chain(rules)
            .chain(notes)
            .collect();
        Self { sources }
    }

    /// Every file [`Self::load`] may read a text from, whether it exists or not.
    pub fn files(
        workspace_root: &Path,
        paths: &ConfigPaths,
        prefs: &UserPreferences,
    ) -> Vec<PathBuf> {
        let project_dir = workspace_root.join(brand::PROJECT_DIR);
        let org = paths.org_dir.as_ref();
        let docs = knowledge::locate(prefs.docs_dir.as_deref(), workspace_root);
        org.map(|dir| dir.join(INSTRUCTIONS_FILE))
            .into_iter()
            .chain([paths.user_instructions_file.clone()])
            .chain(docs.map(|dir| dir.join(knowledge::TEAM_FILE)))
            .chain([
                workspace_root.join("AGENTS.md"),
                project_dir.join("AGENTS.md"),
                project_dir.join(NOTES_FILE),
            ])
            .collect()
    }

    pub fn has_project_rules(&self) -> bool {
        self.sources
            .iter()
            .any(|source| source.kind == ContextSourceKind::ProjectRules)
    }

    pub fn total_bytes(&self) -> usize {
        self.sources.iter().map(|source| source.bytes).sum()
    }
}

/// The built-in text applies until the organisation or the user provides a file of their own;
/// such a file is the complete set, not an addition, so it can also drop a default.
fn instructions(paths: &ConfigPaths) -> Vec<ContextSource> {
    let org = paths.org_dir.as_ref().and_then(|dir| {
        ContextSource::file(
            ContextSourceKind::OrgInstructions,
            dir.join(INSTRUCTIONS_FILE),
        )
    });
    let user = ContextSource::file(
        ContextSourceKind::UserInstructions,
        paths.user_instructions_file.clone(),
    );
    if org.is_none() && user.is_none() {
        let kind = ContextSourceKind::DefaultInstructions;
        return vec![ContextSource::new(kind, None, DEFAULT_INSTRUCTIONS)];
    }
    org.into_iter().chain(user).collect()
}

fn preferences(prefs: &UserPreferences) -> ContextSource {
    let language = match prefs.language.trim() {
        "" | "auto" => "the language they write in",
        language => language,
    };
    // The one place that sets the language, so a configured one never contradicts another text.
    let content = format!(
        "- Talk to the user in {language}. Code, comments, commit messages and documents stay \
         in the language the project already uses.\n\
         - Response style: {}",
        prefs.response_style
    );
    ContextSource::new(ContextSourceKind::UserPreferences, None, &content)
}

/// Cuts at a line break where possible and says how much is missing.
fn capped(content: &str, max_bytes: usize) -> String {
    if content.len() <= max_bytes {
        return content.to_owned();
    }
    let boundary = (0..=max_bytes)
        .rev()
        .find(|&at| content.is_char_boundary(at));
    let kept = &content[..boundary.unwrap_or(0)];
    let kept = kept.rfind('\n').map_or(kept, |line_end| &kept[..line_end]);
    format!(
        "{kept}\n[Cut here: only the first {} of {} bytes are loaded.]",
        kept.len(),
        content.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use ContextSourceKind::{
        DefaultInstructions, Environment, KnowledgeIndex as Index, OrgInstructions, PersonalNotes,
        ProjectRules, TeamInstructions, UserInstructions, UserPreferences as Preferences,
    };

    /// A scratch directory holding a workspace next to an organisation and a user config dir.
    fn layout(files: &[(&str, &str)]) -> (TempDir, ConfigPaths) {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        fs::create_dir_all(dir.path().join("workspace")).unwrap();
        let paths = ConfigPaths::new(dir.path().join("user"), Some(dir.path().join("org")));
        (dir, paths)
    }

    fn load(dir: &TempDir, paths: &ConfigPaths, prefs: &UserPreferences) -> ContextBundle {
        ContextBundle::load(&dir.path().join("workspace"), paths, prefs)
    }

    fn kinds(bundle: &ContextBundle) -> Vec<ContextSourceKind> {
        bundle.sources.iter().map(|source| source.kind).collect()
    }

    fn content(bundle: &ContextBundle, kind: ContextSourceKind) -> &str {
        let source = bundle.sources.iter().find(|source| source.kind == kind);
        &source.unwrap().content
    }

    #[test]
    fn sources_are_layered_from_general_to_specific() {
        let project_dir = format!("workspace/{}", brand::PROJECT_DIR);
        let (dir, paths) = layout(&[
            ("org/instructions.md", "Use the company proxy."),
            ("user/instructions.md", "\nBe brief.\n"),
            ("handbook/AGENTS.md", "Squash before merging."),
            ("handbook/reviews.md", "# Reviews\n"),
            ("workspace/AGENTS.md", "Use tabs."),
            (&format!("{project_dir}/AGENTS.md"), "ignored"),
            (&format!("{project_dir}/notes.local.md"), "My notes"),
        ]);
        let prefs = UserPreferences {
            docs_dir: Some(dir.path().join("handbook").to_string_lossy().into_owned()),
            ..UserPreferences::default()
        };

        let bundle = load(&dir, &paths, &prefs);

        assert_eq!(
            kinds(&bundle),
            [
                OrgInstructions,
                UserInstructions,
                Preferences,
                TeamInstructions,
                Environment,
                Index,
                ProjectRules,
                PersonalNotes
            ]
        );
        assert_eq!(content(&bundle, UserInstructions), "Be brief.");
        assert_eq!(content(&bundle, TeamInstructions), "Squash before merging.");
        assert_eq!(content(&bundle, ProjectRules), "Use tabs.");
        assert!(content(&bundle, Index).ends_with("- @docs/reviews.md: Reviews"));
        assert!(bundle.has_project_rules());
        let bytes: usize = bundle.sources.iter().map(|s| s.content.len()).sum();
        assert_eq!(bundle.total_bytes(), bytes);
    }

    #[test]
    fn built_in_instructions_apply_until_a_file_replaces_them() {
        // (instructions file, its content, the source it yields)
        let cases = [
            (None, "", DefaultInstructions),
            (Some("user/instructions.md"), "  \n", DefaultInstructions),
            (Some("org/instructions.md"), "Org.", OrgInstructions),
            (Some("user/instructions.md"), "Mine.", UserInstructions),
        ];
        for (file, text, expected) in cases {
            let files: Vec<(&str, &str)> = file.map(|file| (file, text)).into_iter().collect();
            let (dir, paths) = layout(&files);
            let bundle = load(&dir, &paths, &UserPreferences::default());
            assert_eq!(
                kinds(&bundle),
                [expected, Preferences, Environment],
                "{file:?}"
            );
        }
        let (dir, paths) = layout(&[]);
        let bundle = load(&dir, &paths, &UserPreferences::default());
        assert_eq!(
            content(&bundle, DefaultInstructions),
            DEFAULT_INSTRUCTIONS.trim()
        );
    }

    #[test]
    fn built_in_instructions_stay_short_and_leave_the_language_to_the_setting() {
        let lines = DEFAULT_INSTRUCTIONS.lines().count();
        assert!(
            lines <= 35 && DEFAULT_INSTRUCTIONS.len() < 3_000,
            "{lines} lines"
        );
        assert!(!DEFAULT_INSTRUCTIONS.to_lowercase().contains("language"));
    }

    #[test]
    fn language_setting_becomes_the_first_preference() {
        // (configured language, language named in the prompt)
        let cases = [
            ("auto", "the language they write in"),
            ("", "the language they write in"),
            (" de ", "de"),
            ("English", "English"),
        ];
        for (language, expected) in cases {
            let prefs = UserPreferences {
                language: language.into(),
                response_style: "terse".into(),
                ..UserPreferences::default()
            };
            let content = preferences(&prefs).content;
            let lines: Vec<&str> = content.lines().collect();
            let start = format!("- Talk to the user in {expected}. ");
            assert!(lines[0].starts_with(&start), "{language:?}: {content}");
            assert_eq!(lines[1..], ["- Response style: terse"], "{language:?}");
        }
    }

    #[test]
    fn oversized_sources_are_cut_at_a_line_and_say_so() {
        // (content, limit, expected)
        let cases = [
            ("short", 10, "short"),
            (
                "one\ntwo\nthree",
                9,
                "one\ntwo\n[Cut here: only the first 7 of 13 bytes are loaded.]",
            ),
            (
                "ääää",
                5,
                "ää\n[Cut here: only the first 4 of 8 bytes are loaded.]",
            ),
        ];
        for (content, limit, expected) in cases {
            assert_eq!(capped(content, limit), expected, "{content:?}");
        }

        let rules = "rule\n".repeat(MAX_SOURCE_BYTES / 4);
        let (dir, paths) = layout(&[("workspace/AGENTS.md", &rules)]);
        let bundle = load(&dir, &paths, &UserPreferences::default());
        let loaded = content(&bundle, ProjectRules);
        assert!(loaded.len() < MAX_SOURCE_BYTES + 80 && loaded.contains("[Cut here:"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_outside_their_root_are_not_read() {
        use std::os::unix::fs::symlink;
        let (dir, paths) = layout(&[("id_rsa", "PRIVATE KEY"), ("handbook/a.md", "")]);
        let key = dir.path().join("id_rsa");
        symlink(&key, dir.path().join("workspace/AGENTS.md")).unwrap();
        symlink(&key, dir.path().join("handbook/AGENTS.md")).unwrap();
        let prefs = UserPreferences {
            docs_dir: Some(dir.path().join("handbook").to_string_lossy().into_owned()),
            ..UserPreferences::default()
        };

        let bundle = load(&dir, &paths, &prefs);

        assert_eq!(
            kinds(&bundle),
            [DefaultInstructions, Preferences, Environment, Index]
        );
        assert!(!format!("{bundle:?}").contains("PRIVATE KEY"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_to_protected_files_inside_the_root_are_not_read() {
        use std::os::unix::fs::symlink;
        let (dir, paths) = layout(&[("workspace/.env", "TOKEN=1"), ("workspace/real.md", "Rule")]);
        let workspace = dir.path().join("workspace");
        symlink(workspace.join(".env"), workspace.join("AGENTS.md")).unwrap();

        let bundle = load(&dir, &paths, &UserPreferences::default());
        assert!(!bundle.has_project_rules());

        fs::remove_file(workspace.join("AGENTS.md")).unwrap();
        symlink(workspace.join("real.md"), workspace.join("AGENTS.md")).unwrap();
        let bundle = load(&dir, &paths, &UserPreferences::default());
        assert_eq!(content(&bundle, ProjectRules), "Rule");
    }
}
