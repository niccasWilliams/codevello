//! One conversation: its workspace, its policy, its engine and the turn that may be running.

use crate::chats::Files;
use crate::context::Usage;
use crate::discovery::with_listed;
use crate::hub::McpHub;
use crate::messages::Desk;
use crate::options::{choose_again, config_options, offered_efforts, Modes};
use crate::protocol::{ContentBlock, NewSession};
use crate::rpc::{Outbox, RpcError};
use crate::server::{locked, Host};
use crate::transcript::{self, Transcript};
use crate::turn::Channel;
use crate::workbench;
use async_trait::async_trait;
use codevello_agent::{facts_by_name, AgentEngine, Connection, OpenFiles, SavedHistory, Sight};
use codevello_core::{
    knowledge, AppConfig, AuthType, ConfigError, ContextBundle, ContextSourceKind, Effort,
    McpServerConfig, McpTransportConfig, ModelCatalog, ModelProfile, PermissionMode, PolicyEngine,
    SessionClaim, SessionError, SessionRecord, SessionStore,
};
use codevello_llm::{ContextWindow, LlmError, ModelFacts};
use codevello_tools::BackgroundCommands;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};
use tokio::sync::RwLock;

/// How long the editor may take to say what a file holds. It has the text at hand.
const EDITOR_PATIENCE: Duration = Duration::from_secs(5);

pub(crate) struct Session {
    pub id: String,
    pub root: PathBuf,
    pub engine: Arc<tokio::sync::Mutex<AgentEngine>>,
    pub policy: Arc<RwLock<PolicyEngine>>,
    pub transcript: Arc<Transcript>,
    pub mcp: McpHub,
    /// The turn that runs and the messages that wait for it.
    pub desk: Arc<Desk>,
    /// What runs in the background. It ends with the session.
    pub commands: BackgroundCommands,
    /// The files it has changed or asks about, for the other chats.
    pub files: Files,
    /// What the next request carries, as far as it was counted last.
    pub usage: Mutex<Usage>,
    /// The files the system prompt was made from.
    context_files: Mutex<Vec<FileState>>,
    settings: Mutex<Settings>,
    /// How to repeat the last turn, if its request failed.
    failed: Mutex<Option<Work>>,
}

/// The configuration a session works with, and the connection last opened from it.
struct Settings {
    config: AppConfig,
    /// Kept until the profile or its key changes: the provider holds the HTTP connections.
    opened: Option<(ModelProfile, Option<String>, Connection)>,
    /// What the endpoints said about their models, as far as this program knows.
    catalog: ModelCatalog,
}

impl Settings {
    /// What is known about a model: from its endpoint where a connection to it is open.
    fn facts(&self, profile: &ModelProfile, model: &str) -> ModelFacts {
        match &self.opened {
            Some((of, _, connection)) if same_endpoint(of, profile) => connection.facts_of(model),
            _ => facts_by_name(profile, model),
        }
    }
}

/// Whether two profiles differ in nothing but what is chosen per session.
fn same_endpoint(one: &ModelProfile, other: &ModelProfile) -> bool {
    let as_other = ModelProfile {
        model: other.model.clone(),
        available_models: other.available_models.clone(),
        reasoning_effort: other.reasoning_effort,
        ..one.clone()
    };
    as_other == *other
}

/// What a turn is to do.
pub(crate) enum Work {
    Compact,
    Prompt(Arc<[ContentBlock]>),
    /// Go on with the request that failed, from where the conversation stands.
    Resume,
}

/// The files of the editor behind a session.
struct EditorFiles {
    out: Outbox,
    session: String,
}

#[async_trait]
impl OpenFiles for EditorFiles {
    async fn text(&self, path: &Path) -> Option<String> {
        let params = json!({ "sessionId": self.session, "path": path.to_string_lossy() });
        let asked = self.out.request("fs/read_text_file", params);
        let answer = tokio::time::timeout(EDITOR_PATIENCE, asked).await;
        let text = answer.ok().and_then(Result::ok);
        let text = text.and_then(|answer| Some(answer["content"].as_str()?.to_owned()));
        if text.is_none() {
            tracing::warn!("the editor did not say what a file holds, so the saved one counts");
        }
        text
    }
}

/// A saved conversation this process may go on with.
pub(crate) struct Saved {
    pub record: SessionRecord,
    pub claim: SessionClaim,
    history: SavedHistory,
}

impl Saved {
    /// Reserves and reads the conversation `id` of the project at `root`. `before` is where it is
    /// open so far, which has it reserved already and keeps it if this fails.
    pub(crate) fn open(
        store: &SessionStore,
        id: &str,
        root: &Path,
        before: Option<&Transcript>,
    ) -> Result<Self, SessionError> {
        if let Some(before) = before {
            let read = before.hand_over(|| Self::read(store, id, root));
            let ((record, history), claim) = read?;
            return Ok(Self {
                record,
                claim,
                history,
            });
        }
        // What cannot be opened at all is refused without waiting for whoever holds it, and
        // without leaving a lock file for an id that was made up.
        store.load(id, root)?;
        let claim = store.claim(id)?;
        // Read again: until the claim was granted, its last holder may have written.
        let (record, history) = Self::read(store, id, root)?;
        Ok(Self {
            record,
            claim,
            history,
        })
    }

    fn read(
        store: &SessionStore,
        id: &str,
        root: &Path,
    ) -> Result<(SessionRecord, SavedHistory), SessionError> {
        let record = store.load(id, root)?;
        let history = transcript::history(&record);
        let mut history = history.map_err(|error| store.damaged(id, &error))?;
        for image in history.images_mut() {
            // One that is gone is named to the model instead.
            store.restore_image(id, image);
        }
        Ok((record, history))
    }
}

impl Session {
    /// Opens a new session in the directory the editor names. The directory decides what the
    /// file tools can reach, so one that cannot be resolved is refused instead of replaced.
    pub(crate) async fn open(
        host: &Host,
        channel: Channel,
        request: NewSession,
        commands: BackgroundCommands,
    ) -> Result<Self, RpcError> {
        let root = workspace_root(&request.cwd)?;
        let config = load_config(host, &root)?;
        let (profile, connection) = config.active_model_profile();
        let record = SessionRecord {
            id: format!("sess_{}", uuid::Uuid::new_v4().simple()),
            ..SessionRecord::new(
                root.display().to_string(),
                profile.to_owned(),
                connection.model.clone(),
            )
        };
        let servers = &request.mcp_servers;
        let session = Self::assemble(host, channel, root, config, servers, record, None);
        let mut session = session.await;
        session.engine.lock().await.set_background(commands.clone());
        session.commands = commands;
        Ok(session)
    }

    /// Goes on with a saved conversation, under the policy a new session in `root` would
    /// have: nothing that was approved in it is approved now. Also returns whether the
    /// connection it used still exists.
    pub(crate) async fn reopen(
        host: &Host,
        channel: Channel,
        root: PathBuf,
        mut config: AppConfig,
        mcp_servers: &[Value],
        saved: Saved,
        commands: BackgroundCommands,
    ) -> (Self, bool) {
        let Saved {
            record,
            claim,
            history,
        } = saved;
        let connected = choose_again(&mut config, &record.profile, &record.model);
        // Also where the endpoint no longer lists the model: it then says so itself, which is
        // better than an answer from another one.
        let catalog = ModelCatalog::load(&host.paths);
        if let Some(profile) = config.profiles.get_mut(&record.profile) {
            if catalog.has_listed(&record.profile, profile, &record.model) {
                profile.model.clone_from(&record.model);
            }
        }
        let mut session = Self::assemble(
            host,
            channel,
            root,
            config,
            mcp_servers,
            record,
            Some(claim),
        )
        .await;
        let mut engine = session.engine.lock().await;
        engine.set_background(commands.clone());
        engine.restore(history);
        drop(engine);
        session.commands = commands;
        (session, connected)
    }

    async fn assemble(
        host: &Host,
        channel: Channel,
        root: PathBuf,
        config: AppConfig,
        mcp_servers: &[Value],
        record: SessionRecord,
        claim: Option<SessionClaim>,
    ) -> Self {
        let security = &config.security;
        let mut policy = PolicyEngine::new(
            root.clone(),
            transcript::mode(&record, security.default_mode),
            security.allow_shell_commands,
            security.require_diff_confirmation,
        );
        policy.set_allow_auto_mode(security.allow_auto_mode);
        policy.set_allow_server_reads(security.allow_gitlab_reads);
        policy.set_allow_other_repositories(security.allow_other_repositories);
        policy.set_readable_folders(&security.readable_folders);
        policy.set_docs_dir(knowledge::locate(
            config.preferences.docs_dir.as_deref(),
            &root,
        ));
        let policy = Arc::new(RwLock::new(policy));
        let servers = with_editor_servers(&config.mcp_servers, mcp_servers);
        let open_files = channel.features.open_files.then(|| channel.out.clone());
        let audits = security.audit_mcp_calls;
        let mcp = McpHub::open(
            host,
            channel,
            &record.id,
            &root,
            audits,
            policy.clone(),
            servers,
        );
        let mcp = mcp.await;
        let name = root.file_name().map_or_else(
            || "workspace".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let context_files = context_files(host, &root, &config);
        let mut engine = AgentEngine::new(
            config.effective_brand(&host.brand),
            name,
            ContextBundle::load(&root, &host.paths, &config.preferences),
            policy.clone(),
            mcp.manager(),
            host.redactor.clone(),
        );
        if let Some(out) = open_files {
            engine.set_open_files(Arc::new(EditorFiles {
                out,
                session: record.id.clone(),
            }));
        }
        let desk = Desk::new(root.clone());
        engine.set_inbox(desk.clone());
        Self {
            id: record.id.clone(),
            root,
            desk,
            commands: engine.background(),
            engine: Arc::new(tokio::sync::Mutex::new(engine)),
            policy,
            transcript: Transcript::new(host.sessions(), record, claim),
            mcp,
            files: Files::default(),
            usage: Mutex::default(),
            context_files: Mutex::new(context_files),
            settings: Mutex::new(Settings {
                config,
                opened: None,
                catalog: ModelCatalog::load(&host.paths),
            }),
            failed: Mutex::new(None),
        }
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        locked(&self.settings)
    }

    pub(crate) fn config(&self) -> AppConfig {
        self.settings().config.clone()
    }

    /// Changes the configuration in place; a connection opened from the old one is reopened
    /// when its profile is no longer the same.
    pub(crate) fn configure(&self, change: impl FnOnce(&mut AppConfig)) -> AppConfig {
        let mut settings = self.settings();
        change(&mut settings.config);
        settings.config.clone()
    }

    /// Makes the engine read the instructions and rules again, if one of their files or a
    /// setting they depend on has changed since.
    pub(crate) async fn refresh_context(&self, host: &Host, engine: &mut AgentEngine) {
        let (config, root) = (self.config(), self.root.clone());
        let known = locked(&self.context_files).clone();
        let from = host.clone();
        let read = tokio::task::spawn_blocking(move || {
            let files = context_files(&from, &root, &config);
            let changed = files != known;
            changed.then(|| {
                let context = ContextBundle::load(&root, &from.paths, &config.preferences);
                (files, context)
            })
        });
        if let Ok(Some((files, context))) = read.await {
            engine.update_context(context);
            *locked(&self.context_files) = files;
        }
        let known = workbench::standing(host, &self.root).await;
        engine.set_context_source(ContextSourceKind::Repository, known.as_deref());
        // Together with the system prompt, which tells the model what is in the folder.
        let docs = self.config().preferences.docs_dir;
        let docs = knowledge::locate(docs.as_deref(), &self.root);
        self.policy.write().await.set_docs_dir(docs);
    }

    /// Takes over the folders outside the project that `saved` opens for reading.
    pub(crate) async fn set_readable_folders(&self, saved: &AppConfig) {
        let folders = &saved.security.readable_folders;
        self.configure(|config| config.security.readable_folders.clone_from(folders));
        self.policy.write().await.set_readable_folders(folders);
    }

    /// Has the next turn read the instructions and rules again.
    pub(crate) fn outdate_context(&self) {
        locked(&self.context_files).clear();
    }

    pub(crate) async fn mode(&self) -> PermissionMode {
        self.policy.read().await.mode()
    }

    pub(crate) async fn modes(&self) -> Modes {
        let policy = self.policy.read().await;
        Modes {
            current: policy.mode(),
            auto: policy.auto_mode_problem().is_none(),
        }
    }

    pub(crate) fn set_catalog(&self, catalog: ModelCatalog) {
        self.settings().catalog = catalog;
    }

    /// The configuration with every model that can be chosen.
    pub(crate) fn offered(&self) -> AppConfig {
        let settings = self.settings();
        with_listed(&settings.config, &settings.catalog)
    }

    /// The complete list of options with their current values.
    pub(crate) async fn options(&self) -> Value {
        let modes = self.modes().await;
        let settings = self.settings();
        let facts = |_: &str, profile: &ModelProfile, model: &str| settings.facts(profile, model);
        let offered = with_listed(&settings.config, &settings.catalog);
        config_options(&offered, modes, &settings.catalog, facts)
    }

    /// The efforts the model in use can be asked for.
    pub(crate) fn efforts(&self) -> Vec<Effort> {
        let settings = self.settings();
        let (_, profile) = settings.config.active_model_profile();
        offered_efforts(profile, settings.facts(profile, &profile.model))
    }

    /// The context window of the model in use, as far as it is known.
    pub(crate) fn window(&self) -> ContextWindow {
        let settings = self.settings();
        let (_, profile) = settings.config.active_model_profile();
        settings.facts(profile, &profile.model).window
    }

    /// The model that answers next, and whether images reach it.
    pub(crate) fn sight(&self) -> Sight {
        let settings = self.settings();
        let (_, profile) = settings.config.active_model_profile();
        let facts = settings.facts(profile, &profile.model);
        Sight {
            model: profile.model.clone(),
            sees: facts.images != Some(false),
        }
    }

    /// The connection of the active profile, opened once and kept while profile and key
    /// stay the same.
    pub(crate) async fn connection(&self, host: &Host) -> Result<Connection, LlmError> {
        let (name, profile) = {
            let settings = self.settings();
            let (name, profile) = settings.config.active_model_profile();
            (name.to_owned(), profile.clone())
        };
        let key = host.stored_key(&name, &profile).await;
        let mut settings = self.settings();
        let opened = settings.opened.as_ref();
        if let Some((.., connection)) =
            opened.filter(|(of, with, _)| *of == profile && *with == key)
        {
            return Ok(connection.clone());
        }
        let connection = (host.connect)(&profile, key.clone(), host.redactor.clone())?;
        settings.opened = Some((profile, key, connection.clone()));
        Ok(connection)
    }

    /// Remembers how a turn that failed can be repeated.
    pub(crate) fn failed_at(&self, work: Work) {
        *locked(&self.failed) = Some(work);
    }

    /// What repeats the failed turn. It can be had once: whatever comes next is another turn.
    pub(crate) fn take_failed(&self) -> Option<Work> {
        locked(&self.failed).take()
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.desk.is_busy()
    }

    /// Stops the running turn, if there is one. What waits behind it is not sent.
    pub(crate) fn cancel(&self) {
        self.desk.cancel();
    }

    /// Ends the session: its turn, its MCP servers and everything it left running.
    pub(crate) fn close(&self) {
        self.cancel();
        self.commands.close();
        self.mcp.close();
    }
}

impl Host {
    pub(crate) fn sessions(&self) -> SessionStore {
        SessionStore::new(self.paths.sessions_dir.clone(), self.redactor.clone())
    }

    /// The stored API key of `profile`, if it uses one. Read off the runtime's threads: a
    /// credential store may wait for the user to unlock it.
    pub(crate) async fn stored_key(&self, name: &str, profile: &ModelProfile) -> Option<String> {
        if profile.auth_type == AuthType::None {
            return None;
        }
        let (secrets, key_ref) = (self.secrets.clone(), profile.effective_key_ref(name));
        let read = tokio::task::spawn_blocking(move || secrets.get_secret(&key_ref));
        read.await.ok()?.ok().flatten()
    }
}

/// The directory a session works in. Fails rather than falling back: the agent must never
/// work in a directory other than the one the editor named.
pub(crate) fn workspace_root(cwd: &str) -> Result<PathBuf, RpcError> {
    let named = Path::new(cwd);
    if !named.is_absolute() {
        return Err(RpcError::invalid_params("`cwd` must be an absolute path"));
    }
    let root = dunce::canonicalize(named)
        .map_err(|error| RpcError::invalid_params(format!("cannot open `cwd` {cwd}: {error}")))?;
    if root.is_dir() {
        Ok(root)
    } else {
        Err(RpcError::invalid_params(format!(
            "`cwd` {cwd} is not a directory"
        )))
    }
}

pub(crate) fn load_config(host: &Host, root: &Path) -> Result<AppConfig, RpcError> {
    AppConfig::load(&host.paths, root).map_err(|error| config_error(host, &error))
}

/// Why the configuration cannot be read or written, for the user. The offending line is not
/// quoted, as the parser would: it may hold a key.
pub(crate) fn config_error(host: &Host, error: &ConfigError) -> RpcError {
    let ConfigError::Parse { path, error } = error else {
        let why = host.redactor.redact(&error.to_string());
        return RpcError::failed(format!("The configuration cannot be used: {why}"))
            .with("reason", "config".into());
    };
    let written = std::fs::read_to_string(path).unwrap_or_default();
    let start = error.span().map_or(0, |span| span.start);
    let before = written.bytes().take(start);
    let line = before.filter(|byte| *byte == b'\n').count() + 1;
    RpcError::failed(format!(
        "There is a mistake in the configuration file {}, line {line}.",
        path.display()
    ))
    .with("reason", "config_invalid".into())
    .with("path", path.to_string_lossy().into())
    .with("line", line.into())
}

/// A file as it was when it was last read: when it was written and how long it is.
type FileState = (PathBuf, Option<(SystemTime, u64)>);

fn context_files(host: &Host, root: &Path, config: &AppConfig) -> Vec<FileState> {
    let files = ContextBundle::files(root, &host.paths, &config.preferences).into_iter();
    let state = |path: &Path| {
        let found = std::fs::metadata(path).ok()?;
        Some((found.modified().ok()?, found.len()))
    };
    files.map(|path| (path.clone(), state(&path))).collect()
}

/// The configured servers and those the editor passes along. A configured server keeps its
/// name: the editor cannot replace one, and none of its own counts as read-only, so every
/// writing call of theirs asks. The flag tells which are the editor's.
fn with_editor_servers(
    configured: &BTreeMap<String, McpServerConfig>,
    editor: &[Value],
) -> BTreeMap<String, (McpServerConfig, bool)> {
    let own = configured.iter();
    let mut servers: BTreeMap<_, _> = own
        .map(|(name, config)| (name.clone(), (config.clone(), false)))
        .collect();
    for server in editor {
        let Some((name, transport)) = editor_server(server) else {
            tracing::warn!("an MCP server passed by the editor is not one this agent can use");
            continue;
        };
        if servers.contains_key(&name) {
            tracing::warn!(
                server = name,
                "configured MCP server kept over the editor's"
            );
            continue;
        }
        let server = McpServerConfig {
            enabled: true,
            description: String::new(),
            read_only: false,
            transport,
        };
        servers.insert(name, (server, true));
    }
    servers
}

/// One server from `session/new`: over stdio, or over HTTP when it says so. The retired
/// SSE transport is not advertised and not read.
fn editor_server(server: &Value) -> Option<(String, McpTransportConfig)> {
    let text = |field: &str| Some(server.get(field)?.as_str()?.to_owned());
    let pairs = |field: &str| -> BTreeMap<String, String> {
        let list = server.get(field).and_then(Value::as_array);
        let pairs = list.into_iter().flatten().filter_map(|pair| {
            Some((
                pair.get("name")?.as_str()?.to_owned(),
                pair.get("value")?.as_str()?.to_owned(),
            ))
        });
        pairs.collect()
    };
    let transport = match server.get("type").and_then(Value::as_str) {
        None | Some("stdio") => {
            let args = server.get("args").and_then(Value::as_array);
            let args = args.into_iter().flatten().filter_map(Value::as_str);
            McpTransportConfig::Stdio {
                command: text("command")?,
                args: args.map(str::to_owned).collect(),
                env: pairs("env"),
            }
        }
        Some("http") => McpTransportConfig::StreamableHttp {
            url: text("url")?,
            headers: pairs("headers"),
            allow_insecure_http: false,
            oauth: None,
        },
        Some(_) => return None,
    };
    Some((text("name")?, transport))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_needs_an_absolute_directory_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.txt");
        std::fs::write(&file, "").unwrap();

        assert!(workspace_root(&dir.path().to_string_lossy()).is_ok());
        for refused in [
            "relative/dir",
            "",
            &file.to_string_lossy(),
            "/no/such/dir/anywhere",
        ] {
            assert!(workspace_root(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn editor_servers_are_added_but_never_replace_a_configured_one() {
        let configured: McpServerConfig = serde_json::from_value(json!({
            "type": "stdio", "command": "configured", "read_only": true,
        }))
        .unwrap();
        let configured = BTreeMap::from([("docs".to_owned(), configured)]);
        let editor = [
            json!({ "name": "docs", "command": "replaced", "args": [], "env": [] }),
            json!({
                "name": "files", "command": "/bin/server", "args": ["--stdio"],
                "env": [{ "name": "MODE", "value": "ro" }],
            }),
            json!({ "type": "http", "name": "web", "url": "https://mcp.example/mcp",
                "headers": [{ "name": "x-team", "value": "a" }] }),
            json!({ "type": "sse", "name": "old", "url": "https://mcp.example/sse" }),
            json!({ "name": "broken" }),
        ];

        let servers = with_editor_servers(&configured, &editor);

        let names: Vec<&str> = servers.keys().map(String::as_str).collect();
        assert_eq!(names, ["docs", "files", "web"]);
        assert!(servers["docs"].0.read_only && !servers["files"].0.read_only);
        assert!(!servers["docs"].1 && servers["files"].1);
        let McpTransportConfig::Stdio { command, args, env } = &servers["files"].0.transport else {
            panic!("expected a stdio server");
        };
        assert_eq!(
            (command.as_str(), args.as_slice()),
            ("/bin/server", ["--stdio".to_owned()].as_slice())
        );
        assert_eq!(env["MODE"], "ro");
        let McpTransportConfig::StreamableHttp { url, headers, .. } = &servers["web"].0.transport
        else {
            panic!("expected an HTTP server");
        };
        assert_eq!(
            (url.as_str(), headers["x-team"].as_str()),
            ("https://mcp.example/mcp", "a")
        );
    }
}
