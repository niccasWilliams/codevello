//! Client-side guardrail: decides which tool actions run, need approval or are refused.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Files that routinely hold credentials. The agent may neither read nor write them.
const PROTECTED_NAMES: &[&str] = &[
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
];
const PROTECTED_EXTENSIONS: &[&str] = &["pem", "key", "p12", "pfx"];
const PROTECTED_DIRS: &[&str] = &[".git", ".ssh", ".aws", ".gnupg"];
/// First path segment under which the file tools reach the knowledge folder.
pub const DOCS_ALIAS: &str = "@docs";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Nothing is changed: file and MCP writes are refused, shell commands ask every time.
    ReadOnly,
    /// Every change is shown first and needs approval.
    #[default]
    AskOnWrite,
    /// File edits approved once apply for the session; shell and MCP writes still ask.
    AutoEdit,
}

impl PermissionMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::AskOnWrite => "ask",
            Self::AutoEdit => "auto-edit",
        }
    }

    /// The one of the two that lets the agent do less without asking.
    #[must_use]
    pub fn stricter(self, other: Self) -> Self {
        match (self, other) {
            (Self::ReadOnly, _) | (_, Self::ReadOnly) => Self::ReadOnly,
            (Self::AskOnWrite, _) | (_, Self::AskOnWrite) => Self::AskOnWrite,
            (Self::AutoEdit, Self::AutoEdit) => Self::AutoEdit,
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::ReadOnly => Self::AskOnWrite,
            Self::AskOnWrite => Self::AutoEdit,
            Self::AutoEdit => Self::ReadOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRisk {
    Read,
    Write,
    Shell,
    McpRead,
    McpWrite,
}

#[derive(Debug, Clone)]
pub struct ToolAction {
    pub tool_name: String,
    pub risk: ToolRisk,
    pub target_path: Option<PathBuf>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    RequireApproval { reason: String },
    Deny { reason: String },
}

impl PolicyDecision {
    fn ask(reason: &str) -> Self {
        Self::RequireApproval {
            reason: reason.to_owned(),
        }
    }

    fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
        }
    }
}

/// Only trusted configuration and interactive approvals change this engine;
/// nothing a model, a file or an MCP server says can.
#[derive(Debug, Clone)]
pub struct PolicyEngine {
    workspace_root: PathBuf,
    docs_root: Option<PathBuf>,
    mode: PermissionMode,
    allow_shell_commands: bool,
    require_diff_confirmation: bool,
    session_approved_tools: HashSet<String>,
}

impl PolicyEngine {
    pub fn new(
        workspace_root: PathBuf,
        mode: PermissionMode,
        allow_shell_commands: bool,
        require_diff_confirmation: bool,
    ) -> Self {
        Self {
            workspace_root: dunce::canonicalize(&workspace_root).unwrap_or(workspace_root),
            docs_root: None,
            mode,
            allow_shell_commands,
            require_diff_confirmation,
            session_approved_tools: HashSet::new(),
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Makes the knowledge folder, which may lie outside the workspace, reachable as `@docs/…`.
    pub fn set_docs_dir(&mut self, dir: Option<PathBuf>) {
        self.docs_root = dir.and_then(|dir| dunce::canonicalize(dir).ok());
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PermissionMode) {
        self.mode = mode;
    }

    pub fn set_allow_shell_commands(&mut self, allow: bool) {
        self.allow_shell_commands = allow;
    }

    pub fn set_require_diff_confirmation(&mut self, require: bool) {
        self.require_diff_confirmation = require;
    }

    pub fn cycle_mode(&mut self) -> PermissionMode {
        self.mode = self.mode.next();
        self.mode
    }

    pub fn allow_for_session(&mut self, tool_name: &str) {
        self.session_approved_tools.insert(tool_name.to_owned());
    }

    /// Takes back approvals given for the session, by the names of their tools: what a name
    /// stands for has changed, so the user is asked again.
    pub fn revoke_for_session(&mut self, is_revoked: impl Fn(&str) -> bool) {
        self.session_approved_tools.retain(|name| !is_revoked(name));
    }

    /// Resolves a relative or absolute path and guarantees the result lies inside the
    /// workspace, or inside the knowledge folder for an `@docs/…` path, even through `..`
    /// segments and symlinks.
    pub fn resolve_path(&self, raw: &Path) -> Result<PathBuf, String> {
        let (root, relative, scope) = match (raw.strip_prefix(DOCS_ALIAS), &self.docs_root) {
            (Ok(relative), Some(docs)) => (docs, relative, "the knowledge folder"),
            _ => (&self.workspace_root, raw, "the workspace"),
        };
        let resolved = resolve_symlinks(&normalize(&root.join(relative)))
            .map_err(|err| format!("cannot resolve {}: {err}", raw.display()))?;
        if resolved.starts_with(root) {
            Ok(resolved)
        } else {
            Err(format!(
                "access outside {scope} is blocked: {}",
                raw.display()
            ))
        }
    }

    /// The name a resolved file goes by in tool output: relative to the workspace, or
    /// `@docs/…` for a knowledge document outside it.
    pub fn display_path(&self, resolved: &Path) -> Option<String> {
        let slashes = |path: &Path| path.to_string_lossy().replace('\\', "/");
        if let Ok(relative) = resolved.strip_prefix(&self.workspace_root) {
            return Some(slashes(relative));
        }
        let relative = resolved.strip_prefix(self.docs_root.as_ref()?).ok()?;
        Some(format!("{DOCS_ALIAS}/{}", slashes(relative)))
    }

    pub fn is_protected_file(&self, path: &Path) -> bool {
        // A protected directory name above the root says nothing about the files below it.
        let inside_root = [Some(&self.workspace_root), self.docs_root.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|root| path.strip_prefix(root).ok())
            .unwrap_or(path);
        names_protected_file(inside_root)
    }

    pub fn evaluate(&self, action: &ToolAction) -> PolicyDecision {
        if let Some(target) = &action.target_path {
            match self.resolve_path(target) {
                Err(reason) => return PolicyDecision::deny(reason),
                Ok(resolved) if self.is_protected_file(&resolved) => {
                    return PolicyDecision::deny(format!(
                        "protected file, the agent may not read or change it: {}",
                        target.display()
                    ));
                }
                Ok(_) => {}
            }
        }

        let approved = self.session_approved_tools.contains(&action.tool_name);
        match (action.risk, self.mode) {
            (ToolRisk::Read | ToolRisk::McpRead, _) => PolicyDecision::Allow,

            (ToolRisk::Write, PermissionMode::ReadOnly) => PolicyDecision::deny(
                "The session is read-only; switch the permission mode to allow changes.",
            ),
            (ToolRisk::Write, PermissionMode::AutoEdit)
                if approved || !self.require_diff_confirmation =>
            {
                PolicyDecision::Allow
            }
            (ToolRisk::Write, _) => {
                PolicyDecision::ask("Writing requires reviewing and approving the diff.")
            }

            (ToolRisk::McpWrite, PermissionMode::ReadOnly) => {
                PolicyDecision::deny("Writing MCP tools are blocked in read-only mode.")
            }
            (ToolRisk::McpWrite, _) if approved => PolicyDecision::Allow,
            (ToolRisk::McpWrite, _) => {
                PolicyDecision::ask("A writing MCP call requires explicit approval.")
            }

            (ToolRisk::Shell, _) if !self.allow_shell_commands => {
                PolicyDecision::deny("Shell commands are disabled by the security configuration.")
            }
            // A command can change anything, so read-only never trusts one in advance.
            (ToolRisk::Shell, mode) if approved && mode != PermissionMode::ReadOnly => {
                PolicyDecision::Allow
            }
            (ToolRisk::Shell, _) => {
                PolicyDecision::ask("Shell commands require their own approval.")
            }
        }
    }
}

/// Whether a path below a root names a credential file or lies in a directory of them.
pub(crate) fn names_protected_file(relative: &Path) -> bool {
    let mut parts: Vec<String> = relative.iter().map(plain_name).collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    let extension = Path::new(&name).extension().and_then(OsStr::to_str);

    name == ".env"
        || name.starts_with(".env.")
        || PROTECTED_NAMES.contains(&name.as_str())
        || extension.is_some_and(|extension| PROTECTED_EXTENSIONS.contains(&extension))
        || parts
            .iter()
            .any(|part| PROTECTED_DIRS.contains(&part.as_str()))
}

/// A path segment as the filesystem may read it. Lower case, because the default macOS and
/// Windows filesystems ignore case. Without an NTFS stream suffix and trailing dots or spaces,
/// because Windows opens `.env` for `.env::$DATA` and for `.env.` alike.
fn plain_name(part: &OsStr) -> String {
    let lower = part.to_string_lossy().to_lowercase();
    let file = lower.split(':').next().unwrap_or_default();
    file.trim_end_matches(['.', ' ']).to_owned()
}

/// Removes `.` and `..` without touching the filesystem, so the path may not exist yet.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Canonicalises the longest existing prefix and re-appends the rest.
///
/// `dunce` keeps Windows paths in their ordinary `C:\` form: the `\\?\` form
/// std returns breaks `cmd.exe` and many tools when used as a working directory.
///
/// Checking only the direct parent would miss a symlink further up a path whose
/// last directories are yet to be created. A dangling symlink is refused
/// outright because writing to it would create its target, wherever that is.
fn resolve_symlinks(path: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        match dunce::canonicalize(existing) {
            Ok(base) => {
                return Ok(missing
                    .iter()
                    .rev()
                    .fold(base, |path, part| path.join(part)))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if existing.symlink_metadata().is_ok() {
                    return Err(io::Error::other("dangling symbolic link"));
                }
                let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                    return Err(err);
                };
                missing.push(name);
                existing = parent;
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;
    use PermissionMode::{AskOnWrite, AutoEdit, ReadOnly};

    fn engine(mode: PermissionMode) -> (TempDir, PolicyEngine) {
        let dir = tempfile::tempdir().unwrap();
        let engine = PolicyEngine::new(dir.path().to_path_buf(), mode, true, true);
        (dir, engine)
    }

    fn action(risk: ToolRisk, target: Option<&str>) -> ToolAction {
        ToolAction {
            tool_name: "tool".into(),
            risk,
            target_path: target.map(PathBuf::from),
            summary: String::new(),
        }
    }

    /// Collapses a decision to its kind so tables stay readable.
    fn kind(decision: &PolicyDecision) -> &'static str {
        match decision {
            PolicyDecision::Allow => "allow",
            PolicyDecision::RequireApproval { .. } => "ask",
            PolicyDecision::Deny { .. } => "deny",
        }
    }

    #[test]
    fn decisions_follow_risk_mode_and_approvals() {
        // (risk, mode, shell allowed, diff required, approved for session, expected)
        let cases = [
            (ToolRisk::Read, ReadOnly, false, true, false, "allow"),
            (ToolRisk::McpRead, ReadOnly, false, true, false, "allow"),
            (ToolRisk::Write, ReadOnly, true, false, true, "deny"),
            (ToolRisk::Write, AskOnWrite, true, false, true, "ask"),
            (ToolRisk::Write, AutoEdit, true, true, false, "ask"),
            (ToolRisk::Write, AutoEdit, true, true, true, "allow"),
            (ToolRisk::Write, AutoEdit, true, false, false, "allow"),
            (ToolRisk::McpWrite, ReadOnly, true, false, true, "deny"),
            (ToolRisk::McpWrite, AskOnWrite, true, false, false, "ask"),
            (ToolRisk::McpWrite, AutoEdit, true, false, true, "allow"),
            (ToolRisk::Shell, AutoEdit, false, false, true, "deny"),
            (ToolRisk::Shell, AutoEdit, true, false, false, "ask"),
            (ToolRisk::Shell, ReadOnly, true, true, false, "ask"),
            (ToolRisk::Shell, ReadOnly, true, true, true, "ask"),
            (ToolRisk::Shell, AskOnWrite, true, true, true, "allow"),
        ];
        for (risk, mode, shell, diff, approved, expected) in cases {
            let (_dir, mut engine) = engine(mode);
            engine.set_allow_shell_commands(shell);
            engine.set_require_diff_confirmation(diff);
            if approved {
                engine.allow_for_session("tool");
            }
            let decision = engine.evaluate(&action(risk, None));
            assert_eq!(
                kind(&decision),
                expected,
                "{risk:?} in {mode:?}, shell={shell} diff={diff} approved={approved}"
            );
        }
    }

    #[test]
    fn paths_must_stay_inside_the_workspace() {
        let (dir, engine) = engine(ReadOnly);
        fs::create_dir(dir.path().join("src")).unwrap();
        let outside = dir.path().parent().unwrap().join("elsewhere.txt");
        let inside = engine.workspace_root().join("src/lib.rs");

        // (requested path, allowed)
        let cases = [
            ("src/lib.rs", true),
            ("./src/../src/lib.rs", true),
            ("new/deeply/nested/file.rs", true),
            ("src/../../elsewhere.txt", false),
            ("../../../../../../../../etc/passwd", false),
            ("new/../../elsewhere.txt", false),
            ("/etc/passwd", false),
            (outside.to_str().unwrap(), false),
            (inside.to_str().unwrap(), true),
        ];
        for (path, allowed) in cases {
            let resolved = engine.resolve_path(Path::new(path));
            assert_eq!(resolved.is_ok(), allowed, "{path}: {resolved:?}");
            if let Ok(resolved) = resolved {
                assert!(resolved.starts_with(engine.workspace_root()), "{path}");
            }
            let decision = engine.evaluate(&action(ToolRisk::Read, Some(path)));
            assert_eq!(decision == PolicyDecision::Allow, allowed, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_lead_out_of_the_workspace() {
        use std::os::unix::fs::symlink;
        let (dir, engine) = engine(AutoEdit);
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "secret").unwrap();
        fs::create_dir(dir.path().join("real")).unwrap();
        symlink(outside.path(), dir.path().join("escape")).unwrap();
        symlink(outside.path().join("missing"), dir.path().join("dangling")).unwrap();
        symlink(dir.path().join("real"), dir.path().join("alias")).unwrap();

        // (requested path, allowed)
        let cases = [
            ("escape/secret.txt", false),
            ("escape/new.txt", false),
            ("escape/new/dirs/file.txt", false),
            ("dangling", false),
            ("dangling/file.txt", false),
            ("alias/file.txt", true),
        ];
        for (path, allowed) in cases {
            let resolved = engine.resolve_path(Path::new(path));
            assert_eq!(resolved.is_ok(), allowed, "{path}: {resolved:?}");
        }
    }

    #[test]
    fn credential_files_are_protected_in_any_spelling() {
        let (dir, engine) = engine(AutoEdit);
        fs::create_dir(dir.path().join(".git")).unwrap();

        // (path, protected)
        let cases = [
            (".env", true),
            (".ENV", true),
            ("config/.env.production", true),
            ("deploy/server.pem", true),
            ("deploy/SERVER.KEY", true),
            ("certs/client.p12", true),
            ("id_ed25519", true),
            (".npmrc", true),
            (".git/config", true),
            (".GIT/hooks/pre-commit", true),
            (".ssh/known_hosts", true),
            (".env::$DATA", true),
            ("id_rsa.", true),
            ("deploy/server.pem ", true),
            (".git::$INDEX_ALLOCATION/config", true),
            ("notes.md::$DATA", false),
            (".gitignore", false),
            (".github/workflows/ci.yml", false),
            ("src/env.rs", false),
            ("docs/keys.md", false),
            ("environment.toml", false),
        ];
        for (path, protected) in cases {
            let absolute = engine.workspace_root().join(path);
            assert_eq!(engine.is_protected_file(&absolute), protected, "{path}");
            let decision = engine.evaluate(&action(ToolRisk::Read, Some(path)));
            assert_eq!(kind(&decision) == "deny", protected, "{path}");
        }
    }

    #[test]
    fn protected_directory_names_above_the_workspace_do_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".aws/project");
        fs::create_dir_all(&root).unwrap();
        let engine = PolicyEngine::new(root, ReadOnly, true, true);

        let file = engine.workspace_root().join("main.tf");
        assert!(!engine.is_protected_file(&file));
    }

    #[test]
    fn docs_alias_is_confined_to_the_knowledge_folder() {
        let (dir, mut engine) = engine(AskOnWrite);
        let docs = tempfile::tempdir().unwrap();
        fs::create_dir_all(docs.path().join(".git")).unwrap();
        fs::create_dir_all(dir.path().join("@docs")).unwrap();
        let shadowed = engine.resolve_path(Path::new("@docs/guide.md")).unwrap();
        assert!(
            shadowed.starts_with(engine.workspace_root()),
            "no folder set"
        );

        engine.set_docs_dir(Some(docs.path().to_path_buf()));
        let root = dunce::canonicalize(docs.path()).unwrap();
        let absolute = root.join("guide.md");

        // (requested path, decision for a read, decision for a write)
        let cases = [
            ("@docs", "allow", "ask"),
            ("@docs/guide.md", "allow", "ask"),
            ("@docs/new/./deep/../guide.md", "allow", "ask"),
            ("@docs/../outside.md", "deny", "deny"),
            ("@docs/../../etc/passwd", "deny", "deny"),
            ("@docs/.env", "deny", "deny"),
            ("@docs/.git/config", "deny", "deny"),
            ("@docs/tls/server.pem", "deny", "deny"),
            (absolute.to_str().unwrap(), "deny", "deny"),
            ("@docsx/guide.md", "allow", "ask"),
        ];
        for (path, read, write) in cases {
            let decide = |risk| kind(&engine.evaluate(&action(risk, Some(path))));
            assert_eq!(
                (decide(ToolRisk::Read), decide(ToolRisk::Write)),
                (read, write),
                "{path}"
            );
        }
        assert_eq!(
            engine.resolve_path(Path::new("@docs/a/b.md")),
            Ok(root.join("a/b.md"))
        );
        assert_eq!(
            engine.display_path(&root.join("a/b.md")).as_deref(),
            Some("@docs/a/b.md")
        );
        let inside = engine.workspace_root().join("src/lib.rs");
        assert_eq!(engine.display_path(&inside).as_deref(), Some("src/lib.rs"));
        assert_eq!(engine.display_path(Path::new("/etc/passwd")), None);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_lead_out_of_the_knowledge_folder() {
        use std::os::unix::fs::symlink;
        let (dir, mut engine) = engine(AskOnWrite);
        let docs = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("secret.txt"), "secret").unwrap();
        symlink(dir.path(), docs.path().join("escape")).unwrap();
        let link = dir.path().join("docs-link");
        symlink(docs.path(), &link).unwrap();
        engine.set_docs_dir(Some(link));

        assert!(engine
            .resolve_path(Path::new("@docs/escape/secret.txt"))
            .is_err());
        assert!(engine.resolve_path(Path::new("@docs/guide.md")).is_ok());
    }

    #[test]
    fn mode_cycles_through_all_variants() {
        let (_dir, mut engine) = engine(ReadOnly);
        let seen = [
            engine.cycle_mode(),
            engine.cycle_mode(),
            engine.cycle_mode(),
        ];
        assert_eq!(seen, [AskOnWrite, AutoEdit, ReadOnly]);
    }
}
