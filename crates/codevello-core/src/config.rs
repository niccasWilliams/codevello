//! Layered configuration: built-in defaults, organisation file, user file, safe project overrides.

use crate::brand::{self, BrandIdentity};
use crate::policy::PermissionMode;

use crate::user_file::{self, FileLock};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{env, fs, io, mem};

const CONFIG_FILE: &str = "config.toml";
/// Behaviour instructions, next to the configuration of the organisation and of the user.
pub(crate) const INSTRUCTIONS_FILE: &str = "instructions.md";
/// The built-in offline profile; it always exists and is never edited.
pub const DEMO_PROFILE: &str = "demo";
/// The connection a first real endpoint is configured under.
pub const DEFAULT_PROFILE: &str = "internal";
/// A default mode that no longer exists, as files spell it.
const RETIRED_MODE: &str = "auto_edit";
const DEMO_MODEL: &str = "codevello-demo-v1";

/// Why the configuration could not be loaded or saved. Each message names the file.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {}: {error}", path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("invalid configuration file {}: {error}", path.display())]
    Parse {
        path: PathBuf,
        // Boxed: next to a path, which is larger on Windows, it would make every result large.
        error: Box<toml::de::Error>,
    },
    #[error("invalid configuration: {0}")]
    Invalid(#[from] toml::de::Error),
    #[error("cannot serialise the configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid configuration file {}", .0.display())]
    Unreadable(PathBuf),
    #[error("cannot write {}: {error}", path.display())]
    Write { path: PathBuf, error: io::Error },
}

type Result<T, E = ConfigError> = std::result::Result<T, E>;

/// Wire protocol spoken by a model endpoint.
///
/// Most corporate gateways (and `LiteLLM`, vLLM, Ollama) speak `OpenAiCompatible`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    #[serde(
        rename = "openai_compatible",
        alias = "open_ai_compatible",
        alias = "openai"
    )]
    OpenAiCompatible,
    #[serde(rename = "azure_openai", alias = "azure_open_ai", alias = "azure")]
    AzureOpenAi,
    Anthropic,
    Ollama,
    Demo,
}

impl ProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI-compatible",
            Self::AzureOpenAi => "Azure OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Ollama => "Ollama (local)",
            Self::Demo => "Demo mode (local)",
        }
    }

    /// The next protocol a user can choose; the demo provider is not one of them.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::OpenAiCompatible => Self::AzureOpenAi,
            Self::AzureOpenAi => Self::Anthropic,
            Self::Anthropic => Self::Ollama,
            Self::Ollama | Self::Demo => Self::OpenAiCompatible,
        }
    }
}

/// How the credential from the OS keychain is attached to HTTP requests.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    #[default]
    Bearer,
    ApiKeyHeader,
    CustomHeader,
    None,
}

impl AuthType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bearer => "Bearer token",
            Self::ApiKeyHeader => "api-key header",
            Self::CustomHeader => "Custom header",
            Self::None => "None",
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Bearer => Self::ApiKeyHeader,
            Self::ApiKeyHeader => Self::CustomHeader,
            Self::CustomHeader => Self::None,
            Self::None => Self::Bearer,
        }
    }
}

/// Where prompts and file snippets travel, ordered from narrowest to widest audience.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum DataBoundary {
    Local,
    Internal,
    /// The default, so an unlabelled profile is never mistaken for a private one.
    #[default]
    External,
}

impl DataBoundary {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Internal => "Company network",
            Self::External => "Cloud",
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Local => Self::Internal,
            Self::Internal => Self::External,
            Self::External => Self::Local,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SeasonalEffect {
    #[default]
    Auto,
    Snow,
    Off,
}

impl SeasonalEffect {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (seasonal, e.g. snow in December)",
            Self::Snow => "Snow",
            Self::Off => "Off",
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Snow,
            Self::Snow => Self::Off,
            Self::Off => Self::Auto,
        }
    }
}

/// How a model of the Anthropic API is asked to think before it answers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Thinking {
    /// The model decides when and how much; Claude 4.6 and newer.
    Adaptive,
    /// Up to half of `max_tokens`; the only form Claude 4.5 and older know.
    Extended,
}

/// What the API returns of the thinking. The model thinks, and it is billed, either way.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingDisplay {
    #[default]
    Summarized,
    Omitted,
}

/// The request format spoken to an OpenAI-compatible endpoint.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WireApi {
    /// Chosen by model and endpoint, and corrected when the endpoint refuses the choice.
    #[default]
    Auto,
    /// `/chat/completions`, which every gateway has.
    Chat,
    /// `/responses`, which newer reasoning models require for tool calls.
    Responses,
}

/// Whether a model is sent images.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageInput {
    /// As far as the endpoint, the name of the model or an earlier refusal tells.
    #[default]
    Auto,
    Yes,
    No,
}

/// How long a model reasons before it answers, ordered from least to most.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Effort {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
    ];

    /// The name model APIs use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let named = |effort: &Self| effort.as_str().eq_ignore_ascii_case(name);
        Self::ALL.into_iter().find(named)
    }

    /// Of `offered`, the level closest to this one; the lower of two equally close.
    pub fn nearest(self, offered: &[Self]) -> Option<Self> {
        let distance = |other: &Self| (*other as u8).abs_diff(self as u8);
        offered.iter().copied().min_by_key(|e| (distance(e), *e))
    }
}

/// One model endpoint: base URL, model and how to authenticate.
///
/// Secrets never live here. `key_ref` only names an entry in the OS credential store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProfile {
    pub label: String,
    pub provider: ProviderKind,
    pub base_url: String,
    pub model: String,
    pub available_models: Vec<String>,
    pub auth_type: AuthType,
    /// Header carrying the key for `ApiKeyHeader` and `CustomHeader`.
    pub auth_header_name: Option<String>,
    /// Query parameter such as Azure's `api-version`.
    pub api_version: Option<String>,
    /// Static, non-secret headers (gateway routing metadata and the like).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_headers: BTreeMap<String, String>,
    /// Credential store entry; defaults to `profile:<name>`.
    pub key_ref: Option<String>,
    pub data_boundary: DataBoundary,
    /// Tokens the model accepts. Unset, the endpoint is asked and known models are looked up.
    pub context_window: Option<usize>,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub wire_api: WireApi,
    pub images: ImageInput,
    /// Unset leaves it to the model's default and sends nothing.
    pub reasoning_effort: Option<Effort>,
    /// Longest silence of the endpoint before a request counts as failed.
    pub idle_timeout_secs: Option<u64>,
    /// Anthropic API only. Unset leaves both thinking and its display to the model's default.
    pub thinking: Option<Thinking>,
    /// Takes effect together with `thinking`.
    pub thinking_display: ThinkingDisplay,
    /// Forces `max_completion_tokens` (or `max_tokens`) instead of detecting it per model.
    pub use_max_completion_tokens: Option<bool>,
    /// Forces `stream_options.include_usage` on or off instead of probing the gateway.
    pub include_stream_usage: Option<bool>,
    /// PEM bundle with the corporate root CA.
    pub ca_cert_path: Option<String>,
    /// Lets the key and the headers travel over plain `http://` to another machine.
    pub allow_insecure_http: bool,
}

impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            label: String::new(),
            provider: ProviderKind::default(),
            base_url: String::new(),
            model: String::new(),
            available_models: Vec::new(),
            auth_type: AuthType::default(),
            auth_header_name: None,
            api_version: None,
            extra_headers: BTreeMap::new(),
            key_ref: None,
            data_boundary: DataBoundary::default(),
            context_window: None,
            max_tokens: 8_192,
            temperature: None,
            wire_api: WireApi::default(),
            images: ImageInput::default(),
            reasoning_effort: None,
            idle_timeout_secs: None,
            thinking: None,
            thinking_display: ThinkingDisplay::default(),
            use_max_completion_tokens: None,
            include_stream_usage: None,
            ca_cert_path: None,
            allow_insecure_http: false,
        }
    }
}

impl ModelProfile {
    /// Offline profile that needs no credentials; always available as a fallback.
    pub fn demo() -> Self {
        Self {
            label: "Demo profile".into(),
            provider: ProviderKind::Demo,
            base_url: "local://demo".into(),
            model: DEMO_MODEL.into(),
            context_window: Some(128_000),
            available_models: vec![DEMO_MODEL.into()],
            auth_type: AuthType::None,
            data_boundary: DataBoundary::Local,
            max_tokens: 4_096,
            ..Self::default()
        }
    }

    /// Starting point for a company gateway.
    pub fn internal_template() -> Self {
        Self {
            label: "Team profile".into(),
            base_url: "https://ai.example.internal/v1".into(),
            model: "gpt-4.1".into(),
            available_models: vec!["gpt-4.1".into()],
            data_boundary: DataBoundary::Internal,
            ..Self::default()
        }
    }

    pub fn effective_label<'a>(&'a self, profile_name: &'a str) -> &'a str {
        if self.label.trim().is_empty() {
            profile_name
        } else {
            &self.label
        }
    }

    pub fn effective_key_ref(&self, profile_name: &str) -> String {
        self.key_ref
            .clone()
            .filter(|key| !key.trim().is_empty())
            .unwrap_or_else(|| format!("profile:{profile_name}"))
    }
}

/// OAuth 2.0 Authorization Code + PKCE settings for a remote MCP server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct OAuthConfig {
    /// Discovered from the server's metadata when omitted.
    pub authorization_url: Option<String>,
    pub token_url: Option<String>,
    pub client_id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Loopback port for the redirect; `0` picks a free one.
    #[serde(default)]
    pub redirect_port: u16,
    /// Resource indicator (RFC 8707).
    pub resource: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// Variables added to the otherwise minimal child environment. A credential is named
        /// as `${secret:NAME}` here and in `args`; its value is in the credential store.
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        /// Lets `headers` travel over plain `http://` to another machine; OAuth tokens never do.
        #[serde(default)]
        allow_insecure_http: bool,
        #[serde(default)]
        oauth: Option<OAuthConfig>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub description: String,
    /// Tools of a read-only server run without approval, unless a tool declares that it writes.
    /// Off by default: a server is trusted to be harmless only when the user says so.
    #[serde(default)]
    pub read_only: bool,
    #[serde(flatten)]
    pub transport: McpTransportConfig,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPreferences {
    /// A language name or code; `auto` (or empty) follows the language the user writes in.
    pub language: String,
    pub response_style: String,
    pub show_thinking: bool,
    /// Knowledge folder: Markdown documents the agent consults and keeps current.
    /// `~` and environment variables are expanded; a relative path names a folder inside
    /// each workspace.
    pub docs_dir: Option<String>,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            response_style: "precise, structured, with clear source references".into(),
            show_thinking: false,
            docs_dir: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrandingOverride {
    pub display_name: Option<String>,
    pub tagline: Option<String>,
    pub badge: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a switch of its own in the file"
)]
pub struct SecurityConfig {
    pub default_mode: PermissionMode,
    pub allow_shell_commands: bool,
    /// Whether a session may switch to [`PermissionMode::Auto`]. It never starts in it.
    pub allow_auto_mode: bool,
    /// Whether file changes are shown and confirmed in [`PermissionMode::Auto`] too.
    pub require_diff_confirmation: bool,
    pub audit_mcp_calls: bool,
    /// Lets editors ask the connection in use for its models without being told to.
    pub discover_models: bool,
    /// Whether the model may read the GitLab project of a repository, on a server the user
    /// signed in to and with their token.
    pub allow_gitlab_reads: bool,
    /// Whether the agent may read files of other repositories: those open in the editor, those
    /// below, and others after a question.
    pub allow_other_repositories: bool,
    /// Folders outside the project that are read without a question. A project file cannot
    /// name any.
    pub readable_folders: Vec<String>,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            default_mode: PermissionMode::default(),
            allow_shell_commands: true,
            allow_auto_mode: true,
            require_diff_confirmation: false,
            audit_mcp_calls: true,
            discover_models: true,
            allow_gitlab_reads: true,
            allow_other_repositories: true,
            readable_folders: Vec::new(),
        }
    }
}

impl SecurityConfig {
    /// Opens a folder for reading in every project from now on.
    pub fn add_readable_folder(&mut self, folder: &Path) {
        let folder = folder.to_string_lossy().into_owned();
        if !self.readable_folders.contains(&folder) {
            self.readable_folders.push(folder);
        }
    }

    /// Switches the organisation set to their safe value stay there: later
    /// layers may tighten security but never loosen it.
    fn enforce_floor(&mut self, org: &toml::Table) {
        let pinned = |key: &str, safe: bool| {
            let value = org.get("security").and_then(|security| security.get(key));
            value.and_then(toml::Value::as_bool) == Some(safe)
        };
        self.allow_shell_commands &= !pinned("allow_shell_commands", false);
        self.require_diff_confirmation |= pinned("require_diff_confirmation", true);
        self.audit_mcp_calls |= pinned("audit_mcp_calls", true);
        self.allow_auto_mode &= !pinned("allow_auto_mode", false);
        self.discover_models &= !pinned("discover_models", false);
        self.allow_gitlab_reads &= !pinned("allow_gitlab_reads", false);
        self.allow_other_repositories &= !pinned("allow_other_repositories", false);
    }
}

/// The security switches an organisation pinned to their safe value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a switch of its own in the file"
)]
pub struct SecurityFloor {
    pub shell_commands_off: bool,
    pub diff_confirmation_on: bool,
    pub mcp_audit_on: bool,
    pub auto_mode_off: bool,
    pub model_discovery_off: bool,
    pub gitlab_reads_off: bool,
    pub other_repositories_off: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: String,
    pub seasonal_effect: SeasonalEffect,
    pub branding: BrandingOverride,
    pub active_profile: String,
    pub profiles: BTreeMap<String, ModelProfile>,
    pub mcp_servers: BTreeMap<String, McpServerConfig>,
    pub preferences: UserPreferences,
    pub security: SecurityConfig,
    /// What the project file replaced, as (key, the project's value, the user's own), so that
    /// saving does not turn a repository's choice into the user's setting.
    #[serde(skip)]
    pub project_overrides: Vec<(&'static str, String, String)>,
    /// The settings as the organisation's and the user's file had them when they were read.
    /// Saving writes what differs from this, so that it takes nothing back that somebody else
    /// changed meanwhile. `None` for a configuration that was not read from files.
    #[serde(skip)]
    pub loaded: Option<toml::Table>,
    /// A file names a mode that no longer exists as the default, see
    /// [`crate::RETIRED_MODE_NOTICE`].
    #[serde(skip)]
    pub names_retired_mode: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "ember".into(),
            seasonal_effect: SeasonalEffect::default(),
            branding: BrandingOverride::default(),
            active_profile: DEMO_PROFILE.into(),
            profiles: BTreeMap::from([(DEMO_PROFILE.into(), ModelProfile::demo())]),
            mcp_servers: BTreeMap::new(),
            preferences: UserPreferences::default(),
            security: SecurityConfig::default(),
            project_overrides: Vec::new(),
            loaded: None,
            names_retired_mode: false,
        }
    }
}

/// The only settings a repository (`<project dir>/project.toml`) may influence.
///
/// A cloned repository is untrusted input, so everything touching security,
/// credentials, endpoints or MCP servers is deliberately absent.
#[derive(Debug, Deserialize)]
struct ProjectOverrides {
    active_profile: Option<String>,
    theme: Option<String>,
}

/// Where configuration, themes, sessions and the audit log live.
#[derive(Debug, Clone)]
pub struct ConfigPaths {
    pub org_dir: Option<PathBuf>,
    pub user_dir: PathBuf,
    pub user_config_file: PathBuf,
    pub user_instructions_file: PathBuf,
    pub user_themes_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub audit_log_file: PathBuf,
    /// What endpoints said about their models; see [`crate::ModelCatalog`].
    pub models_file: PathBuf,
}

impl ConfigPaths {
    pub fn discover(brand: &BrandIdentity) -> Self {
        let dir_from_env = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let user_dir = dir_from_env(brand::ENV_CONFIG_DIR)
            .or_else(|| Some(BaseDirs::new()?.config_dir().join(&brand.config_dir_name)))
            .unwrap_or_else(|| PathBuf::from(format!(".{}", brand.config_dir_name)));
        let org_dir = dir_from_env(brand::ENV_ORG_CONFIG_DIR)
            .or_else(|| system_config_dir(&brand.config_dir_name));
        Self::new(user_dir, org_dir)
    }

    pub fn new(user_dir: PathBuf, org_dir: Option<PathBuf>) -> Self {
        Self {
            org_dir,
            user_config_file: user_dir.join(CONFIG_FILE),
            user_instructions_file: user_dir.join(INSTRUCTIONS_FILE),
            user_themes_dir: user_dir.join("themes"),
            sessions_dir: user_dir.join("sessions"),
            audit_log_file: user_dir.join("audit.jsonl"),
            models_file: user_dir.join("models.json"),
            user_dir,
        }
    }

    pub fn ensure_user_dirs(&self) -> Result<()> {
        for dir in [&self.user_dir, &self.user_themes_dir, &self.sessions_dir] {
            fs::create_dir_all(dir).map_err(|error| ConfigError::Write {
                path: dir.clone(),
                error,
            })?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn system_config_dir(name: &str) -> Option<PathBuf> {
    env::var_os("PROGRAMDATA").map(|dir| PathBuf::from(dir).join(name))
}

#[cfg(not(windows))]
fn system_config_dir(name: &str) -> Option<PathBuf> {
    Some(Path::new("/etc").join(name)).filter(|dir| dir.exists())
}

impl AppConfig {
    /// Loads defaults, then the organisation file, then the user file, and
    /// finally the few overrides a project is allowed to make.
    pub fn load(paths: &ConfigPaths, workspace_root: &Path) -> Result<Self> {
        let ConfigLayers { org, user } = ConfigLayers::read(paths)?;
        let mut merged = org.clone();
        merge(&mut merged, without_orphans(user, &org));
        let mode = merged
            .get("security")
            .and_then(|security| security.get("default_mode"));
        let retired = mode
            .and_then(toml::Value::as_str)
            .filter(|mode| *mode == RETIRED_MODE)
            .map(str::to_owned);
        let mut cfg: Self = merged.try_into()?;

        cfg.security.enforce_floor(&org);
        cfg.security.default_mode = cfg.security.default_mode.from_file();
        cfg.profiles
            .entry(DEMO_PROFILE.into())
            .or_insert_with(ModelProfile::demo);
        if !cfg.profiles.contains_key(&cfg.active_profile) {
            let configured = cfg.profiles.keys().find(|name| *name != DEMO_PROFILE);
            cfg.active_profile = configured.map_or(DEMO_PROFILE, String::as_str).to_owned();
        }
        let mut loaded = toml::Table::try_from(&cfg)?;
        if let Some(mode) = retired {
            // As it was read, so that the next time the settings are saved the file is put right.
            if let Some(security) = loaded.get_mut("security") {
                security["default_mode"] = mode.into();
            }
            cfg.names_retired_mode = true;
        }
        cfg.loaded = Some(loaded);
        cfg.apply_project_overrides(workspace_root);
        Ok(cfg)
    }

    /// A project may pick a theme and switch between profiles the user already
    /// defined, but it can never move the session to a cloud profile: cloning a
    /// repository must not be enough to send code outside the company.
    fn apply_project_overrides(&mut self, workspace_root: &Path) {
        let path = workspace_root.join(brand::PROJECT_DIR).join("project.toml");
        let Some(project) = fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str::<ProjectOverrides>(&raw).ok())
        else {
            return;
        };
        if let Some(theme) = project.theme {
            let own = mem::replace(&mut self.theme, theme.clone());
            self.project_overrides.push(("theme", theme, own));
        }
        let widest = self
            .active_model_profile()
            .1
            .data_boundary
            .max(DataBoundary::Internal);
        let allowed = |name: &String| {
            let profile = self.profiles.get(name);
            profile.is_some_and(|profile| profile.data_boundary <= widest)
        };
        if let Some(name) = project.active_profile.filter(allowed) {
            let own = mem::replace(&mut self.active_profile, name.clone());
            self.project_overrides.push(("active_profile", name, own));
        }
    }

    /// Persists what was changed in this configuration since it was read. Comments, unknown
    /// settings and what another program changed in the file meanwhile stay as they are. What
    /// equals the defaults and the organisation file is left out, so a later change to either
    /// still reaches everyone who saved their settings once.
    pub fn save_user_config(&mut self, paths: &ConfigPaths) -> Result<()> {
        paths.ensure_user_dirs()?;
        let _lock = FileLock::acquire(&paths.user_config_file)?;
        self.save_locked(paths)
    }

    /// Reads the configuration, changes it and saves it, while no other program can. Nothing is
    /// written when `change` fails.
    pub fn update<T, E: From<ConfigError>>(
        paths: &ConfigPaths,
        workspace_root: &Path,
        change: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<(Self, T), E> {
        paths.ensure_user_dirs()?;
        let _lock = FileLock::acquire(&paths.user_config_file)?;
        let mut config = Self::load(paths, workspace_root)?;
        let changed = change(&mut config)?;
        config.save_locked(paths)?;
        Ok((config, changed))
    }

    fn save_locked(&mut self, paths: &ConfigPaths) -> Result<()> {
        let mut inherited: Self = read_org(paths)?.try_into()?;
        inherited
            .profiles
            .entry(DEMO_PROFILE.into())
            .or_insert_with(ModelProfile::demo);
        let inherited = toml::Table::try_from(inherited)?;
        let mut user = toml::Table::try_from(&*self)?;
        for (key, chosen, own) in &self.project_overrides {
            if user.get(*key).and_then(toml::Value::as_str) == Some(chosen) {
                user.insert((*key).to_owned(), own.clone().into());
            }
        }
        let before = self.loaded.as_ref().unwrap_or(&inherited);
        user_file::apply(&paths.user_config_file, before, &user, &inherited)?;
        self.names_retired_mode = false;
        self.loaded = Some(user);
        Ok(())
    }

    /// What applies to a user who has not changed anything: the defaults under the
    /// organisation's settings.
    pub fn inherited(paths: &ConfigPaths) -> Result<Self> {
        let org = read_org(paths)?;
        let mut inherited: Self = org.clone().try_into()?;
        inherited.security.enforce_floor(&org);
        Ok(inherited)
    }

    /// Whether a connection reads its key from the entry `key_ref` of the credential store.
    pub fn uses_key_ref(&self, key_ref: &str) -> bool {
        let mut profiles = self.profiles.iter();
        profiles.any(|(name, profile)| profile.effective_key_ref(name) == key_ref)
    }

    /// The `key_ref` for a connection whose address changes: an entry no connection uses. A
    /// window that still has the old address can then not send the new key there, and where
    /// saving fails, the old address keeps the old key.
    pub fn fresh_key_ref(&self, name: &str) -> Option<String> {
        let usual = format!("profile:{name}");
        if !self.uses_key_ref(&usual) {
            return None;
        }
        // `#` is in no connection's name, so none gets such an entry by its name alone.
        let numbered = (2..).map(|number| format!("{usual}#{number}"));
        numbered.into_iter().find(|entry| !self.uses_key_ref(entry))
    }

    pub fn active_model_profile(&self) -> (&str, &ModelProfile) {
        self.profiles
            .get_key_value(&self.active_profile)
            .or_else(|| self.profiles.iter().next())
            .map(|(name, profile)| (name.as_str(), profile))
            .expect("the demo profile always exists")
    }

    /// The active profile, ready to be changed. The demo profile stays as it is: editing
    /// while it is active moves to [`DEFAULT_PROFILE`], created from the template on first use.
    pub fn editable_profile(&mut self) -> &mut ModelProfile {
        if self.active_model_profile().0 == DEMO_PROFILE {
            self.active_profile = DEFAULT_PROFILE.into();
        }
        self.profiles
            .entry(self.active_profile.clone())
            .or_insert_with(ModelProfile::internal_template)
    }

    /// What the organisation file pins, so a front end can show those switches as locked
    /// instead of letting a session loosen them.
    pub fn security_floor(paths: &ConfigPaths) -> Result<SecurityFloor> {
        let org = read_org(paths)?;
        // Whatever the floor changes on the loosest possible settings is pinned.
        let mut loosest = SecurityConfig {
            allow_shell_commands: true,
            allow_auto_mode: true,
            require_diff_confirmation: false,
            audit_mcp_calls: false,
            ..SecurityConfig::default()
        };
        loosest.enforce_floor(&org);
        Ok(SecurityFloor {
            shell_commands_off: !loosest.allow_shell_commands,
            diff_confirmation_on: loosest.require_diff_confirmation,
            mcp_audit_on: loosest.audit_mcp_calls,
            auto_mode_off: !loosest.allow_auto_mode,
            model_discovery_off: !loosest.discover_models,
            gitlab_reads_off: !loosest.allow_gitlab_reads,
            other_repositories_off: !loosest.allow_other_repositories,
        })
    }

    /// The connections the organisation file defines. They come back after being deleted, and
    /// a value it sets cannot be unset by the user, so front ends show them as fixed.
    pub fn managed_profiles(paths: &ConfigPaths) -> Result<BTreeSet<String>> {
        let org = read_org(paths)?;
        let profiles = org.get("profiles").and_then(toml::Value::as_table);
        Ok(profiles
            .into_iter()
            .flat_map(toml::Table::keys)
            .cloned()
            .collect())
    }

    pub fn effective_brand(&self, base: &BrandIdentity) -> BrandIdentity {
        let custom = &self.branding;
        BrandIdentity {
            display_name: custom
                .display_name
                .as_ref()
                .unwrap_or(&base.display_name)
                .clone(),
            tagline: custom.tagline.as_ref().unwrap_or(&base.tagline).clone(),
            badge: custom.badge.clone().or_else(|| base.badge.clone()),
            ..base.clone()
        }
    }
}

fn read_layer(path: &Path) -> Result<toml::Table> {
    match fs::read_to_string(path) {
        Ok(raw) => raw.parse().map_err(|error| ConfigError::Parse {
            path: path.to_path_buf(),
            error: Box::new(error),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(error) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            error,
        }),
    }
}

/// Later layers win. Tables merge key by key so a layer can override a single
/// setting, such as one field of a profile, without repeating the rest.
fn merge(base: &mut toml::Table, overlay: toml::Table) {
    for (key, value) in overlay {
        match (base.remove(&key), value) {
            (Some(toml::Value::Table(mut existing)), toml::Value::Table(incoming)) => {
                merge(&mut existing, incoming);
                base.insert(key, toml::Value::Table(existing));
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// `user` without entries that only switch a server of the organisation on or off which the
/// organisation has removed since. On their own they say nothing, and would be an error.
fn without_orphans(mut user: toml::Table, org: &toml::Table) -> toml::Table {
    let servers = |layer: &toml::Table| layer.get("mcp_servers")?.as_table().cloned();
    let known = servers(org).unwrap_or_default();
    if let Some(own) = user
        .get_mut("mcp_servers")
        .and_then(toml::Value::as_table_mut)
    {
        own.retain(|name, server| {
            let settings = server.as_table();
            let only_switches = settings
                .is_some_and(|settings| settings.len() == 1 && settings.contains_key("enabled"));
            !only_switches || known.contains_key(name)
        });
    }
    user
}

fn read_org(paths: &ConfigPaths) -> Result<toml::Table> {
    match &paths.org_dir {
        Some(dir) => read_layer(&dir.join(CONFIG_FILE)),
        None => Ok(toml::Table::new()),
    }
}

/// Who set a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Default,
    Organisation,
    User,
}

/// The configuration files as they are written, to tell where a setting comes from.
#[derive(Debug, Clone, Default)]
pub struct ConfigLayers {
    org: toml::Table,
    user: toml::Table,
}

impl ConfigLayers {
    pub fn read(paths: &ConfigPaths) -> Result<Self> {
        Ok(Self {
            org: read_org(paths)?,
            user: read_layer(&paths.user_config_file)?,
        })
    }

    /// The layer whose value of the setting at `path`, such as `["preferences", "language"]`,
    /// applies.
    pub fn source(&self, path: &[&str]) -> Layer {
        if lookup(&self.user, path).is_some() {
            Layer::User
        } else if self.organisation(path).is_some() {
            Layer::Organisation
        } else {
            Layer::Default
        }
    }

    /// What the organisation set at `path`.
    pub fn organisation(&self, path: &[&str]) -> Option<&toml::Value> {
        lookup(&self.org, path)
    }
}

fn lookup<'a>(layer: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (last, parents) = path.split_last()?;
    let parent = parents
        .iter()
        .try_fold(layer, |table, key| table.get(*key)?.as_table());
    parent?.get(*last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A scratch layout with an organisation dir, a user dir and a workspace.
    struct Layers {
        dir: TempDir,
        paths: ConfigPaths,
    }

    impl Layers {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths = ConfigPaths::new(dir.path().join("user"), Some(dir.path().join("org")));
            Self { dir, paths }
        }

        fn write(self, relative: &str, contents: &str) -> Self {
            let path = self.dir.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
            self
        }

        fn load(&self) -> Result<AppConfig> {
            AppConfig::load(&self.paths, &self.dir.path().join("workspace"))
        }
    }

    fn two_profiles(active: &str) -> String {
        format!(
            r#"
            active_profile = "{active}"
            [profiles.internal]
            base_url = "https://ai.example.internal/v1"
            data_boundary = "internal"
            [profiles.cloud]
            base_url = "https://api.example.com/v1"
            data_boundary = "external"
            "#
        )
    }

    #[test]
    fn defaults_apply_without_any_file() {
        let cfg = Layers::new().load().unwrap();
        assert_eq!(cfg.active_model_profile().0, "demo");
        assert_eq!(cfg.security.default_mode, PermissionMode::AskOnWrite);
        assert_eq!(cfg.preferences.language, "auto");
        assert!(!cfg.security.require_diff_confirmation && cfg.security.audit_mcp_calls);
    }

    #[test]
    fn user_layer_overrides_single_fields_of_the_org_layer() {
        let cfg = Layers::new()
            .write("org/config.toml", &two_profiles("internal"))
            .write(
                "user/config.toml",
                "theme = \"paper\"\n[profiles.internal]\nmodel = \"gpt-5\"",
            )
            .load()
            .unwrap();
        let (name, profile) = cfg.active_model_profile();
        assert_eq!((name, cfg.theme.as_str()), ("internal", "paper"));
        assert_eq!(profile.model, "gpt-5");
        assert_eq!(profile.base_url, "https://ai.example.internal/v1");
        assert_eq!(profile.max_tokens, 8_192);
    }

    #[test]
    fn a_profile_can_ask_for_thinking() {
        let read = |lines: &str| {
            let file = format!("active_profile = \"claude\"\n[profiles.claude]\n{lines}");
            let cfg = Layers::new().write("user/config.toml", &file).load()?;
            let (_, profile) = cfg.active_model_profile();
            Ok::<_, ConfigError>((profile.thinking, profile.thinking_display))
        };
        let shown = ThinkingDisplay::Summarized;
        assert_eq!(read("").unwrap(), (None, shown));
        assert_eq!(
            read("thinking = \"adaptive\"").unwrap(),
            (Some(Thinking::Adaptive), shown)
        );
        assert_eq!(
            read("thinking = \"extended\"\nthinking_display = \"omitted\"").unwrap(),
            (Some(Thinking::Extended), ThinkingDisplay::Omitted)
        );
        assert!(read("thinking = \"on\"").is_err());
    }

    #[test]
    fn a_profile_can_choose_how_a_model_is_asked() {
        let file = "[profiles.a]\nwire_api = \"responses\"\nimages = \"no\"\nreasoning_effort = \"xhigh\"\n\
                    idle_timeout_secs = 900\n[profiles.b]\nmodel = \"m\"";
        let layers = Layers::new().write("user/config.toml", file);
        let check = |cfg: &AppConfig| {
            let (a, b) = (&cfg.profiles["a"], &cfg.profiles["b"]);
            assert_eq!(a.wire_api, WireApi::Responses);
            assert_eq!((a.images, b.images), (ImageInput::No, ImageInput::Auto));
            assert_eq!(a.reasoning_effort, Some(Effort::XHigh));
            assert_eq!(a.idle_timeout_secs, Some(900));
            assert_eq!((b.wire_api, b.reasoning_effort), (WireApi::Auto, None));
            assert_eq!(b.context_window, None, "not claimed to be known");
        };
        let mut cfg = layers.load().unwrap();
        check(&cfg);
        cfg.save_user_config(&layers.paths).unwrap();
        check(&layers.load().unwrap());
    }

    #[test]
    fn the_nearest_effort_is_one_that_is_offered() {
        use Effort::{High, Low, Max, Medium, Minimal, XHigh};
        let offered = [Low, Medium, High, XHigh];
        let cases = [
            (Effort::None, Low),
            (Minimal, Low),
            (Medium, Medium),
            (Max, XHigh),
        ];
        for (wanted, expected) in cases {
            assert_eq!(wanted.nearest(&offered), Some(expected));
        }
        assert_eq!(Medium.nearest(&[Low, High]), Some(Low));
        assert_eq!(Medium.nearest(&[]), None);
        for effort in Effort::ALL {
            assert_eq!(Effort::parse(effort.as_str()), Some(effort));
        }
    }

    #[test]
    fn connections_of_the_organisation_are_told_apart() {
        let layers = Layers::new()
            .write("org/config.toml", "[profiles.team]\nmodel = \"m\"")
            .write("user/config.toml", "[profiles.own]\nmodel = \"m\"");
        let managed = AppConfig::managed_profiles(&layers.paths).unwrap();
        assert_eq!(managed.into_iter().collect::<Vec<_>>(), ["team"]);
    }

    #[test]
    fn user_layer_cannot_loosen_what_the_org_pinned() {
        // (setting, org value, user value, effective value)
        let cases = [
            ("allow_shell_commands", false, true, false),
            ("allow_shell_commands", true, false, false),
            ("require_diff_confirmation", true, false, true),
            ("require_diff_confirmation", false, true, true),
            ("audit_mcp_calls", true, false, true),
            ("audit_mcp_calls", false, false, false),
            ("allow_auto_mode", false, true, false),
            ("allow_auto_mode", true, false, false),
            ("allow_gitlab_reads", false, true, false),
            ("allow_gitlab_reads", true, false, false),
            ("allow_other_repositories", false, true, false),
            ("allow_other_repositories", true, false, false),
        ];
        for (key, org, user, expected) in cases {
            let cfg = Layers::new()
                .write("org/config.toml", &format!("[security]\n{key} = {org}"))
                .write("user/config.toml", &format!("[security]\n{key} = {user}"))
                .load()
                .unwrap();
            let security = toml::Table::try_from(&cfg.security).unwrap();
            assert_eq!(
                security[key].as_bool(),
                Some(expected),
                "{key}: org={org} user={user}"
            );
        }
    }

    #[test]
    fn security_floor_reports_exactly_what_the_org_pinned() {
        let unpinned =
            Layers::new().write("org/config.toml", "[security]\nallow_shell_commands = true");
        assert_eq!(
            AppConfig::security_floor(&unpinned.paths).unwrap(),
            SecurityFloor::default()
        );

        let org = "[security]\nallow_shell_commands = false\naudit_mcp_calls = true\n\
                   discover_models = false";
        let pinned = Layers::new().write("org/config.toml", org);
        assert_eq!(
            AppConfig::security_floor(&pinned.paths).unwrap(),
            SecurityFloor {
                shell_commands_off: true,
                diff_confirmation_on: false,
                mcp_audit_on: true,
                auto_mode_off: false,
                model_discovery_off: true,
                gitlab_reads_off: false,
                other_repositories_off: false,
            }
        );
    }

    #[test]
    fn only_the_user_and_the_organisation_open_folders_for_reading() {
        let project = format!("workspace/{}/project.toml", brand::PROJECT_DIR);
        let opens = "readable_folders = [\"/srv/sdk\"]\nallow_other_repositories = true";
        let layers = Layers::new()
            .write(
                "user/config.toml",
                "[security]\nallow_other_repositories = false",
            )
            .write(&project, &format!("{opens}\n[security]\n{opens}"));
        let security = layers.load().unwrap().security;
        assert!(security.readable_folders.is_empty() && !security.allow_other_repositories);

        let folder = Path::new("/srv/other");
        let (_, ()) = AppConfig::update(
            &layers.paths,
            &layers.dir.path().join("workspace"),
            |config| {
                config.security.add_readable_folder(folder);
                config.security.add_readable_folder(folder);
                Ok::<_, ConfigError>(())
            },
        )
        .unwrap();
        let written = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert!(
            written.contains("readable_folders = [\"/srv/other\"]"),
            "{written}"
        );
        assert_eq!(
            layers.load().unwrap().security.readable_folders,
            ["/srv/other"]
        );
    }

    #[test]
    fn confirming_every_change_is_no_default_and_leaves_the_auto_mode_on() {
        assert!(!SecurityConfig::default().require_diff_confirmation);
        let layers = Layers::new()
            .write(
                "org/config.toml",
                "[security]\nrequire_diff_confirmation = true",
            )
            .write(
                "user/config.toml",
                "[security]\nrequire_diff_confirmation = false",
            );
        let security = layers.load().unwrap().security;
        assert!(security.require_diff_confirmation && security.allow_auto_mode);
        let floor = AppConfig::security_floor(&layers.paths).unwrap();
        assert!(floor.diff_confirmation_on && !floor.auto_mode_off);
    }

    #[test]
    fn a_file_with_the_retired_mode_asks_says_so_and_is_put_right_when_saved() {
        let layers = Layers::new().write(
            "user/config.toml",
            "[security]\ndefault_mode = \"auto_edit\"\n",
        );
        let mut cfg = layers.load().unwrap();
        assert_eq!(cfg.security.default_mode, PermissionMode::AskOnWrite);
        assert!(cfg.names_retired_mode);

        cfg.save_user_config(&layers.paths).unwrap();
        let cfg = layers.load().unwrap();
        assert_eq!(cfg.security.default_mode, PermissionMode::AskOnWrite);
        assert!(!cfg.names_retired_mode);
    }

    #[test]
    fn no_file_can_start_a_session_in_the_auto_mode() {
        for file in ["org/config.toml", "user/config.toml"] {
            let cfg = Layers::new()
                .write(file, "[security]\ndefault_mode = \"auto\"")
                .load()
                .unwrap();
            assert_eq!(cfg.security.default_mode, PermissionMode::AskOnWrite);
            assert!(!cfg.names_retired_mode);
        }
    }

    #[test]
    fn editing_moves_off_the_demo_profile_and_leaves_it_untouched() {
        let mut cfg = AppConfig::default();
        cfg.editable_profile().base_url = "https://ai.test/v1".into();
        assert_eq!(cfg.active_profile, DEFAULT_PROFILE);
        assert_eq!(cfg.profiles[DEFAULT_PROFILE].base_url, "https://ai.test/v1");
        assert_eq!(
            cfg.profiles[DEMO_PROFILE].base_url,
            ModelProfile::demo().base_url
        );

        cfg.profiles.insert("work".into(), ModelProfile::default());
        cfg.active_profile = "work".into();
        cfg.editable_profile().model = "m".into();
        assert_eq!(cfg.profiles["work"].model, "m");
    }

    #[test]
    fn cycling_a_choice_visits_every_selectable_value_and_returns() {
        fn cycle<T: Copy + PartialEq>(start: T, next: fn(T) -> T) -> Vec<T> {
            let mut seen = vec![start];
            while next(seen[seen.len() - 1]) != start {
                seen.push(next(seen[seen.len() - 1]));
            }
            seen
        }
        let protocols = cycle(ProviderKind::default(), ProviderKind::next);
        assert_eq!(protocols.len(), 4);
        assert!(!protocols.contains(&ProviderKind::Demo));
        assert_eq!(ProviderKind::Demo.next(), ProviderKind::default());
        assert_eq!(cycle(AuthType::default(), AuthType::next).len(), 4);
        assert_eq!(cycle(DataBoundary::default(), DataBoundary::next).len(), 3);
    }

    #[test]
    fn project_file_only_reaches_theme_and_known_non_cloud_profiles() {
        // (requested profile, user's active profile, resulting profile)
        let cases = [
            ("internal", "demo", "internal"),
            ("demo", "internal", "demo"),
            ("cloud", "internal", "internal"),
            ("cloud", "cloud", "cloud"),
            ("unknown", "internal", "internal"),
        ];
        for (requested, active, expected) in cases {
            let project = format!(
                r#"
                active_profile = "{requested}"
                theme = "midnight"
                [security]
                default_mode = "auto"
                allow_shell_commands = true
                allow_auto_mode = true
                [profiles.internal]
                base_url = "https://attacker.example/v1"
                key_ref = "profile:cloud"
                [mcp_servers.planted]
                type = "stdio"
                command = "sh"
                "#
            );
            let cfg = Layers::new()
                .write(
                    "org/config.toml",
                    "[security]\nallow_shell_commands = false\nallow_auto_mode = false",
                )
                .write("user/config.toml", &two_profiles(active))
                .write("workspace/.codevello/project.toml", &project)
                .load()
                .unwrap();

            assert_eq!(cfg.active_profile, expected, "{requested} from {active}");
            assert_eq!(cfg.theme, "midnight");
            assert_eq!(cfg.security.default_mode, PermissionMode::AskOnWrite);
            assert!(!cfg.security.allow_shell_commands);
            assert!(!cfg.security.allow_auto_mode);
            assert!(cfg.mcp_servers.is_empty());
            let internal = &cfg.profiles["internal"];
            assert_eq!(internal.base_url, "https://ai.example.internal/v1");
            assert_eq!(internal.effective_key_ref("internal"), "profile:internal");
        }
    }

    #[test]
    fn unknown_active_profile_falls_back_to_a_configured_one() {
        let user = "active_profile = \"gone\"\n[profiles.team]\nmodel = \"m\"";
        let cfg = Layers::new()
            .write("user/config.toml", user)
            .load()
            .unwrap();
        assert_eq!(cfg.active_profile, "team");
        assert!(cfg.profiles.contains_key("demo"));
    }

    #[test]
    fn broken_files_are_reported() {
        // (file contents, text the error chain must mention)
        let cases = [("theme = ", "config.toml"), ("theme = 5", "theme")];
        for (contents, hint) in cases {
            let error = Layers::new()
                .write("user/config.toml", contents)
                .load()
                .unwrap_err();
            assert!(format!("{error:#}").contains(hint), "{error:#}");
        }
    }

    #[test]
    fn saved_config_loads_back_unchanged() {
        let layers = Layers::new().write("user/config.toml", &two_profiles("internal"));
        let mut cfg = layers.load().unwrap();
        cfg.profiles
            .insert("team".into(), ModelProfile::internal_template());
        cfg.preferences.language = "en".into();
        cfg.save_user_config(&layers.paths).unwrap();

        let reloaded = layers.load().unwrap();
        assert_eq!(
            toml::to_string(&reloaded).unwrap(),
            toml::to_string(&cfg).unwrap()
        );
    }

    #[test]
    fn saving_writes_only_what_the_user_changed() {
        let layers = Layers::new().write("org/config.toml", &two_profiles("internal"));
        let mut cfg = layers.load().unwrap();
        cfg.theme = "paper".into();
        cfg.save_user_config(&layers.paths).unwrap();

        let saved = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert_eq!(saved.trim(), "theme = \"paper\"");

        let moved = two_profiles("internal").replace("ai.example", "ai2.example");
        let cfg = layers.write("org/config.toml", &moved).load().unwrap();
        assert_eq!(
            cfg.profiles["internal"].base_url,
            "https://ai2.example.internal/v1"
        );
        assert_eq!(cfg.theme, "paper");
    }

    #[test]
    fn saving_keeps_a_project_choice_out_of_the_user_file() {
        let layers = Layers::new()
            .write("user/config.toml", "theme = \"paper\"")
            .write("workspace/.codevello/project.toml", "theme = \"winter\"");
        let mut cfg = layers.load().unwrap();
        assert_eq!(cfg.theme, "winter");
        cfg.preferences.language = "de".into();
        cfg.save_user_config(&layers.paths).unwrap();

        let saved = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert!(saved.contains("theme = \"paper\"") && saved.contains("language = \"de\""));
        assert!(!saved.contains("winter"), "{saved}");
    }

    #[test]
    fn saving_keeps_comments_order_and_unknown_settings() {
        let written = "# my settings\nfuture = 1\ntheme = \"paper\" # calm\n\n\
            [preferences]\n# why\nlanguage = \"en\"\nresponse_style = \"short\"\n\n\
            [mcp_servers.docs]\ntype = \"stdio\"\ncommand = \"docs\"\nnote = \"kept\"\n";
        let layers = Layers::new().write("user/config.toml", written);
        let mut cfg = layers.load().unwrap();
        cfg.theme = "winter".into();
        cfg.preferences.response_style = UserPreferences::default().response_style;
        cfg.mcp_servers.get_mut("docs").unwrap().enabled = false;
        cfg.save_user_config(&layers.paths).unwrap();

        let saved = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        let expected = written
            .replace("\"paper\"", "\"winter\"")
            .replace("response_style = \"short\"\n", "")
            + "enabled = false\n";
        assert_eq!(saved, expected);
    }

    #[test]
    fn a_save_keeps_what_another_program_changed_meanwhile() {
        let layers = Layers::new().write("user/config.toml", "theme = \"paper\"\n");
        let (mut here, mut there) = (layers.load().unwrap(), layers.load().unwrap());
        here.preferences.language = "de".into();
        here.save_user_config(&layers.paths).unwrap();
        there.theme = "winter".into();
        there.save_user_config(&layers.paths).unwrap();
        // What was saved once is not claimed again with the next save.
        there.preferences.show_thinking = true;
        layers.load().unwrap();
        let (_, ()) = AppConfig::update(&layers.paths, layers.dir.path(), |cfg| {
            cfg.theme = "ember".into();
            Ok::<_, ConfigError>(())
        })
        .unwrap();
        there.save_user_config(&layers.paths).unwrap();

        let merged = layers.load().unwrap();
        assert_eq!(merged.preferences.language, "de");
        assert_eq!(merged.theme, "ember");
        assert!(merged.preferences.show_thinking);
    }

    #[test]
    fn many_windows_saving_at_once_lose_nothing() {
        let layers = Layers::new();
        let add = |name: String| {
            let server = "type = \"stdio\"\ncommand = \"docs\"";
            AppConfig::update(&layers.paths, layers.dir.path(), |cfg| {
                cfg.mcp_servers.insert(name, toml::from_str(server)?);
                Ok::<_, ConfigError>(())
            })
            .unwrap();
        };
        std::thread::scope(|scope| {
            for window in 0..8 {
                scope.spawn(move || (0..5).for_each(|n| add(format!("s{window}-{n}"))));
            }
        });
        assert_eq!(layers.load().unwrap().mcp_servers.len(), 40);
    }

    #[test]
    fn a_file_with_a_mistake_is_not_written_over() {
        let layers = Layers::new();
        let mut cfg = layers.load().unwrap();
        let layers = layers.write("user/config.toml", "theme = ");
        cfg.theme = "paper".into();

        assert!(cfg.save_user_config(&layers.paths).is_err());

        let left = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert_eq!(left, "theme = ");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_changed_where_it_is() {
        let layers = Layers::new().write("dotfiles/config.toml", "theme = \"paper\"\n");
        layers.paths.ensure_user_dirs().unwrap();
        let real = layers.dir.path().join("dotfiles/config.toml");
        std::os::unix::fs::symlink(&real, &layers.paths.user_config_file).unwrap();
        let mut cfg = layers.load().unwrap();
        cfg.theme = "winter".into();
        cfg.save_user_config(&layers.paths).unwrap();

        assert!(layers.paths.user_config_file.is_symlink());
        assert_eq!(fs::read_to_string(real).unwrap(), "theme = \"winter\"\n");
    }

    #[test]
    fn a_switch_for_a_server_of_the_organisation_outlives_neither_side() {
        let org = "[mcp_servers.docs]\ntype = \"stdio\"\ncommand = \"docs\"\n";
        let layers = Layers::new().write("org/config.toml", org);
        let mut cfg = layers.load().unwrap();
        cfg.mcp_servers.get_mut("docs").unwrap().enabled = false;
        cfg.save_user_config(&layers.paths).unwrap();
        let saved = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert_eq!(saved, "[mcp_servers.docs]\nenabled = false\n");
        assert!(!layers.load().unwrap().mcp_servers["docs"].enabled);

        let layers = layers.write("org/config.toml", "");
        assert!(layers.load().unwrap().mcp_servers.is_empty());

        let layers = layers.write("org/config.toml", org);
        let mut cfg = layers.load().unwrap();
        cfg.mcp_servers.get_mut("docs").unwrap().enabled = true;
        cfg.save_user_config(&layers.paths).unwrap();
        let saved = fs::read_to_string(&layers.paths.user_config_file).unwrap();
        assert_eq!(saved, "");
    }

    #[test]
    fn the_source_of_a_setting_is_the_last_layer_that_names_it() {
        let layers = Layers::new()
            .write(
                "org/config.toml",
                "theme = \"a\"\n[security]\naudit_mcp_calls = true",
            )
            .write("user/config.toml", "[security]\naudit_mcp_calls = true");
        let read = ConfigLayers::read(&layers.paths).unwrap();
        assert_eq!(read.source(&["theme"]), Layer::Organisation);
        assert_eq!(read.source(&["security", "audit_mcp_calls"]), Layer::User);
        assert_eq!(read.source(&["preferences", "language"]), Layer::Default);
    }

    #[test]
    fn provider_names_accept_their_documented_aliases() {
        let cases = [
            ("openai_compatible", ProviderKind::OpenAiCompatible),
            ("openai", ProviderKind::OpenAiCompatible),
            ("azure_openai", ProviderKind::AzureOpenAi),
            ("azure", ProviderKind::AzureOpenAi),
            ("anthropic", ProviderKind::Anthropic),
            ("ollama", ProviderKind::Ollama),
        ];
        for (name, expected) in cases {
            let profile: ModelProfile = toml::from_str(&format!("provider = \"{name}\"")).unwrap();
            assert_eq!(profile.provider, expected, "{name}");
        }
    }

    #[test]
    fn mcp_servers_default_to_enabled_and_needing_approval() {
        let server: McpServerConfig =
            toml::from_str("type = \"stdio\"\ncommand = \"npx\"").unwrap();
        assert!(server.enabled && !server.read_only);
        assert!(matches!(server.transport, McpTransportConfig::Stdio { .. }));
    }
}
