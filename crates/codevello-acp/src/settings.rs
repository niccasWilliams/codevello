//! The general settings, read and changed one at a time. Each says where its value comes from
//! and whether it can be changed: what the organisation requires stays required.

use crate::mcp_view::layer_id;
use crate::options::{mode_named, mode_state, Modes};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use crate::session::{config_error, load_config};
use codevello_core::brand::PROJECT_DIR;
use codevello_core::{
    fsutil, knowledge, AppConfig, ConfigLayers, KnowledgeIndex, Layer, PermissionMode,
    PolicyEngine, SecurityFloor, DEFAULT_INSTRUCTIONS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_LANGUAGE_CHARS: usize = 40;
/// These go into every request.
const MAX_STYLE_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Key {
    Language,
    ResponseStyle,
    KnowledgeFolder,
    DefaultMode,
    AllowShellCommands,
    AllowAutoMode,
    RequireDiffConfirmation,
    AuditMcpCalls,
    DiscoverModels,
    AllowGitlabReads,
    AllowOtherRepositories,
    ReadableFolders,
}

const KEYS: [Key; 12] = [
    Key::Language,
    Key::ResponseStyle,
    Key::KnowledgeFolder,
    Key::DefaultMode,
    Key::AllowShellCommands,
    Key::AllowAutoMode,
    Key::RequireDiffConfirmation,
    Key::AuditMcpCalls,
    Key::DiscoverModels,
    Key::AllowGitlabReads,
    Key::AllowOtherRepositories,
    Key::ReadableFolders,
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    key: Key,
    /// `null` goes back to what applies without a choice of the user.
    value: Value,
    /// Only says what the value would do.
    #[serde(default)]
    check: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum File {
    Instructions,
    Configuration,
}

#[derive(Deserialize)]
struct FileRef {
    id: File,
}

impl Key {
    fn id(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::ResponseStyle => "responseStyle",
            Self::KnowledgeFolder => "knowledgeFolder",
            Self::DefaultMode => "defaultMode",
            Self::AllowShellCommands => "allowShellCommands",
            Self::AllowAutoMode => "allowAutoMode",
            Self::RequireDiffConfirmation => "requireDiffConfirmation",
            Self::AuditMcpCalls => "auditMcpCalls",
            Self::DiscoverModels => "discoverModels",
            Self::AllowGitlabReads => "allowGitlabReads",
            Self::AllowOtherRepositories => "allowOtherRepositories",
            Self::ReadableFolders => "readableFolders",
        }
    }

    /// Where the setting is in the configuration files.
    fn path(self) -> [&'static str; 2] {
        match self {
            Self::Language => ["preferences", "language"],
            Self::ResponseStyle => ["preferences", "response_style"],
            Self::KnowledgeFolder => ["preferences", "docs_dir"],
            Self::DefaultMode => ["security", "default_mode"],
            Self::AllowShellCommands => ["security", "allow_shell_commands"],
            Self::AllowAutoMode => ["security", "allow_auto_mode"],
            Self::RequireDiffConfirmation => ["security", "require_diff_confirmation"],
            Self::AuditMcpCalls => ["security", "audit_mcp_calls"],
            Self::DiscoverModels => ["security", "discover_models"],
            Self::AllowGitlabReads => ["security", "allow_gitlab_reads"],
            Self::AllowOtherRepositories => ["security", "allow_other_repositories"],
            Self::ReadableFolders => ["security", "readable_folders"],
        }
    }

    fn is_pinned(self, floor: SecurityFloor) -> bool {
        match self {
            Self::AllowShellCommands => floor.shell_commands_off,
            Self::AllowAutoMode => floor.auto_mode_off,
            Self::RequireDiffConfirmation => floor.diff_confirmation_on,
            Self::AuditMcpCalls => floor.mcp_audit_on,
            Self::DiscoverModels => floor.model_discovery_off,
            Self::AllowGitlabReads => floor.gitlab_reads_off,
            // Without the one, the other has no effect.
            Self::AllowOtherRepositories | Self::ReadableFolders => floor.other_repositories_off,
            _ => false,
        }
    }

    fn value(self, config: &AppConfig) -> Value {
        let (preferences, security) = (&config.preferences, &config.security);
        match self {
            Self::Language => json!(preferences.language),
            Self::ResponseStyle => json!(preferences.response_style),
            Self::KnowledgeFolder => json!(preferences.docs_dir),
            Self::DefaultMode => json!(security.default_mode.label()),
            Self::AllowShellCommands => json!(security.allow_shell_commands),
            Self::AllowAutoMode => json!(security.allow_auto_mode),
            Self::RequireDiffConfirmation => json!(security.require_diff_confirmation),
            Self::AuditMcpCalls => json!(security.audit_mcp_calls),
            Self::DiscoverModels => json!(security.discover_models),
            Self::AllowGitlabReads => json!(security.allow_gitlab_reads),
            Self::AllowOtherRepositories => json!(security.allow_other_repositories),
            Self::ReadableFolders => json!(security.readable_folders),
        }
    }

    /// Takes over the setting from another configuration.
    fn copy(self, from: &AppConfig, to: &mut AppConfig) {
        let (preferences, security) = (&mut to.preferences, &mut to.security);
        match self {
            Self::Language => preferences.language.clone_from(&from.preferences.language),
            Self::ResponseStyle => {
                let style = &from.preferences.response_style;
                preferences.response_style.clone_from(style);
            }
            Self::KnowledgeFolder => preferences.docs_dir.clone_from(&from.preferences.docs_dir),
            Self::DefaultMode => security.default_mode = from.security.default_mode,
            Self::AllowShellCommands => {
                security.allow_shell_commands = from.security.allow_shell_commands;
            }
            Self::AllowAutoMode => security.allow_auto_mode = from.security.allow_auto_mode,
            Self::RequireDiffConfirmation => {
                security.require_diff_confirmation = from.security.require_diff_confirmation;
            }
            Self::AuditMcpCalls => security.audit_mcp_calls = from.security.audit_mcp_calls,
            Self::DiscoverModels => security.discover_models = from.security.discover_models,
            Self::AllowGitlabReads => {
                security.allow_gitlab_reads = from.security.allow_gitlab_reads;
            }
            Self::AllowOtherRepositories => {
                security.allow_other_repositories = from.security.allow_other_repositories;
            }
            Self::ReadableFolders => {
                let folders = &from.security.readable_folders;
                security.readable_folders.clone_from(folders);
            }
        }
    }

    /// When a change takes effect in the chats that are open.
    fn applies(self) -> &'static str {
        match self {
            Self::Language | Self::ResponseStyle | Self::KnowledgeFolder => "nextMessage",
            Self::DefaultMode => "newChat",
            _ => "now",
        }
    }

    /// Checks a new value and puts it into `config`.
    fn set(self, value: &Value, config: &mut AppConfig) -> Result<(), RpcError> {
        let refused =
            |why: String| RpcError::refused("invalid_value", why).with("key", self.id().into());
        let line = |limit: usize| {
            let text = value.as_str().map(str::trim);
            let text = text.ok_or_else(|| refused("The value must be text.".to_owned()))?;
            if text.contains(char::is_control) {
                return Err(refused("Enter a single line.".to_owned()));
            }
            if text.chars().count() > limit {
                return Err(refused(format!("Enter at most {limit} characters.")));
            }
            Ok(text.to_owned())
        };
        let switch = || {
            let on = value.as_bool();
            on.ok_or_else(|| refused("The value must be true or false.".to_owned()))
        };
        let (preferences, security) = (&mut config.preferences, &mut config.security);
        match self {
            Self::Language => {
                let language = line(MAX_LANGUAGE_CHARS)?;
                preferences.language = if language.is_empty() {
                    "auto".to_owned()
                } else {
                    language
                };
            }
            Self::ResponseStyle => {
                let style = line(MAX_STYLE_CHARS)?;
                if style.is_empty() {
                    let why = "Describe a style, or reset it to the standard.".to_owned();
                    return Err(refused(why));
                }
                preferences.response_style = style;
            }
            Self::KnowledgeFolder => preferences.docs_dir = Some(line(4096)?),
            Self::DefaultMode => {
                let mode = value.as_str().and_then(mode_named);
                let unknown = || refused("There is no such mode.".to_owned());
                let mode = mode.ok_or_else(unknown)?;
                if mode != mode.from_file() {
                    let why = "The auto mode is switched on in a chat, for that chat only.";
                    return Err(refused(why.to_owned()));
                }
                security.default_mode = mode;
            }
            Self::AllowShellCommands => security.allow_shell_commands = switch()?,
            Self::AllowAutoMode => security.allow_auto_mode = switch()?,
            Self::RequireDiffConfirmation => security.require_diff_confirmation = switch()?,
            Self::AuditMcpCalls => security.audit_mcp_calls = switch()?,
            Self::DiscoverModels => security.discover_models = switch()?,
            Self::AllowGitlabReads => security.allow_gitlab_reads = switch()?,
            Self::AllowOtherRepositories => security.allow_other_repositories = switch()?,
            Self::ReadableFolders => {
                let named = value.as_array().and_then(|folders| {
                    let folders = folders.iter().map(|folder| folder.as_str());
                    folders.collect::<Option<Vec<_>>>()
                });
                let expected = || refused("The value must be a list of folders.".to_owned());
                let mut folders: Vec<String> = Vec::new();
                for folder in named.ok_or_else(expected)? {
                    // One that is gone since may stay in the list, or no other could be removed.
                    if !security.readable_folders.iter().any(|kept| kept == folder) {
                        PolicyEngine::readable_folder(folder).map_err(refused)?;
                    }
                    if !folders.iter().any(|known| known == folder) {
                        folders.push(folder.to_owned());
                    }
                }
                security.readable_folders = folders;
            }
        }
        Ok(())
    }
}

/// The settings as the files have them now, and what they are measured against.
struct Current {
    config: AppConfig,
    /// What applies where the user chose nothing.
    inherited: AppConfig,
    layers: ConfigLayers,
    floor: SecurityFloor,
    /// The project of the chat, if one is open.
    root: Option<PathBuf>,
}

impl Current {
    fn read(host: &Host, root: Option<PathBuf>) -> Result<Self, RpcError> {
        let paths = &host.paths;
        let at = root.as_deref().unwrap_or(&paths.user_dir);
        let failed = |error| config_error(host, &error);
        Ok(Self {
            config: load_config(host, at)?,
            inherited: AppConfig::inherited(paths).map_err(failed)?,
            layers: ConfigLayers::read(paths).map_err(failed)?,
            floor: AppConfig::security_floor(paths).map_err(failed)?,
            root,
        })
    }

    fn setting(&self, key: Key) -> Value {
        let source = self.layers.source(&key.path());
        let mut setting = json!({
            "key": key.id(),
            "value": key.value(&self.config),
            "source": layer_id(source),
            "default": key.value(&self.inherited),
            "editable": true,
            "lockedReason": null,
            "applies": key.applies(),
        });
        if key.is_pinned(self.floor) {
            setting["source"] = layer_id(Layer::Organisation).into();
            setting["editable"] = false.into();
            setting["lockedReason"] = LOCKED.into();
        }
        match key {
            Key::DefaultMode => {
                // No chat starts in the auto mode.
                let modes = mode_state(Modes {
                    current: PermissionMode::default(),
                    auto: false,
                });
                setting["options"] = modes["availableModes"].clone();
            }
            Key::KnowledgeFolder => {
                let chosen = self.config.preferences.docs_dir.as_deref();
                let folder = folder(chosen, self.root.as_deref());
                let is_unset = chosen.is_none_or(|chosen| chosen.trim().is_empty());
                if is_unset && folder["exists"] == true {
                    setting["source"] = "project".into();
                }
                setting["folder"] = folder;
            }
            _ => {}
        }
        setting
    }

    fn files(&self, host: &Host) -> Vec<Value> {
        let file = |id: &str, path: PathBuf, own: bool| {
            json!({
                "id": id,
                "path": path.to_string_lossy(),
                "exists": path.is_file(),
                "canPrepare": own,
            })
        };
        let paths = &host.paths;
        let mut files = vec![
            file("instructions", paths.user_instructions_file.clone(), true),
            file("configuration", paths.user_config_file.clone(), true),
        ];
        if let Some(root) = &self.root {
            files.push(file("projectRules", root.join("AGENTS.md"), false));
            let notes = root.join(PROJECT_DIR).join("notes.local.md");
            files.push(file("personalNotes", notes, false));
        }
        files
    }
}

const LOCKED: &str = "Set by your organisation.";

/// The knowledge folder a setting leads to; `null` when there is none.
fn folder(chosen: Option<&str>, root: Option<&Path>) -> Value {
    let chosen = chosen.map(str::trim).filter(|chosen| !chosen.is_empty());
    // Without a project only an absolute folder can be found.
    let found = match (root, chosen) {
        (Some(root), chosen) => knowledge::locate(chosen, root),
        (None, Some(chosen)) if knowledge::is_absolute(chosen) => {
            knowledge::resolve(chosen, Path::new(""))
        }
        (None, _) => None,
    };
    if let Some(dir) = found {
        let index = KnowledgeIndex::scan(&dir);
        return json!({
            "path": dir.to_string_lossy(),
            "exists": true,
            "documents": index.docs.len(),
            "more": index.truncated,
        });
    }
    let Some(chosen) = chosen else {
        return Value::Null;
    };
    if root.is_none() && !knowledge::is_absolute(chosen) {
        // Each project has its own; whether it does shows once one is open.
        return json!({ "path": chosen, "exists": null, "perProject": true });
    }
    json!({ "path": chosen, "exists": false })
}

fn crashed(_: tokio::task::JoinError) -> RpcError {
    RpcError::failed("The request ended on an internal error, which is a bug.")
}

impl Server {
    pub(crate) async fn settings(
        self: &Arc<Self>,
        method: &str,
        request: Value,
    ) -> Result<Value, RpcError> {
        match method {
            "get" => self.all_settings(&request).await,
            "set" => self.change_setting(request).await,
            "prepare_file" => self.prepare_file(request).await,
            _ => Err(RpcError::method_not_found(&format!(
                "{}settings/{method}",
                crate::EXTENSION_PREFIX
            ))),
        }
    }

    async fn current(&self, root: Option<PathBuf>) -> Result<Current, RpcError> {
        let host = self.host.clone();
        let read = tokio::task::spawn_blocking(move || Current::read(&host, root));
        read.await.map_err(crashed)?
    }

    async fn all_settings(&self, request: &Value) -> Result<Value, RpcError> {
        let root = self
            .session_of(request)?
            .map(|session| session.root.clone());
        let current = self.current(root).await?;
        let host = self.host.clone();
        let shown = tokio::task::spawn_blocking(move || {
            let settings: Vec<Value> = KEYS.iter().map(|key| current.setting(*key)).collect();
            json!({ "settings": settings, "files": current.files(&host) })
        });
        shown.await.map_err(crashed)
    }

    async fn change_setting(self: &Arc<Self>, request: Value) -> Result<Value, RpcError> {
        let root = self.session_of(&request)?;
        let root = root.map(|session| session.root.clone());
        let Change { key, value, check } = params(request)?;
        let mut current = self.current(root.clone()).await?;
        if key.is_pinned(current.floor) {
            return Err(RpcError::refused("organization", LOCKED).with("key", key.id().into()));
        }
        let mut wanted = current.config.clone();
        if value.is_null() {
            key.copy(&current.inherited, &mut wanted);
        } else {
            key.set(&value, &mut wanted)?;
        }
        if key == Key::KnowledgeFolder {
            let docs_dir = &mut wanted.preferences.docs_dir;
            let is_empty = docs_dir.as_deref().is_some_and(str::is_empty);
            // An empty text is only needed to do without the folder of the organisation.
            if is_empty && current.inherited.preferences.docs_dir.is_none() {
                *docs_dir = None;
            }
            let chosen = docs_dir.clone().filter(|chosen| !chosen.is_empty());
            let at = root.clone();
            let found =
                tokio::task::spawn_blocking(move || folder(chosen.as_deref(), at.as_deref()));
            let found = found.await.map_err(crashed)?;
            if check {
                return Ok(json!({ "folder": found }));
            }
            if found["exists"] == false && !value.is_null() {
                let why = "This folder does not exist.";
                return Err(RpcError::refused("folder_not_found", why)
                    .with("key", key.id().into())
                    .with("path", found["path"].clone()));
            }
        }
        if check {
            return Ok(json!({ "value": key.value(&wanted) }));
        }
        let saved = wanted.clone();
        let at = root.unwrap_or_else(|| self.host.paths.user_dir.clone());
        current.config = self
            .update_config(at, move |config| {
                key.copy(&saved, config);
                Ok(())
            })
            .await?;
        self.apply(key, &current.config).await;
        let current = self.current(current.root).await?;
        let shown = tokio::task::spawn_blocking(move || current.setting(key));
        let shown = shown.await.map_err(crashed)?;
        Ok(json!({ "setting": shown, "applies": key.applies() }))
    }

    /// Hands a changed setting to every open chat.
    async fn apply(self: &Arc<Self>, key: Key, saved: &AppConfig) {
        for session in self.sessions() {
            session.configure(|config| key.copy(saved, config));
            let security = &saved.security;
            match key {
                Key::Language | Key::ResponseStyle | Key::KnowledgeFolder => {
                    session.outdate_context();
                    // A running turn holds the engine and goes on as it began.
                    if let Ok(mut engine) = session.engine.try_lock() {
                        session.refresh_context(&self.host, &mut engine).await;
                    }
                }
                // A chat keeps the mode it was opened with or switched to.
                Key::DefaultMode => {}
                Key::AllowShellCommands => {
                    let mut policy = session.policy.write().await;
                    policy.set_allow_shell_commands(security.allow_shell_commands);
                }
                Key::AllowAutoMode => {
                    self.allow_auto_mode(&session, security.allow_auto_mode)
                        .await;
                }
                Key::RequireDiffConfirmation => {
                    let mut policy = session.policy.write().await;
                    policy.set_require_diff_confirmation(security.require_diff_confirmation);
                }
                Key::AuditMcpCalls => session.mcp.set_audit(security.audit_mcp_calls).await,
                Key::DiscoverModels => self.look_for_models(&session),
                Key::AllowGitlabReads => {
                    let mut policy = session.policy.write().await;
                    policy.set_allow_server_reads(security.allow_gitlab_reads);
                }
                Key::AllowOtherRepositories => {
                    let mut policy = session.policy.write().await;
                    policy.set_allow_other_repositories(security.allow_other_repositories);
                }
                Key::ReadableFolders => session.set_readable_folders(saved).await,
            }
        }
    }

    /// Makes sure a file of the user's own exists, so that the editor can open it.
    async fn prepare_file(&self, request: Value) -> Result<Value, RpcError> {
        let FileRef { id } = params(request)?;
        let host = self.host.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let paths = &host.paths;
            let configuration = format!("# Settings of {}.\n", host.brand.display_name);
            let (path, content) = match id {
                // With the built-in text, which a file of the user's own replaces entirely.
                File::Instructions => (&paths.user_instructions_file, DEFAULT_INSTRUCTIONS),
                File::Configuration => (&paths.user_config_file, configuration.as_str()),
            };
            let created = !path.exists();
            if created {
                let unwritable = |error: String| {
                    let why = format!("{} cannot be created: {error}", path.display());
                    RpcError::failed(why).with("reason", "file".into())
                };
                paths
                    .ensure_user_dirs()
                    .map_err(|error| unwritable(error.to_string()))?;
                fsutil::write_private(path, content.as_bytes())
                    .map_err(|error| unwritable(error.to_string()))?;
            }
            Ok(json!({ "path": path.to_string_lossy(), "created": created }))
        });
        prepared.await.map_err(crashed)?
    }
}
