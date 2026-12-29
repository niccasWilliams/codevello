//! The MCP servers of one session. They connect in the background: a chat opens at once,
//! however slow or broken a server is, and what becomes of each is reported as it happens.

use crate::mcp_view::{self, Shown, Source};
use crate::server::{locked, Host};
use crate::turn::Channel;
use crate::EXTENSION_PREFIX;
use codevello_core::{ConfigLayers, McpServerConfig, PolicyEngine};
use codevello_mcp::{
    exposed_prefix, AuditLogger, Connector, McpManager, McpServerHealth, NamespacedMcpTool,
    StdioDirs,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{watch, OwnedMutexGuard, RwLock};
use tokio::task::AbortHandle;

/// Where local MCP servers start, below the user's configuration directory.
const MCP_START_DIR: &str = "mcp";
/// How long a turn waits for a server that has only just been started, counted from its start:
/// its tools are worth a moment, but not more.
const STARTUP_PATIENCE: Duration = Duration::from_secs(8);

pub(crate) struct McpHub {
    shared: Arc<Shared>,
    /// Connections being made, by server. Dropping one ends it with the process it started.
    /// `None` once the session has ended.
    connecting: Mutex<Option<HashMap<String, Connecting>>>,
    /// One change to the servers at a time, so that the later one is the one that stays.
    changing: tokio::sync::Mutex<()>,
}

struct Connecting(AbortHandle);

impl Drop for Connecting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Shared {
    session: String,
    host: Host,
    channel: Channel,
    connector: Connector,
    manager: Arc<RwLock<McpManager>>,
    policy: Arc<RwLock<PolicyEngine>>,
    servers: Mutex<BTreeMap<String, Known>>,
    /// The session has ended. Its id may name another one by now, so nothing is told any more.
    closed: AtomicBool,
    /// Held from the look at a server until what was seen is on its way to the editor, so that
    /// what arrives last is how it is.
    telling: Arc<tokio::sync::Mutex<()>>,
    /// Counts what happened to the servers, for whoever waits for one.
    changes: watch::Sender<u64>,
}

/// A server of this session as it was last connected, or is being connected.
#[derive(Clone)]
struct Known {
    config: McpServerConfig,
    from_editor: bool,
    /// Only the outcome of the latest attempt counts.
    attempt: u64,
    started: Instant,
}

/// A server with its present state.
pub(crate) struct Snapshot {
    pub config: McpServerConfig,
    pub from_editor: bool,
    pub health: McpServerHealth,
    pub tools: Vec<NamespacedMcpTool>,
}

/// How local servers are started for a chat in `workspace`.
pub(crate) fn connector(host: &Host, workspace: &Path) -> Connector {
    Connector {
        // An empty directory of the user's own: launchers such as `npx` prefer code they find
        // where they start, and whatever a server may read there, there is nothing.
        dirs: StdioDirs {
            start: host.paths.user_dir.join(MCP_START_DIR),
            workspace: workspace.to_path_buf(),
        },
        client: (host.brand.app_id.clone(), host.version.to_owned()),
        secrets: host.secrets.clone(),
        redactor: host.redactor.clone(),
    }
}

pub(crate) fn audit(host: &Host, enabled: bool) -> AuditLogger {
    AuditLogger::new(enabled, host.paths.audit_log_file.clone())
}

impl McpHub {
    /// Starts connecting `configured` and the servers the `editor` brought along. A configured
    /// server keeps its name.
    pub(crate) async fn open(
        host: &Host,
        channel: Channel,
        session: &str,
        workspace: &Path,
        audit_calls: bool,
        policy: Arc<RwLock<PolicyEngine>>,
        servers: BTreeMap<String, (McpServerConfig, bool)>,
    ) -> Self {
        let manager = McpManager::empty(audit(host, audit_calls));
        let hub = Self {
            shared: Arc::new(Shared {
                session: session.to_owned(),
                host: host.clone(),
                channel,
                connector: connector(host, workspace),
                manager: Arc::new(RwLock::new(manager)),
                policy,
                servers: Mutex::default(),
                closed: AtomicBool::new(false),
                telling: Arc::default(),
                changes: watch::Sender::new(0),
            }),
            connecting: Mutex::new(Some(HashMap::new())),
            changing: tokio::sync::Mutex::default(),
        };
        for (name, (config, from_editor)) in servers {
            hub.connect(&name, config, from_editor).await;
        }
        hub
    }

    /// Ends every server and every attempt to reach one. Said out loud and not left to the last
    /// reference: work that still looks at the session for a moment would keep them running.
    pub(crate) fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        drop(locked(&self.connecting).take());
        locked(&self.shared.servers).clear();
        let manager = self.shared.manager.clone();
        tokio::spawn(async move {
            let mut manager = manager.write().await;
            let names = manager.statuses().iter().map(|status| status.name.clone());
            for name in names.collect::<Vec<_>>() {
                manager.forget(&name);
            }
        });
    }

    /// Ends an attempt that is still running, and the program it may have started. Returns
    /// whether the session is still there.
    fn give_up(&self, name: &str) -> bool {
        let mut connecting = locked(&self.connecting);
        connecting.as_mut().map(|it| it.remove(name)).is_some()
    }

    pub(crate) fn manager(&self) -> Arc<RwLock<McpManager>> {
        self.shared.manager.clone()
    }

    /// Takes over the configuration of a server, which may be new, and connects to it anew;
    /// `None` when it was removed.
    pub(crate) async fn adopt(&self, name: &str, config: Option<McpServerConfig>) {
        let _changing = self.changing.lock().await;
        let known = locked(&self.shared.servers).get(name).cloned();
        let same_server = match (&known, &config) {
            (Some(known), Some(config)) => known.config.transport == config.transport,
            (Some(known), None) if known.from_editor => return,
            (Some(_), None) => false,
            (None, _) => true,
        };
        if !same_server {
            self.shared.withdraw_approvals(name).await;
        }
        if let Some(config) = config {
            return self.connect(name, config, false).await;
        }
        self.give_up(name);
        locked(&self.shared.servers).remove(name);
        self.shared.manager.write().await.forget(name);
        self.shared.changed(name).await;
    }

    /// Connects to a server again, with the configuration it has here.
    pub(crate) async fn reconnect(&self, name: &str) -> bool {
        let _changing = self.changing.lock().await;
        let known = locked(&self.shared.servers).get(name).cloned();
        let Some(known) = known else { return false };
        self.connect(name, known.config, known.from_editor).await;
        true
    }

    async fn connect(&self, name: &str, config: McpServerConfig, from_editor: bool) {
        if !self.give_up(name) {
            return;
        }
        let attempt = {
            let mut servers = locked(&self.shared.servers);
            let attempt = servers.get(name).map_or(0, |known| known.attempt) + 1;
            let known = Known {
                config: config.clone(),
                from_editor,
                attempt,
                started: Instant::now(),
            };
            servers.insert(name.to_owned(), known);
            attempt
        };
        if !config.enabled {
            let off = self.shared.connector.connect(name, &config).await;
            self.shared.manager.write().await.settle(name, &config, off);
            return self.shared.changed(name).await;
        }
        self.shared.manager.write().await.starting(name, &config);
        self.shared.changed(name).await;
        let (shared, server) = (self.shared.clone(), name.to_owned());
        let task = tokio::spawn(async move {
            let outcome = shared.connector.connect(&server, &config).await;
            let mut manager = shared.manager.write().await;
            // Asked under the manager's lock: a newer attempt enters itself there afterwards.
            if !shared.is_latest(&server, attempt) {
                return;
            }
            manager.settle(&server, &config, outcome);
            drop(manager);
            shared.changed(&server).await;
        });
        let attempt = Connecting(task.abort_handle());
        // Closed meanwhile, it is dropped, which ends it.
        if let Some(connecting) = locked(&self.connecting).as_mut() {
            connecting.insert(name.to_owned(), attempt);
        }
    }

    /// Waits for servers that were started only just now, so that the model gets to know their
    /// tools with the first message.
    pub(crate) async fn ready(&self) {
        let mut changes = self.shared.changes.subscribe();
        loop {
            changes.mark_unchanged();
            let Some(deadline) = self.shared.last_deadline().await else {
                return;
            };
            tokio::select! {
                () = tokio::time::sleep_until(deadline.into()) => return,
                _ = changes.changed() => {}
            }
        }
    }

    /// Nothing is told of the servers for as long as this is kept. Whoever answers how they are
    /// takes it before the look and keeps it until the answer is sent.
    pub(crate) async fn hold_news(&self) -> OwnedMutexGuard<()> {
        self.shared.telling.clone().lock_owned().await
    }

    /// The servers of this session by name.
    pub(crate) async fn snapshots(&self) -> BTreeMap<String, Snapshot> {
        let names: Vec<String> = locked(&self.shared.servers).keys().cloned().collect();
        let mut snapshots = BTreeMap::new();
        for name in names {
            if let Some(snapshot) = self.shared.snapshot(&name).await {
                snapshots.insert(name, snapshot);
            }
        }
        snapshots
    }

    /// Notes that a call failed because the server wants a sign-in.
    pub(crate) async fn sign_in_required(&self, name: &str, detail: &str) {
        let mut manager = self.shared.manager.write().await;
        manager.sign_in_required(name, detail);
        drop(manager);
        self.shared.changed(name).await;
    }

    pub(crate) async fn set_audit(&self, enabled: bool) {
        let audit = audit(&self.shared.host, enabled);
        self.shared.manager.write().await.set_audit(audit);
    }
}

impl Shared {
    fn is_latest(&self, name: &str, attempt: u64) -> bool {
        let servers = locked(&self.servers);
        servers
            .get(name)
            .is_some_and(|known| known.attempt == attempt)
    }

    /// Until when a turn should wait at most; `None` when no server is starting.
    async fn last_deadline(&self) -> Option<Instant> {
        let manager = self.manager.read().await;
        let servers = locked(&self.servers);
        let starting = manager
            .statuses()
            .iter()
            .filter(|status| status.health == McpServerHealth::Starting);
        let started = starting.filter_map(|status| Some(servers.get(&status.name)?.started));
        started.max().map(|started| started + STARTUP_PATIENCE)
    }

    async fn snapshot(&self, name: &str) -> Option<Snapshot> {
        let known = locked(&self.servers).get(name).cloned()?;
        let manager = self.manager.read().await;
        let status = manager.statuses().iter().find(|s| s.name == name)?;
        let tools = manager.tools().into_iter();
        Some(Snapshot {
            config: known.config,
            from_editor: known.from_editor,
            health: status.health.clone(),
            tools: tools.filter(|t| t.server_name == name).cloned().collect(),
        })
    }

    async fn withdraw_approvals(&self, server: &str) {
        let prefix = exposed_prefix(server);
        let mut policy = self.policy.write().await;
        policy.revoke_for_session(|tool| tool.starts_with(&prefix));
    }

    /// Wakes whoever waits and tells an editor that shows MCP servers.
    async fn changed(&self, name: &str) {
        self.changes.send_modify(|count| *count += 1);
        if !self.channel.features.mcp {
            return;
        }
        let _telling = self.telling.lock().await;
        let server = match self.snapshot(name).await {
            Some(snapshot) => {
                let layers = ConfigLayers::read(&self.host.paths).unwrap_or_default();
                let source = if snapshot.from_editor {
                    Source::Editor
                } else {
                    Source::of(&layers, name)
                };
                let shown = Shown::connected(name, &snapshot, source, &layers);
                mcp_view::server(&self.host, shown).await
            }
            None => Value::Null,
        };
        let params = json!({ "sessionId": self.session, "name": name, "server": server });
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let method = format!("{EXTENSION_PREFIX}mcp/changed");
        self.channel.out.notify(&method, params).await;
    }
}
