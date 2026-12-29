//! MCP servers, managed from the editor: list, add, change, test, sign in, take over from
//! another program. Only the user reaches this, through the editor's own surface: nothing the
//! model says and no file of a project does.

use crate::hub::{self, Snapshot};
use crate::mcp_draft::{self, Draft, Prepared};
use crate::mcp_import::{self, Found};
use crate::mcp_view::{self, is_switched_off, Shown, Source};
use crate::protocol::params;
use crate::rpc::{Id, RpcError};
use crate::server::{locked, Host, Server};
use crate::session::{config_error, Session};
use crate::EXTENSION_PREFIX;
use codevello_agent::tools_are_searched;
use codevello_auth::{OAuthTokenBundle, SecretStore, SecretStoreError, LOGIN_TIMEOUT};
use codevello_core::{AppConfig, ConfigError, ConfigLayers, McpServerConfig, McpTransportConfig};
use codevello_mcp::{
    secret_account, secret_names, McpManager, McpServerHealth, NamespacedMcpTool, SignIn,
    SignInError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    #[serde(default)]
    session_id: Option<String>,
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Switch {
    name: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submitted {
    server: Draft,
    /// The server the draft changes; without it, the draft is a new one.
    #[serde(default)]
    original_name: Option<String>,
    /// The state of that server the draft started from.
    #[serde(default)]
    revision: Option<String>,
    /// The program start the user agreed to, as an earlier answer showed it.
    #[serde(default)]
    confirmed: Option<Value>,
    #[serde(default)]
    values: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Pasted {
    text: String,
    /// Which servers to save; a preview has none.
    #[serde(default)]
    servers: Vec<Chosen>,
}

#[derive(Deserialize)]
struct Chosen {
    /// The name in the pasted text.
    name: String,
    /// The name to save it under, if another one.
    #[serde(default, rename = "as")]
    rename: Option<String>,
    /// Whether it may take the place of a server of that name.
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    confirmed: Option<Value>,
    #[serde(default)]
    values: BTreeMap<String, String>,
}

/// Sign-ins that wait for the browser, by server, with what cancels each.
#[derive(Default)]
pub(crate) struct Logins(Mutex<HashMap<String, Arc<Notify>>>);

impl Logins {
    fn cancel(&self, name: &str) -> bool {
        let waiting = locked(&self.0).remove(name);
        waiting.map(|login| login.notify_one()).is_some()
    }

    pub(crate) fn cancel_all(&self) {
        for (_, login) in locked(&self.0).drain() {
            login.notify_one();
        }
    }

    /// Ends the bookkeeping of a sign-in, unless a later one has taken its place.
    fn finished(&self, name: &str, login: &Arc<Notify>) {
        let mut waiting = locked(&self.0);
        if waiting
            .get(name)
            .is_some_and(|other| Arc::ptr_eq(other, login))
        {
            waiting.remove(name);
        }
    }
}

/// What a request about MCP servers starts from: the files as they are now.
struct Scope {
    config: AppConfig,
    layers: ConfigLayers,
    root: PathBuf,
    session: Option<Arc<Session>>,
}

impl Scope {
    fn check_editable(&self, name: &str) -> Result<(), RpcError> {
        match Source::of(&self.layers, name).locked() {
            Some(why) => Err(RpcError::refused("organization", why).with("name", name.into())),
            None if self.config.mcp_servers.contains_key(name) => Ok(()),
            None => Err(unknown_server(name)),
        }
    }
}

fn unknown_server(name: &str) -> RpcError {
    let why = format!("There is no MCP server `{name}`.");
    RpcError::refused("unknown_server", why).with("name", name.into())
}

fn storage(error: &SecretStoreError) -> RpcError {
    RpcError::failed(error.to_string()).with("reason", "credential_store".into())
}

fn crashed(_: tokio::task::JoinError) -> RpcError {
    RpcError::failed("The request ended on an internal error, which is a bug.")
}

impl Server {
    pub(crate) async fn mcp(
        self: &Arc<Self>,
        method: &str,
        request: Value,
    ) -> Result<Value, RpcError> {
        match method {
            "test" => self.test_server(request).await,
            "save" => self.save_server(request).await,
            "set_enabled" => self.switch_server(request).await,
            "delete" => self.delete_server(request).await,
            "reconnect" => self.reconnect_server(request).await,
            "login" => self.sign_in(request).await,
            "cancel_login" => {
                let at: Named = params(request)?;
                Ok(json!({ "cancelled": self.logins.cancel(&at.name) }))
            }
            "logout" => self.sign_out(request).await,
            "preview_import" => self.preview_import(request).await,
            "save_import" => self.save_import(request).await,
            _ => Err(RpcError::method_not_found(&format!(
                "{EXTENSION_PREFIX}mcp/{method}"
            ))),
        }
    }

    async fn scope(&self, request: &Value) -> Result<Scope, RpcError> {
        let session = self.session_of(request)?;
        let paths = self.host.paths.clone();
        let root = session
            .as_ref()
            .map_or_else(|| paths.user_dir.clone(), |session| session.root.clone());
        let at = root.clone();
        let read = tokio::task::spawn_blocking(move || {
            Ok::<_, ConfigError>((AppConfig::load(&paths, &at)?, ConfigLayers::read(&paths)?))
        });
        let (config, layers) = read
            .await
            .map_err(crashed)?
            .map_err(|error| config_error(&self.host, &error))?;
        Ok(Scope {
            config,
            layers,
            root,
            session,
        })
    }

    /// `mcp/list`, answered from here: no news of a server may come between the look at it and
    /// the answer, or the editor would take the older one for the newer.
    pub(crate) async fn answer_list(&self, id: &Id, request: &Value) {
        let (outcome, _held) = match self.session_of(request) {
            Ok(Some(session)) => {
                let held = session.mcp.hold_news().await;
                (self.list_servers(request).await, Some(held))
            }
            _ => (self.list_servers(request).await, None),
        };
        self.out.respond(id, outcome).await;
    }

    async fn list_servers(&self, request: &Value) -> Result<Value, RpcError> {
        let scope = self.scope(request).await?;
        let mut snapshots = BTreeMap::new();
        if let Some(session) = &scope.session {
            // Removed elsewhere, such as in a terminal: its tools must not stay.
            for (name, snapshot) in session.mcp.snapshots().await {
                if snapshot.from_editor || scope.config.mcp_servers.contains_key(&name) {
                    snapshots.insert(name, snapshot);
                } else {
                    // Told of like any other change, so after this answer.
                    let session = session.clone();
                    self.in_background(async move { session.mcp.adopt(&name, None).await });
                }
            }
        }
        let mut servers = Vec::new();
        for (name, config) in &scope.config.mcp_servers {
            let snapshot = snapshots.remove(name);
            // One of the editor's own is hidden by a configured one from the next chat on.
            let used = snapshot.filter(|snapshot| snapshot.config == *config);
            servers.push(self.view(&scope.layers, name, config, used.as_ref()).await);
        }
        for (name, snapshot) in &snapshots {
            let shown = Shown::connected(name, snapshot, Source::Editor, &scope.layers);
            servers.push(mcp_view::server(&self.host, shown).await);
        }
        let searched = match &scope.session {
            Some(session) => {
                let window = session.window().tokens.unwrap_or(0);
                let manager = session.mcp.manager();
                let manager = manager.read().await;
                tools_are_searched(&manager.tools(), window)
            }
            None => false,
        };
        Ok(json!({
            "servers": servers,
            "toolsAreSearched": searched,
            "configFile": self.host.paths.user_config_file.to_string_lossy(),
        }))
    }

    async fn view(
        &self,
        layers: &ConfigLayers,
        name: &str,
        config: &McpServerConfig,
        snapshot: Option<&Snapshot>,
    ) -> Value {
        let shown = Shown {
            name,
            config,
            source: Source::of(layers, name),
            switched_off: is_switched_off(layers, name),
            health: snapshot.map(|snapshot| &snapshot.health),
            tools: snapshot.map_or(&[], |snapshot| &snapshot.tools),
        };
        mcp_view::server(&self.host, shown).await
    }

    /// The server `name` with its state in the chat the request came from.
    async fn view_now(&self, scope: &Scope, name: &str) -> Value {
        let Some(config) = scope.config.mcp_servers.get(name) else {
            return Value::Null;
        };
        let mut snapshots = match &scope.session {
            Some(session) => session.mcp.snapshots().await,
            None => BTreeMap::new(),
        };
        let snapshot = snapshots.remove(name);
        self.view(&scope.layers, name, config, snapshot.as_ref())
            .await
    }

    /// Connects to a server as the form describes it. Nothing is saved.
    async fn test_server(&self, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let submitted: Submitted = params(request)?;
        let original = submitted.original_name.as_deref();
        let existing = original.and_then(|name| scope.config.mcp_servers.get(name));
        let mut draft = submitted.server;
        draft.enabled = true;
        let prepared = mcp_draft::prepare(&self.host, draft, existing, &submitted.values)?;
        if let Some(question) =
            unconfirmed(&prepared.config, existing, submitted.confirmed.as_ref())
        {
            return Ok(json!({ "ok": false, "confirm": question, "warnings": prepared.warnings }));
        }
        let from = original.unwrap_or(&prepared.name).to_owned();
        let store = Unsaved {
            typed: prepared.secrets,
            server: prepared.name.clone(),
            stored_as: from,
            store: self.host.secrets.clone(),
        };
        let mut connector = hub::connector(&self.host, &scope.root);
        connector.secrets = Arc::new(store);
        let (name, config) = (prepared.name, prepared.config);
        let outcome = connector.connect(&name, &config).await;
        // A manager of its own shows the server as a chat would.
        let mut manager = McpManager::empty(hub::audit(&self.host, false));
        manager.settle(&name, &config, outcome);
        let health = manager.statuses().first().map(|status| &status.health);
        let tools: Vec<&NamespacedMcpTool> = manager.tools();
        let (state, problem) = mcp_view::state(&self.host, &config, health);
        Ok(json!({
            "ok": matches!(health, Some(McpServerHealth::Connected { .. })),
            "state": state,
            "problem": problem,
            "tools": tools.iter().map(|tool| mcp_view::tool(tool)).collect::<Vec<_>>(),
            "toolTokens": tools.iter().map(|tool| codevello_agent::tool_tokens(tool)).sum::<usize>(),
            "warnings": prepared.warnings,
        }))
    }

    async fn save_server(&self, request: Value) -> Result<Value, RpcError> {
        let mut scope = self.scope(&request).await?;
        let submitted: Submitted = params(request)?;
        self.store_server(&mut scope, submitted).await
    }

    /// Saves one server: its credentials to the store, the rest to the user's file, and hands
    /// it to every open chat.
    async fn store_server(
        &self,
        scope: &mut Scope,
        submitted: Submitted,
    ) -> Result<Value, RpcError> {
        let original = submitted.original_name;
        let existing = match &original {
            Some(name) => {
                scope.check_editable(name)?;
                let known = scope.config.mcp_servers.get(name);
                Some(known.ok_or_else(|| unknown_server(name))?.clone())
            }
            None => None,
        };
        let shown = submitted.revision.zip(existing.as_ref());
        if shown.is_some_and(|(shown, now)| shown != mcp_view::revision(&self.host, now)) {
            return Err(changed_elsewhere(original.as_deref().unwrap_or_default()));
        }
        let prepared = mcp_draft::prepare(
            &self.host,
            submitted.server,
            existing.as_ref(),
            &submitted.values,
        )?;
        let name = prepared.name.clone();
        if original.as_ref() != Some(&name) && scope.config.mcp_servers.contains_key(&name) {
            return Err(name_taken(&name));
        }
        let question = unconfirmed(
            &prepared.config,
            existing.as_ref(),
            submitted.confirmed.as_ref(),
        );
        if let Some(question) = question {
            return Ok(
                json!({ "saved": false, "confirm": question, "warnings": prepared.warnings }),
            );
        }
        let (warnings, config) = (prepared.warnings.clone(), prepared.config.clone());
        let (host, root) = (self.host.clone(), scope.root.clone());
        let replaced = original.clone().zip(existing);
        let saved =
            tokio::task::spawn_blocking(move || write(&host, &root, prepared, replaced.as_ref()));
        scope.config = saved.await.map_err(crashed)??;
        self.logins.cancel(&name);
        if let Some(old) = original.filter(|old| *old != name) {
            self.logins.cancel(&old);
            self.adopt_server(&old, None).await;
        }
        self.adopt_server(&name, Some(&config)).await;
        let server = self.view_now(scope, &name).await;
        Ok(json!({ "saved": true, "server": server, "warnings": warnings }))
    }

    /// Hands a changed server to every open chat; `None` when it was removed.
    async fn adopt_server(&self, name: &str, config: Option<&McpServerConfig>) {
        for session in self.sessions() {
            session.configure(|own| {
                match config {
                    Some(config) => own.mcp_servers.insert(name.to_owned(), config.clone()),
                    None => own.mcp_servers.remove(name),
                };
            });
            session.mcp.adopt(name, config.cloned()).await;
        }
    }

    async fn switch_server(&self, request: Value) -> Result<Value, RpcError> {
        let mut scope = self.scope(&request).await?;
        let Switch { name, enabled } = params(request)?;
        if enabled && is_switched_off(&scope.layers, &name) {
            let why = "Your organisation switched this server off.";
            return Err(RpcError::refused("organization", why).with("name", name.into()));
        }
        let server = name.clone();
        scope.config = self
            .update_config(scope.root.clone(), move |config| {
                let entry = config.mcp_servers.get_mut(&server);
                entry.ok_or_else(|| unknown_server(&server))?.enabled = enabled;
                Ok(())
            })
            .await?;
        let config = scope.config.mcp_servers.get(&name).cloned();
        self.adopt_server(&name, config.as_ref()).await;
        Ok(json!({ "server": self.view_now(&scope, &name).await }))
    }

    async fn delete_server(&self, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let Named { name, .. } = params(request)?;
        scope.check_editable(&name)?;
        self.logins.cancel(&name);
        let server = name.clone();
        let store = self.host.secrets.clone();
        let warning = Arc::new(Mutex::new(None));
        let failed = warning.clone();
        self.update_config(scope.root.clone(), move |config| {
            let removed = config.mcp_servers.remove(&server);
            let removed = removed.ok_or_else(|| unknown_server(&server))?;
            // A credential store that is out of reach must not keep a server in place.
            if let Err(error) = forget_credentials(store.as_ref(), &server, &removed) {
                *locked(&failed) = Some(error.to_string());
            }
            Ok(())
        })
        .await?;
        self.adopt_server(&name, None).await;
        let warning = locked(&warning).take();
        let warnings = warning.map(|why| {
            format!("Its credentials could not be removed from the credential store: {why}")
        });
        Ok(json!({ "warnings": warnings.iter().collect::<Vec<_>>() }))
    }

    /// Changes the configuration as it is in the file now, off the runtime's threads.
    pub(crate) async fn update_config(
        &self,
        root: PathBuf,
        change: impl FnOnce(&mut AppConfig) -> Result<(), RpcError> + Send + 'static,
    ) -> Result<AppConfig, RpcError> {
        let host = self.host.clone();
        let updated = tokio::task::spawn_blocking(move || {
            let updated = AppConfig::update(&host.paths, &root, |config| {
                change(config).map_err(Failure::Rpc)
            });
            updated
                .map(|(config, ())| config)
                .map_err(|error| error.into_rpc(&host))
        });
        updated.await.map_err(crashed)?
    }

    async fn reconnect_server(&self, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let Named { name, session_id } = params(request)?;
        let session = scope.session.as_ref().ok_or_else(|| {
            let sent = session_id.unwrap_or_default();
            RpcError::unknown_session(&sent)
        })?;
        // From the file, which somebody may have changed by hand.
        match scope.config.mcp_servers.get(&name) {
            Some(config) => session.mcp.adopt(&name, Some(config.clone())).await,
            None if session.mcp.reconnect(&name).await => {}
            None => return Err(unknown_server(&name)),
        }
        Ok(json!({ "server": self.view_now(&scope, &name).await }))
    }

    /// Begins a sign-in and answers with the page the editor opens. How it ends is told in a
    /// notification.
    async fn sign_in(self: &Arc<Self>, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let Named { name, .. } = params(request)?;
        let config = scope.config.mcp_servers.get(&name);
        let config = config.ok_or_else(|| unknown_server(&name))?;
        self.logins.cancel(&name);
        let cancel = Arc::new(Notify::new());
        locked(&self.logins.0).insert(name.clone(), cancel.clone());
        let (store, redactor) = (self.host.secrets.clone(), self.host.redactor.clone());
        let begun = tokio::select! {
            begun = SignIn::begin(&name, config, store.as_ref(), redactor) => begun,
            () = cancel.notified() => {
                return Err(RpcError::refused("cancelled", "The sign-in was cancelled."));
            }
        };
        let sign_in = match begun {
            Ok(sign_in) => sign_in,
            Err(error) => {
                self.logins.finished(&name, &cancel);
                let reason = match error {
                    SignInError::NotConfigured(_) => "no_oauth",
                    _ => "sign_in_failed",
                };
                let why = match error {
                    SignInError::NotConfigured(_) => {
                        "This server has no OAuth client ID to sign in with.".to_owned()
                    }
                    error => self.host.redactor.redact(&error.to_string()),
                };
                return Err(RpcError::refused(reason, why).with("name", name.into()));
            }
        };
        let answer = json!({
            "authorizationUrl": sign_in.authorize_url(),
            "callbackPort": sign_in.callback_port(),
            "expiresInSeconds": LOGIN_TIMEOUT.as_secs(),
        });
        let server = self.clone();
        self.in_background(async move { server.await_sign_in(name, sign_in, cancel).await });
        Ok(answer)
    }

    async fn await_sign_in(&self, name: String, sign_in: SignIn, cancel: Arc<Notify>) {
        let store = self.host.secrets.clone();
        let outcome = tokio::select! {
            biased;
            () = cancel.notified() => None,
            finished = sign_in.finish(store.as_ref()) => Some(finished),
        };
        self.logins.finished(&name, &cancel);
        let (outcome, message) = match outcome {
            None => ("cancelled", None),
            Some(Ok(())) => ("signedIn", None),
            Some(Err(error)) => {
                let why = self.host.redactor.redact(&error.to_string());
                ("failed", Some(why))
            }
        };
        let params = json!({ "name": name, "outcome": outcome, "message": message });
        let method = format!("{EXTENSION_PREFIX}mcp/login_finished");
        self.out.notify(&method, params).await;
        if outcome == "signedIn" {
            for session in self.sessions() {
                session.mcp.reconnect(&name).await;
            }
        }
    }

    async fn sign_out(&self, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let Named { name, .. } = params(request)?;
        if !scope.config.mcp_servers.contains_key(&name) {
            return Err(unknown_server(&name));
        }
        self.logins.cancel(&name);
        let (store, server) = (self.host.secrets.clone(), name.clone());
        let removed = tokio::task::spawn_blocking(move || {
            OAuthTokenBundle::delete_from_store(store.as_ref(), &server)
        });
        removed
            .await
            .map_err(crashed)?
            .map_err(|error| storage(&error))?;
        for session in self.sessions() {
            session.mcp.reconnect(&name).await;
        }
        Ok(json!({ "server": self.view_now(&scope, &name).await }))
    }

    /// What a pasted configuration would add. Nothing is saved, and no credential comes back.
    async fn preview_import(&self, request: Value) -> Result<Value, RpcError> {
        let scope = self.scope(&request).await?;
        let pasted: Pasted = params(request)?;
        let found = mcp_import::read(&pasted.text)?;
        let servers = found.into_iter().map(|found| self.preview(&scope, found));
        Ok(json!({ "servers": servers.collect::<Vec<_>>() }))
    }

    fn preview(&self, scope: &Scope, found: Found) -> Value {
        let Found {
            original,
            draft,
            notes,
            prompts,
        } = found;
        let unusable = |why: &str| {
            json!({
                "name": original, "status": "unsupported", "problem": why, "notes": notes,
            })
        };
        let prepared = match draft {
            Ok(draft) => mcp_draft::prepare(&self.host, draft, None, &BTreeMap::new()),
            Err(why) => return unusable(&why),
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return unusable(&error.message),
        };
        let name = &prepared.name;
        let exists = scope.config.mcp_servers.contains_key(name);
        let missing: Vec<Value> = prepared
            .missing
            .iter()
            .map(|name| json!({ "name": name, "prompt": prompts.get(name) }))
            .collect();
        let status = if exists {
            "exists"
        } else if missing.is_empty() {
            "ready"
        } else {
            "needsValues"
        };
        let mut preview = json!({
            "name": original,
            "as": name,
            "status": status,
            "replaceable": exists && Source::of(&scope.layers, name).locked().is_none(),
            "enabled": prepared.config.enabled,
            "description": prepared.config.description,
            "toCredentialStore": prepared.secrets.keys().collect::<Vec<_>>(),
            "missing": missing,
            "notes": notes,
            "warnings": prepared.warnings,
        });
        match &prepared.config.transport {
            McpTransportConfig::Stdio { .. } => {
                preview["transport"] = "stdio".into();
                preview["confirm"] = question(&prepared.config).unwrap_or_default();
            }
            McpTransportConfig::StreamableHttp { url, headers, .. } => {
                preview["transport"] = "http".into();
                preview["url"] = url.as_str().into();
                preview["headers"] = json!(headers);
            }
        }
        preview
    }

    /// Saves the chosen servers of a pasted configuration, each on its own: one that cannot be
    /// saved does not keep the others from it.
    async fn save_import(&self, request: Value) -> Result<Value, RpcError> {
        let mut scope = self.scope(&request).await?;
        let pasted: Pasted = params(request)?;
        let mut found: BTreeMap<String, Found> = mcp_import::read(&pasted.text)?
            .into_iter()
            .map(|found| (found.original.clone(), found))
            .collect();
        let mut results = Vec::new();
        for chosen in pasted.servers {
            let name = chosen.name.clone();
            let outcome = match found.remove(&name).map(|found| found.draft) {
                Some(Ok(draft)) => self.import(&mut scope, draft, chosen).await,
                Some(Err(why)) => Err(RpcError::refused("unsupported", why)),
                None => Err(unknown_server(&name)),
            };
            let mut result = match outcome {
                Ok(result) => result,
                Err(error) => json!({
                    "saved": false,
                    "error": {
                        "message": error.message,
                        "reason": error.data.as_ref().and_then(|data| data.get("reason")),
                    },
                }),
            };
            result["name"] = name.into();
            results.push(result);
        }
        Ok(json!({ "results": results }))
    }

    async fn import(
        &self,
        scope: &mut Scope,
        mut draft: Draft,
        chosen: Chosen,
    ) -> Result<Value, RpcError> {
        if let Some(name) = chosen.rename {
            draft.name = name;
        }
        draft.enabled = chosen.enabled.unwrap_or(draft.enabled);
        let exists = scope.config.mcp_servers.contains_key(&draft.name);
        let original_name = (chosen.replace && exists).then(|| draft.name.clone());
        let submitted = Submitted {
            server: draft,
            original_name,
            revision: None,
            confirmed: chosen.confirmed,
            values: chosen.values,
        };
        self.store_server(scope, submitted).await
    }
}

fn name_taken(name: &str) -> RpcError {
    let why = format!("There is an MCP server `{name}` already.");
    RpcError::refused("name_taken", why).with("name", name.into())
}

/// The program start the user has to agree to first; `None` where there is nothing new to
/// start or the user did.
fn unconfirmed(
    config: &McpServerConfig,
    existing: Option<&McpServerConfig>,
    confirmed: Option<&Value>,
) -> Option<Value> {
    let launch = mcp_draft::launch(config)?;
    let known = existing.and_then(mcp_draft::launch);
    let agreed = confirmed == Some(&launch) || known.as_ref() == Some(&launch);
    (!agreed).then(|| question(config)).flatten()
}

fn question(config: &McpServerConfig) -> Option<Value> {
    Some(json!({
        "launch": mcp_draft::launch(config)?,
        "program": mcp_draft::program(config),
    }))
}

/// Why the configuration was not changed.
enum Failure {
    Config(ConfigError),
    Rpc(RpcError),
}

impl From<ConfigError> for Failure {
    fn from(error: ConfigError) -> Self {
        Self::Config(error)
    }
}

impl Failure {
    fn into_rpc(self, host: &Host) -> RpcError {
        match self {
            Self::Config(error) => config_error(host, &error),
            Self::Rpc(error) => error,
        }
    }
}

/// Writes a server and its credentials, in place of `replaced` where it changes one. When the
/// configuration cannot be written, the credential store is as it was before.
fn write(
    host: &Host,
    root: &Path,
    prepared: Prepared,
    replaced: Option<&(String, McpServerConfig)>,
) -> Result<AppConfig, RpcError> {
    let store = host.secrets.as_ref();
    let Prepared {
        name,
        config,
        secrets,
        kept,
        ..
    } = prepared;
    let mut entries: Vec<(String, String)> = secrets
        .into_iter()
        .map(|(secret, value)| (secret_account(&name, &secret), value))
        .collect();
    if let Some((old, _)) = replaced.filter(|(old, _)| *old != name) {
        for secret in &kept {
            let value = store.get_secret(&secret_account(old, secret));
            if let Some(value) = value.map_err(|error| storage(&error))? {
                entries.push((secret_account(&name, secret), value));
            }
        }
    }
    let mut before = Vec::with_capacity(entries.len());
    let written = entries.into_iter().try_for_each(|(account, value)| {
        let old = store.get_secret(&account)?;
        store.set_secret(&account, &value)?;
        before.push((account, old));
        Ok(())
    });
    let saved = written.map_err(|error| storage(&error)).and_then(|()| {
        AppConfig::update(&host.paths, root, |now| {
            let servers = &mut now.mcp_servers;
            if let Some((old_name, old)) = replaced {
                if servers.get(old_name) != Some(old) {
                    return Err(Failure::Rpc(changed_elsewhere(old_name)));
                }
                servers.remove(old_name);
            }
            if servers.contains_key(&name) {
                return Err(Failure::Rpc(name_taken(&name)));
            }
            servers.insert(name.clone(), config.clone());
            Ok(())
        })
        .map_err(|error| error.into_rpc(host))
    });
    let saved = match saved {
        Ok((saved, ())) => saved,
        Err(error) => {
            for (account, old) in before {
                let undone = match old {
                    Some(old) => store.set_secret(&account, &old),
                    None => store.delete_secret(&account),
                };
                if let Err(error) = undone {
                    tracing::warn!("a credential could not be put back: {error}");
                }
            }
            return Err(error);
        }
    };
    if let Some((old_name, old)) = replaced {
        if let Err(error) = clean_up(store, old_name, old, &name, &config) {
            // The server works; what is left is an entry nobody uses.
            tracing::warn!("an unused credential could not be removed: {error}");
        }
    }
    Ok(saved)
}

fn changed_elsewhere(name: &str) -> RpcError {
    let why = "This server was changed elsewhere meanwhile. Load it again.";
    RpcError::refused("changed_elsewhere", why).with("name", name.into())
}

/// Removes what the changed server no longer uses, and moves its sign-in along with its name.
fn clean_up(
    store: &dyn SecretStore,
    old_name: &str,
    old: &McpServerConfig,
    name: &str,
    config: &McpServerConfig,
) -> Result<(), SecretStoreError> {
    let used = secret_names(&config.transport);
    let is_renamed = old_name != name;
    for secret in secret_names(&old.transport) {
        if is_renamed || !used.contains(&secret) {
            store.delete_secret(&secret_account(old_name, &secret))?;
        }
    }
    if is_renamed {
        if let Some(tokens) = OAuthTokenBundle::load_from_store(store, old_name) {
            tokens.save_to_store(store, name)?;
            OAuthTokenBundle::delete_from_store(store, old_name)?;
        }
    }
    Ok(())
}

fn forget_credentials(
    store: &dyn SecretStore,
    name: &str,
    config: &McpServerConfig,
) -> Result<(), SecretStoreError> {
    for secret in secret_names(&config.transport) {
        store.delete_secret(&secret_account(name, &secret))?;
    }
    match &config.transport {
        McpTransportConfig::StreamableHttp { oauth: Some(_), .. } => {
            OAuthTokenBundle::delete_from_store(store, name)
        }
        _ => Ok(()),
    }
}

/// The credential store with values that were typed for a test and are not to be kept.
struct Unsaved {
    typed: BTreeMap<String, String>,
    server: String,
    /// The name the stored values of the server are kept under.
    stored_as: String,
    store: Arc<dyn SecretStore>,
}

impl SecretStore for Unsaved {
    fn get_secret(&self, account: &str) -> Result<Option<String>, SecretStoreError> {
        let own = account.strip_prefix(&secret_account(&self.server, ""));
        match own {
            Some(name) => match self.typed.get(name) {
                Some(value) => Ok(Some(value.clone())),
                None => self
                    .store
                    .get_secret(&secret_account(&self.stored_as, name)),
            },
            None => self.store.get_secret(account),
        }
    }

    fn set_secret(&self, account: &str, secret: &str) -> Result<(), SecretStoreError> {
        self.store.set_secret(account, secret)
    }

    fn delete_secret(&self, account: &str) -> Result<(), SecretStoreError> {
        self.store.delete_secret(account)
    }
}
