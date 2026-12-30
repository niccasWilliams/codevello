//! The settings dialog: its fields, inline editing, and how each change is applied and saved.

use crate::app::{add_missing, App};
use crate::modal::{digit_index, navigate, Modal};
use codevello_agent::facts_by_name;
use codevello_core::{
    knowledge, same_origin, AppConfig, AuthType, ImageInput, ModelProfile, PolicyEngine,
    SecurityFloor, ThemeRegistry, WireApi, DEFAULT_PROFILE,
};
use crossterm::event::KeyCode;

const MAX_IMPORTED_MODELS: usize = 20;
const IMAGE_INPUTS: [ImageInput; 3] = [ImageInput::Auto, ImageInput::Yes, ImageInput::No];
const WIRE_APIS: [WireApi; 3] = [WireApi::Auto, WireApi::Chat, WireApi::Responses];
const TOKEN_PARAMETERS: [Option<bool>; 3] = [None, Some(true), Some(false)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Connection,
    Appearance,
    Security,
    Preferences,
}

impl Tab {
    pub const ALL: [Self; 4] = [
        Self::Connection,
        Self::Appearance,
        Self::Security,
        Self::Preferences,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Connection => "1 Connection",
            Self::Appearance => "2 Appearance",
            Self::Security => "3 Security",
            Self::Preferences => "4 Preferences",
        }
    }

    /// The tab a key switches to, if it is one of the tab keys.
    fn target(self, code: KeyCode) -> Option<Self> {
        let offset = match code {
            KeyCode::Tab | KeyCode::Right => 1,
            KeyCode::BackTab | KeyCode::Left => Self::ALL.len() - 1,
            KeyCode::Char(c) => return Self::ALL.get(digit_index(c)?).copied(),
            _ => return None,
        };
        Some(Self::ALL[(self as usize + offset) % Self::ALL.len()])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    ActiveConnection,
    /// Never listed as a row; only edited inline after pressing `n`.
    NewConnection,
    BaseUrl,
    Model,
    Models,
    ApiKey,
    Provider,
    AuthScheme,
    AuthHeader,
    TokenParameter,
    Route,
    Images,
    Effort,
    Boundary,
    Theme(String),
    Seasonal,
    BrandName,
    BrandBadge,
    DefaultMode,
    ConfirmDiffs,
    AllowShell,
    AuditMcp,
    OtherRepositories,
    ReadableFolders,
    Language,
    ResponseStyle,
    DocsDir,
    ShowThinking,
}

impl Field {
    /// Row label and the help line shown while the row is selected.
    #[rustfmt::skip]
    pub fn text(&self) -> (&'static str, &'static str) {
        match self {
            Self::ActiveConnection => ("Connection", "A connection is one base URL, one API key and any number of models. Enter switches, n adds one."),
            Self::NewConnection => ("New connection", "A short name for the connection, e.g. work or ollama."),
            Self::BaseUrl => ("Base URL", "Endpoint shared by all models of this connection, e.g. https://ai.example.internal/v1."),
            Self::Model => ("Active model", "Model used for new requests. /model switches it at any time."),
            Self::Models => ("Models", "Comma-separated model IDs on this connection. Press t to import them from the endpoint."),
            Self::ApiKey => ("API key", "One key for all models of this connection. Typed masked, stored only in the OS keychain."),
            Self::Provider => ("Protocol", "API protocol of the endpoint: OpenAI-compatible, Azure OpenAI, Anthropic or Ollama."),
            Self::AuthScheme => ("Auth scheme", "How the key is sent: bearer token, api-key header or a custom header."),
            Self::AuthHeader => ("Auth header", "Header name for the api-key and custom schemes. Defaults to api-key."),
            Self::TokenParameter => ("Token parameter", "Auto detects models that need max_completion_tokens and recovers from HTTP 400."),
            Self::Images => ("Images", "Whether the model sees images. Auto goes by the endpoint, the name of the model and earlier refusals."),
            Self::Route => ("Request format", "Auto finds out whether a model needs /responses or /chat/completions and remembers it."),
            Self::Effort => ("Reasoning effort", "How long the model thinks before it answers. The default leaves it to the model."),
            Self::Boundary => ("Data boundary", "Label in the header that shows where prompts are sent: local, internal or cloud."),
            Self::Theme(_) => ("Theme", "Arrow keys preview a theme. Enter saves it."),
            Self::Seasonal => ("Seasonal effect", "Light snowfall on empty background cells: automatic in December, always or never."),
            Self::BrandName => ("App title", "Custom title in the header. Leave empty for the default."),
            Self::BrandBadge => ("Badge", "Short tag next to the title, e.g. INTERNAL."),
            Self::DefaultMode => ("Default mode", "Mode of this and new sessions. Shift+Tab switches it for the session only."),
            Self::ConfirmDiffs => ("Confirm diffs", "Show and confirm every file change in auto mode too. Off lets auto mode apply them at once."),
            Self::AllowShell => ("Shell commands", "Let the agent propose shell commands. In ask mode each one asks unless allowed for the session."),
            Self::AuditMcp => ("MCP audit log", "Log MCP tool calls (tool, time, status) without tokens or payloads. Applies on restart."),
            Self::OtherRepositories => ("Other repositories", "Let the agent read files outside the project, never change them. It asks once for each repository."),
            Self::ReadableFolders => ("Readable folders", "Folders outside the project that are read without asking, by their full path, separated by semicolons. Empty takes all back."),
            Self::Language => ("Language", "Preferred language for replies, e.g. en or de."),
            Self::ResponseStyle => ("Response style", "Tells the agent how to structure and phrase its replies."),
            Self::DocsDir => ("Knowledge folder", "Folder of Markdown documents on how you work; the agent reads them as @docs/ and keeps them current. Empty unsets it."),
            Self::ShowThinking => ("Show thinking", "Expand the model's reasoning by default. Ctrl+T toggles it."),
        }
    }

    /// Whether the organisation pinned this switch, so a session must not loosen it.
    pub fn is_locked(&self, floor: SecurityFloor) -> bool {
        match self {
            Self::ConfirmDiffs => floor.diff_confirmation_on,
            Self::AllowShell => floor.shell_commands_off,
            Self::AuditMcp => floor.mcp_audit_on,
            Self::OtherRepositories | Self::ReadableFolders => floor.other_repositories_off,
            _ => false,
        }
    }

    /// Advances a connection field that steps through a fixed set of choices.
    fn cycle(&self, profile: &mut ModelProfile) {
        match self {
            Self::Provider => profile.provider = profile.provider.next(),
            Self::AuthScheme => profile.auth_type = profile.auth_type.next(),
            Self::Boundary => profile.data_boundary = profile.data_boundary.next(),
            Self::Images => profile.images = next_in(&IMAGE_INPUTS, &profile.images),
            Self::Route => {
                profile.wire_api = next_in(&WIRE_APIS, &profile.wire_api);
            }
            Self::Effort => {
                let known = facts_by_name(profile, &profile.model).efforts;
                let mut choices = vec![None];
                choices.extend(known.unwrap_or_default().into_iter().map(Some));
                profile.reasoning_effort = next_in(&choices, &profile.reasoning_effort);
            }
            Self::TokenParameter => {
                let current = &profile.use_max_completion_tokens;
                profile.use_max_completion_tokens = next_in(&TOKEN_PARAMETERS, current);
            }
            _ => {}
        }
    }

    /// The text to start editing from; `None` for fields that toggle or cycle instead.
    /// Connection fields move off the demo profile first, so the buffer shows what will be edited.
    fn edit_buffer(&self, config: &mut AppConfig) -> Option<String> {
        Some(match self {
            Self::NewConnection => String::new(),
            Self::ApiKey => {
                config.editable_profile();
                String::new()
            }
            Self::BaseUrl => config.editable_profile().base_url.clone(),
            Self::Model => config.editable_profile().model.clone(),
            Self::Models => model_list(config.editable_profile()),
            Self::AuthHeader => {
                let header = &config.editable_profile().auth_header_name;
                header.clone().unwrap_or_default()
            }
            Self::BrandName => config.branding.display_name.clone().unwrap_or_default(),
            Self::BrandBadge => config.branding.badge.clone().unwrap_or_default(),
            Self::Language => config.preferences.language.clone(),
            Self::ResponseStyle => config.preferences.response_style.clone(),
            Self::DocsDir => config.preferences.docs_dir.clone().unwrap_or_default(),
            Self::ReadableFolders => config.security.readable_folders.join("; "),
            _ => return None,
        })
    }

    /// Writes an edited value into the config; reports whether anything changed.
    fn set_text(&self, config: &mut AppConfig, value: String) -> bool {
        match self {
            Self::BaseUrl => config.editable_profile().base_url = value,
            Self::AuthHeader => config.editable_profile().auth_header_name = non_empty(value),
            Self::BrandName => config.branding.display_name = non_empty(value),
            Self::BrandBadge => config.branding.badge = non_empty(value),
            Self::Language if !value.is_empty() => config.preferences.language = value,
            Self::ResponseStyle if !value.is_empty() => config.preferences.response_style = value,
            Self::Model if !value.is_empty() => {
                let profile = config.editable_profile();
                add_missing(&mut profile.available_models, [value.clone()]);
                profile.model = value;
            }
            Self::Models => {
                let models: Vec<String> = value
                    .split(',')
                    .map(|model| model.trim().to_owned())
                    .filter(|model| !model.is_empty())
                    .collect();
                let Some(first) = models.first() else {
                    return false;
                };
                let profile = config.editable_profile();
                if !models.contains(&profile.model) {
                    profile.model.clone_from(first);
                }
                profile.available_models = models;
            }
            _ => return false,
        }
        true
    }
}

pub(crate) struct InlineEdit {
    pub field: Field,
    pub buffer: String,
}

pub(crate) struct Settings {
    pub tab: Tab,
    pub selected: usize,
    pub show_advanced: bool,
    pub editing: Option<InlineEdit>,
    /// A new address that waits for the key to send there.
    moving_to: Option<String>,
    pub has_api_key: bool,
    /// Whether a connection test is waiting for the endpoint.
    pub testing: bool,
    /// Feedback on the last action: `Ok` confirms it, `Err` explains what went wrong.
    pub status: Option<Result<String, String>>,
    /// Theme to return to when a preview on the Appearance tab is abandoned.
    saved_theme: String,
}

impl Settings {
    pub fn fields(&self, themes: &ThemeRegistry) -> Vec<Field> {
        match self.tab {
            Tab::Connection => {
                let mut fields = vec![
                    Field::ActiveConnection,
                    Field::BaseUrl,
                    Field::Model,
                    Field::Models,
                    Field::ApiKey,
                ];
                if self.show_advanced {
                    fields.extend([
                        Field::Provider,
                        Field::AuthScheme,
                        Field::AuthHeader,
                        Field::TokenParameter,
                        Field::Route,
                        Field::Images,
                        Field::Effort,
                        Field::Boundary,
                    ]);
                }
                fields
            }
            Tab::Appearance => themes
                .list()
                .into_iter()
                .map(|theme| Field::Theme(theme.id.clone()))
                .chain([Field::Seasonal, Field::BrandName, Field::BrandBadge])
                .collect(),
            Tab::Security => vec![
                Field::DefaultMode,
                Field::ConfirmDiffs,
                Field::AllowShell,
                Field::AuditMcp,
                Field::OtherRepositories,
                Field::ReadableFolders,
            ],
            Tab::Preferences => vec![
                Field::Language,
                Field::ResponseStyle,
                Field::DocsDir,
                Field::ShowThinking,
            ],
        }
    }

    fn edit(&mut self, field: Field, buffer: String) {
        self.editing = Some(InlineEdit { field, buffer });
    }
}

impl App {
    pub(crate) fn open_settings(&mut self) {
        self.state.modal = Some(Modal::Settings(self.settings()));
    }

    /// Opens the settings with the API key of the active connection ready to type.
    pub(crate) fn open_login(&mut self) {
        self.state.config.editable_profile();
        let mut settings = self.settings();
        let fields = settings.fields(&self.state.themes);
        settings.selected = fields.iter().position(|f| *f == Field::ApiKey).unwrap_or(0);
        settings.edit(Field::ApiKey, String::new());
        let (name, _) = self.state.config.active_model_profile();
        settings.status = Some(Ok(format!(
            "API key for connection '{name}', shared by all of its models."
        )));
        self.state.modal = Some(Modal::Settings(settings));
    }

    fn settings(&self) -> Settings {
        Settings {
            tab: Tab::Connection,
            selected: 0,
            show_advanced: false,
            editing: None,
            moving_to: None,
            has_api_key: self.api_key().is_some(),
            testing: false,
            status: None,
            saved_theme: self.state.theme.id.clone(),
        }
    }

    pub(crate) async fn settings_key(
        &mut self,
        mut settings: Settings,
        code: KeyCode,
    ) -> Option<Modal> {
        if settings.editing.is_some() {
            self.edit_key(&mut settings, code).await;
        } else if matches!(code, KeyCode::Esc | KeyCode::Char('q')) {
            self.state.theme = self.state.themes.get(&settings.saved_theme);
            return None;
        } else if let Some(tab) = settings.tab.target(code) {
            self.state.theme = self.state.themes.get(&settings.saved_theme);
            settings.tab = tab;
            settings.selected = 0;
            settings.status = None;
        } else {
            self.field_key(&mut settings, code).await;
        }
        Some(Modal::Settings(settings))
    }

    async fn field_key(&mut self, settings: &mut Settings, code: KeyCode) {
        let fields = settings.fields(&self.state.themes);
        let on_connection = settings.tab == Tab::Connection;
        match code {
            KeyCode::Char('n') if on_connection => {
                settings.edit(Field::NewConnection, String::new());
                settings.status = Some(Ok(
                    "Type a name for the new connection, e.g. work or ollama, then press Enter."
                        .to_owned(),
                ));
            }
            KeyCode::Char('e') if on_connection => {
                settings.show_advanced = !settings.show_advanced;
                let last = settings.fields(&self.state.themes).len() - 1;
                settings.selected = settings.selected.min(last);
            }
            KeyCode::Char('t') if on_connection => {
                self.ask_for_models();
                settings.testing = true;
                settings.status = None;
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(field) = fields.get(settings.selected) {
                    self.activate(settings, field).await;
                }
            }
            _ => {
                if navigate(&mut settings.selected, fields.len(), code) {
                    if let Some(Field::Theme(id)) = fields.get(settings.selected) {
                        self.state.theme = self.state.themes.get(id);
                    }
                }
            }
        }
    }

    async fn edit_key(&mut self, settings: &mut Settings, code: KeyCode) {
        let Some(edit) = &mut settings.editing else {
            return;
        };
        match code {
            KeyCode::Char(c) => edit.buffer.push(c),
            KeyCode::Backspace => {
                edit.buffer.pop();
            }
            KeyCode::Esc => {
                settings.editing = None;
                settings.moving_to = None;
                settings.status = Some(Ok("Edit cancelled".to_owned()));
            }
            KeyCode::Enter => {
                if let Some(edit) = settings.editing.take() {
                    let value = edit.buffer.trim().to_owned();
                    self.commit(settings, &edit.field, value).await;
                }
            }
            _ => {}
        }
    }

    async fn commit(&mut self, settings: &mut Settings, field: &Field, value: String) {
        let status = match field {
            Field::BaseUrl if self.leaves_credentials(&value) => {
                self.ask_for_new_key(settings, value)
            }
            Field::ApiKey if settings.moving_to.is_some() => {
                let address = settings.moving_to.take().unwrap_or_default();
                self.move_connection(address, &value)
            }
            Field::ApiKey => self.store_api_key(&value),
            Field::NewConnection => self.add_connection(&value),
            Field::DocsDir => self.set_docs_dir(non_empty(value)).await,
            Field::ReadableFolders => self.set_readable_folders(&value).await,
            _ => {
                if !field.set_text(&mut self.state.config, value) {
                    return;
                }
                if matches!(field, Field::Language | Field::ResponseStyle) {
                    self.reload_context().await;
                }
                self.state.save_config()
            }
        };
        settings.status = Some(status);
        settings.has_api_key = self.api_key().is_some();
    }

    /// Stores the knowledge folder as typed, once it names a folder the agent can use, and
    /// answers with what is in effect now: the folder and how many documents it holds.
    async fn set_docs_dir(&mut self, folder: Option<String>) -> Result<String, String> {
        let root = self.state.workspace_root.clone();
        if let Some(raw) = folder.as_deref() {
            if knowledge::locate(Some(raw), &root).is_none() {
                let hint = "a relative path has to lie inside the workspace";
                return Err(format!("No such folder: {raw} ({hint})"));
            }
        }
        self.state.config.preferences.docs_dir = folder;
        self.reload_context().await;
        let saved = self.state.save_config()?;
        let folder = self.state.config.preferences.docs_dir.as_deref();
        Ok(format!("{saved} · {}", knowledge::describe(folder, &root)))
    }

    /// Opens the folders that are named for reading, and closes those that no longer are.
    async fn set_readable_folders(&mut self, written: &str) -> Result<String, String> {
        let folders = written.split(';').map(str::trim);
        let folders: Vec<String> = folders
            .filter(|folder| !folder.is_empty())
            .map(str::to_owned)
            .collect();
        for folder in &folders {
            PolicyEngine::readable_folder(folder)?;
        }
        self.policy.write().await.set_readable_folders(&folders);
        self.state.config.security.readable_folders = folders;
        self.state.save_config()
    }

    /// Enter on a row: start editing a text field, or toggle, cycle and save anything else.
    async fn activate(&mut self, settings: &mut Settings, field: &Field) {
        if field.is_locked(self.state.floor) {
            let locked = "Set by your organisation; it cannot be changed here.";
            settings.status = Some(Err(locked.to_owned()));
            return;
        }
        let config = &mut self.state.config;
        if let Some(buffer) = field.edit_buffer(config) {
            return settings.edit(field.clone(), buffer);
        }
        match field {
            Field::ActiveConnection => {
                // Make sure there is always a real connection to switch to from the demo.
                let default = config.profiles.entry(DEFAULT_PROFILE.into());
                default.or_insert_with(ModelProfile::internal_template);
                let names: Vec<&String> = config.profiles.keys().collect();
                config.active_profile = next_in(&names, &&config.active_profile).clone();
                settings.has_api_key = self.api_key().is_some();
                settings.testing = false;
                self.forget_models();
            }
            Field::Provider
            | Field::AuthScheme
            | Field::Boundary
            | Field::TokenParameter
            | Field::Route
            | Field::Images
            | Field::Effort => {
                field.cycle(config.editable_profile());
            }
            Field::Theme(id) => {
                self.state.theme = self.state.themes.get(id);
                config.theme.clone_from(id);
                settings.saved_theme.clone_from(id);
            }
            Field::Seasonal => config.seasonal_effect = config.seasonal_effect.next(),
            Field::DefaultMode => {
                let mode = config.security.default_mode.next();
                config.security.default_mode = mode;
                self.set_mode(mode).await;
            }
            Field::ConfirmDiffs => {
                let on = toggle(&mut config.security.require_diff_confirmation);
                self.policy.write().await.set_require_diff_confirmation(on);
            }
            Field::AllowShell => {
                let on = toggle(&mut config.security.allow_shell_commands);
                self.policy.write().await.set_allow_shell_commands(on);
            }
            Field::AuditMcp => {
                toggle(&mut config.security.audit_mcp_calls);
            }
            Field::OtherRepositories => {
                let on = toggle(&mut config.security.allow_other_repositories);
                self.policy.write().await.set_allow_other_repositories(on);
            }
            Field::ShowThinking => {
                self.state.show_thinking = toggle(&mut config.preferences.show_thinking);
            }
            _ => return,
        }
        settings.status = Some(self.state.save_config());
    }

    /// The outcome of a connection test: the endpoint answered with its models, which are
    /// added to the connection that was asked, or it did not.
    pub(crate) fn import_models(
        &mut self,
        connection: &str,
        models: Result<Vec<String>, String>,
    ) -> Result<String, String> {
        let models = models?;
        let found = models.len();
        if let Some(profile) = self.state.config.profiles.get_mut(connection) {
            let imported = models.into_iter().take(MAX_IMPORTED_MODELS);
            add_missing(&mut profile.available_models, imported);
        }
        self.state.save_config()?;
        let models = if found == 1 { "model" } else { "models" };
        Ok(format!(
            "Connected · {found} {models} found. Pick one with /model."
        ))
    }

    /// Whether the active connection has credentials that were given for another address than
    /// `address`.
    fn leaves_credentials(&self, address: &str) -> bool {
        let (name, profile) = self.state.config.active_model_profile();
        if same_origin(&profile.base_url, address) {
            return false;
        }
        // Also a key that is not in use just now. If the store cannot tell, there may be one.
        let stored = self.secrets.get_secret(&profile.effective_key_ref(name));
        let has_key = stored.map_or(profile.auth_type != AuthType::None, |key| key.is_some());
        has_key || !profile.extra_headers.is_empty()
    }

    /// A key given for one address is not sent to another: the new address is taken once the
    /// key for it was typed.
    fn ask_for_new_key(&self, settings: &mut Settings, address: String) -> Result<String, String> {
        if !address.starts_with("http://") && !address.starts_with("https://") {
            return Err("The base URL must start with http:// or https://.".to_owned());
        }
        let (_, profile) = self.state.config.active_model_profile();
        if !profile.extra_headers.is_empty() {
            let names: Vec<&str> = profile.extra_headers.keys().map(String::as_str).collect();
            return Err(format!(
                "Not changed: the values of {} were given for the old address. Add a connection \
                 for the new one with `n`, or remove them from {} first.",
                names.join(", "),
                self.state.paths.user_config_file.display()
            ));
        }
        settings.moving_to = Some(address);
        settings.edit(Field::ApiKey, String::new());
        Ok(
            "The stored key was given for the old address. Type the key for the new one, or \
            leave it empty if it needs none; the stored key is then removed. Esc changes nothing."
                .to_owned(),
        )
    }

    fn move_connection(&mut self, address: String, key: &str) -> Result<String, String> {
        let config = &mut self.state.config;
        let name = config.active_profile.clone();
        let old = config.editable_profile().effective_key_ref(&name);
        let key_ref = config.fresh_key_ref(&name);
        let mut profile = config.editable_profile().clone();
        profile.key_ref = key_ref;
        profile.base_url = address;
        if key.is_empty() {
            profile.auth_type = AuthType::None;
            // Whatever a forgotten connection of this name left there is for another address.
            let removed = self
                .secrets
                .delete_secret(&profile.effective_key_ref(&name));
            removed.map_err(|error| format!("Keychain error: {error}"))?;
        } else {
            if profile.auth_type == AuthType::None {
                profile.auth_type = AuthType::default();
            }
            self.secrets
                .set_secret(&profile.effective_key_ref(&name), key)
                .map_err(|error| format!("Keychain error: {error}"))?;
        }
        config.profiles.insert(name, profile);
        self.state.save_config()?;
        // Last: had saving failed, the old address would still need its key.
        if !self.state.config.uses_key_ref(&old) {
            let removed = self.secrets.delete_secret(&old);
            removed.map_err(|error| format!("The old key could not be removed: {error}"))?;
        }
        Ok("Saved. The key for the old address was removed.".to_owned())
    }

    fn store_api_key(&mut self, key: &str) -> Result<String, String> {
        if key.is_empty() {
            return Ok("Empty key ignored".to_owned());
        }
        self.state.config.editable_profile();
        let (name, profile) = self.state.config.active_model_profile();
        let key_ref = profile.effective_key_ref(name);
        self.secrets
            .set_secret(&key_ref, key)
            .map_err(|e| format!("Keychain error: {e}"))?;
        self.state.save_config()?;
        Ok(format!("API key stored in the OS keychain ({key_ref})"))
    }

    fn add_connection(&mut self, label: &str) -> Result<String, String> {
        let config = &mut self.state.config;
        let name = slug(label);
        if name.is_empty() {
            return Err("Enter a short name for the connection.".to_owned());
        }
        if config.profiles.contains_key(&name) {
            return Err(format!("A connection named '{name}' already exists."));
        }
        let profile = ModelProfile {
            label: label.to_owned(),
            ..ModelProfile::internal_template()
        };
        config.profiles.insert(name.clone(), profile);
        config.active_profile = name;
        self.state.save_config()?;
        Ok(format!(
            "Connection '{label}' added. Set its base URL, models and API key next."
        ))
    }
}

/// The models of a connection as shown and edited in the `Models` field.
pub(crate) fn model_list(profile: &ModelProfile) -> String {
    if profile.available_models.is_empty() {
        profile.model.clone()
    } else {
        profile.available_models.join(", ")
    }
}

/// The entry after `current`, wrapping around; a value outside `all` restarts at the first.
fn next_in<T: Clone + PartialEq>(all: &[T], current: &T) -> T {
    let next = all.iter().position(|v| v == current).map_or(0, |i| i + 1);
    all[next % all.len()].clone()
}

fn toggle(flag: &mut bool) -> bool {
    *flag = !*flag;
    *flag
}

fn non_empty(value: String) -> Option<String> {
    Some(value).filter(|v| !v.is_empty())
}

/// Turns a display name into a config key: lowercase ASCII words joined by dashes.
fn slug(name: &str) -> String {
    let dashed: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '-' | '_' => c,
            _ => '-',
        })
        .collect();
    dashed.trim_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{key, test_app};
    use codevello_core::{Effort, DEMO_PROFILE};

    fn open(app: &App) -> &Settings {
        match &app.state.modal {
            Some(Modal::Settings(settings)) => settings,
            _ => panic!("expected the settings dialog"),
        }
    }

    async fn press(app: &mut App, codes: &[KeyCode]) {
        for code in codes {
            app.on_key(key(*code)).await;
        }
    }

    async fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            app.on_key(key(KeyCode::Char(c))).await;
        }
    }

    #[test]
    fn tab_keys_cycle_and_digits_jump() {
        let tab = Tab::Connection;
        assert_eq!(tab.target(KeyCode::Tab), Some(Tab::Appearance));
        assert_eq!(tab.target(KeyCode::Left), Some(Tab::Preferences));
        assert_eq!(
            Tab::Preferences.target(KeyCode::Right),
            Some(Tab::Connection)
        );
        assert_eq!(tab.target(KeyCode::Char('3')), Some(Tab::Security));
        assert_eq!(tab.target(KeyCode::Char('5')), None);
        assert_eq!(tab.target(KeyCode::Char('n')), None);
    }

    #[test]
    fn slug_keeps_ascii_words_and_drops_the_rest() {
        assert_eq!(slug("Work GPT_2"), "work-gpt_2");
        assert_eq!(slug("  Büro!  "), "b-ro");
        assert_eq!(slug("???"), "");
    }

    #[test]
    fn next_in_wraps_and_restarts_for_unknown_values() {
        assert_eq!(next_in(&[1, 2, 3], &1), 2);
        assert_eq!(next_in(&[1, 2, 3], &3), 1);
        assert_eq!(next_in(&[1, 2, 3], &9), 1);
    }

    #[test]
    fn only_efforts_the_model_knows_can_be_chosen() {
        let mut profile = ModelProfile {
            model: "o3".into(),
            ..ModelProfile::default()
        };
        let mut seen = Vec::new();
        for _ in 0..4 {
            Field::Effort.cycle(&mut profile);
            seen.push(profile.reasoning_effort.map(Effort::as_str));
        }
        assert_eq!(seen, [Some("low"), Some("medium"), Some("high"), None]);

        profile.model = "our-model".into();
        Field::Effort.cycle(&mut profile);
        assert_eq!(profile.reasoning_effort, None);
    }

    #[test]
    fn editing_a_connection_field_leaves_the_demo_profile_untouched() {
        let mut config = AppConfig::default();
        let demo = config.profiles[DEMO_PROFILE].base_url.clone();
        assert!(Field::BaseUrl.set_text(&mut config, "https://ai.test/v1".to_owned()));
        assert_eq!(config.active_profile, DEFAULT_PROFILE);
        assert_eq!(
            config.profiles[DEFAULT_PROFILE].base_url,
            "https://ai.test/v1"
        );
        assert_eq!(config.profiles[DEMO_PROFILE].base_url, demo);
    }

    #[test]
    fn the_model_list_is_parsed_and_keeps_a_valid_active_model() {
        let mut config = AppConfig::default();
        assert!(Field::Models.set_text(&mut config, " a, b,,c ".to_owned()));
        let profile = &config.profiles[DEFAULT_PROFILE];
        assert_eq!(profile.available_models, ["a", "b", "c"]);
        assert_eq!(profile.model, "a");

        assert!(Field::Model.set_text(&mut config, "d".to_owned()));
        assert!(!Field::Models.set_text(&mut config, " , ".to_owned()));
        let profile = &config.profiles[DEFAULT_PROFILE];
        assert_eq!(profile.available_models, ["a", "b", "c", "d"]);
        assert_eq!(profile.model, "d");
    }

    #[tokio::test]
    async fn an_inline_edit_is_applied_and_saved_on_enter() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('4'), KeyCode::Enter]).await;
        let language = app.state.config.preferences.language.clone();
        assert_eq!(open(&app).editing.as_ref().unwrap().buffer, language);

        press(&mut app, &vec![KeyCode::Backspace; language.len()]).await;
        type_text(&mut app, "fr").await;
        press(&mut app, &[KeyCode::Enter]).await;

        assert_eq!(app.state.config.preferences.language, "fr");
        assert!(open(&app).editing.is_none());
        assert_eq!(open(&app).status, Some(Ok("Saved".to_owned())));
        let saved = std::fs::read_to_string(&app.state.paths.user_config_file).unwrap();
        assert!(saved.contains("language = \"fr\""));
    }

    #[tokio::test]
    async fn the_knowledge_folder_is_checked_then_reaches_the_prompt_the_policy_and_mentions() {
        let (mut app, dir) = test_app().await;
        std::fs::create_dir(dir.path().join("handbook")).unwrap();
        std::fs::write(dir.path().join("handbook/git.md"), "# Git\n").unwrap();
        app.run_command("/config").await;
        let field = [
            KeyCode::Char('4'),
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Enter,
        ];
        press(&mut app, &field).await;
        assert_eq!(open(&app).editing.as_ref().unwrap().field, Field::DocsDir);

        type_text(&mut app, "no/such").await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert!(
            matches!(&open(&app).status, Some(Err(e)) if e.starts_with("No such folder: no/such"))
        );
        assert_eq!(app.state.config.preferences.docs_dir, None);

        press(&mut app, &[KeyCode::Enter]).await;
        type_text(&mut app, "handbook").await;
        press(&mut app, &[KeyCode::Enter]).await;
        let status = open(&app).status.clone().unwrap().unwrap();
        assert!(status.starts_with("Saved · ") && status.ends_with("handbook, documents: 1"));
        assert_eq!(
            app.state.config.preferences.docs_dir.as_deref(),
            Some("handbook")
        );
        assert_eq!(app.state.workspace_files[0], "docs/git.md");
        let labels = app
            .state
            .context
            .sources
            .iter()
            .map(|source| source.kind.label());
        assert!(labels
            .into_iter()
            .any(|label| label.starts_with("Knowledge folder")));
        let read = |policy: &codevello_core::PolicyEngine| {
            codevello_tools::read_file(policy, "@docs/git.md", 1, 1).is_ok()
        };
        assert!(read(&*app.policy.read().await));

        press(&mut app, &[KeyCode::Enter]).await;
        press(&mut app, &[KeyCode::Backspace; 8]).await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(open(&app).status, Some(Ok("Saved · not set".to_owned())));
        assert!(!read(&*app.policy.read().await));
        assert!(!app
            .state
            .workspace_files
            .contains(&"docs/git.md".to_owned()));
    }

    #[tokio::test]
    async fn a_new_address_asks_for_its_own_key_and_never_gets_the_old_one() {
        let (mut app, _dir) = test_app().await;
        let profile = ModelProfile {
            base_url: "https://a.test".into(),
            ..ModelProfile::default()
        };
        app.state.config.profiles.insert("team".into(), profile);
        app.state.config.active_profile = "team".into();
        app.secrets
            .set_secret("profile:team", "old-key-0123")
            .unwrap();
        app.run_command("/config").await;
        let retype = |address: &'static str, old: usize| {
            let mut keys = vec![KeyCode::Enter];
            keys.extend(vec![KeyCode::Backspace; old]);
            keys.extend(address.chars().map(KeyCode::Char));
            keys.push(KeyCode::Enter);
            keys
        };
        press(&mut app, &[KeyCode::Down]).await;

        press(&mut app, &retype("https://a.test/v1", 14)).await;
        assert!(open(&app).editing.is_none(), "the same place needs no key");
        assert_eq!(app.api_key().as_deref(), Some("old-key-0123"));

        press(&mut app, &retype("https://b.test/v1", 17)).await;
        assert_eq!(open(&app).editing.as_ref().unwrap().field, Field::ApiKey);
        let url = |app: &App| app.state.config.profiles["team"].base_url.clone();
        assert_eq!(
            url(&app),
            "https://a.test/v1",
            "not before the key is there"
        );
        press(&mut app, &[KeyCode::Esc]).await;
        assert_eq!(url(&app), "https://a.test/v1");
        assert_eq!(app.api_key().as_deref(), Some("old-key-0123"));

        press(&mut app, &retype("https://b.test/v1", 17)).await;
        type_text(&mut app, "new-key-0123").await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(url(&app), "https://b.test/v1");
        assert_eq!(app.api_key().as_deref(), Some("new-key-0123"));
        assert_eq!(app.secrets.get_secret("profile:team").unwrap(), None);

        press(&mut app, &retype("https://c.test/v1", 17)).await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(url(&app), "https://c.test/v1");
        assert_eq!(app.api_key(), None);
        assert_eq!(app.secrets.get_secret("profile:team#2").unwrap(), None);
    }

    #[tokio::test]
    async fn escape_cancels_an_edit_and_keeps_the_dialog_open() {
        let (mut app, _dir) = test_app().await;
        let language = app.state.config.preferences.language.clone();
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('4'), KeyCode::Enter]).await;
        type_text(&mut app, "q1").await;
        press(&mut app, &[KeyCode::Esc]).await;
        assert_eq!(app.state.config.preferences.language, language);
        assert!(open(&app).editing.is_none());

        press(&mut app, &[KeyCode::Char('q')]).await;
        assert!(app.state.modal.is_none());
    }

    #[tokio::test]
    async fn login_stores_the_key_in_the_secret_store_only() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/login").await;
        assert!(!open(&app).has_api_key);
        type_text(&mut app, "sk-test").await;
        press(&mut app, &[KeyCode::Enter]).await;

        assert_eq!(app.api_key().as_deref(), Some("sk-test"));
        assert!(open(&app).has_api_key);
        let saved = std::fs::read_to_string(&app.state.paths.user_config_file).unwrap();
        assert!(!saved.contains("sk-test"));
    }

    #[tokio::test]
    async fn n_adds_a_connection_once() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        for _ in 0..2 {
            press(&mut app, &[KeyCode::Char('n')]).await;
            type_text(&mut app, "Work GPT").await;
            press(&mut app, &[KeyCode::Enter]).await;
        }
        assert_eq!(app.state.config.active_profile, "work-gpt");
        assert_eq!(app.state.config.profiles["work-gpt"].label, "Work GPT");
        assert!(matches!(&open(&app).status, Some(Err(e)) if e.contains("already exists")));
    }

    #[tokio::test]
    async fn the_advanced_section_toggles_and_keeps_the_selection_valid() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('e')]).await;
        press(&mut app, &[KeyCode::Down; 9]).await;
        assert_eq!(open(&app).selected, 9);
        press(&mut app, &[KeyCode::Char('e')]).await;
        assert_eq!(open(&app).selected, 4);
    }

    #[tokio::test]
    async fn a_theme_preview_ends_when_leaving_the_tab_unless_saved() {
        let (mut app, _dir) = test_app().await;
        let original = app.state.theme.id.clone();
        app.run_command("/config").await;
        // Two steps that are guaranteed to end on a theme other than the saved one.
        let original_is_first = app.state.themes.list()[0].id == original;
        let other = if original_is_first {
            KeyCode::Down
        } else {
            KeyCode::Up
        };
        press(&mut app, &[KeyCode::Char('2'), KeyCode::Down, other]).await;
        let previewed = app.state.theme.id.clone();
        assert_ne!(previewed, original);
        press(&mut app, &[KeyCode::Tab]).await;
        assert_eq!(app.state.theme.id, original);

        press(
            &mut app,
            &[
                KeyCode::Char('2'),
                KeyCode::Down,
                other,
                KeyCode::Enter,
                KeyCode::Esc,
            ],
        )
        .await;
        assert_eq!(app.state.theme.id, previewed);
        assert_eq!(app.state.config.theme, previewed);
    }

    #[tokio::test]
    async fn security_changes_reach_the_policy_engine() {
        let (mut app, _dir) = test_app().await;
        let mode = app.state.mode;
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('3'), KeyCode::Enter]).await;
        assert_eq!(app.state.config.security.default_mode, mode.next());
        assert_eq!(app.policy.read().await.mode(), mode.next());

        press(&mut app, &[KeyCode::Down, KeyCode::Char(' ')]).await;
        assert!(app.state.config.security.require_diff_confirmation);
    }

    #[tokio::test]
    async fn readable_folders_are_checked_reach_the_policy_and_are_taken_back() {
        let (mut app, _dir) = test_app().await;
        let other = tempfile::tempdir().unwrap();
        let sdk = other.path().join("sdk");
        std::fs::create_dir_all(&sdk).unwrap();
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('3')]).await;
        press(&mut app, &[KeyCode::Down; 12]).await;
        // The switch above the last field, off and on again.
        press(&mut app, &[KeyCode::Up, KeyCode::Enter]).await;
        assert_eq!(app.policy.read().await.readable_elsewhere(), None);
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(app.policy.read().await.readable_elsewhere(), Some(vec![]));
        press(&mut app, &[KeyCode::Down]).await;
        press(&mut app, &[KeyCode::Enter]).await;
        let editing = open(&app).editing.as_ref().unwrap();
        assert_eq!(editing.field, Field::ReadableFolders);

        type_text(&mut app, "sdk").await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert!(matches!(&open(&app).status, Some(Err(_))));
        let kept = |app: &App| app.state.config.security.readable_folders.join("|");
        assert_eq!(kept(&app), "");

        press(&mut app, &[KeyCode::Enter]).await;
        let written = sdk.to_string_lossy().into_owned();
        type_text(&mut app, &format!("{written}; ")).await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(kept(&app), written);
        let may_read = |app: &App| {
            let policy = app.policy.clone();
            let sdk = sdk.clone();
            async move { policy.read().await.resolve_readable(&sdk).is_ok() }
        };
        assert!(may_read(&app).await);

        press(&mut app, &[KeyCode::Enter]).await;
        press(&mut app, &vec![KeyCode::Backspace; written.chars().count()]).await;
        press(&mut app, &[KeyCode::Enter]).await;
        assert_eq!(kept(&app), "");
        assert!(!may_read(&app).await);
    }

    #[tokio::test]
    async fn a_pinned_switch_cannot_be_loosened_for_the_session() {
        let (mut app, _dir) = test_app().await;
        app.state.floor.shell_commands_off = true;
        app.state.config.security.allow_shell_commands = false;
        app.run_command("/config").await;
        press(
            &mut app,
            &[KeyCode::Char('3'), KeyCode::Down, KeyCode::Down],
        )
        .await;
        press(&mut app, &[KeyCode::Enter]).await;

        assert!(!app.state.config.security.allow_shell_commands);
        assert!(matches!(&open(&app).status, Some(Err(e)) if e.contains("organisation")));
        press(&mut app, &[KeyCode::Up, KeyCode::Enter]).await;
        assert!(
            app.state.config.security.require_diff_confirmation,
            "unpinned ones still toggle"
        );
    }

    #[tokio::test]
    async fn the_connection_test_runs_in_the_background_and_reports_back() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('t')]).await;
        assert!(
            open(&app).testing,
            "the key handler does not wait for the endpoint"
        );
        assert_eq!(open(&app).status, None);

        app.models_answered().await;
        assert!(!open(&app).testing);
        assert!(matches!(&open(&app).status, Some(Ok(m)) if m.starts_with("Connected · 1 model ")));
    }

    #[tokio::test]
    async fn closing_the_settings_abandons_a_running_test() {
        let (mut app, _dir) = test_app().await;
        app.run_command("/config").await;
        press(&mut app, &[KeyCode::Char('t'), KeyCode::Esc]).await;
        assert!(!app.is_asking_for_models());
    }
}
