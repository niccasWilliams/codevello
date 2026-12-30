//! Client-side guardrail: decides which tool actions run, need approval or are refused.

use crate::brand;
use crate::command::{self, Syntax};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

mod reading;

pub use reading::Place;
use reading::Reading;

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
/// What editors, shells and git run without being asked to, by the name of the file or of a
/// folder above it. A change here can take effect without any command the user would see.
const RUN_BY_OTHERS: &[&str] = &[
    ".claude",
    ".cursor",
    ".devcontainer",
    ".devcontainer.json",
    ".envrc",
    ".exrc",
    ".githooks",
    ".husky",
    ".idea",
    ".lefthook",
    ".lefthook.yaml",
    ".lefthook.yml",
    ".lefthook-local.yml",
    ".lefthook.toml",
    ".lefthook.json",
    ".mcp.json",
    ".mise",
    ".mise.toml",
    ".mise.local.toml",
    ".nvim.lua",
    ".nvimrc",
    ".pre-commit-config.yaml",
    ".vimrc",
    ".vscode",
    ".vs",
    ".zed",
    "lefthook-local.yml",
    "lefthook.json",
    "lefthook.toml",
    "lefthook.yaml",
    "lefthook.yml",
    "mise.local.toml",
    "mise.toml",
    "opencode.json",
    brand::PROJECT_DIR,
];
/// The same for files with any name, by their ending.
const RUN_BY_ENDING: &[&str] = &[".code-workspace"];
/// How examples of a `.env` file end, as in `.env.example` and `.env.local.example`. They hold no
/// credentials and are there to be read and shared.
const EXAMPLES: &[&str] = &[".example", ".sample", ".template"];
/// First path segment under which the file tools reach the knowledge folder.
pub const DOCS_ALIAS: &str = "@docs";

/// What the model is told that wants to change a file of another repository.
const NEVER_CHANGED: &str = "Files outside this project are never changed from this chat, in no \
    mode, also where they may be read. Do not try another way: tell the user what should change \
    there, and that it takes a chat opened in that repository";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Nothing is changed: file and MCP writes are refused, shell commands ask every time.
    ReadOnly,
    /// Every change is shown first and needs approval.
    ///
    /// Up to version 0.2 there was a mode between this one and the next. Files that still name
    /// it get this one, the stricter of its neighbours.
    #[default]
    #[serde(alias = "auto_edit")]
    AskOnWrite,
    /// Changes and commands run at once; what publishes, throws work away, reaches outside the
    /// project or needs the rights of an administrator asks. Chosen for one session at a time,
    /// never by a configuration file.
    Auto,
}

impl PermissionMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::AskOnWrite => "ask",
            Self::Auto => "auto",
        }
    }

    /// The mode a new or reopened session may start in when `self` is asked for by a file:
    /// everything but the auto mode, in whose place the closest one that asks comes.
    #[must_use]
    pub fn from_file(self) -> Self {
        self.stricter(Self::AskOnWrite)
    }

    /// The one of the two that lets the agent do less without asking.
    #[must_use]
    pub fn stricter(self, other: Self) -> Self {
        let freedom = |mode| match mode {
            Self::ReadOnly => 0,
            Self::AskOnWrite => 1,
            Self::Auto => 2,
        };
        if freedom(self) <= freedom(other) {
            self
        } else {
            other
        }
    }

    /// The next mode when stepping through them. The auto mode is left out: it is chosen by
    /// its name, never passed on the way to another one.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::ReadOnly => Self::AskOnWrite,
            Self::AskOnWrite | Self::Auto => Self::ReadOnly,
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
    /// Reads from a server the user signed in to, with their token.
    ServerRead,
}

#[derive(Debug, Clone)]
pub struct ToolAction {
    pub tool_name: String,
    pub risk: ToolRisk,
    pub target_path: Option<PathBuf>,
    /// The command line of a [`ToolRisk::Shell`] action.
    pub command: Option<String>,
    pub summary: String,
}

/// What everyone who switches [`PermissionMode::Auto`] on has to know.
pub const AUTO_MODE_WARNING: &str = "File changes and commands now run without asking, also \
    programs nobody checked. Inside the project that includes deleting and overwriting, also work \
    that is not committed yet; making something new outside it, installing global tools, and \
    requests with POST run too. It stops for commits, pushes, publishing and deploying, for git \
    commands that throw work away, for a database that is emptied or dropped, for changes outside \
    the project or on other machines, and for administrator rights. It recognises these by the text of a \
    command and is no sandbox: what a script or program does inside is not seen, and the agent may \
    have written that script a moment before. Use it only with code you trust and can restore. It \
    ends with this session.";

/// The name of a mode that no longer exists, as it was written on a command line and in editors.
pub const RETIRED_MODE: &str = "auto-edit";
/// What someone is told whose settings still name [`RETIRED_MODE`].
pub const RETIRED_MODE_NOTICE: &str =
    "The mode auto-edit no longer exists. This session uses ask instead; choose auto to let \
     changes and commands run without asking.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    RequireApproval { reason: String },
    Deny { reason: String },
}

impl PolicyDecision {
    fn ask(reason: impl Into<String>) -> Self {
        Self::RequireApproval {
            reason: reason.into(),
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
#[expect(clippy::struct_excessive_bools, reason = "each is a switch of its own")]
pub struct PolicyEngine {
    workspace_root: PathBuf,
    docs_root: Option<PathBuf>,
    mode: PermissionMode,
    allow_shell_commands: bool,
    require_diff_confirmation: bool,
    allow_auto_mode: bool,
    allow_server_reads: bool,
    /// What may be read outside the project.
    reading: Reading,
    /// Folders for temporary files, whose content the auto mode lets commands delete.
    temporary_dirs: Vec<PathBuf>,
    session_approved_tools: HashSet<String>,
    /// Command lines approved word for word.
    approved_commands: HashSet<String>,
    /// Beginnings of commands approved, such as `npm test`.
    approved_beginnings: Vec<Vec<String>>,
}

impl PolicyEngine {
    /// The auto mode is off until [`Self::set_allow_auto_mode`] and has to be chosen with
    /// [`Self::set_mode`]; asked for here, the session starts in the mode below it.
    pub fn new(
        workspace_root: PathBuf,
        mode: PermissionMode,
        allow_shell_commands: bool,
        require_diff_confirmation: bool,
    ) -> Self {
        Self {
            workspace_root: dunce::canonicalize(&workspace_root).unwrap_or(workspace_root),
            docs_root: None,
            mode: mode.from_file(),
            allow_shell_commands,
            require_diff_confirmation,
            allow_auto_mode: false,
            allow_server_reads: true,
            reading: Reading::new(BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())),
            temporary_dirs: temporary_dirs(),
            session_approved_tools: HashSet::new(),
            approved_commands: HashSet::new(),
            approved_beginnings: Vec::new(),
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Makes the knowledge folder, which may lie outside the workspace, reachable as `@docs/…`.
    pub fn set_docs_dir(&mut self, dir: Option<PathBuf>) {
        self.docs_root = dir.and_then(|dir| dunce::canonicalize(dir).ok());
    }

    pub(crate) fn temporary_dirs(&self) -> &[PathBuf] {
        &self.temporary_dirs
    }

    #[cfg(test)]
    pub(crate) fn set_temporary_dirs(&mut self, dirs: Vec<PathBuf>) {
        self.temporary_dirs = dirs;
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    /// Switches the mode, or says why this session cannot have it.
    pub fn set_mode(&mut self, mode: PermissionMode) -> Result<(), &'static str> {
        if let (PermissionMode::Auto, Some(problem)) = (mode, self.auto_mode_problem()) {
            return Err(problem);
        }
        self.mode = mode;
        Ok(())
    }

    /// Lets the session switch to the auto mode; it does not switch it on.
    pub fn set_allow_auto_mode(&mut self, allow: bool) {
        self.allow_auto_mode = allow;
        if self.auto_mode_problem().is_some() {
            self.mode = self.mode.from_file();
        }
    }

    /// Why this session cannot use the auto mode, if it cannot.
    pub fn auto_mode_problem(&self) -> Option<&'static str> {
        let home = BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
        if !self.allow_auto_mode {
            Some("The auto mode is turned off by the security configuration.")
        } else if holds_everything(&self.workspace_root, home.as_deref()) {
            Some(
                "The auto mode needs a project folder. This session works in a folder that holds \
                 your whole home directory or disk.",
            )
        } else {
            None
        }
    }

    pub fn set_allow_shell_commands(&mut self, allow: bool) {
        self.allow_shell_commands = allow;
    }

    /// Whether the model may read from the servers the user signed in to.
    pub fn set_allow_server_reads(&mut self, allow: bool) {
        self.allow_server_reads = allow;
    }

    /// Has every file change shown and confirmed in the auto mode too. Commands then run
    /// unasked only if they are everyday ones that leave the files of the project alone.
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

    /// Stops asking about this command line, word for word, for the rest of the session. In the
    /// auto mode an approval is for one time only, so there it changes nothing.
    pub fn allow_command(&mut self, command: &str) {
        if self.mode == PermissionMode::Auto {
            return;
        }
        self.approved_commands.insert(command.trim().to_owned());
    }

    /// Stops asking about everyday commands that begin like `command`, see
    /// [`Self::command_beginning`]. Without such a beginning, only the command itself counts.
    pub fn allow_commands_like(&mut self, command: &str) {
        if self.mode == PermissionMode::Auto {
            return;
        }
        let actions = command::assess(command, Syntax::NATIVE, self);
        match actions.as_ref().ok().and_then(command::beginning) {
            Some(beginning) => self.approved_beginnings.push(beginning.to_vec()),
            None => self.allow_command(command),
        }
    }

    /// The words a person can approve instead of the whole command, such as `npm test`. `None`
    /// unless the command is a single everyday one; later ones have to be everyday ones too.
    pub fn command_beginning(&self, command: &str) -> Option<String> {
        let actions = command::assess(command, Syntax::NATIVE, self).ok()?;
        command::beginning(&actions).map(|words| words.join(" "))
    }

    /// The directory a command moves to before it does anything else, as the user knows it:
    /// relative to the workspace where it is inside. `None` for one that runs at its root.
    pub fn command_directory(&self, command: &str) -> Option<String> {
        let dir = command::directory(command, Syntax::NATIVE, &self.workspace_root)?;
        let inside = self.display_path(&dir);
        Some(inside.unwrap_or_else(|| dir.to_string_lossy().into_owned()))
    }

    /// Resolves a relative or absolute path and guarantees the result lies inside the
    /// workspace, or inside the knowledge folder for an `@docs/…` path, even through `..`
    /// segments and symlinks.
    pub fn resolve_path(&self, raw: &Path) -> Result<PathBuf, String> {
        let (resolved, root, scope) = self.locate(raw)?;
        if resolved.starts_with(root) {
            Ok(resolved)
        } else {
            Err(format!(
                "access outside {scope} is blocked: {}",
                raw.display()
            ))
        }
    }

    /// Where a path leads, with `..` and every link followed, the root it has to be in and what
    /// that is called.
    fn locate(&self, raw: &Path) -> Result<(PathBuf, &Path, &'static str), String> {
        let (root, relative, scope) = match (raw.strip_prefix(DOCS_ALIAS), &self.docs_root) {
            (Ok(relative), Some(docs)) => (docs, relative, "the knowledge folder"),
            _ => (&self.workspace_root, raw, "the workspace"),
        };
        let path = normalize(&root.join(relative));
        self.stays_on_known_shares(&path, raw)?;
        let resolved = resolve_symlinks(&path)
            .map_err(|err| format!("cannot resolve {}: {err}", raw.display()))?;
        Ok((resolved, root, scope))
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

    /// Whether an editor, a shell or git may run what the resolved file says on its own.
    pub(crate) fn runs_by_itself(&self, path: &Path) -> bool {
        let inside = path.strip_prefix(&self.workspace_root).unwrap_or(path);
        let mut parts = inside.iter().map(plain_name);
        parts.any(|part| {
            RUN_BY_OTHERS.contains(&part.as_str())
                || RUN_BY_ENDING.iter().any(|ending| part.ends_with(ending))
        })
    }

    /// Whether the auto mode writes the resolved file without asking.
    fn writes_unasked(&self, target: Option<&PathBuf>) -> PolicyDecision {
        let resolved = target.and_then(|target| self.resolve_path(target).ok());
        match resolved {
            _ if self.require_diff_confirmation => {
                PolicyDecision::ask("The security configuration has every file change confirmed.")
            }
            Some(path) if !path.starts_with(&self.workspace_root) => {
                PolicyDecision::ask("The auto mode asks before it changes the knowledge folder.")
            }
            Some(path) if self.runs_by_itself(&path) => PolicyDecision::ask(
                "The auto mode asks here: other programs may run what this file says on their own.",
            ),
            Some(_) => PolicyDecision::Allow,
            None => PolicyDecision::ask("Writing requires reviewing and approving the diff."),
        }
    }

    fn evaluate_command(&self, command: Option<&str>) -> PolicyDecision {
        let ask = || PolicyDecision::ask("Shell commands require their own approval.");
        // A command can change anything, so read-only never trusts one in advance.
        let (Some(command), false) = (command, self.mode == PermissionMode::ReadOnly) else {
            return ask();
        };
        if self.mode == PermissionMode::Auto {
            return self.runs_unasked(command);
        }
        if self.approved_commands.contains(command.trim()) {
            return PolicyDecision::Allow;
        }
        match command::assess(command, Syntax::NATIVE, self) {
            Ok(actions) if command::covered(&actions, &self.approved_beginnings) => {
                PolicyDecision::Allow
            }
            _ => ask(),
        }
    }

    /// Whether the auto mode runs a command without asking.
    fn runs_unasked(&self, command: &str) -> PolicyDecision {
        if let Some(why) = command::stop(command, Syntax::NATIVE, self) {
            return PolicyDecision::ask(format!("The auto mode asks here: {why}."));
        }
        if self.require_diff_confirmation {
            if let Err(why) = command::changes_no_files(command, Syntax::NATIVE, self) {
                return PolicyDecision::ask(format!(
                    "The security configuration has every file change confirmed, and this command \
                     may make one: {why}."
                ));
            }
        }
        PolicyDecision::Allow
    }

    pub fn evaluate(&self, action: &ToolAction) -> PolicyDecision {
        if let Some(target) = &action.target_path {
            match self.resolve_path(target) {
                Err(_) if action.risk == ToolRisk::Read => return self.evaluate_reading(target),
                Err(reason) if action.risk == ToolRisk::Write => {
                    return PolicyDecision::deny(format!("{reason}. {NEVER_CHANGED}"));
                }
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
            (ToolRisk::ServerRead, _) if !self.allow_server_reads => PolicyDecision::deny(
                "Reading from GitLab is turned off for the agent by the security configuration.",
            ),
            (ToolRisk::Read | ToolRisk::McpRead | ToolRisk::ServerRead, _) => PolicyDecision::Allow,

            (ToolRisk::Write, PermissionMode::ReadOnly) => PolicyDecision::deny(
                "The session is read-only; switch the permission mode to allow changes.",
            ),
            (ToolRisk::Write, PermissionMode::Auto) => {
                self.writes_unasked(action.target_path.as_ref())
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
            (ToolRisk::Shell, _) => self.evaluate_command(action.command.as_deref()),
        }
    }
}

/// The folders for temporary files on this machine, with the links in their names followed.
fn temporary_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![std::env::temp_dir()];
    if cfg!(unix) {
        dirs.extend(["/tmp", "/var/tmp"].map(PathBuf::from));
    }
    let home = BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    let dirs = dirs
        .into_iter()
        .filter_map(|dir| dunce::canonicalize(dir).ok());
    // `TMPDIR=/` would make everything temporary.
    dirs.filter(|dir| !holds_everything(dir, home.as_deref()))
        .collect()
}

/// Whether `root` holds the home directory, so that "inside the project" would mean nothing.
fn holds_everything(root: &Path, home: Option<&Path>) -> bool {
    let home = home.map(|home| dunce::canonicalize(home).unwrap_or_else(|_| home.to_path_buf()));
    root.parent().is_none() || home.is_some_and(|home| home.starts_with(root))
}

/// Whether a path below a root names a credential file or lies in a directory of them.
pub(crate) fn names_protected_file(relative: &Path) -> bool {
    let mut parts: Vec<String> = relative.iter().map(plain_name).collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    let extension = Path::new(&name).extension().and_then(OsStr::to_str);

    name == ".env"
        || (name.starts_with(".env.") && !EXAMPLES.iter().any(|end| name.ends_with(end)))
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
pub fn resolve_symlinks(path: &Path) -> io::Result<PathBuf> {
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
    use PermissionMode::{AskOnWrite, Auto, ReadOnly};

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
            command: None,
            summary: String::new(),
        }
    }

    fn run(command: &str) -> ToolAction {
        ToolAction {
            command: Some(command.into()),
            ..action(ToolRisk::Shell, None)
        }
    }

    /// An engine in the auto mode, as a user who switched it on has it.
    fn auto() -> (TempDir, PolicyEngine) {
        let (dir, mut engine) = engine(AskOnWrite);
        engine.set_require_diff_confirmation(false);
        engine.set_allow_auto_mode(true);
        engine.set_mode(Auto).unwrap();
        (dir, engine)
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
            (ToolRisk::Write, AskOnWrite, true, false, false, "ask"),
            (ToolRisk::McpWrite, ReadOnly, true, false, true, "deny"),
            (ToolRisk::McpWrite, AskOnWrite, true, false, false, "ask"),
            (ToolRisk::McpWrite, AskOnWrite, true, false, true, "allow"),
            (ToolRisk::Shell, AskOnWrite, false, false, true, "deny"),
            (ToolRisk::Shell, AskOnWrite, true, false, false, "ask"),
            (ToolRisk::Shell, ReadOnly, true, true, false, "ask"),
            (ToolRisk::Shell, ReadOnly, true, true, true, "ask"),
            // An approval by tool is no approval of every command.
            (ToolRisk::Shell, AskOnWrite, true, true, true, "ask"),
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
        let (dir, engine) = engine(AskOnWrite);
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
        let (dir, engine) = engine(AskOnWrite);
        fs::create_dir(dir.path().join(".git")).unwrap();

        // (path, protected)
        let cases = [
            (".env", true),
            (".ENV", true),
            ("config/.env.production", true),
            (".env.example", false),
            ("web/.ENV.Sample", false),
            (".env.template", false),
            (".env.example.local", true),
            (".git/.env.example", true),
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
    fn stepping_through_the_modes_leaves_the_auto_mode_out() {
        let (_dir, mut engine) = engine(ReadOnly);
        let seen = [engine.cycle_mode(), engine.cycle_mode()];
        assert_eq!(seen, [AskOnWrite, ReadOnly]);
    }

    #[test]
    fn a_file_that_names_the_retired_mode_gets_the_one_that_asks() {
        #[derive(Deserialize)]
        struct Saved {
            mode: PermissionMode,
        }
        let saved: Saved = toml::from_str("mode = \"auto_edit\"").unwrap();
        assert_eq!(saved.mode, AskOnWrite);
    }

    #[test]
    fn auto_has_to_be_allowed_and_chosen() {
        let (_dir, mut engine) = engine(Auto);
        assert_eq!(engine.mode(), AskOnWrite, "not by a configured default");
        assert!(engine.set_mode(Auto).is_err(), "off until it is allowed");
        assert_eq!(engine.mode(), AskOnWrite);

        engine.set_allow_auto_mode(true);
        assert_eq!(engine.mode(), AskOnWrite, "allowed is not switched on");
        engine.set_mode(Auto).unwrap();
        assert_eq!(engine.cycle_mode(), ReadOnly);

        engine.set_mode(Auto).unwrap();
        engine.set_allow_auto_mode(false);
        assert_eq!(engine.mode(), AskOnWrite, "locked while it was on");
    }

    #[test]
    fn auto_needs_a_folder_smaller_than_the_home_directory() {
        let home = tempfile::tempdir().unwrap();
        let home = dunce::canonicalize(home.path()).unwrap();
        let above = home.parent().unwrap();
        let disk = home.ancestors().last().unwrap();
        for (root, everything) in [
            (home.as_path(), true),
            (above, true),
            (disk, true),
            (&home.join("project"), false),
        ] {
            assert_eq!(holds_everything(root, Some(&home)), everything, "{root:?}");
        }
        assert!(holds_everything(disk, None));
    }

    #[test]
    fn auto_changes_the_project_and_asks_beyond_it() {
        let (_dir, mut engine) = auto();
        let docs = tempfile::tempdir().unwrap();
        engine.set_docs_dir(Some(docs.path().to_path_buf()));
        // (path, decision for a write)
        let cases = [
            ("src/lib.rs", "allow"),
            ("package.json", "allow"),
            (".github/workflows/ci.yml", "allow"),
            ("src/../src/new.rs", "allow"),
            (".vscode/tasks.json", "ask"),
            ("web/.husky/pre-commit", "ask"),
            (".claude/settings.json", "ask"),
            (".githooks/pre-commit", "ask"),
            (".mcp.json", "ask"),
            (".mise.toml", "ask"),
            (".pre-commit-config.yaml", "ask"),
            (".zed/tasks.json", "ask"),
            ("web/lefthook.yml", "ask"),
            ("app.code-workspace", "ask"),
            (".env.example", "allow"),
            (".ENVRC", "ask"),
            ("src/../.idea/x.xml", "ask"),
            ("@docs/guide.md", "ask"),
            ("../outside.rs", "deny"),
            (".env", "deny"),
            (".git/hooks/pre-commit", "deny"),
        ];
        for (path, expected) in cases {
            let decision = engine.evaluate(&action(ToolRisk::Write, Some(path)));
            assert_eq!(kind(&decision), expected, "{path}");
        }
        let project_file = format!("{}/project.toml", brand::PROJECT_DIR);
        let decision = engine.evaluate(&action(ToolRisk::Write, Some(&project_file)));
        assert_eq!(kind(&decision), "ask");
        let decision = engine.evaluate(&action(ToolRisk::McpWrite, None));
        assert_eq!(kind(&decision), "ask");
    }

    #[test]
    fn auto_runs_commands_and_says_why_it_asks() {
        let (_dir, mut engine) = auto();
        for command in ["cargo test", "npm install", "python x.py", "some-tool x"] {
            assert_eq!(engine.evaluate(&run(command)), PolicyDecision::Allow);
        }
        let PolicyDecision::RequireApproval { reason } = engine.evaluate(&run("git push")) else {
            panic!("`git push` has to ask");
        };
        assert!(
            reason.contains("sends commits to another machine"),
            "{reason}"
        );

        engine.set_allow_shell_commands(false);
        assert_eq!(kind(&engine.evaluate(&run("cargo test"))), "deny");
    }

    #[test]
    fn auto_asks_every_time_whatever_was_approved() {
        let (_dir, mut engine) = auto();
        engine.set_mode(AskOnWrite).unwrap();
        engine.allow_command("git push");
        engine.set_mode(Auto).unwrap();
        assert_eq!(kind(&engine.evaluate(&run("git push"))), "ask");

        engine.allow_command("git push --tags");
        engine.allow_commands_like("npm test");
        assert_eq!(kind(&engine.evaluate(&run("git push --tags"))), "ask");
        engine.set_mode(AskOnWrite).unwrap();
        for command in ["git push --tags", "npm test"] {
            let decision = engine.evaluate(&run(command));
            assert_eq!(kind(&decision), "ask", "{command}: not kept for later");
        }
    }

    #[test]
    fn auto_shows_every_file_change_where_that_is_required() {
        let (_dir, mut engine) = auto();
        engine.set_require_diff_confirmation(true);
        engine.allow_for_session("tool");
        let decision = engine.evaluate(&action(ToolRisk::Write, Some("src/lib.rs")));
        assert_eq!(kind(&decision), "ask");
        // (command, decision): what may change files unseen asks as well.
        for (command, expected) in [
            ("cargo test", "allow"),
            ("git status", "allow"),
            ("ls src", "allow"),
            ("sed -i s/a/b/ src/lib.rs", "ask"),
            ("echo x > new.rs", "ask"),
            ("rm notes.txt", "ask"),
            ("python x.py", "ask"),
            ("cargo fmt --all", "ask"),
            ("npm run lint", "allow"),
            ("cargo test -p core --release -j8", "allow"),
            ("npm run lint:fix", "ask"),
            ("npm run fix", "ask"),
            ("npm run codegen", "ask"),
            ("npx rubocop -a", "ask"),
            ("npx rubocop -x", "ask"),
            ("npx tsc", "ask"),
            ("npx tsc -p .", "ask"),
            ("tsc", "ask"),
            ("tsc --noEmit", "allow"),
            ("npm run tsc", "allow"),
            ("rubocop -a", "ask"),
            ("npx biome check --apply", "ask"),
            ("ruff check --fix-only src", "ask"),
            ("go build -o src/a.rs", "ask"),
            ("pytest --junitxml=src/a.rs", "ask"),
            ("git switch topic", "ask"),
            ("npx eslint --fix src", "ask"),
            ("npm run format", "ask"),
            ("git push", "ask"),
        ] {
            assert_eq!(kind(&engine.evaluate(&run(command))), expected, "{command}");
        }
    }

    #[test]
    fn an_approved_command_covers_itself_and_nothing_else() {
        let (_dir, mut engine) = engine(AskOnWrite);
        engine.allow_command("git push origin main");
        for (command, expected) in [
            ("git push origin main", "allow"),
            ("git push origin main ", "allow"),
            ("git push origin main --force", "ask"),
            ("git push", "ask"),
            ("cargo test", "ask"),
        ] {
            assert_eq!(kind(&engine.evaluate(&run(command))), expected, "{command}");
        }
        engine.set_mode(ReadOnly).unwrap();
        let decision = engine.evaluate(&run("git push origin main"));
        assert_eq!(kind(&decision), "ask", "read-only trusts none in advance");
    }

    #[test]
    fn an_approved_beginning_covers_everyday_commands_that_share_it() {
        let (dir, mut engine) = engine(AskOnWrite);
        fs::create_dir(dir.path().join("web")).unwrap();
        engine.allow_commands_like("npm test");
        for (command, expected) in [
            ("npm test", "allow"),
            ("npm test -- --watch=false", "allow"),
            ("cd web && npm test", "allow"),
            ("npm run lint", "ask"),
            ("npm test; rm -rf src", "ask"),
            ("npm test && npm publish", "ask"),
            ("npm test > new.log", "ask"),
            ("npm test --script-shell=./x", "ask"),
            ("npm testing", "ask"),
            ("cd web", "ask"),
        ] {
            // PowerShell 5 knows no `&&`, so those lines ask there.
            let expected = if cfg!(windows) && command.contains("&&") {
                "ask"
            } else {
                expected
            };
            assert_eq!(kind(&engine.evaluate(&run(command))), expected, "{command}");
        }
    }

    #[test]
    fn a_beginning_is_offered_for_single_everyday_commands_only() {
        let (_dir, engine) = engine(AskOnWrite);
        // (command, beginning)
        let cases = [
            ("npm test -- --watch=false", Some("npm test")),
            ("npm run lint", Some("npm run lint")),
            ("cargo test -p core", Some("cargo test")),
            ("git status --short", Some("git status")),
            ("pytest -q tests", Some("pytest")),
            ("npm test; npm run lint", None),
            ("git push origin main", None),
            ("python tool.py", None),
            ("sh -c ls", None),
            ("sudo ls", None),
            ("mkdir new", None),
            ("npm test > new.log", None),
            ("cd src", None),
        ];
        for (command, beginning) in cases {
            let offered = engine.command_beginning(command);
            assert_eq!(offered.as_deref(), beginning, "{command}");
        }
    }
}
