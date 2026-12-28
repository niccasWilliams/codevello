//! The connection to one editor: reads its messages, answers them and keeps its sessions.

use crate::connections::{self, Submitted};
use crate::files;
use crate::options::{config_options, mode_named, mode_state, model_choices, MODE, MODEL};
use crate::protocol::{
    params, update, CancelRequest, ClientFeatures, ContentBlock, NewSession, Prompt, SessionRef,
    SetConfigOption, SetMode,
};
use crate::rpc::{self, Id, Incoming, Outbox, RpcError};
use crate::session::{load_config, Session};
use crate::turn::{self, Channel};
use crate::wire::{write_lines, Frame, FrameReader, MAX_MESSAGE_BYTES};
use crate::{EXTENSION_PREFIX, META_PREFIX, PROTOCOL_VERSION};
use codevello_agent::Connection;
use codevello_auth::SecretStore;
use codevello_core::{
    knowledge, AppConfig, BrandIdentity, ConfigPaths, ModelProfile, PermissionMode, SecretRedactor,
};
use codevello_llm::LlmError;
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio::task::JoinSet;

/// How long running work gets to stop once the editor has gone.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Opens the model connection of a profile with its key.
pub type Connect = Arc<
    dyn Fn(&ModelProfile, Option<String>, SecretRedactor) -> Result<Connection, LlmError>
        + Send
        + Sync,
>;

/// What the process that serves an editor brings along.
pub struct Host {
    pub brand: BrandIdentity,
    pub paths: ConfigPaths,
    pub secrets: Arc<dyn SecretStore>,
    pub redactor: SecretRedactor,
    /// [`Connection::open`], unless a test talks to a model that needs no network.
    pub connect: Connect,
    /// The version of the program, which the editor is told.
    pub version: &'static str,
}

impl Host {
    /// Connections to the endpoints the profiles name.
    pub fn live_connections() -> Connect {
        Arc::new(Connection::open)
    }
}

struct Server {
    host: Host,
    out: Outbox,
    /// What the editor can show; `None` until it has said so with `initialize`.
    features: Mutex<Option<ClientFeatures>>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Everything that answers later: opening sessions, turns, questions to an endpoint.
    work: Mutex<JoinSet<()>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Serves one editor until it closes `input`. Then every turn is stopped, with the commands
/// it started, before this returns. Nothing but protocol messages is written to `output`.
pub async fn serve<R, W>(host: Host, input: R, output: W) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, lines) = Outbox::new();
    let writer = tokio::spawn(write_lines(output, lines));
    let server = Arc::new(Server {
        host,
        out,
        features: Mutex::new(None),
        sessions: Mutex::default(),
        work: Mutex::default(),
    });
    let mut frames = FrameReader::new(input);
    let read = loop {
        match frames.next().await {
            Ok(Some(Frame::Message(line))) => server.receive(&line).await,
            Ok(Some(Frame::TooLong)) => server.out.reject(None, too_long()).await,
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    server.shut_down().await;
    drop(server);
    // Ends once the last message is written, or at once if the editor no longer reads.
    let _ = tokio::time::timeout(SHUTDOWN_GRACE, writer).await;
    read
}

fn too_long() -> RpcError {
    let limit = MAX_MESSAGE_BYTES / (1024 * 1024);
    RpcError::invalid_request(format!("a message may not be larger than {limit} MiB"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OptionalSession {
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileSearch {
    session_id: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    limit: Option<usize>,
}

impl Server {
    async fn receive(self: &Arc<Self>, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        match rpc::parse(line) {
            Ok(Incoming::Request { id, method, params }) => {
                tracing::debug!(method, "request");
                self.request(id, &method, params).await;
            }
            Ok(Incoming::Notification { method, params }) => self.notification(&method, params),
            Ok(Incoming::Response { id, outcome }) => self.out.resolve(&id, outcome),
            Err((id, error)) => self.out.reject(id, error).await,
        }
    }

    /// Answers a request, at once where that takes no waiting, otherwise from a task of its
    /// own so that the next message, such as a cancellation, is read meanwhile.
    async fn request(self: &Arc<Self>, id: Id, method: &str, params: Value) {
        let server = self.clone();
        if method != "initialize" && locked(&self.features).is_none() {
            let error = RpcError::invalid_request("`initialize` comes first");
            return self.out.respond(&id, Err(error)).await;
        }
        match method {
            "initialize" => self.out.respond(&id, Ok(self.initialize(&params))).await,
            "session/new" => self.later(id, async move { server.new_session(params).await }),
            "session/prompt" => self.prompt(id, params).await,
            "session/set_mode" => self.out.respond(&id, self.set_mode(params).await).await,
            "session/set_config_option" => {
                self.out.respond(&id, self.set_option(params).await).await;
            }
            "session/close" => self.out.respond(&id, self.close(params)).await,
            method if method.starts_with(EXTENSION_PREFIX) => {
                let method = method.to_owned();
                self.later(id, async move { server.extension(&method, params).await });
            }
            method => {
                let error = RpcError::method_not_found(method);
                self.out.respond(&id, Err(error)).await;
            }
        }
    }

    fn notification(&self, method: &str, sent: Value) {
        match method {
            "session/cancel" => {
                let named = params::<SessionRef>(sent);
                if let Ok(session) = named.and_then(|at| self.session(&at.session_id)) {
                    session.cancel();
                }
            }
            "$/cancel_request" => {
                if let Ok(cancelled) = params::<CancelRequest>(sent) {
                    let request = &cancelled.request_id;
                    let _ = self
                        .sessions()
                        .iter()
                        .any(|session| session.cancel_request(request));
                }
            }
            // An unknown notification is ignored, as the protocol asks.
            method => tracing::debug!(method, "notification ignored"),
        }
    }

    /// Runs `work` in the background and answers `id` with what it returns.
    fn later<F>(&self, id: Id, work: F)
    where
        F: Future<Output = Result<Value, RpcError>> + Send + 'static,
    {
        let out = self.out.clone();
        let mut running = locked(&self.work);
        while running.try_join_next().is_some() {}
        running.spawn(async move {
            let outcome = work.await;
            out.respond(&id, outcome).await;
        });
    }

    fn features(&self) -> ClientFeatures {
        locked(&self.features).unwrap_or_default()
    }

    fn sessions(&self) -> Vec<Arc<Session>> {
        locked(&self.sessions).values().cloned().collect()
    }

    fn session(&self, id: &str) -> Result<Arc<Session>, RpcError> {
        let session = locked(&self.sessions).get(id).cloned();
        session.ok_or_else(|| RpcError::unknown_session(id))
    }

    fn initialize(&self, params: &Value) -> Value {
        *locked(&self.features) = Some(ClientFeatures::of(params));
        json!({
            // The only version this side speaks; an editor that needs another one hangs up.
            "protocolVersion": PROTOCOL_VERSION,
            "agentCapabilities": {
                "loadSession": false,
                "promptCapabilities": { "image": false, "audio": false, "embeddedContext": true },
                "mcpCapabilities": { "http": true, "sse": false },
                "sessionCapabilities": { "close": {} },
                "_meta": {
                    format!("{META_PREFIX}extensions"): {
                        "connections": 1,
                        "fileSearch": 1,
                        "modelRefresh": 1,
                    },
                },
            },
            "agentInfo": {
                "name": self.host.brand.app_id,
                "title": self.host.brand.display_name,
                "version": self.host.version,
            },
            "authMethods": [],
        })
    }

    async fn new_session(&self, request: Value) -> Result<Value, RpcError> {
        let session = Session::open(&self.host, params::<NewSession>(request)?).await?;
        let (config, mode) = (session.config(), session.mode().await);
        let opened = json!({
            "sessionId": session.id,
            "modes": mode_state(mode),
            "configOptions": config_options(&config, mode),
        });
        locked(&self.sessions).insert(session.id.clone(), Arc::new(session));
        Ok(opened)
    }

    /// Stops the session's turn and forgets the session. One that is not there was closed
    /// already, which is what the editor wanted.
    fn close(&self, request: Value) -> Result<Value, RpcError> {
        let at: SessionRef = params(request)?;
        if let Some(session) = locked(&self.sessions).remove(&at.session_id) {
            session.cancel();
        }
        Ok(json!({}))
    }

    async fn prompt(self: &Arc<Self>, id: Id, request: Value) {
        let started = params::<Prompt>(request).and_then(|prompt| {
            let session = self.session(&prompt.session_id)?;
            let busy = || RpcError::invalid_request("this session is still answering a prompt");
            let stop = session.begin_turn(id.clone()).ok_or_else(busy)?;
            Ok((session, prompt.prompt, stop))
        });
        let (session, blocks, stop) = match started {
            Ok(started) => started,
            Err(error) => return self.out.respond(&id, Err(error)).await,
        };
        let server = self.clone();
        self.later(id, async move {
            let outcome = server.turn(&session, blocks, &stop).await;
            session.end_turn();
            outcome
        });
    }

    /// One turn up to its stop reason. A cancelled turn is dropped where it stands, which
    /// ends the commands it started and withdraws its open questions, and then says so.
    async fn turn(
        &self,
        session: &Session,
        blocks: Vec<ContentBlock>,
        stop: &Notify,
    ) -> Result<Value, RpcError> {
        let channel = Channel {
            out: self.out.clone(),
            features: self.features(),
            brand: self.host.brand.clone(),
        };
        let turn = async {
            let connection = session.connection(&self.host).await;
            let connection = connection.map_err(|error| self.redacted(&error))?;
            Ok(turn::run(channel, session, blocks, connection).await)
        };
        tokio::select! {
            biased;
            () = stop.notified() => Ok(json!({ "stopReason": "cancelled" })),
            finished = AssertUnwindSafe(turn).catch_unwind() => match finished {
                Ok(Ok(None)) => Ok(json!({ "stopReason": "end_turn" })),
                Ok(Ok(Some(error))) => Err(RpcError::failed(error)),
                Ok(Err(error)) => Err(error),
                Err(_) => Err(RpcError::failed(
                    "The request ended on an internal error, which is a bug.",
                )),
            },
        }
    }

    /// A failed connection as the user may read it, without a key in it.
    fn redacted(&self, error: &LlmError) -> RpcError {
        RpcError::failed(self.host.redactor.redact(&error.to_string()))
    }

    async fn set_mode(&self, request: Value) -> Result<Value, RpcError> {
        let request: SetMode = params(request)?;
        let session = self.session(&request.session_id)?;
        apply_mode(&session, &request.mode_id).await?;
        self.options_changed(&session).await;
        Ok(json!({}))
    }

    async fn set_option(&self, request: Value) -> Result<Value, RpcError> {
        let request: SetConfigOption = params(request)?;
        let session = self.session(&request.session_id)?;
        let value = request.value.as_str().unwrap_or_default();
        match request.config_id.as_str() {
            MODE => {
                let mode = apply_mode(&session, value).await?;
                let fields = json!({ "currentModeId": mode.label() });
                let changed = update(&session.id, "current_mode_update", fields);
                self.out.notify("session/update", changed).await;
            }
            MODEL => self.choose_model(&session, value)?,
            other => {
                return Err(RpcError::invalid_params(format!(
                    "unknown option `{other}`"
                )));
            }
        }
        let options = config_options(&session.config(), session.mode().await);
        Ok(json!({ "configOptions": options }))
    }

    /// Switches the session to a model and remembers the choice for the next one, as the
    /// terminal does. A choice that cannot be saved still holds for this session.
    fn choose_model(&self, session: &Session, value: &str) -> Result<(), RpcError> {
        let choices = model_choices(&session.config());
        let unknown = || RpcError::invalid_params(format!("unknown model `{value}`"));
        let choice = choices.into_iter().find(|choice| choice.value == value);
        let choice = choice.ok_or_else(unknown)?;
        let config = session.configure(|config| {
            config.active_profile.clone_from(&choice.profile);
            if let Some(profile) = config.profiles.get_mut(&choice.profile) {
                profile.model.clone_from(&choice.model);
            }
        });
        if let Err(error) = config.save_user_config(&self.host.paths) {
            tracing::warn!(%error, "the chosen model could not be saved");
        }
        Ok(())
    }

    /// Tells the editor the session's options as they are now.
    async fn options_changed(&self, session: &Session) {
        let options = config_options(&session.config(), session.mode().await);
        let fields = json!({ "configOptions": options });
        let changed = update(&session.id, "config_option_update", fields);
        self.out.notify("session/update", changed).await;
    }

    async fn extension(&self, method: &str, request: Value) -> Result<Value, RpcError> {
        match method.strip_prefix(EXTENSION_PREFIX).unwrap_or_default() {
            "connections/list" => {
                let config = self.config_for(&request)?;
                Ok(connections::list(&self.host, &config).await)
            }
            "connections/test" => {
                let config = self.config_for(&request)?;
                connections::test(&self.host, &config, &params::<Submitted>(request)?).await
            }
            "connections/save" => self.save_connection(request).await,
            "models/refresh" => self.refresh_models(request).await,
            "files/search" => self.search_files(request).await,
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    /// The configuration a request is about: that of the session it names, or the user's
    /// own while no project is open.
    fn config_for(&self, request: &Value) -> Result<AppConfig, RpcError> {
        let at: OptionalSession = params(request.clone())?;
        match at.session_id {
            Some(id) => Ok(self.session(&id)?.config()),
            None => load_config(&self.host, &self.host.paths.user_dir),
        }
    }

    async fn save_connection(&self, request: Value) -> Result<Value, RpcError> {
        let mut config = self.config_for(&request)?;
        let submitted: Submitted = params(request)?;
        connections::save(&self.host, &mut config, &submitted).await?;
        self.adopt(&config).await;
        Ok(connections::list(&self.host, &config).await)
    }

    /// Hands the saved connections to every open session and tells the editor.
    async fn adopt(&self, saved: &AppConfig) {
        for session in self.sessions() {
            session.configure(|config| {
                config.profiles.clone_from(&saved.profiles);
                config.active_profile.clone_from(&saved.active_profile);
            });
            self.options_changed(&session).await;
        }
    }

    async fn refresh_models(&self, request: Value) -> Result<Value, RpcError> {
        let at: SessionRef = params(request)?;
        let session = self.session(&at.session_id)?;
        let connection = session.connection(&self.host).await;
        let connection = connection.map_err(|error| self.redacted(&error))?;
        let mut config = session.config();
        let provider = connection.provider.as_ref();
        connections::refresh_models(&self.host, &mut config, provider).await?;
        session.configure(|current| current.profiles.clone_from(&config.profiles));
        let options = config_options(&session.config(), session.mode().await);
        Ok(json!({ "configOptions": options }))
    }

    async fn search_files(&self, request: Value) -> Result<Value, RpcError> {
        let request: FileSearch = params(request)?;
        let session = self.session(&request.session_id)?;
        let policy = session.policy.read().await.clone();
        let docs = session.config().preferences.docs_dir;
        let docs = knowledge::locate(docs.as_deref(), &session.root);
        let limit = request.limit.unwrap_or(files::DEFAULT_LIMIT);
        let search = move || files::search(&policy, docs.as_deref(), &request.query, limit);
        let found = tokio::task::spawn_blocking(search).await;
        let found = found.map_err(|_| RpcError::failed("The file search failed."))?;
        // One object per file, so that more can be said about one later.
        let files: Vec<Value> = found.iter().map(|path| json!({ "path": path })).collect();
        Ok(json!({ "files": files }))
    }

    /// Stops every turn and waits for what is running to end, so that no command outlives
    /// the editor that started it.
    async fn shut_down(&self) {
        self.out.close();
        self.sessions().iter().for_each(|session| session.cancel());
        locked(&self.sessions).clear();
        let mut running = std::mem::take(&mut *locked(&self.work));
        let finished = async { while running.join_next().await.is_some() {} };
        if tokio::time::timeout(SHUTDOWN_GRACE, finished)
            .await
            .is_err()
        {
            running.shutdown().await;
        }
    }
}

async fn apply_mode(session: &Session, id: &str) -> Result<PermissionMode, RpcError> {
    let unknown = || RpcError::invalid_params(format!("unknown mode `{id}`"));
    let mode = mode_named(id).ok_or_else(unknown)?;
    session.policy.write().await.set_mode(mode);
    Ok(mode)
}
