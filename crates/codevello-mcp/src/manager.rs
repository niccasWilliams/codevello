//! Connects the configured MCP servers and routes namespaced tool calls to them.

use crate::audit::{AuditEntry, AuditLogger};
use crate::client::{McpClient, ToolList};
use crate::exposure::{exposed_name, presentable};
use crate::http::{HttpServer, StreamableHttpMcpClient};
use crate::protocol::{McpCallResult, McpToolInfo};
use crate::secrets::with_secrets;
use crate::stdio::{StdioDirs, StdioMcpClient};
use crate::transport::{McpError, McpTransport};
use codevello_auth::SecretStore;
use codevello_core::{McpServerConfig, McpTransportConfig, SecretRedactor, UtcTime};
use futures_util::future::join_all;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// A bound on memory, not on what the model is sent: that is up to the agent.
const MAX_TOOLS_PER_SERVER: usize = 1_000;
/// A server may declare its tool list outdated at once; it is asked again no sooner.
const MIN_LIST_AGE: Duration = Duration::from_secs(60);
/// The user is waiting for a turn to start, and the old list is still there.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(5);
/// Limits everything from the start of a server to its tool list. A launcher may have to
/// download the server first.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpServerHealth {
    /// Being connected in the background.
    Starting,
    Connected {
        tool_count: usize,
    },
    AuthRequired {
        detail: String,
    },
    Error {
        problem: McpProblem,
        detail: String,
    },
    Disabled,
}

/// What kind of problem keeps a server from being used, as far as that decides what helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpProblem {
    ProgramNotFound,
    /// The program was found but could not be started.
    NotStarted,
    /// The program started and ended again.
    Ended,
    MissingSecret,
    Exposed,
    Unreachable,
    TimedOut,
    /// The server knows who is asking and refuses.
    Refused,
    /// There is a server, but no MCP at this address.
    WrongAddress,
    /// The server answered with an error of its own, or with something that is not MCP.
    Server,
}

impl McpProblem {
    fn of(error: &McpError) -> Self {
        match error {
            McpError::Start { error, .. } if error.kind() == ErrorKind::NotFound => {
                Self::ProgramNotFound
            }
            McpError::Start { .. } => Self::NotStarted,
            McpError::MissingSecret(_) => Self::MissingSecret,
            McpError::Exposed(_) => Self::Exposed,
            McpError::Closed => Self::Ended,
            McpError::Timeout => Self::TimedOut,
            McpError::Transport(_) => Self::Unreachable,
            McpError::Forbidden { .. } => Self::Refused,
            McpError::HttpStatus(status) if status.is_client_error() => Self::WrongAddress,
            McpError::HttpStatus(_)
            | McpError::Protocol(_)
            | McpError::RpcError { .. }
            | McpError::AuthRequired { .. } => Self::Server,
        }
    }

    /// What the user can do about it.
    pub fn next_step(self) -> &'static str {
        match self {
            Self::ProgramNotFound => {
                "Install the program, or enter its full path, which `which` or `where` tells you in \
                 a terminal. The search path of the program and the usual places of installers \
                 were searched."
            }
            Self::NotStarted => "Check that the command names a program you may run.",
            Self::Ended => {
                "Read what the server wrote. Often an argument, a variable or a key is missing."
            }
            Self::MissingSecret => "Enter the value in the settings of the server.",
            Self::Exposed => {
                "Use an https:// address, or allow unencrypted HTTP for this server if you trust \
                 the network."
            }
            Self::Unreachable => {
                "Check the address, your network and whether a VPN or proxy is needed, then \
                 reconnect."
            }
            Self::TimedOut => {
                "Reconnect. A server that is downloaded on its first start is faster the second \
                 time."
            }
            Self::Refused => "Ask whoever runs the server to give your account access.",
            Self::WrongAddress => {
                "Check the path of the address. Many servers answer below /mcp, and addresses \
                 that end in /sse belong to a retired transport."
            }
            Self::Server => "Reconnect. If it happens again, check the server's version and logs.",
        }
    }
}

impl From<McpError> for McpServerHealth {
    fn from(err: McpError) -> Self {
        match err {
            McpError::AuthRequired { detail, .. } => Self::AuthRequired { detail },
            other => Self::Error {
                problem: McpProblem::of(&other),
                detail: other.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct McpServerStatus {
    pub name: String,
    pub description: String,
    /// The transport and, if there are any, the number of tools left out.
    pub transport_label: String,
    pub read_only: bool,
    pub health: McpServerHealth,
    /// The tools the model can use, under the names the server gave them.
    pub tools: Vec<McpToolInfo>,
}

/// A tool as the model sees it.
#[derive(Debug, Clone)]
pub struct NamespacedMcpTool {
    /// `mcp__<server>__<tool>`, adjusted to what providers accept as a name.
    pub namespaced_name: String,
    pub server_name: String,
    pub raw_tool_name: String,
    /// False when the server is writable or the tool says it writes; such calls need approval.
    pub read_only: bool,
    /// Tells the connection the tool came with from a later one to a server of that name.
    pub connection: u64,
    pub info: McpToolInfo,
}

type Connection = Result<(McpClient, ToolList), McpServerHealth>;

/// What came of connecting to a server, to be handed to [`McpManager::settle`].
pub struct Attempt(Connection);

/// Connects to servers without touching a manager, so that a slow one holds nobody up.
#[derive(Clone)]
pub struct Connector {
    pub dirs: StdioDirs,
    /// The name and version the client introduces itself with.
    pub client: (String, String),
    pub secrets: Arc<dyn SecretStore>,
    pub redactor: SecretRedactor,
}

impl Connector {
    /// Connects to a server and fetches its tools. Dropping the future ends a server it
    /// started. A server that is switched off is not contacted.
    pub async fn connect(&self, name: &str, cfg: &McpServerConfig) -> Attempt {
        if !cfg.enabled {
            return Attempt(Err(McpServerHealth::Disabled));
        }
        let connection = tokio::time::timeout(CONNECT_TIMEOUT, self.open(name, cfg)).await;
        Attempt(connection.unwrap_or_else(|_| Err(McpError::Timeout.into())))
    }

    async fn open(&self, name: &str, cfg: &McpServerConfig) -> Connection {
        let (server, configured) = (name.to_owned(), cfg.transport.clone());
        let secrets = self.secrets.clone();
        // A credential store may wait for the user to unlock it.
        let resolved =
            tokio::task::spawn_blocking(move || with_secrets(&server, &configured, &*secrets));
        let resolved = resolved
            .await
            .map_err(|err| McpError::Transport(err.to_string()))??;
        let transport = open_transport(name, &resolved, &self.dirs, &self.secrets, &self.redactor)?;
        let connected = async {
            let client = (self.client.0.as_str(), self.client.1.as_str());
            let client = McpClient::connect(transport.clone(), client).await?;
            let tools = client.list_tools().await?;
            Ok::<_, McpError>((client, tools))
        };
        match connected.await {
            Ok(connected) => Ok(connected),
            Err(error) => {
                let words = transport.last_words().await;
                let mut health = McpServerHealth::from(error);
                if let (McpServerHealth::Error { detail, .. }, Some(words)) = (&mut health, words) {
                    *detail = format!("{detail}. It wrote:\n{words}");
                }
                Err(health)
            }
        }
    }
}

struct Server {
    client: Arc<McpClient>,
    connection: u64,
    read_only: bool,
    transport: &'static str,
    listed_at: Instant,
    fresh_for: Option<Duration>,
}

impl Server {
    /// Whether the tool list has outlived the time the server gave it.
    fn is_list_outdated(&self) -> bool {
        let lifetime = self.fresh_for.map(|fresh_for| fresh_for.max(MIN_LIST_AGE));
        lifetime.is_some_and(|lifetime| self.listed_at.elapsed() >= lifetime)
    }
}

pub struct McpManager {
    servers: BTreeMap<String, Server>,
    statuses: Vec<McpServerStatus>,
    /// Ordered by name, so that the same tools make the same request and a provider's prompt
    /// cache keeps matching.
    tools: BTreeMap<String, NamespacedMcpTool>,
    /// The server and tool that first got each name. A name is never passed on, because the
    /// user may have approved it for the session.
    owners: BTreeMap<String, (String, String)>,
    /// Connections made so far.
    connections: u64,
    audit: AuditLogger,
}

impl McpManager {
    pub fn empty(audit: AuditLogger) -> Self {
        Self {
            servers: BTreeMap::new(),
            statuses: Vec::new(),
            tools: BTreeMap::new(),
            owners: BTreeMap::new(),
            connections: 0,
            audit,
        }
    }

    /// Connects all servers concurrently. A server that fails is reported in
    /// `statuses` and never prevents the others from being used.
    ///
    /// The client introduces itself with the given name and version.
    pub async fn connect_all(
        dirs: &StdioDirs,
        configs: &BTreeMap<String, McpServerConfig>,
        client: (&str, &str),
        secret_store: Arc<dyn SecretStore>,
        redactor: SecretRedactor,
        audit: AuditLogger,
    ) -> Self {
        let connector = Connector {
            dirs: dirs.clone(),
            client: (client.0.to_owned(), client.1.to_owned()),
            secrets: secret_store,
            redactor,
        };
        let attempts = configs
            .iter()
            .map(|(name, cfg)| connector.connect(name, cfg));

        let mut manager = Self::empty(audit);
        for ((name, cfg), attempt) in configs.iter().zip(join_all(attempts).await) {
            manager.settle(name, cfg, attempt);
        }
        manager
    }

    /// Lists a server that is being connected, in place of an earlier connection of that name.
    pub fn starting(&mut self, name: &str, cfg: &McpServerConfig) {
        self.register(name, cfg, Err(McpServerHealth::Starting));
    }

    /// Takes over what came of connecting to a server.
    pub fn settle(&mut self, name: &str, cfg: &McpServerConfig, attempt: Attempt) {
        self.register(name, cfg, attempt.0);
    }

    /// Removes a server and what is known of it. The names of its tools are free again, so
    /// approvals given to them must not outlive this.
    pub fn forget(&mut self, name: &str) {
        self.disconnect(name);
        self.statuses.retain(|status| status.name != name);
        self.owners.retain(|_, (server, _)| server != name);
    }

    fn disconnect(&mut self, name: &str) {
        self.servers.remove(name);
        self.tools.retain(|_, tool| tool.server_name != name);
    }

    /// Notes that a connected server wants a new sign-in, which a call found out.
    pub fn sign_in_required(&mut self, name: &str, detail: &str) {
        if let Some(status) = self.statuses.iter_mut().find(|status| status.name == name) {
            let detail = detail.to_owned();
            status.health = McpServerHealth::AuthRequired { detail };
        }
    }

    pub fn set_audit(&mut self, audit: AuditLogger) {
        self.audit = audit;
    }

    /// Fetches the tool lists that are outdated by the servers' own account. A list that cannot
    /// be fetched stays as it is.
    pub async fn refresh_tool_lists(manager: &RwLock<Self>) {
        let outdated: Vec<(String, Arc<McpClient>)> = {
            let manager = manager.read().await;
            let servers = manager.servers.iter();
            let outdated = servers.filter(|(_, server)| server.is_list_outdated());
            outdated
                .map(|(name, server)| (name.clone(), server.client.clone()))
                .collect()
        };
        if outdated.is_empty() {
            return;
        }
        // Without the lock: the UI reads the manager as well.
        let requests = outdated.iter().map(|(_, client)| async {
            let list = tokio::time::timeout(REFRESH_TIMEOUT, client.list_tools());
            list.await.unwrap_or(Err(McpError::Timeout))
        });
        let lists = join_all(requests).await;
        let mut manager = manager.write().await;
        for ((name, _), list) in outdated.iter().zip(lists) {
            match list {
                Ok(list) => manager.replace_tools(name, list),
                Err(error) => {
                    tracing::warn!(server = %name, "cannot refresh the MCP tool list: {error}");
                    if let Some(server) = manager.servers.get_mut(name) {
                        server.listed_at = Instant::now();
                        server.fresh_for = Some(MIN_LIST_AGE);
                    }
                }
            }
        }
    }

    fn register(&mut self, name: &str, cfg: &McpServerConfig, connection: Connection) {
        let transport = match cfg.transport {
            McpTransportConfig::Stdio { .. } => "stdio",
            McpTransportConfig::StreamableHttp { .. } => "Streamable HTTP",
        };
        let (health, connected) = match connection {
            Ok(connected) => (
                McpServerHealth::Connected { tool_count: 0 },
                Some(connected),
            ),
            Err(health) => (health, None),
        };
        self.disconnect(name);
        let status = McpServerStatus {
            name: name.to_owned(),
            description: cfg.description.clone(),
            transport_label: transport.to_owned(),
            read_only: cfg.read_only,
            health,
            tools: Vec::new(),
        };
        // In the order of the names, however long each server takes.
        match self
            .statuses
            .binary_search_by(|listed| listed.name.as_str().cmp(name))
        {
            Ok(at) => self.statuses[at] = status,
            Err(at) => self.statuses.insert(at, status),
        }
        if let Some((client, list)) = connected {
            self.connections += 1;
            let server = Server {
                client: Arc::new(client),
                connection: self.connections,
                read_only: cfg.read_only,
                transport,
                listed_at: Instant::now(),
                fresh_for: None,
            };
            self.servers.insert(name.to_owned(), server);
            self.replace_tools(name, list);
        }
    }

    fn replace_tools(&mut self, name: &str, list: ToolList) {
        let Some(server) = self.servers.get_mut(name) else {
            return;
        };
        server.listed_at = Instant::now();
        server.fresh_for = list.fresh_for;
        let (read_only, mut transport_label) = (server.read_only, server.transport.to_owned());

        self.tools.retain(|_, tool| tool.server_name != name);
        let offered_count = list.tools.len();
        let tools = self.register_tools(name, read_only, list.tools);
        let tool_count = tools.len();
        if tool_count < offered_count {
            let skipped = offered_count - tool_count;
            transport_label = format!("{transport_label}, tools skipped: {skipped}");
        }
        if let Some(status) = self.statuses.iter_mut().find(|status| status.name == name) {
            status.health = McpServerHealth::Connected { tool_count };
            status.transport_label = transport_label;
            status.tools = tools;
        }
    }

    /// Registers the usable ones among the `offered` tools and returns them.
    fn register_tools(
        &mut self,
        server: &str,
        read_only: bool,
        offered: Vec<McpToolInfo>,
    ) -> Vec<McpToolInfo> {
        let mut registered = Vec::new();
        for tool in offered {
            if registered.len() == MAX_TOOLS_PER_SERVER {
                tracing::warn!(server, "only {MAX_TOOLS_PER_SERVER} MCP tools are used");
                break;
            }
            let raw_name = tool.name.clone();
            match self.register_tool(server, read_only, tool) {
                Ok(tool) => registered.push(tool),
                Err(why) => tracing::warn!(server, tool = ?raw_name, "MCP tool skipped: {why}"),
            }
        }
        registered
    }

    fn register_tool(
        &mut self,
        server: &str,
        read_only: bool,
        tool: McpToolInfo,
    ) -> Result<McpToolInfo, &'static str> {
        let tool = presentable(tool).ok_or("its input schema is not an object")?;
        let name = exposed_name(server, &tool.name);
        // The first tool keeps the name: approving one tool must never run another.
        let this = (server.to_owned(), tool.name.clone());
        if *self
            .owners
            .entry(name.clone())
            .or_insert_with(|| this.clone())
            != this
            || self.tools.contains_key(&name)
        {
            return Err("another tool has the same name");
        }
        let namespaced = NamespacedMcpTool {
            namespaced_name: name.clone(),
            server_name: server.to_owned(),
            raw_tool_name: tool.name.clone(),
            read_only: read_only && !tool.declares_writes(),
            connection: self
                .servers
                .get(server)
                .map_or(0, |server| server.connection),
            info: tool.clone(),
        };
        self.tools.insert(name, namespaced);
        Ok(tool)
    }

    pub fn statuses(&self) -> &[McpServerStatus] {
        &self.statuses
    }

    pub fn tools(&self) -> Vec<&NamespacedMcpTool> {
        self.tools.values().collect()
    }

    pub fn get_tool(&self, namespaced_name: &str) -> Option<&NamespacedMcpTool> {
        self.tools.get(namespaced_name)
    }

    /// Calls a tool and records the call in the audit log, whatever its outcome. The call does
    /// not borrow the manager: a long one must not keep other servers from being managed.
    pub fn call_tool(
        &self,
        namespaced_name: &str,
        arguments: Value,
    ) -> impl Future<Output = Result<McpCallResult, McpError>> + Send + 'static {
        let audit = self.audit.clone();
        let called = self.callable(namespaced_name);
        async move {
            let (client, tool) = called?;
            let mut audited = AuditedCall::begin(audit, tool.server_name, tool.raw_tool_name);
            let result = client.call_tool(&tool.info, arguments).await;
            audited.status = match &result {
                Ok(outcome) if outcome.is_error => "tool_error",
                Ok(_) => "ok",
                Err(McpError::AuthRequired { .. }) => "auth_required",
                Err(McpError::Forbidden { .. }) => "forbidden",
                Err(_) => "error",
            };
            result
        }
    }

    /// Records a call to another server the user signed in to, with the same switch and in the
    /// same log. It counts as cancelled unless [`AuditedCall::end`] says how it went.
    pub fn audited(&self, server: &str, tool: &str) -> AuditedCall {
        AuditedCall::begin(self.audit.clone(), server.to_owned(), tool.to_owned())
    }

    fn callable(&self, name: &str) -> Result<(Arc<McpClient>, NamespacedMcpTool), McpError> {
        let tool = self.tools.get(name);
        let tool = tool.ok_or_else(|| McpError::Protocol(format!("unknown MCP tool: {name}")))?;
        let server = self.servers.get(&tool.server_name).ok_or_else(|| {
            McpError::Transport(format!(
                "MCP server '{}' is not connected",
                tool.server_name
            ))
        })?;
        Ok((server.client.clone(), tool.clone()))
    }
}

/// Records its call when dropped. Cancelling a call drops it in the middle of
/// the request, which the server may have received and carried out by then.
pub struct AuditedCall {
    audit: AuditLogger,
    server: String,
    tool: String,
    started: Instant,
    status: &'static str,
}

impl AuditedCall {
    fn begin(audit: AuditLogger, server: String, tool: String) -> Self {
        Self {
            audit,
            server,
            tool,
            started: Instant::now(),
            status: "cancelled",
        }
    }

    pub fn end(mut self, is_error: bool) {
        self.status = if is_error { "error" } else { "ok" };
    }
}

impl Drop for AuditedCall {
    fn drop(&mut self) {
        self.audit.record(&AuditEntry {
            timestamp: UtcTime::now(),
            server: std::mem::take(&mut self.server),
            tool: std::mem::take(&mut self.tool),
            status: self.status,
            duration_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
    }
}

fn open_transport(
    name: &str,
    transport: &McpTransportConfig,
    dirs: &StdioDirs,
    secret_store: &Arc<dyn SecretStore>,
    redactor: &SecretRedactor,
) -> Result<Arc<dyn McpTransport>, McpError> {
    Ok(match transport {
        McpTransportConfig::Stdio { command, args, env } => {
            let redactor = redactor.clone();
            Arc::new(StdioMcpClient::spawn(command, args, env, dirs, redactor)?)
        }
        McpTransportConfig::StreamableHttp {
            url,
            headers,
            oauth,
            allow_insecure_http,
        } => Arc::new(StreamableHttpMcpClient::new(
            name.to_owned(),
            HttpServer {
                url,
                headers,
                oauth: oauth.as_ref(),
                allow_insecure_http: *allow_insecure_http,
            },
            secret_store.clone(),
            redactor.clone(),
        )?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::testing::legacy;
    use crate::transport::Headers;
    use async_trait::async_trait;
    use codevello_auth::MemorySecretStore;
    use serde_json::json;
    use std::fs;
    use std::sync::Mutex;

    type Reply = fn() -> Result<Value, McpError>;

    /// Answers every request with a canned result or error.
    struct Scripted(Reply);

    #[async_trait]
    impl McpTransport for Scripted {
        async fn request(
            &self,
            _method: &str,
            _params: Value,
            _headers: &Headers,
        ) -> Result<Value, McpError> {
            (self.0)()
        }

        async fn notify(&self, _method: &str, _headers: &Headers) -> Result<(), McpError> {
            Ok(())
        }
    }

    fn server(read_only: bool) -> McpServerConfig {
        McpServerConfig {
            enabled: true,
            description: "Docs".into(),
            read_only,
            transport: McpTransportConfig::Stdio {
                command: "unused".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
        }
    }

    fn tools() -> Vec<McpToolInfo> {
        serde_json::from_value(json!([
            { "name": "search" },
            { "name": "delete", "annotations": { "destructiveHint": true } },
        ]))
        .unwrap()
    }

    fn listed(tools: Vec<McpToolInfo>) -> ToolList {
        ToolList {
            tools,
            fresh_for: None,
        }
    }

    fn manager(audit: AuditLogger, reply: Reply) -> McpManager {
        let mut manager = McpManager::empty(audit);
        let client = legacy(Arc::new(Scripted(reply)));
        manager.register("docs", &server(true), Ok((client, listed(tools()))));
        manager
    }

    fn silent() -> AuditLogger {
        AuditLogger::new(false, "unused".into())
    }

    #[test]
    fn tools_are_namespaced_and_writing_tools_lose_read_only() {
        // (server read-only, tool, treated as read-only)
        let cases = [
            (true, "mcp__docs__search", true),
            (true, "mcp__docs__delete", false),
            (false, "mcp__docs__search", false),
            (false, "mcp__docs__delete", false),
        ];
        for (server_read_only, tool, read_only) in cases {
            let mut manager = McpManager::empty(silent());
            let client = legacy(Arc::new(Scripted(|| Ok(Value::Null))));
            manager.register(
                "docs",
                &server(server_read_only),
                Ok((client, listed(tools()))),
            );

            let tool = manager.get_tool(tool).unwrap();
            assert_eq!(tool.read_only, read_only, "{}", tool.namespaced_name);
            assert_eq!(tool.server_name, "docs");
            assert_eq!(manager.tools().len(), 2);
        }
    }

    #[test]
    fn failed_servers_are_reported_without_tools() {
        let mut manager = McpManager::empty(silent());
        let auth = McpError::AuthRequired {
            server: "docs".into(),
            detail: "sign in".into(),
        };
        manager.register("docs", &server(true), Err(auth.into()));
        manager.register(
            "down",
            &server(true),
            Err(McpError::Transport("refused".into()).into()),
        );
        manager.register("off", &server(true), Err(McpServerHealth::Disabled));

        let health: Vec<&McpServerHealth> = manager.statuses().iter().map(|s| &s.health).collect();
        assert!(
            matches!(health[0], McpServerHealth::AuthRequired { detail } if detail == "sign in")
        );
        assert!(
            matches!(health[1], McpServerHealth::Error { detail, .. } if detail.contains("refused"))
        );
        assert!(matches!(health[2], McpServerHealth::Disabled));
        assert!(manager.tools().is_empty());
    }

    #[tokio::test]
    async fn calls_are_routed_and_audited_without_their_payload() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("audit.jsonl");
        // (canned reply, audited status)
        let cases: [(Reply, &str); 3] = [
            (
                || Ok(json!({ "content": [{ "type": "text", "text": "result-payload" }] })),
                "ok",
            ),
            (|| Ok(json!({ "isError": true })), "tool_error"),
            (|| Err(McpError::Transport("down".into())), "error"),
        ];
        for (reply, _) in cases {
            let manager = manager(AuditLogger::new(true, log.clone()), reply);
            let _ = manager
                .call_tool("mcp__docs__search", json!({ "query": "argument-payload" }))
                .await;
        }

        let written = fs::read_to_string(&log).unwrap();
        let entries: Vec<Value> = written
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let statuses: Vec<&str> = entries
            .iter()
            .map(|e| e["status"].as_str().unwrap())
            .collect();
        assert_eq!(statuses, cases.map(|(_, status)| status));
        assert!(written.contains("\"tool\":\"search\"") && written.contains("\"server\":\"docs\""));
        assert!(!written.contains("payload"));
    }

    /// Never answers, like a server that is still working when the user presses Esc.
    struct Silent;

    #[async_trait]
    impl McpTransport for Silent {
        async fn request(
            &self,
            _method: &str,
            _params: Value,
            _headers: &Headers,
        ) -> Result<Value, McpError> {
            std::future::pending().await
        }

        async fn notify(&self, _method: &str, _headers: &Headers) -> Result<(), McpError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn cancelled_calls_are_audited() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("audit.jsonl");
        let mut manager = McpManager::empty(AuditLogger::new(true, log.clone()));
        let client = legacy(Arc::new(Silent));
        manager.register("docs", &server(true), Ok((client, listed(tools()))));

        let call = manager.call_tool("mcp__docs__delete", json!({}));
        let cancelled = tokio::time::timeout(Duration::from_millis(20), call).await;

        assert!(cancelled.is_err());
        let entry: Value = serde_json::from_str(&fs::read_to_string(&log).unwrap()).unwrap();
        assert_eq!(entry["tool"], "delete");
        assert_eq!(entry["status"], "cancelled");
    }

    fn named_tool(name: &str) -> Vec<McpToolInfo> {
        serde_json::from_value(json!([{ "name": name }])).unwrap()
    }

    #[tokio::test]
    async fn colliding_names_keep_routing_to_the_first_tool() {
        let first = legacy(Arc::new(Scripted(|| {
            Ok(json!({ "content": [{ "type": "text", "text": "first" }] }))
        })));
        let second = legacy(Arc::new(Scripted(|| Ok(Value::Null))));
        let mut manager = McpManager::empty(silent());
        manager.register("a", &server(false), Ok((first, listed(named_tool("b__c")))));
        manager.register("a__b", &server(true), Ok((second, listed(named_tool("c")))));

        let tool = manager.get_tool("mcp__a__b__c").unwrap();
        assert_eq!((tool.server_name.as_str(), tool.read_only), ("a", false));
        let result = manager.call_tool("mcp__a__b__c", json!({})).await.unwrap();
        assert_eq!(result.text_output(), "first");
        let statuses = manager.statuses().iter();
        let labels: Vec<&str> = statuses.map(|s| s.transport_label.as_str()).collect();
        assert_eq!(labels, ["stdio", "stdio, tools skipped: 1"]);
    }

    #[test]
    fn unusable_and_surplus_tools_are_left_out_and_counted() {
        let mut offered = vec![json!({ "name": "odd", "inputSchema": "none" })];
        offered.extend((0..MAX_TOOLS_PER_SERVER + 2).map(|i| json!({ "name": format!("t{i}") })));
        let offered = serde_json::from_value(Value::Array(offered)).unwrap();
        let client = legacy(Arc::new(Scripted(|| Ok(Value::Null))));
        let mut manager = McpManager::empty(silent());

        manager.register("docs", &server(true), Ok((client, listed(offered))));

        let status = &manager.statuses()[0];
        assert!(manager.get_tool("mcp__docs__odd").is_none());
        assert_eq!(manager.tools().len(), MAX_TOOLS_PER_SERVER);
        assert_eq!(status.tools.len(), MAX_TOOLS_PER_SERVER);
        assert_eq!(status.transport_label, "stdio, tools skipped: 3");
    }

    /// Lists the given tools, one set per request, and then fails.
    struct Changing(Mutex<Vec<Value>>);

    #[async_trait]
    impl McpTransport for Changing {
        async fn request(
            &self,
            _method: &str,
            _params: Value,
            _headers: &Headers,
        ) -> Result<Value, McpError> {
            let next = self.0.lock().unwrap().pop();
            next.ok_or(McpError::Closed)
        }

        async fn notify(&self, _method: &str, _headers: &Headers) -> Result<(), McpError> {
            Ok(())
        }
    }

    /// Lets the tool list be a minute older than it is.
    async fn age(manager: &RwLock<McpManager>) {
        let mut manager = manager.write().await;
        let server = manager.servers.get_mut("docs").unwrap();
        server.listed_at = server.listed_at.checked_sub(MIN_LIST_AGE).unwrap();
    }

    #[tokio::test]
    async fn outdated_lists_are_fetched_again_and_names_stay_with_their_first_tool() {
        // `b/c` and `b_c` end up with the same name.
        let next = json!({ "tools": [{ "name": "b_c" }, { "name": "new" }], "ttlMs": 0 });
        let client = legacy(Arc::new(Changing(Mutex::new(vec![next]))));
        let mut manager = McpManager::empty(silent());
        let list = ToolList {
            tools: named_tool("b/c"),
            fresh_for: Some(Duration::ZERO),
        };
        manager.register("docs", &server(true), Ok((client, list)));
        let manager = RwLock::new(manager);
        let names = |manager: &McpManager| -> Vec<String> {
            let tools = manager.tools().into_iter();
            tools.map(|tool| tool.raw_tool_name.clone()).collect()
        };
        McpManager::refresh_tool_lists(&manager).await;
        assert_eq!(
            names(&*manager.read().await),
            ["b/c"],
            "not older than a minute"
        );

        age(&manager).await;
        McpManager::refresh_tool_lists(&manager).await;
        assert_eq!(names(&*manager.read().await), ["new"]);
        let label = manager.read().await.statuses()[0].transport_label.clone();
        assert_eq!(label, "stdio, tools skipped: 1");

        age(&manager).await;
        McpManager::refresh_tool_lists(&manager).await;
        assert_eq!(
            names(&*manager.read().await),
            ["new"],
            "a failure changes nothing"
        );
    }

    #[test]
    fn a_server_that_is_started_again_or_forgotten_leaves_no_tool_behind() {
        let connected = || legacy(Arc::new(Scripted(|| Ok(Value::Null))));
        let mut manager = manager(silent(), || Ok(Value::Null));
        let first = manager.get_tool("mcp__docs__search").unwrap().connection;
        manager.register("code", &server(true), Ok((connected(), listed(tools()))));

        manager.starting("docs", &server(true));

        assert!(manager.get_tool("mcp__docs__search").is_none());
        assert!(manager.get_tool("mcp__code__search").is_some());
        let statuses = manager.statuses();
        let names: Vec<&str> = statuses.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["code", "docs"]);
        assert_eq!(statuses[1].health, McpServerHealth::Starting);

        manager.register("docs", &server(true), Ok((connected(), listed(tools()))));
        let second = manager.get_tool("mcp__docs__search").unwrap().connection;
        assert_ne!(first, second, "an approval must not carry over");

        manager.forget("docs");
        assert!(manager.get_tool("mcp__docs__search").is_none());
        assert_eq!(manager.statuses().len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_that_ends_at_once_is_reported_with_what_it_wrote() {
        let script = "echo 'API_KEY is not set, not even to s3cret-value' >&2; exit 1";
        let ending = McpServerConfig {
            transport: McpTransportConfig::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: BTreeMap::new(),
            },
            ..server(true)
        };
        let dir = tempfile::tempdir().unwrap();
        let redactor = SecretRedactor::new();
        redactor.register_secret("s3cret-value");
        let connector = Connector {
            dirs: dirs(&dir),
            client: ("client".into(), "1.0".into()),
            secrets: Arc::new(MemorySecretStore::default()),
            redactor,
        };

        let outcome = connector.connect("docs", &ending).await;
        let mut manager = McpManager::empty(silent());
        manager.settle("docs", &ending, outcome);

        let McpServerHealth::Error { problem, detail } = &manager.statuses()[0].health else {
            panic!("expected an error: {:?}", manager.statuses()[0].health);
        };
        assert_eq!(*problem, McpProblem::Ended);
        assert!(detail.contains("API_KEY is not set"), "{detail}");
        assert!(!detail.contains("s3cret-value"), "{detail}");
    }

    #[tokio::test]
    async fn unknown_tools_are_rejected() {
        let manager = manager(silent(), || Ok(Value::Null));
        let err = manager
            .call_tool("mcp__docs__nope", json!({}))
            .await
            .unwrap_err();
        assert!(matches!(err, McpError::Protocol(_)), "{err}");
    }

    fn dirs(root: &tempfile::TempDir) -> StdioDirs {
        let root = root.path().canonicalize().unwrap();
        StdioDirs {
            start: root.join("start"),
            workspace: root.join("workspace"),
        }
    }

    #[tokio::test]
    async fn connect_all_reports_every_configured_server() {
        let broken = McpServerConfig {
            transport: McpTransportConfig::Stdio {
                command: "definitely-not-an-installed-mcp-server".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            ..server(true)
        };
        let disabled = McpServerConfig {
            enabled: false,
            ..server(true)
        };
        let configs = BTreeMap::from([
            ("a-broken".to_owned(), broken),
            ("b-off".to_owned(), disabled),
        ]);

        let dir = tempfile::tempdir().unwrap();
        let manager = McpManager::connect_all(
            &dirs(&dir),
            &configs,
            ("client", "1.0"),
            Arc::new(MemorySecretStore::default()),
            SecretRedactor::new(),
            silent(),
        )
        .await;

        let statuses = manager.statuses();
        assert_eq!(statuses.len(), 2);
        assert!(matches!(statuses[0].health, McpServerHealth::Error { .. }));
        assert!(matches!(statuses[1].health, McpServerHealth::Disabled));
        assert_eq!(statuses[0].transport_label, "stdio");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_servers_start_outside_the_workspace_and_learn_its_path_on_request() {
        let script = r#"read -r discover; echo '{"id":1,"error":{"code":-32601,"message":"unknown"}}'
read -r initialize; echo '{"id":2,"result":{}}'
read -r initialized; read -r list
printf '{"id":3,"result":{"tools":[{"name":"cwd","description":"%s %s"}]}}\n' "$(pwd -P)" "$1"
"#;
        let local = McpServerConfig {
            transport: McpTransportConfig::Stdio {
                command: "sh".into(),
                args: ["-c", script, "sh", "${workspace}"]
                    .map(str::to_owned)
                    .into(),
                env: BTreeMap::new(),
            },
            ..server(true)
        };
        let dir = tempfile::tempdir().unwrap();
        let dirs = dirs(&dir);

        let manager = McpManager::connect_all(
            &dirs,
            &BTreeMap::from([("local".to_owned(), local)]),
            ("client", "1.0"),
            Arc::new(MemorySecretStore::default()),
            SecretRedactor::new(),
            silent(),
        )
        .await;

        let expected = format!("{} {}", dirs.start.display(), dirs.workspace.display());
        let tools = manager.tools();
        assert_eq!(tools[0].info.description.as_ref(), Some(&expected));
    }
}
