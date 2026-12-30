//! The connection to one editor: reads its messages, answers them and keeps its sessions.

use crate::attach;
use crate::changes;
use crate::chats::{Awaited, Chats, Files, Place, MAX_ANSWERING, MAX_OPEN};
use crate::commands;
use crate::connections::{self, Named, Renaming, Submitted, Tested};
use crate::files;
use crate::mcp::Logins;
use crate::messages::{self, Message, Next, Stop};
use crate::options::{
    choose, effort_named, mode_named, mode_state, model_choices, EFFORT, MODE, MODEL,
};
use crate::protocol::{
    params, update, CancelRequest, ClientFeatures, ListSessions, NewSession, Prompt, SavedSession,
    SessionRef, SetConfigOption, SetMode,
};
use crate::rpc::{self, Id, Incoming, Outbox, RpcError};
use crate::session::{config_error, load_config, workspace_root, Saved, Session, Work};
use crate::transcript;
use crate::turn::{self, Channel};
use crate::wire::{write_lines, Frame, FrameReader, MAX_MESSAGE_BYTES};
use crate::workbench;
use crate::{EXTENSION_PREFIX, META_PREFIX, PROTOCOL_VERSION};
use codevello_agent::Connection;
use codevello_auth::SecretStore;
use codevello_core::{
    knowledge, AppConfig, BrandIdentity, ConfigError, ConfigPaths, ModelCatalog, ModelProfile,
    PermissionMode, SecretRedactor, SessionError, SessionSummary, UtcTime, AUTO_MODE_WARNING,
    RETIRED_MODE, RETIRED_MODE_NOTICE,
};
use codevello_llm::{LlmError, ModelMemory, TokenUsage};
use codevello_tools::AllChats;
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio::task::JoinSet;

/// How long running work gets to stop once the editor has gone.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long to wait for a conversation another process still holds. A window that reloads
/// starts a new program while the old one ends, which rarely takes more than a moment; a
/// second window that has it open should not keep the user waiting for the refusal.
const CLAIM_PATIENCE: Duration = Duration::from_secs(3);
const CLAIM_RETRY: Duration = Duration::from_millis(100);

/// The command that compacts the conversation.
const COMPACT: &str = "compact";

/// Entries in one answer to `session/list`.
const SESSION_PAGE: usize = 50;

/// Opens the model connection of a profile with its key.
pub type Connect = Arc<
    dyn Fn(&ModelProfile, Option<String>, SecretRedactor) -> Result<Connection, LlmError>
        + Send
        + Sync,
>;

/// What the process that serves an editor brings along.
#[derive(Clone)]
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
        let memory = ModelMemory::default();
        Arc::new(move |profile, key, redactor| {
            Connection::open_with(profile, key, redactor, memory.clone())
        })
    }
}

pub(crate) struct Server {
    pub host: Host,
    pub out: Outbox,
    /// Sign-ins to MCP servers that wait for the browser.
    pub logins: Logins,
    /// What the editor can show; `None` until it has said so with `initialize`.
    features: Mutex<Option<ClientFeatures>>,
    chats: Arc<Chats>,
    /// What the chats have running in the background, for the limit they share.
    commands: AllChats,
    /// What the endpoints listed when a connection was tested, by its name.
    pub tested: Mutex<HashMap<String, Tested>>,
    /// Work nobody waits for. Unlike a turn it is dropped when the editor has gone.
    asides: Mutex<JoinSet<()>>,
    /// Everything that answers later: opening sessions, turns, questions to an endpoint.
    work: Mutex<JoinSet<()>>,
    /// Changes to a repository that were shown and wait for a yes.
    pub prepared: workbench::Actions,
    /// The GitLab servers the user is signed in to.
    pub gitlab: workbench::Gitlab,
    /// Requests about the repository that are being answered, with what ends them.
    looking: Mutex<HashMap<Id, Arc<Notify>>>,
    /// Where the user has the program look for repositories, by project.
    pub roots: workbench::Roots,
    /// The folders open in the editor, which every chat may read.
    folders: Mutex<Vec<PathBuf>>,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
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
        logins: Logins::default(),
        features: Mutex::new(None),
        chats: Arc::default(),
        commands: AllChats::default(),
        tested: Mutex::default(),
        asides: Mutex::default(),
        work: Mutex::default(),
        prepared: workbench::Actions::default(),
        gitlab: workbench::Gitlab::default(),
        looking: Mutex::default(),
        roots: workbench::Roots::default(),
        folders: Mutex::default(),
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

const RETIRED_MODE_TITLE: &str = "Mode changed to ask";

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

/// The folders open in the editor.
#[derive(Debug, Deserialize)]
struct OpenFolders {
    folders: Vec<PathBuf>,
}

/// A message that waits, by the id the editor gave it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OneMessage {
    session_id: String,
    id: String,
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
            "session/new" => self.opening(id, async move { server.new_session(params).await }),
            "session/load" | "session/resume" => {
                let awaited = self.chats.await_chat(&params["sessionId"]);
                let replay = method == "session/load";
                self.opening(
                    id,
                    async move { server.reopen(params, replay, awaited).await },
                );
            }
            "session/list" => self.later(id, async move { server.list_sessions(params).await }),
            "session/delete" => self.later(id, async move { server.delete_session(params).await }),
            "session/prompt" => self.prompt(id, params).await,
            "session/set_mode" => self.out.respond(&id, self.set_mode(params).await).await,
            "session/set_config_option" => {
                self.out.respond(&id, self.set_option(params).await).await;
            }
            "session/close" => self.out.respond(&id, self.close(params)).await,
            method if method.starts_with(EXTENSION_PREFIX) => {
                if method.strip_prefix(EXTENSION_PREFIX) == Some("mcp/list") {
                    return self
                        .in_background(async move { server.answer_list(&id, &params).await });
                }
                let method = method.to_owned();
                let at = id.clone();
                if workbench::only_looks(&method) {
                    return self.cancellable(id, async move {
                        server.extension(at, &method, params).await
                    });
                }
                self.later(
                    id,
                    async move { server.extension(at, &method, params).await },
                );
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
                    if let Some(stop) = locked(&self.looking).get(request) {
                        return stop.notify_one();
                    }
                    for session in self.sessions() {
                        if session.desk.cancel_request(request) {
                            return;
                        }
                        let meant = |message: &Message| message.request == *request;
                        if let Some(message) = session.desk.withdraw(meant) {
                            let out = self.out.clone();
                            return self.in_background(async move {
                                let answer = messages::answered("cancelled", "withdrawn");
                                out.respond(&message.request, Ok(answer)).await;
                            });
                        }
                    }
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
        self.in_background(async move {
            let outcome = work.await;
            out.respond(&id, outcome).await;
        });
    }

    /// [`Self::later`] for work the editor may call off, which is dropped where it stands. So it
    /// must not change anything.
    fn cancellable<F>(self: &Arc<Self>, id: Id, work: F)
    where
        F: Future<Output = Result<Value, RpcError>> + Send + 'static,
    {
        let stop = Arc::new(Notify::new());
        locked(&self.looking).insert(id.clone(), stop.clone());
        let server = self.clone();
        self.later(id.clone(), async move {
            let outcome = tokio::select! {
                biased;
                () = stop.notified() => Err(RpcError::cancelled()),
                outcome = work => outcome,
            };
            locked(&server.looking).remove(&id);
            outcome
        });
    }

    /// [`Self::later`] for a request that opens a session, which `work` returns with the
    /// answer: only once the editor knows the session can it be told of its commands.
    fn opening<F>(self: &Arc<Self>, id: Id, work: F)
    where
        F: Future<Output = Result<(String, Value), RpcError>> + Send + 'static,
    {
        let (out, server) = (self.out.clone(), self.clone());
        self.in_background(async move {
            match work.await {
                Ok((session, answer)) => {
                    out.respond(&id, Ok(answer)).await;
                    let commands = json!({ "availableCommands": [{
                        "name": COMPACT,
                        "description": "Summarise the older part of the conversation to free \
                                        room in the context window",
                    }] });
                    let update = update(&session, "available_commands_update", commands);
                    out.notify("session/update", update).await;
                    if let Ok(session) = server.session(&session) {
                        server.tell_of_retired_mode(&session).await;
                        server.look_for_models(&session);
                        if server.features().commands {
                            let session = Arc::downgrade(&session);
                            server.aside(commands::report(server.channel(), session));
                        }
                    }
                }
                Err(error) => out.respond(&id, Err(error)).await,
            }
        });
    }

    /// Says that the configuration names a mode that no longer exists, where that is seen
    /// beside the conversation instead of in it.
    async fn tell_of_retired_mode(&self, session: &Session) {
        let channel = self.channel();
        if session.config().names_retired_mode && channel.features.notices {
            channel
                .notice(session, "warning", RETIRED_MODE_TITLE, RETIRED_MODE_NOTICE)
                .await;
        }
    }

    /// Runs `work` as long as the editor is there.
    pub(crate) fn aside(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut running = locked(&self.asides);
        while running.try_join_next().is_some() {}
        running.spawn(work);
    }

    /// Runs `work` until it is done or the editor has gone.
    pub(crate) fn in_background(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut running = locked(&self.work);
        while running.try_join_next().is_some() {}
        running.spawn(work);
    }

    fn features(&self) -> ClientFeatures {
        locked(&self.features).unwrap_or_default()
    }

    pub(crate) fn sessions(&self) -> Vec<Arc<Session>> {
        self.chats.all()
    }

    pub(crate) fn session(&self, id: &str) -> Result<Arc<Session>, RpcError> {
        let session = self.chats.get(id);
        session.ok_or_else(|| RpcError::unknown_session(id))
    }

    /// The session a request names, if it does.
    pub(crate) fn session_of(&self, request: &Value) -> Result<Option<Arc<Session>>, RpcError> {
        let at: OptionalSession = params(request.clone())?;
        at.session_id.map(|id| self.session(&id)).transpose()
    }

    fn initialize(&self, params: &Value) -> Value {
        *locked(&self.features) = Some(ClientFeatures::of(params));
        json!({
            // The only version this side speaks; an editor that needs another one hangs up.
            "protocolVersion": PROTOCOL_VERSION,
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": attach::capabilities(),
                "mcpCapabilities": { "http": true, "sse": false },
                "sessionCapabilities": { "close": {}, "delete": {}, "list": {}, "resume": {} },
                "_meta": {
                    format!("{META_PREFIX}extensions"): {
                        "changes": 1,
                        "chats": 1,
                        "commands": 1,
                        "connections": 1,
                        "connectionEditing": 1,
                        "context": 1,
                        "fileSearch": 1,
                        "folders": 1,
                        "images": 1,
                        "mcp": 1,
                        "mcpImport": 1,
                        "messages": 1,
                        "modelDiscovery": 1,
                        "modelRefresh": 1,
                        "retry": 1,
                        "settings": 1,
                    },
                    format!("{META_PREFIX}chats"): {
                        "maxOpen": MAX_OPEN,
                        "maxRunning": MAX_ANSWERING,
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

    async fn new_session(self: &Arc<Self>, request: Value) -> Result<(String, Value), RpcError> {
        let request = params::<NewSession>(request)?;
        let place = self.chats.place()?;
        let commands = self.commands.chat();
        let session = Session::open(&self.host, self.channel(), request, commands).await?;
        workbench::attach(self, &session).await;
        let mut opened = session_state(&session).await;
        let id = session.id.clone();
        opened["sessionId"] = id.as_str().into();
        let session = Arc::new(session);
        settle(place, session.clone(), None)?;
        self.open_folders(&session).await;
        Ok((id, opened))
    }

    /// `session/load`, which tells the editor the whole conversation before it answers, and
    /// `session/resume`, for an editor that still has it.
    async fn reopen(
        self: &Arc<Self>,
        request: Value,
        replay: bool,
        awaited: Awaited,
    ) -> Result<(String, Value), RpcError> {
        let SavedSession { session_id, setup } = params(request)?;
        let root = workspace_root(&setup.cwd)?;
        let (place, before) = self.step_aside(&awaited, &session_id, &root)?;
        // All that can fail comes first, so that the chat goes on as it was if it does.
        let read = self.read_again(&session_id, &root, before.as_deref()).await;
        let (config, saved) = match read {
            Ok(read) => read,
            Err(error) => {
                if let Some(before) = before {
                    settle(place, before, Some(&awaited))?;
                }
                return Err(error);
            }
        };
        let (commands, files) = match before {
            Some(before) => {
                before.mcp.close();
                (before.commands.clone(), before.files.hand_over())
            }
            None => (self.commands.chat(), Files::default()),
        };
        let mut record = saved.record.clone();
        let (channel, servers) = (self.channel(), &setup.mcp_servers);
        let opened = channel.clone();
        let reopened = Session::reopen(&self.host, opened, root, config, servers, saved, commands);
        let (mut session, connected) = reopened.await;
        session.files = files;
        workbench::attach(self, &session).await;

        if replay {
            let store = self.host.sessions();
            for image in record.messages.iter_mut().flat_map(|m| &mut m.images) {
                store.restore_image(&session_id, image);
            }
            let updates = {
                let kept = self.host.sessions().kept_changes(&record.id);
                transcript::replay(&record, &session.root, channel.features, &kept)
            };
            for (kind, fields) in updates {
                channel.update(&session, kind, fields).await;
            }
        }
        let info = json!({
            "title": session.transcript.title(),
            "updatedAt": record.updated_at.to_string(),
        });
        channel.update(&session, "session_info_update", info).await;
        let config = session.config();
        let (active, _) = config.active_model_profile();
        let total_tokens = session.engine.lock().await.last_usage().total_tokens;
        if total_tokens > 0 {
            let usage = TokenUsage {
                total_tokens,
                ..TokenUsage::default()
            };
            let usage = turn::usage_fields(&usage, session.window());
            channel.update(&session, "usage_update", usage).await;
        }
        if !connected && channel.features.notices {
            let body = format!(
                "This conversation used the connection `{}`, which no longer exists. The next \
                 message sends it to `{active}`.",
                record.profile
            );
            channel
                .notice(&session, "warning", "Another connection", &body)
                .await;
        }
        let state = session_state(&session).await;
        let session = Arc::new(session);
        settle(place, session.clone(), Some(&awaited))?;
        self.open_folders(&session).await;
        Ok((session_id, state))
    }

    /// Makes way for a session of this connection that is opened again, as a view does that
    /// was closed and comes back, and returns the one that was open. One that is working is
    /// left alone.
    fn step_aside(
        &self,
        awaited: &Awaited,
        id: &str,
        root: &Path,
    ) -> Result<(Place, Option<Arc<Session>>), RpcError> {
        let known = self.host.sessions().contains(id);
        if !known.map_err(|error| RpcError::saved_session(id, &error))? {
            return Err(RpcError::unknown_session(id));
        }
        self.chats.place_of(awaited, root)
    }

    /// The configuration and the saved conversation `id`, taken over from `before` if it is
    /// open. If either cannot be had, nothing has changed.
    async fn read_again(
        &self,
        id: &str,
        root: &Path,
        before: Option<&Session>,
    ) -> Result<(AppConfig, Saved), RpcError> {
        let config = load_config(&self.host, root)?;
        let before = before.map(|session| session.transcript.clone());
        let (name, root) = (id.to_owned(), root.to_owned());
        let saved = self
            .patiently(move |host| Saved::open(&host.sessions(), &name, &root, before.as_deref()));
        let saved = saved.await;
        let saved = saved.map_err(|error| RpcError::saved_session(id, &error))?;
        Ok((config, saved))
    }

    /// Does `work` on the saved sessions, again for a while where another process holds the
    /// one it is about.
    async fn patiently<T, F>(&self, work: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: Fn(&Host) -> Result<T, SessionError> + Send + Sync + 'static,
    {
        let work = Arc::new(work);
        let started = Instant::now();
        loop {
            let (work, host) = (work.clone(), self.host.clone());
            match tokio::task::spawn_blocking(move || work(&host)).await {
                Ok(Err(SessionError::InUse)) if started.elapsed() < CLAIM_PATIENCE => {
                    tokio::time::sleep(CLAIM_RETRY).await;
                }
                Ok(outcome) => return outcome,
                Err(error) => std::panic::resume_unwind(error.into_panic()),
            }
        }
    }

    async fn list_sessions(&self, request: Value) -> Result<Value, RpcError> {
        let request = match request {
            Value::Null => ListSessions::default(),
            request => params(request)?,
        };
        let root = request.cwd.as_deref().map(|cwd| {
            let named = Path::new(cwd);
            if !named.is_absolute() {
                return Err(RpcError::invalid_params("`cwd` must be an absolute path"));
            }
            // A project that is gone still has its conversations under the name it had.
            Ok(dunce::canonicalize(named).unwrap_or_else(|_| named.to_owned()))
        });
        let root = root.transpose()?;
        let after = request.cursor.as_deref().map(Cursor::parse).transpose()?;
        let store = self.host.sessions();
        let listed = tokio::task::spawn_blocking(move || store.list(root.as_deref())).await;
        let listed = listed.map_err(|_| RpcError::failed("The saved sessions cannot be read."))?;

        let mut rest = listed
            .into_iter()
            .filter(|session| after.as_ref().is_none_or(|after| after.precedes(session)));
        let page: Vec<SessionSummary> = rest.by_ref().take(SESSION_PAGE).collect();
        let last = page.last().filter(|_| rest.next().is_some());
        let mut answer = json!({ "sessions": page.iter().map(session_info).collect::<Vec<_>>() });
        if let Some(last) = last {
            answer["nextCursor"] = Cursor::after(last).to_string().into();
        }
        Ok(answer)
    }

    /// Removes a conversation for good; one that is open here is stopped and closed first.
    async fn delete_session(&self, request: Value) -> Result<Value, RpcError> {
        let SessionRef { session_id: id } = params(request)?;
        let open = self.chats.remove(&id);
        let deleted = if let Some(session) = open {
            session.close();
            self.patiently(move |_| session.transcript.delete()).await
        } else {
            let id = id.clone();
            self.patiently(move |host| host.sessions().delete(&id))
                .await
        };
        deleted.map_err(|error| RpcError::saved_session(&id, &error))?;
        Ok(json!({}))
    }

    fn channel(&self) -> Channel {
        Channel {
            out: self.out.clone(),
            features: self.features(),
            brand: self.host.brand.clone(),
            paths: self.host.paths.clone(),
        }
    }

    /// Takes over which folders are open in the editor, for the chats that are open and those
    /// to come. Beside its own project, each may read in them.
    async fn set_folders(&self, request: Value) -> Result<Value, RpcError> {
        let OpenFolders { folders } = params(request)?;
        if folders.iter().any(|folder| !folder.is_absolute()) {
            let why = "every folder must be an absolute path";
            return Err(RpcError::invalid_params(why));
        }
        *locked(&self.folders) = folders;
        for session in self.sessions() {
            self.open_folders(&session).await;
        }
        Ok(json!({}))
    }

    /// Lets a chat that is open read in the folders of the editor. Called once
    /// [`Self::sessions`] has it, so that none misses a change made meanwhile.
    async fn open_folders(&self, session: &Session) {
        let mut policy = session.policy.write().await;
        let folders = locked(&self.folders).clone();
        policy.set_open_folders(&folders);
    }

    /// Stops the session's turn and its commands and forgets the session. One that is not there
    /// was closed already, which is what the editor wanted.
    fn close(&self, request: Value) -> Result<Value, RpcError> {
        let at: SessionRef = params(request)?;
        if let Some(session) = self.chats.remove(&at.session_id) {
            session.close();
        }
        Ok(json!({}))
    }

    async fn prompt(self: &Arc<Self>, id: Id, request: Value) {
        let started = params::<Prompt>(request).and_then(|prompt| {
            let session = self.session(&prompt.session_id)?;
            let name = prompt.queue_name()?;
            let is_retry = prompt.is_retry();
            if is_retry && name.is_some() {
                let why = "a failed request cannot wait for its turn";
                return Err(RpcError::invalid_params(why));
            }
            self.chats.may_begin(&session)?;
            let message = Message {
                request: id.clone(),
                name,
                without_images: prompt.without_images(),
                work: if prompt.command() == Some(COMPACT) {
                    Work::Compact
                } else {
                    Work::Prompt(prompt.blocks.into())
                },
            };
            let messages::Submitted::Begins(mut message, stop) = session.desk.submit(message)?
            else {
                return Ok(None);
            };
            let failed = session.take_failed();
            if is_retry {
                message.work = failed.ok_or_else(|| {
                    // Nothing can wait yet: messages are read one after another.
                    session.desk.next(true);
                    RpcError::invalid_request("there is no failed request to try again")
                })?;
            }
            Ok(Some((session, (message, stop))))
        });
        match started {
            Ok(Some((session, turn))) => {
                let server = self.clone();
                self.in_background(async move { server.answer(&session, turn).await });
            }
            // It is answered once a turn has read it.
            Ok(None) => {}
            Err(error) => self.out.respond(&id, Err(error)).await,
        }
    }

    /// Runs the turn that has begun, and then one for each message that still waits.
    async fn answer(self: &Arc<Self>, session: &Arc<Session>, first: (Message, Stop)) {
        let mut turn = Some(first);
        while let Some((message, stop)) = turn {
            self.look_for_models(session);
            let channel = self.channel();
            let offered = session.options().await;
            let work = (message.work, message.without_images);
            let outcome = self.turn(&channel, session, work, &stop).await;
            // The endpoint may have taught what its model can do.
            if session.options().await != offered {
                self.options_changed(session).await;
            }
            turn::close(&channel, session).await;
            let next = session.desk.next(outcome.is_ok());
            self.out.respond(&message.request, outcome).await;
            turn = self.go_on(session, next).await;
        }
    }

    /// Tells the editor what becomes of the messages that waited for a turn.
    async fn go_on(&self, session: &Session, next: Next) -> Option<(Message, Stop)> {
        for message in next.returned {
            let answer = messages::answered("cancelled", "returned");
            self.out.respond(&message.request, Ok(answer)).await;
        }
        let begins = next.begins?;
        if let Some(name) = &begins.0.name {
            messages::changed(&self.channel(), session, name, "started").await;
        }
        Some(begins)
    }

    async fn withdraw(&self, request: Value) -> Result<Value, RpcError> {
        let wanted: OneMessage = params(request)?;
        let session = self.session(&wanted.session_id)?;
        let meant = |message: &Message| message.name.as_ref() == Some(&wanted.id);
        let withdrawn = session.desk.withdraw(meant);
        if let Some(message) = &withdrawn {
            let answer = messages::answered("cancelled", "withdrawn");
            self.out.respond(&message.request, Ok(answer)).await;
        }
        Ok(json!({ "withdrawn": withdrawn.is_some() }))
    }

    /// One turn up to its stop reason. A cancelled turn is dropped where it stands, which
    /// ends the commands it started and withdraws its open questions, and then says so.
    async fn turn(
        &self,
        channel: &Channel,
        session: &Session,
        (work, without_images): (Work, bool),
        stop: &Notify,
    ) -> Result<Value, RpcError> {
        let turn = async {
            let connection = session.connection(&self.host).await;
            let connection = match connection {
                Ok(connection) => connection,
                Err(error) => {
                    session.failed_at(work);
                    return Err(self.redacted(&error));
                }
            };
            if matches!(work, Work::Compact) {
                turn::compact(channel, &self.chats, session, connection).await;
                return Ok(None);
            }
            session.mcp.ready().await;
            let mut engine = session.engine.lock().await;
            session.refresh_context(&self.host, &mut engine).await;
            drop(engine);
            let chats = &self.chats;
            let failed = turn::run(channel, chats, session, work, connection, without_images);
            Ok(failed.await.map(|failure| {
                session.failed_at(failure.again);
                failure.error
            }))
        };
        tokio::select! {
            biased;
            () = stop.notified() => Ok(json!({ "stopReason": "cancelled" })),
            finished = AssertUnwindSafe(turn).catch_unwind() => match finished {
                Ok(Ok(None)) => Ok(json!({ "stopReason": "end_turn" })),
                Ok(Ok(Some(error)) | Err(error)) => Err(error),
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
        self.apply_mode(&session, &request.mode_id).await?;
        self.options_changed(&session).await;
        Ok(json!({}))
    }

    /// Sets the mode and saves it with the conversation, so that one switched to read-only is
    /// still read-only when it is opened again.
    async fn apply_mode(&self, session: &Session, id: &str) -> Result<PermissionMode, RpcError> {
        let unknown = || RpcError::invalid_params(format!("unknown mode `{id}`"));
        let mode = mode_named(id).ok_or_else(unknown)?;
        let refused = |problem: &str| RpcError::invalid_params(problem.to_owned());
        let before = session.mode().await;
        session
            .policy
            .write()
            .await
            .set_mode(mode)
            .map_err(refused)?;
        // The auto mode is for as long as someone watches; a reopened chat starts below it.
        let saved = mode.from_file();
        session.transcript.note(|record| record.mode = Some(saved));
        let channel = self.channel();
        channel.save(session).await;
        if id == RETIRED_MODE {
            // The editor believes in the mode it named, so it is told which one it got.
            self.mode_changed(session, mode).await;
            channel
                .notice(session, "warning", RETIRED_MODE_TITLE, RETIRED_MODE_NOTICE)
                .await;
        }
        if mode == PermissionMode::Auto && before != mode {
            let title = "Auto mode is on";
            channel
                .notice(session, "warning", title, AUTO_MODE_WARNING)
                .await;
        }
        Ok(mode)
    }

    /// Offers the auto mode in an open chat or takes it away, and leaves it if the chat is in it.
    pub(crate) async fn allow_auto_mode(&self, session: &Session, allow: bool) {
        let before = session.mode().await;
        session.policy.write().await.set_allow_auto_mode(allow);
        let mode = session.mode().await;
        if mode != before {
            self.mode_changed(session, mode).await;
        }
        self.options_changed(session).await;
    }

    async fn mode_changed(&self, session: &Session, mode: PermissionMode) {
        let fields = json!({ "currentModeId": mode.label() });
        let changed = update(&session.id, "current_mode_update", fields);
        self.out.notify("session/update", changed).await;
    }

    async fn set_option(self: &Arc<Self>, request: Value) -> Result<Value, RpcError> {
        let request: SetConfigOption = params(request)?;
        let session = self.session(&request.session_id)?;
        let value = request.value.as_str().unwrap_or_default();
        match request.config_id.as_str() {
            MODE => {
                let mode = self.apply_mode(&session, value).await?;
                self.mode_changed(&session, mode).await;
            }
            MODEL => self.choose_model(&session, value)?,
            EFFORT => self.choose_effort(&session, value)?,
            other => {
                return Err(RpcError::invalid_params(format!(
                    "unknown option `{other}`"
                )));
            }
        }
        Ok(json!({ "configOptions": session.options().await }))
    }

    /// Switches the session to a model and remembers the choice for the next one, as the
    /// terminal does. A choice that cannot be saved still holds for this session.
    fn choose_model(self: &Arc<Self>, session: &Arc<Session>, value: &str) -> Result<(), RpcError> {
        let choices = model_choices(&session.offered());
        let unknown = || RpcError::invalid_params(format!("unknown model `{value}`"));
        let choice = choices.into_iter().find(|choice| choice.value == value);
        let choice = choice.ok_or_else(unknown)?;
        self.remember(session, |config| choose(config, &choice));
        let (server, session) = (self.clone(), session.clone());
        self.aside(async move {
            // Chosen, so no longer new, also in the other chats.
            let _ = server
                .models_seen(json!({ "models": [choice.value] }))
                .await;
            server.look_for_models(&session);
        });
        Ok(())
    }

    /// Sets how long the model in use reasons, for the connection it belongs to.
    fn choose_effort(&self, session: &Session, value: &str) -> Result<(), RpcError> {
        let effort = effort_named(value, &session.efforts())?;
        let active = session.config().active_model_profile().0.to_owned();
        self.remember(session, |config| {
            if let Some(profile) = config.profiles.get_mut(&active) {
                profile.reasoning_effort = effort;
            }
        });
        Ok(())
    }

    /// Changes the session's configuration and the files as they are now: another window may
    /// have changed them since this session read them.
    fn choose(
        &self,
        session: &Session,
        change: impl Fn(&mut AppConfig),
    ) -> Result<(), ConfigError> {
        session.configure(&change);
        let saved = AppConfig::update(&self.host.paths, &session.root, |config| {
            change(config);
            Ok::<_, ConfigError>(())
        });
        saved.map(|_| ())
    }

    /// [`Self::choose`] for a choice that holds for this session even if it cannot be saved.
    fn remember(&self, session: &Session, change: impl Fn(&mut AppConfig)) {
        if let Err(error) = self.choose(session, change) {
            tracing::warn!("{}", config_error(&self.host, &error).message);
        }
    }

    /// Tells the editor the session's options as they are now.
    pub(crate) async fn options_changed(&self, session: &Session) {
        let fields = json!({ "configOptions": session.options().await });
        let changed = update(&session.id, "config_option_update", fields);
        self.out.notify("session/update", changed).await;
    }

    async fn extension(
        self: &Arc<Self>,
        id: Id,
        method: &str,
        request: Value,
    ) -> Result<Value, RpcError> {
        let name = method.strip_prefix(EXTENSION_PREFIX).unwrap_or_default();
        match name.split_once('/') {
            Some(("mcp", action)) => return self.mcp(action, request).await,
            Some(("commands", action)) => return self.commands(action, request).await,
            Some(("settings", action)) => return self.settings(action, request).await,
            Some((area @ ("repo" | "git" | "gitlab" | "actions"), action)) => {
                return workbench::handle(self, area, action, request).await;
            }
            _ => {}
        }
        match name {
            "context/get" => self.context(request).await,
            "connections/list" => self.list_connections(&request).await,
            "connections/test" => self.test_connection(request).await,
            "connections/save" => self.save_connection(request).await,
            "connections/rename" => self.rename_connection(request).await,
            "connections/delete" => {
                let mut config = self.saved_config(&request)?;
                let name = params::<Named>(request.clone())?.name;
                connections::delete(&self.host, &mut config, &name).await?;
                self.models_moved(name, None).await;
                self.adopt(&config, None, None).await;
                self.list_connections(&request).await
            }
            "connections/activate" => {
                let mut config = self.saved_config(&request)?;
                let name = params::<Named>(request.clone())?.name;
                connections::activate(&self.host, &mut config, &name)?;
                self.adopt(&config, Some(Adopted::InUse), None).await;
                self.list_connections(&request).await
            }
            "models/refresh" => {
                let at: SessionRef = params(request)?;
                self.refresh_models(&*self.session(&at.session_id)?).await
            }
            "models/seen" => self.models_seen(request).await,
            "changes/get" => {
                let wanted: changes::OneChange = params(request)?;
                changes::get(&*self.session(&wanted.session_id)?, wanted).await
            }
            "messages/withdraw" => self.withdraw(request).await,
            "changes/undo" => self.undo_changes(id, request).await,
            "files/search" => self.search_files(request).await,
            "folders/set" => self.set_folders(request).await,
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

    async fn list_connections(&self, request: &Value) -> Result<Value, RpcError> {
        let config = self.config_for(request)?;
        connections::list(&self.host, &config).await
    }

    /// The configuration a change is made to: the files as they are now. A session may have read
    /// them before somebody else changed them.
    fn saved_config(&self, request: &Value) -> Result<AppConfig, RpcError> {
        let session = self.session_of(request)?;
        let root = session.map_or_else(
            || self.host.paths.user_dir.clone(),
            |session| session.root.clone(),
        );
        load_config(&self.host, &root)
    }

    /// Tested against the files: they say for which address a stored key was given.
    async fn test_connection(&self, request: Value) -> Result<Value, RpcError> {
        let config = self.saved_config(&request)?;
        let submitted: Submitted = params(request)?;
        let (report, tested) = connections::test(&self.host, &config, &submitted).await?;
        if let Some(tested) = tested {
            locked(&self.tested).insert(submitted.name().to_owned(), tested);
        }
        Ok(report)
    }

    async fn save_connection(self: &Arc<Self>, request: Value) -> Result<Value, RpcError> {
        let mut config = self.saved_config(&request)?;
        let submitted: Submitted = params(request.clone())?;
        let name = submitted.name().to_owned();
        // As the form showed it.
        let edited = self.config_for(&request)?.profiles.remove(&name);
        let edited = edited.map(|profile| (name.clone(), profile));
        // What the test just before heard is the answer to the question for the models.
        let tested = locked(&self.tested).remove(&name);
        let served = connections::save(&self.host, &mut config, &submitted, tested).await?;
        if let (Some(answer), Some(profile)) = (served, config.profiles.get(&name)) {
            self.record_models(name, profile.clone(), answer).await?;
        } else if submitted.has_typed_key() {
            // Another key may be allowed to use other models.
            self.models_moved(name, None).await;
        }
        self.adopt(
            &config,
            submitted.activate.then_some(Adopted::InUse),
            edited,
        )
        .await;
        self.list_connections(&request).await
    }

    async fn rename_connection(self: &Arc<Self>, request: Value) -> Result<Value, RpcError> {
        let mut config = self.saved_config(&request)?;
        let renaming: Renaming = params(request.clone())?;
        connections::rename(&self.host, &mut config, &renaming).await?;
        let (name, new_name) = (renaming.name.clone(), renaming.new_name.clone());
        self.models_moved(name, Some(new_name)).await;
        self.adopt(&config, Some(Adopted::Renamed(&renaming)), None)
            .await;
        self.list_connections(&request).await
    }

    /// Hands the saved connections to every open session and tells the editor. A session keeps
    /// the connection it uses while that one exists, unless `how` says otherwise, and on each
    /// connection the model it chose, unless that is what was `edited`, given as it was before.
    async fn adopt(
        self: &Arc<Self>,
        saved: &AppConfig,
        how: Option<Adopted<'_>>,
        edited: Option<(String, ModelProfile)>,
    ) {
        for session in self.sessions() {
            session.configure(|config| {
                let chosen = std::mem::replace(&mut config.profiles, saved.profiles.clone());
                for (name, own) in chosen {
                    let edited = edited.as_ref().filter(|(of, _)| *of == name);
                    let name = match how {
                        Some(Adopted::Renamed(to)) if name == to.name => &to.new_name,
                        _ => &name,
                    };
                    if let Some(profile) = config.profiles.get_mut(name) {
                        keep_choice(profile, own, edited.map(|(_, before)| before));
                    }
                }
                match how {
                    Some(Adopted::InUse) => {
                        config.active_profile.clone_from(&saved.active_profile);
                    }
                    Some(Adopted::Renamed(to)) if config.active_profile == to.name => {
                        config.active_profile.clone_from(&to.new_name);
                    }
                    _ => {}
                }
                if !config.profiles.contains_key(&config.active_profile) {
                    config.active_profile.clone_from(&saved.active_profile);
                }
            });
            self.options_changed(&session).await;
            self.look_for_models(&session);
        }
    }

    /// Has the list of models follow a renamed connection, or forgets it.
    async fn models_moved(&self, name: String, to: Option<String>) {
        let moved = move |host: &Host| ModelCatalog::moved(&host.paths, &name, to.as_deref());
        match self.host.catalog(moved).await {
            Ok(catalog) => self.sessions().iter().for_each(|session| {
                session.set_catalog(catalog.clone());
            }),
            Err(error) => tracing::warn!("{}", error.message),
        }
    }

    /// Holds the turn meanwhile, so that no prompt starts on files that are being put back.
    async fn undo_changes(self: &Arc<Self>, id: Id, request: Value) -> Result<Value, RpcError> {
        let wanted: changes::Undo = params(request)?;
        let session = self.session(&wanted.session_id)?;
        if session.desk.begin(id).is_none() {
            let why = "Wait until the answer is finished, or stop it.";
            return Err(RpcError::refused("busy", why));
        }
        let outcome = changes::undo(&session, &wanted).await;
        if !wanted.check && outcome.is_ok() {
            turn::close(&self.channel(), &session).await;
        }
        // What the user has sent meanwhile is about the files as they are now.
        let next = session.desk.next(true);
        if let Some(turn) = self.go_on(&session, next).await {
            let server = self.clone();
            self.in_background(async move { server.answer(&session, turn).await });
        }
        outcome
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
        self.logins.cancel_all();
        for session in self.chats.close() {
            session.close();
        }
        let mut asides = std::mem::take(&mut *locked(&self.asides));
        asides.shutdown().await;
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

/// Leaves a chat the model and the effort it chose on a connection that was saved again. What the
/// user changed there holds for the chats that had what stood there before. At another address
/// the old choice means nothing.
fn keep_choice(saved: &mut ModelProfile, own: ModelProfile, edited: Option<&ModelProfile>) {
    if saved.provider != own.provider || saved.base_url != own.base_url {
        return;
    }
    let is_edited = |changed: fn(&ModelProfile, &ModelProfile) -> bool| {
        edited.is_some_and(|before| changed(before, saved) && !changed(before, &own))
    };
    let model = is_edited(|one, other| one.model != other.model);
    let effort = is_edited(|one, other| one.reasoning_effort != other.reasoning_effort);
    if !model {
        saved.model = own.model;
    }
    if !effort {
        saved.reasoning_effort = own.reasoning_effort;
    }
}

/// What a change of the connections means for a session beyond the connections themselves.
#[derive(Clone, Copy)]
enum Adopted<'a> {
    /// It uses the connection that was just saved or chosen.
    InUse,
    Renamed(&'a Renaming),
}

/// Opens `session` in its place, or ends it if the editor has gone or closed it while it was
/// opened.
fn settle(place: Place, session: Arc<Session>, awaited: Option<&Awaited>) -> Result<(), RpcError> {
    place.fill(session, awaited).map_err(|session| {
        session.close();
        RpcError::cancelled()
    })
}

/// What the editor is told of a session it opened.
async fn session_state(session: &Session) -> Value {
    let modes = session.modes().await;
    json!({
        "modes": mode_state(modes),
        "configOptions": session.options().await,
    })
}

fn session_info(session: &SessionSummary) -> Value {
    json!({
        "sessionId": session.id,
        "cwd": session.workspace,
        "title": session.title,
        "updatedAt": session.updated_at.to_string(),
    })
}

/// Where a page of the session list ended. Naming the last entry, not a position, neither
/// repeats nor skips one when a session is saved in between.
struct Cursor {
    updated_at: UtcTime,
    id: String,
}

impl Cursor {
    fn after(session: &SessionSummary) -> Self {
        Self {
            updated_at: session.updated_at,
            id: session.id.clone(),
        }
    }

    fn parse(text: &str) -> Result<Self, RpcError> {
        let parts = text.split_once('/').and_then(|(time, id)| {
            let updated_at = serde_json::from_value(time.into()).ok()?;
            let id = id.to_owned();
            Some(Self { updated_at, id })
        });
        parts.ok_or_else(|| RpcError::invalid_params("unknown `cursor`"))
    }

    fn precedes(&self, session: &SessionSummary) -> bool {
        (session.updated_at, &session.id) < (self.updated_at, &self.id)
    }
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.updated_at, self.id)
    }
}
