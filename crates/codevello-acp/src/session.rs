//! One conversation: its workspace, its policy, its engine and the turn that may be running.

use crate::options::{choose_again, config_options, offered_efforts};
use crate::protocol::NewSession;
use crate::rpc::{Id, RpcError};
use crate::server::Host;
use crate::transcript::{self, Transcript};
use codevello_agent::{facts_by_name, AgentEngine, Connection, SavedHistory};
use codevello_core::{
    knowledge, AppConfig, AuthType, ContextBundle, Effort, McpServerConfig, McpTransportConfig,
    ModelProfile, PermissionMode, PolicyEngine, SessionClaim, SessionError, SessionRecord,
    SessionStore,
};
use codevello_llm::{ContextWindow, LlmError, ModelFacts};
use codevello_mcp::{AuditLogger, McpManager, StdioDirs};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{Notify, RwLock};

/// Where local MCP servers start, below the user's configuration directory.
const MCP_START_DIR: &str = "mcp";

pub(crate) struct Session {
    pub id: String,
    pub root: PathBuf,
    pub engine: Arc<tokio::sync::Mutex<AgentEngine>>,
    pub policy: Arc<RwLock<PolicyEngine>>,
    pub transcript: Arc<Transcript>,
    settings: Mutex<Settings>,
    turn: Mutex<Option<RunningTurn>>,
}

/// The configuration a session works with, and the connection last opened from it.
struct Settings {
    config: AppConfig,
    /// Kept until the profile or its key changes: the provider holds the HTTP connections.
    opened: Option<(ModelProfile, Option<String>, Connection)>,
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

struct RunningTurn {
    request: Id,
    stop: Arc<Notify>,
}

/// A saved conversation this process may go on with.
pub(crate) struct Saved {
    pub record: SessionRecord,
    pub claim: SessionClaim,
    history: SavedHistory,
}

impl Saved {
    /// Reserves and reads the conversation `id` of the project at `root`.
    pub(crate) fn open(store: &SessionStore, id: &str, root: &Path) -> Result<Self, SessionError> {
        // What cannot be opened at all is refused without waiting for whoever holds it, and
        // without leaving a lock file for an id that was made up.
        store.load(id, root)?;
        let claim = store.claim(id)?;
        // Read again: until the claim was granted, its last holder may have written.
        let record = store.load(id, root)?;
        let history = transcript::history(&record).map_err(|error| store.damaged(id, &error))?;
        Ok(Self {
            record,
            claim,
            history,
        })
    }
}

impl Session {
    /// Opens a new session in the directory the editor names. The directory decides what the
    /// file tools can reach, so one that cannot be resolved is refused instead of replaced.
    pub(crate) async fn open(host: &Host, request: NewSession) -> Result<Self, RpcError> {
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
        let session = Self::assemble(host, root, config, &request.mcp_servers, record, None);
        Ok(session.await)
    }

    /// Goes on with a saved conversation, under the policy a new session in `root` would
    /// have: nothing that was approved in it is approved now. Also returns whether the
    /// connection it used still exists.
    pub(crate) async fn reopen(
        host: &Host,
        root: PathBuf,
        mcp_servers: &[Value],
        saved: Saved,
    ) -> Result<(Self, bool), RpcError> {
        let mut config = load_config(host, &root)?;
        let Saved {
            record,
            claim,
            history,
        } = saved;
        let connected = choose_again(&mut config, &record.profile, &record.model);
        let session = Self::assemble(host, root, config, mcp_servers, record, Some(claim)).await;
        session.engine.lock().await.restore(history);
        Ok((session, connected))
    }

    async fn assemble(
        host: &Host,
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
        policy.set_docs_dir(knowledge::locate(
            config.preferences.docs_dir.as_deref(),
            &root,
        ));
        let policy = Arc::new(RwLock::new(policy));
        let mcp = connect_mcp(host, &config, mcp_servers, &root).await;
        let name = root.file_name().map_or_else(
            || "workspace".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let engine = AgentEngine::new(
            config.effective_brand(&host.brand),
            name,
            ContextBundle::load(&root, &host.paths, &config.preferences),
            policy.clone(),
            Arc::new(RwLock::new(mcp)),
            host.redactor.clone(),
        );
        Self {
            id: record.id.clone(),
            root,
            engine: Arc::new(tokio::sync::Mutex::new(engine)),
            policy,
            transcript: Transcript::new(host.sessions(), record, claim),
            settings: Mutex::new(Settings {
                config,
                opened: None,
            }),
            turn: Mutex::new(None),
        }
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn turn(&self) -> MutexGuard<'_, Option<RunningTurn>> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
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

    pub(crate) async fn mode(&self) -> PermissionMode {
        self.policy.read().await.mode()
    }

    /// The complete list of options with their current values.
    pub(crate) async fn options(&self) -> Value {
        let mode = self.mode().await;
        let settings = self.settings();
        let facts = |_: &str, profile: &ModelProfile, model: &str| settings.facts(profile, model);
        config_options(&settings.config, mode, facts)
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

    /// Records the turn answering `request` and returns what stops it; `None` while
    /// another one is running.
    pub(crate) fn begin_turn(&self, request: Id) -> Option<Arc<Notify>> {
        let mut turn = self.turn();
        if turn.is_some() {
            return None;
        }
        let stop = Arc::new(Notify::new());
        *turn = Some(RunningTurn {
            request,
            stop: stop.clone(),
        });
        Some(stop)
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.turn().is_some()
    }

    pub(crate) fn end_turn(&self) {
        *self.turn() = None;
    }

    /// Stops the running turn, if there is one. A turn that has not got as far as
    /// listening yet finds the request waiting for it.
    pub(crate) fn cancel(&self) {
        if let Some(turn) = self.turn().as_ref() {
            turn.stop.notify_one();
        }
    }

    /// [`Self::cancel`] for the turn that answers `request`; whether that was this one.
    pub(crate) fn cancel_request(&self, request: &Id) -> bool {
        let turn = self.turn();
        let ours = turn.as_ref().filter(|turn| turn.request == *request);
        ours.map(|turn| turn.stop.notify_one()).is_some()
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
    AppConfig::load(&host.paths, root)
        .map_err(|error| RpcError::failed(format!("The configuration cannot be loaded: {error}")))
}

async fn connect_mcp(host: &Host, config: &AppConfig, editor: &[Value], root: &Path) -> McpManager {
    let audit = AuditLogger::new(
        config.security.audit_mcp_calls,
        host.paths.audit_log_file.clone(),
    );
    // An empty directory of the user's own: launchers such as `npx` prefer code they find
    // where they start, and whatever a server may read there, there is nothing.
    let dirs = StdioDirs {
        start: host.paths.user_dir.join(MCP_START_DIR),
        workspace: root.to_path_buf(),
    };
    let servers = with_editor_servers(&config.mcp_servers, editor);
    McpManager::connect_all(
        &dirs,
        &servers,
        (&host.brand.app_id, host.version),
        host.secrets.clone(),
        host.redactor.clone(),
        audit,
    )
    .await
}

/// The configured servers and those the editor passes along. A configured server keeps its
/// name: the editor cannot replace one, and none of its own counts as read-only, so every
/// writing call of theirs asks.
fn with_editor_servers(
    configured: &BTreeMap<String, McpServerConfig>,
    editor: &[Value],
) -> BTreeMap<String, McpServerConfig> {
    let mut servers = configured.clone();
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
        servers.insert(name, server);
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
        assert!(servers["docs"].read_only && !servers["files"].read_only);
        let McpTransportConfig::Stdio { command, args, env } = &servers["files"].transport else {
            panic!("expected a stdio server");
        };
        assert_eq!(
            (command.as_str(), args.as_slice()),
            ("/bin/server", ["--stdio".to_owned()].as_slice())
        );
        assert_eq!(env["MODE"], "ro");
        let McpTransportConfig::StreamableHttp { url, headers, .. } = &servers["web"].transport
        else {
            panic!("expected an HTTP server");
        };
        assert_eq!(
            (url.as_str(), headers["x-team"].as_str()),
            ("https://mcp.example/mcp", "a")
        );
    }
}
