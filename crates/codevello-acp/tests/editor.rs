//! The protocol end to end: an editor on one side of a pipe, the agent with a scripted model
//! on the other.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use async_trait::async_trait;
use codevello_acp::{serve, Host, MAX_MESSAGE_BYTES};
use codevello_agent::Connection;
use codevello_auth::{MemorySecretStore, SecretStore, SecretStoreError};
use codevello_core::{
    BrandIdentity, ConfigPaths, Effort, SavedMessage, SecretRedactor, SessionRecord, SessionStore,
};
use codevello_llm::MessageRole::{Assistant, Tool, User};
use codevello_llm::{
    ChatRequest, ChatResponse, LlmError, LlmProvider, MessageRole, ModelFacts, ModelInfo, Replay,
    StreamEvent, TokenUsage, ToolCall,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[path = "editor/address.rs"]
mod address;
#[path = "editor/chats.rs"]
mod chats;
#[path = "editor/elsewhere.rs"]
mod elsewhere;
#[path = "editor/images.rs"]
mod images;
#[path = "editor/mcp.rs"]
mod mcp;
#[path = "editor/meanwhile.rs"]
mod meanwhile;
#[path = "editor/models.rs"]
mod models;
#[path = "editor/settings.rs"]
mod settings;

/// Long enough for a loaded machine, short enough that a hanging test fails.
const PATIENCE: Duration = Duration::from_secs(20);
const NO_DISCOVERY: &str = "[security]\ndiscover_models = false\n";
const PIPE_BYTES: usize = 64 * 1024;

enum Reply {
    Say(ChatResponse),
    Refuse(&'static str),
    /// Images are not taken: by the model or, otherwise, this one image.
    RefuseImages {
        by_model: bool,
    },
    /// The connection breaks after some text.
    Break(&'static str),
    /// The model never answers, as a request to a stalled endpoint does not.
    Hang,
}

/// What the endpoint says when it is asked for its models.
#[derive(Clone)]
enum Listing {
    Models(&'static [&'static str]),
    None,
    Refuse,
    Hang,
}

/// How a connection was opened: its address, key and header values.
type Opened = (String, Option<String>, Vec<String>);

/// Plays its replies in order and records every request. Once they are used up it answers
/// `done`.
struct Scripted {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<ChatRequest>>,
    listing: Mutex<Listing>,
    /// How often it was asked for its models.
    listed: AtomicUsize,
    opened: Mutex<Vec<Opened>>,
    sees_images: Mutex<Option<bool>>,
}

#[async_trait]
impl LlmProvider for Scripted {
    async fn stream_chat(
        &self,
        request: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        self.requests.lock().unwrap().push(request);
        let reply = self.replies.lock().unwrap().pop_front();
        let response = match reply {
            Some(Reply::Say(response)) => response,
            Some(Reply::Refuse(why)) => {
                return Err(LlmError::Api {
                    status: 400,
                    message: why.into(),
                })
            }
            Some(Reply::RefuseImages { by_model }) => {
                let message = "no images".to_owned();
                if by_model {
                    *self.sees_images.lock().unwrap() = Some(false);
                    return Err(LlmError::ImagesUnsupported { message });
                }
                return Err(LlmError::ImageRefused { message });
            }
            Some(Reply::Break(text)) => {
                let _ = tx.send(StreamEvent::TextDelta(text.into())).await;
                return Err(LlmError::Api {
                    status: 500,
                    message: "the connection broke".into(),
                });
            }
            Some(Reply::Hang) => std::future::pending().await,
            None => say("done"),
        };
        if let Some(thinking) = &response.thinking {
            let _ = tx.send(StreamEvent::ThinkingDelta(thinking.clone())).await;
        }
        if !response.content.is_empty() {
            let _ = tx
                .send(StreamEvent::TextDelta(response.content.clone()))
                .await;
            let _ = tx.send(StreamEvent::Usage(response.usage.clone())).await;
        }
        Ok(response)
    }

    fn facts(&self, _model: &str) -> ModelFacts {
        ModelFacts {
            images: *self.sees_images.lock().unwrap(),
            ..ModelFacts::default()
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(self.served_models().await?.unwrap_or_default())
    }

    async fn served_models(&self) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        let listing = self.listing.lock().unwrap().clone();
        let model = |id: &&str| ModelInfo {
            id: (*id).to_owned(),
            ..ModelInfo::default()
        };
        match listing {
            Listing::Models(ids) => Ok(Some(ids.iter().map(model).collect())),
            Listing::None => Ok(None),
            Listing::Refuse => Err(LlmError::Unauthorized(401)),
            Listing::Hang => std::future::pending().await,
        }
    }
}

fn say(content: &str) -> ChatResponse {
    ChatResponse {
        content: content.into(),
        usage: TokenUsage {
            prompt_tokens: 40,
            completion_tokens: 2,
            total_tokens: 42,
            ..TokenUsage::default()
        },
        ..ChatResponse::default()
    }
}

fn call(tool: &str, arguments: Value) -> Reply {
    let call = ToolCall {
        id: "call-1".into(),
        name: tool.into(),
        arguments,
        argument_error: None,
    };
    Reply::Say(ChatResponse {
        tool_calls: vec![call],
        ..ChatResponse::default()
    })
}

fn edit_guide() -> Reply {
    call(
        "edit_file",
        json!({ "path": "guide.md", "old_text": "30", "new_text": "60" }),
    )
}

/// What a request of the agent is answered with; `None` leaves it open.
type Answer = Option<fn() -> Value>;

fn allow_once() -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": "allow-once" } })
}

fn deny() -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": "deny" } })
}

/// A credential store that is slow when asked to be: the next look at `account` waits.
#[derive(Clone)]
struct Vault {
    store: MemorySecretStore,
    held: Arc<Mutex<Option<Hold>>>,
}

struct Hold {
    account: String,
    reached: tokio::sync::oneshot::Sender<()>,
    released: std::sync::mpsc::Receiver<()>,
}

impl Vault {
    /// Resolves once somebody looks at `account`, who then waits until the sender is dropped.
    fn hold(
        &self,
        account: String,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (reached, somebody) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel();
        *self.held.lock().unwrap() = Some(Hold {
            account,
            reached,
            released,
        });
        (somebody, release)
    }
}

impl SecretStore for Vault {
    fn get_secret(&self, account: &str) -> Result<Option<String>, SecretStoreError> {
        let hold = {
            let mut held = self.held.lock().unwrap();
            held.take_if(|hold| hold.account == account)
        };
        let found = self.store.get_secret(account);
        if let Some(hold) = hold {
            let _ = hold.reached.send(());
            let _ = hold.released.recv();
        }
        found
    }

    fn set_secret(&self, account: &str, secret: &str) -> Result<(), SecretStoreError> {
        self.store.set_secret(account, secret)
    }

    fn delete_secret(&self, account: &str) -> Result<(), SecretStoreError> {
        self.store.delete_secret(account)
    }
}

/// The editor's side of the pipe, in a workspace containing `guide.md` and `.env`.
struct Editor {
    dir: Arc<TempDir>,
    to_agent: Option<DuplexStream>,
    from_agent: Lines<BufReader<DuplexStream>>,
    served: JoinHandle<std::io::Result<()>>,
    provider: Arc<Scripted>,
    secrets: Vault,
    next_id: i64,
    /// Every line the agent wrote, as it wrote it.
    lines: Vec<String>,
    /// The agent's own notifications, those under `_codevello/`.
    told: Vec<Value>,
    answer: Answer,
    /// Files with unsaved changes, by name.
    open: BTreeMap<String, String>,
    /// The files the agent asked the editor for.
    looked_up: Vec<PathBuf>,
    /// No connection can be opened, as with a key that is missing.
    refuse_connection: Arc<AtomicBool>,
}

/// A finished request: its result or error, and what the agent sent meanwhile.
struct Finished {
    outcome: Result<Value, Value>,
    updates: Vec<Value>,
    asked: Vec<Value>,
}

impl Finished {
    fn result(&self) -> &Value {
        self.outcome.as_ref().unwrap()
    }

    fn error_code(&self) -> i64 {
        self.outcome.as_ref().unwrap_err()["code"].as_i64().unwrap()
    }

    /// The updates of one kind, in order.
    fn updates(&self, kind: &str) -> Vec<&Value> {
        let of_kind = |update: &&Value| update["sessionUpdate"] == kind;
        self.updates.iter().filter(of_kind).collect()
    }

    fn text(&self, kind: &str) -> String {
        let chunks = self.updates(kind).into_iter();
        chunks
            .map(|chunk| chunk["content"]["text"].as_str().unwrap())
            .collect()
    }
}

impl Editor {
    /// An agent that has not been greeted yet.
    fn start(replies: impl IntoIterator<Item = Reply>) -> Self {
        let dir = tempdir().unwrap();
        let work = dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("guide.md"), "timeout = 30\n").unwrap();
        fs::write(work.join(".env"), "TOKEN=hidden\n").unwrap();
        Self::start_in(Arc::new(dir), replies)
    }

    /// Another agent for the same user and workspace, as a second window starts one.
    fn start_in(dir: Arc<TempDir>, replies: impl IntoIterator<Item = Reply>) -> Self {
        let provider = Arc::new(Scripted {
            replies: Mutex::new(replies.into_iter().collect()),
            requests: Mutex::default(),
            listing: Mutex::new(Listing::Models(&["small", "large"])),
            listed: AtomicUsize::new(0),
            opened: Mutex::default(),
            sees_images: Mutex::default(),
        });
        // What the program does on its own would come between the answers a test waits for.
        let org = dir.path().join("org");
        if !org.exists() {
            fs::create_dir_all(&org).unwrap();
            fs::write(org.join("config.toml"), NO_DISCOVERY).unwrap();
        }
        let redactor = SecretRedactor::new();
        let secrets = Vault {
            store: MemorySecretStore::new(redactor.clone()),
            held: Arc::default(),
        };
        let scripted = provider.clone();
        let refuse_connection = Arc::new(AtomicBool::new(false));
        let refused = refuse_connection.clone();
        let host = Host {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(dir.path().join("config"), Some(dir.path().join("org"))),
            secrets: Arc::new(secrets.clone()),
            redactor,
            connect: Arc::new(move |profile, key, _redactor| {
                if refused.load(Ordering::SeqCst) {
                    return Err(LlmError::Unauthorized(401));
                }
                let headers = profile.extra_headers.values().cloned().collect();
                let opened = (profile.base_url.clone(), key, headers);
                scripted.opened.lock().unwrap().push(opened);
                Ok(Connection::with_provider(scripted.clone(), profile))
            }),
            version: "0.0.0-test",
        };
        let (to_agent, input) = tokio::io::duplex(PIPE_BYTES);
        let (output, from_agent) = tokio::io::duplex(PIPE_BYTES);
        Self {
            dir,
            to_agent: Some(to_agent),
            from_agent: BufReader::new(from_agent).lines(),
            served: tokio::spawn(serve(host, input, output)),
            provider,
            secrets,
            next_id: 0,
            lines: Vec::new(),
            told: Vec::new(),
            answer: Some(deny),
            open: BTreeMap::new(),
            looked_up: Vec::new(),
            refuse_connection,
        }
    }

    /// An agent that knows an editor with every capability.
    async fn greeted(replies: impl IntoIterator<Item = Reply>) -> Self {
        Self::start(replies).with_every_capability().await
    }

    /// [`Self::start_in`], greeted.
    async fn beside(dir: &Arc<TempDir>, replies: impl IntoIterator<Item = Reply>) -> Self {
        let editor = Self::start_in(dir.clone(), replies);
        editor.with_every_capability().await
    }

    async fn with_every_capability(mut self) -> Self {
        let capabilities = json!({
            "session": { "notices": {}, "compaction": {} },
            "elicitation": { "form": {} },
            "fs": { "readTextFile": true },
            "_meta": { "codevello/extensions": { "mcp": 1 } },
        });
        self.greet(capabilities).await;
        self
    }

    async fn greet(&mut self, capabilities: Value) -> Value {
        let params = json!({ "protocolVersion": 1, "clientCapabilities": capabilities });
        self.call("initialize", params).await.result().clone()
    }

    fn work(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path().join("work")).unwrap()
    }

    fn guide(&self) -> String {
        fs::read_to_string(self.work().join("guide.md")).unwrap()
    }

    async fn write(&mut self, line: &str) {
        let pipe = self.to_agent.as_mut().unwrap();
        pipe.write_all(line.as_bytes()).await.unwrap();
        pipe.write_all(b"\n").await.unwrap();
    }

    async fn send(&mut self, message: Value) {
        self.write(&message.to_string()).await;
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await;
    }

    /// Sends a request and returns its id.
    async fn request(&mut self, method: &str, params: Value) -> i64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        id
    }

    /// The agent's next message.
    async fn read(&mut self) -> Value {
        let line = tokio::time::timeout(PATIENCE, self.from_agent.next_line());
        let line = line.await.expect("the agent wrote nothing").unwrap();
        let line = line.expect("the agent closed the connection");
        let message: Value = serde_json::from_str(&line).expect("a line that is not JSON");
        assert_eq!(message["jsonrpc"], "2.0", "{line}");
        self.lines.push(line);
        message
    }

    /// Whether `message` is one of the agent's own notifications, which is then kept.
    fn keep_own(&mut self, message: &Value) -> bool {
        let method = message["method"].as_str().unwrap_or_default();
        let own = method.starts_with("_codevello/");
        if own {
            self.told.push(message.clone());
        }
        own
    }

    /// Reads until `id` is answered, answering what the agent asks meanwhile.
    async fn finish(&mut self, id: i64) -> Finished {
        let (mut updates, mut asked) = (Vec::new(), Vec::new());
        loop {
            let message = self.read().await;
            if message.get("method").is_none() {
                assert_eq!(message["id"], id, "an answer to another request: {message}");
                let failed = message.get("error").cloned();
                let outcome = failed.map_or_else(|| Ok(message["result"].clone()), Err);
                return Finished {
                    outcome,
                    updates,
                    asked,
                };
            }
            if message.get("id").is_none() && self.keep_own(&message) {
                continue;
            }
            if message.get("id").is_none() {
                assert_eq!(message["method"], "session/update", "{message}");
                updates.push(message["params"]["update"].clone());
                continue;
            }
            if self.shows(&message).await {
                continue;
            }
            if let Some(result) = self.answer {
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result() });
                self.send(answer).await;
            }
            asked.push(message);
        }
    }

    /// Answers `message` if it asks what a file holds: with the text in the editor, or the one
    /// that is saved.
    async fn shows(&mut self, message: &Value) -> bool {
        if message["method"] != "fs/read_text_file" {
            return false;
        }
        let path = message["params"]["path"].as_str().unwrap();
        let name = Path::new(path).file_name().unwrap().to_str().unwrap();
        assert_ne!(name, ".env", "a protected file was asked for");
        self.looked_up.push(path.into());
        let text = self.open.get(name).cloned();
        let answer = match text.or_else(|| fs::read_to_string(path).ok()) {
            Some(text) => {
                json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "content": text } })
            }
            None => {
                json!({ "jsonrpc": "2.0", "id": message["id"], "error": { "code": -32002, "message": "none" } })
            }
        };
        self.send(answer).await;
        true
    }

    /// Reads until the agent asks for something, and returns the question.
    async fn question(&mut self) -> Value {
        loop {
            let message = self.read().await;
            if message.get("id").is_some() && !self.shows(&message).await {
                assert!(message.get("method").is_some(), "it ended: {message}");
                return message;
            }
        }
    }

    async fn choose(&mut self, question: &Value, option: &str) {
        let outcome = json!({ "outcome": { "outcome": "selected", "optionId": option } });
        let answer = json!({ "jsonrpc": "2.0", "id": question["id"], "result": outcome });
        self.send(answer).await;
    }

    async fn call(&mut self, method: &str, params: Value) -> Finished {
        let id = self.request(method, params).await;
        self.finish(id).await
    }

    /// Opens a session in the workspace and returns its id.
    async fn session(&mut self) -> String {
        let params = json!({ "cwd": self.work(), "mcpServers": [] });
        let opened = self.call("session/new", params).await;
        let commands = loop {
            let message = self.read().await;
            if !self.keep_own(&message) {
                break message;
            }
        };
        let update = &commands["params"]["update"];
        assert_eq!(update["sessionUpdate"], "available_commands_update");
        assert_eq!(update["availableCommands"][0]["name"], "compact");
        opened.result()["sessionId"].as_str().unwrap().to_owned()
    }

    /// [`Self::model_asked`] for a turn that reads files on the way.
    async fn files_read_until_asked(&mut self, count: usize) {
        let asked = async {
            while self.provider.requests.lock().unwrap().len() < count {
                let message = tokio::time::timeout(Duration::from_millis(5), self.read()).await;
                if let Ok(message) = message {
                    self.shows(&message).await;
                }
            }
        };
        let asked = tokio::time::timeout(PATIENCE, asked).await;
        asked.expect("the model was not asked");
    }

    /// Waits until the model was asked for the `count`th time.
    async fn model_asked(&self, count: usize) {
        let asked = async {
            while self.provider.requests.lock().unwrap().len() < count {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let asked = tokio::time::timeout(PATIENCE, asked).await;
        asked.expect("the model was not asked");
    }

    /// `session/load` or `session/resume` in the workspace.
    async fn reopen(&mut self, method: &str, session: &str) -> Finished {
        let params = json!({ "sessionId": session, "cwd": self.work(), "mcpServers": [] });
        self.call(method, params).await
    }

    /// The file `session` is saved in.
    fn saved(&self, session: &str) -> PathBuf {
        let sessions = self.dir.path().join("config/sessions");
        sessions.join(format!("{session}.json"))
    }

    /// The titles `session/list` answers with, for the workspace.
    async fn titles(&mut self) -> Vec<String> {
        let params = json!({ "cwd": self.work() });
        let listed = self.call("session/list", params).await;
        let sessions = listed.result()["sessions"].as_array().unwrap().iter();
        sessions
            .map(|session| session["title"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn prompt(&mut self, session: &str, text: &str) -> i64 {
        let prompt = json!([{ "type": "text", "text": text }]);
        self.request(
            "session/prompt",
            json!({ "sessionId": session, "prompt": prompt }),
        )
        .await
    }

    async fn turn(&mut self, session: &str, text: &str) -> Finished {
        let id = self.prompt(session, text).await;
        self.finish(id).await
    }

    /// What the model was sent in its `index`th request, last message first.
    fn told(&self, index: usize) -> String {
        let requests = self.provider.requests.lock().unwrap();
        requests[index].messages.last().unwrap().content.clone()
    }

    /// Hangs up, as an editor that quits does, and waits for the agent to end.
    async fn hang_up(mut self) -> std::io::Result<()> {
        drop(self.to_agent.take());
        let served = tokio::time::timeout(PATIENCE, &mut self.served);
        served.await.expect("the agent kept running").unwrap()
    }
}

#[tokio::test]
async fn a_change_can_be_compared_again_in_a_reopened_chat() {
    let write =
        |path: &str, content: &str| call("write_file", json!({ "path": path, "content": content }));
    let secret = "api_key = \"abcdefgh12345678\"\n";
    let replies = [
        edit_guide(),
        write("new.txt", "new\n"),
        write("login.txt", secret),
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let done = editor.turn(&session, "go").await;
    let change = |update: &Value| update["_meta"]["codevello/change"].clone();
    let finished = |update: &&&Value| update["status"] == "completed";
    let live = done.updates("tool_call_update");
    let live: Vec<Value> = live.iter().filter(finished).map(|u| change(u)).collect();
    assert_eq!(live[0]["path"], "guide.md");
    assert!(
        live.iter().all(|change| change["id"].is_string()),
        "{live:?}"
    );
    let get = |id: &Value| json!({ "sessionId": session, "id": id });
    let of_secret = editor
        .call("_codevello/changes/get", get(&live[2]["id"]))
        .await;
    assert_eq!(of_secret.result()["after"], secret);

    editor
        .call("session/close", json!({ "sessionId": session }))
        .await
        .result();
    let reopened = editor.reopen("session/load", &session).await;
    let told: Vec<Value> = reopened
        .updates("tool_call")
        .into_iter()
        .map(change)
        .collect();
    assert_eq!(told[..2], live[..2]);
    assert_eq!(
        told[2]["id"],
        Value::Null,
        "a credential is not written down"
    );
    let texts = editor
        .call("_codevello/changes/get", get(&told[0]["id"]))
        .await;
    let expected =
        json!({ "path": "guide.md", "before": "timeout = 30\n", "after": "timeout = 60\n" });
    assert_eq!(*texts.result(), expected);
    let created = editor
        .call("_codevello/changes/get", get(&told[1]["id"]))
        .await;
    assert_eq!(created.result()["before"], Value::Null);

    let kept = editor.saved(&session).with_extension("changes");
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 2);
    for id in [&live[2]["id"], &json!("unknown"), &json!("../guide")] {
        let refused = editor.call("_codevello/changes/get", get(id)).await;
        assert_eq!(refused.outcome.unwrap_err()["data"]["reason"], "not_kept");
    }
    editor
        .call("session/delete", json!({ "sessionId": session }))
        .await
        .result();
    assert!(!kept.exists());
}

/// `(path, action)` of every file in the answer to an undo.
fn actions(undone: &Finished) -> Vec<(&str, &str)> {
    let files = undone.result()["files"].as_array().unwrap().iter();
    files
        .map(|file| {
            (
                file["path"].as_str().unwrap(),
                file["action"].as_str().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn changes_are_taken_back_only_where_nobody_else_touched_the_file() {
    let write =
        |path: &str, content: &str| call("write_file", json!({ "path": path, "content": content }));
    let replies = [
        edit_guide(),
        call(
            "edit_file",
            json!({ "path": "guide.md", "old_text": "60", "new_text": "90" }),
        ),
        write("new.txt", "new\n"),
        write("touched.txt", "agent\n"),
        write("typing.txt", "agent\n"),
        write("src/deep.txt", "deep\n"),
        Reply::Say(say("Changed.")),
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let done = editor.turn(&session, "go").await;
    let calls = done.updates("tool_call_update").into_iter();
    let ids = calls.map(|update| &update["_meta"]["codevello/change"]["id"]);
    let ids: Vec<Value> = ids.filter(|id| id.is_string()).cloned().collect();
    assert_eq!(ids.len(), 6);
    fs::write(editor.work().join("touched.txt"), "agent and me\n").unwrap();
    editor
        .open
        .insert("typing.txt".into(), "agent\nand me".into());

    let undo = |check: bool| json!({ "sessionId": session, "changes": ids, "check": check });
    let expected = [
        ("guide.md", "restore"),
        ("new.txt", "delete"),
        ("touched.txt", "keep"),
        ("typing.txt", "keep"),
        ("src/deep.txt", "delete"),
    ];
    let checked = editor.call("_codevello/changes/undo", undo(true)).await;
    assert_eq!(actions(&checked), expected);
    assert_eq!(checked.result()["commands"], false);
    assert_eq!(
        checked.result()["files"][2]["reason"],
        "It was changed since."
    );
    assert_eq!(editor.guide(), "timeout = 90\n");

    let read_only = json!({ "sessionId": session, "modeId": "read-only" });
    editor.call("session/set_mode", read_only).await.result();
    let refused = editor.call("_codevello/changes/undo", undo(false)).await;
    assert!(actions(&refused)
        .iter()
        .all(|(_, action)| *action == "keep"));
    let asks = json!({ "sessionId": session, "modeId": "ask" });
    editor.call("session/set_mode", asks).await.result();

    let undone = editor.call("_codevello/changes/undo", undo(false)).await;
    assert_eq!(actions(&undone), expected);
    assert_eq!(editor.guide(), "timeout = 30\n");
    let text = |name: &str| fs::read_to_string(editor.work().join(name)).ok();
    assert_eq!(text("new.txt"), None);
    assert_eq!(text("src/deep.txt"), None);
    assert_eq!(text("touched.txt").as_deref(), Some("agent and me\n"));
    assert_eq!(text("typing.txt").as_deref(), Some("agent\n"));

    let asked = editor.provider.requests.lock().unwrap().len();
    editor.turn(&session, "And now?").await.result();
    {
        let requests = editor.provider.requests.lock().unwrap();
        let messages = &requests[asked].messages;
        let note = &messages[messages.len() - 2].content;
        assert!(note.contains("before your changes: `guide.md`."), "{note}");
        assert!(
            note.contains("are deleted: `new.txt`, `src/deep.txt`."),
            "{note}"
        );
        assert!(!note.contains("touched.txt"), "{note}");
    }
    editor
        .call("session/close", json!({ "sessionId": session }))
        .await
        .result();
    let reopened = editor.reopen("session/load", &session).await;
    let calls = reopened.updates("tool_call").into_iter();
    let undone: Vec<bool> = calls
        .map(|update| {
            update["_meta"]["codevello/change"]["undone"]
                .as_bool()
                .unwrap()
        })
        .collect();
    assert_eq!(undone, [true, true, true, false, false, true]);
    assert_eq!(reopened.text("user_message_chunk"), "goAnd now?");
}

#[tokio::test]
async fn taking_back_names_commands_and_waits_for_the_answer_to_end() {
    let command = if cfg!(windows) {
        "Write-Output 1"
    } else {
        "echo 1"
    };
    let replies = [
        edit_guide(),
        call("run_shell", json!({ "command": command })),
        Reply::Say(say("Done.")),
        Reply::Hang,
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let done = editor.turn(&session, "go").await;
    let calls = done.updates("tool_call_update").into_iter();
    let ids = calls.map(|update| update["_meta"]["codevello/change"]["id"].clone());
    let ids: Vec<Value> = ids.filter(Value::is_string).collect();
    let undo = json!({ "sessionId": session, "changes": ids });

    let running = editor.prompt(&session, "more").await;
    editor.model_asked(4).await;
    let busy = editor
        .request("_codevello/changes/undo", undo.clone())
        .await;
    let busy = editor.finish(busy).await.outcome.unwrap_err();
    assert_eq!(busy["data"]["reason"], "busy");
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    editor.finish(running).await.result();

    let undone = editor.call("_codevello/changes/undo", undo.clone()).await;
    assert_eq!(undone.result()["commands"], true);
    assert_eq!(editor.guide(), "timeout = 30\n");
    let again = editor.call("_codevello/changes/undo", undo).await;
    assert_eq!(
        again.outcome.unwrap_err()["data"]["reason"],
        "nothing_to_undo"
    );
}

#[tokio::test]
async fn unsaved_text_is_read_and_never_passed_over() {
    let read = |path: &str| call("read_file", json!({ "path": path }));
    let replies = [
        read("guide.md"),
        read(".env"),
        edit_guide(),
        edit_guide(),
        edit_guide(),
        Reply::Say(say("Done.")),
    ];
    let mut editor = Editor::greeted(replies).await;
    let session = editor.session().await;
    let auto = json!({ "sessionId": session, "modeId": "auto" });
    editor.call("session/set_mode", auto).await.result();
    let typed = "timeout = 30 # typed\n";
    editor.open.insert("guide.md".into(), typed.into());

    let turn = editor.prompt(&session, "Look at @guide.md").await;
    // Refused: the file stays as it is.
    let question = editor.question().await;
    let call = &question["params"]["toolCall"];
    assert_eq!(question["method"], "session/request_permission");
    assert_eq!(call["_meta"]["codevello/unsaved"]["path"], "guide.md");
    assert!(editor.told(0).contains("30 # typed"));
    assert!(
        editor.told(1).contains("not saved yet"),
        "{}",
        editor.told(1)
    );
    assert!(editor.told(1).contains("30 # typed"));
    assert!(editor.told(2).contains("protected"), "{}", editor.told(2));
    editor.choose(&question, "deny").await;

    // Said to be saved while it is not: asked once more, then saved indeed.
    let question = editor.question().await;
    assert!(
        editor.told(3).contains("did not let you"),
        "{}",
        editor.told(3)
    );
    editor.choose(&question, "continue").await;
    let question = editor.question().await;
    assert_eq!(editor.guide(), "timeout = 30\n");
    fs::write(
        editor.work().join("guide.md"),
        editor.open.remove("guide.md").unwrap(),
    )
    .unwrap();
    editor.choose(&question, "continue").await;

    // The third edit no longer finds its text, which only goes to the model.
    editor.finish(turn).await.result();
    assert_eq!(editor.guide(), "timeout = 60 # typed\n");
}

#[tokio::test]
async fn what_is_typed_during_an_approval_stops_the_change() {
    let mut editor = Editor::greeted([edit_guide(), Reply::Say(say("Done."))]).await;
    let session = editor.session().await;
    let turn = editor.prompt(&session, "go").await;
    let question = editor.question().await;
    assert_eq!(question["params"]["options"][0]["optionId"], "allow-once");
    editor
        .open
        .insert("guide.md".into(), "timeout = 31\n".into());
    editor.choose(&question, "allow-once").await;
    editor.finish(turn).await.result();

    assert_eq!(editor.guide(), "timeout = 30\n");
    assert!(
        editor.told(1).contains("edited meanwhile"),
        "{}",
        editor.told(1)
    );
}

#[tokio::test]
async fn an_editor_that_cannot_show_files_is_not_asked_for_them() {
    let mut editor = Editor::start([edit_guide()]);
    editor
        .greet(json!({ "fs": { "readTextFile": false } }))
        .await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let done = editor.turn(&session, "go").await;
    assert_eq!(done.asked.len(), 1);
    assert_eq!(editor.guide(), "timeout = 60\n");
    assert!(!editor
        .lines
        .iter()
        .any(|line| line.contains("fs/read_text_file")));
}

#[tokio::test]
async fn a_failed_request_is_repeated_without_the_prompt_or_the_tools_before_it() {
    let replies = [
        edit_guide(),
        Reply::Break("Half an ans"),
        Reply::Refuse("overloaded"),
        Reply::Say(say("Done.")),
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let retry = json!({
        "sessionId": session, "prompt": [], "_meta": { "codevello/retry": true },
    });

    let nothing = editor.call("session/prompt", retry.clone()).await;
    assert_eq!(nothing.error_code(), -32600);
    let broken = editor.turn(&session, "Use 60 seconds").await;
    assert_eq!(broken.text("agent_message_chunk"), "Half an ans");
    assert!(broken.outcome.is_err());
    let refused = editor.call("session/prompt", retry.clone()).await;
    assert!(refused.outcome.is_err());
    // By hand, as a second run of the tool would undo it.
    fs::write(editor.work().join("guide.md"), "timeout = 30 of mine\n").unwrap();
    let done = editor.call("session/prompt", retry.clone()).await;

    assert_eq!(done.result()["stopReason"], "end_turn");
    assert_eq!(done.text("agent_message_chunk"), "Done.");
    assert_eq!(done.updates("tool_call"), Vec::<&Value>::new());
    assert_eq!(editor.guide(), "timeout = 30 of mine\n");
    {
        let requests = editor.provider.requests.lock().unwrap();
        let said = |index: usize| {
            let messages = requests[index].messages.iter();
            let said = messages.map(|message| (message.role, message.content.clone()));
            said.collect::<Vec<_>>()
        };
        assert_eq!(requests.len(), 4);
        assert_eq!((said(1), said(1)), (said(2), said(3)));
    }
    let nothing = editor.call("session/prompt", retry).await;
    assert_eq!(nothing.error_code(), -32600);
    assert_eq!(
        editor.turn(&session, "Thanks").await.result()["stopReason"],
        "end_turn"
    );

    editor
        .call("session/close", json!({ "sessionId": session }))
        .await
        .result();
    let reopened = editor.reopen("session/load", &session).await;
    assert_eq!(reopened.text("user_message_chunk"), "Use 60 secondsThanks");
    assert_eq!(reopened.text("agent_message_chunk"), "Done.done");
    assert_eq!(reopened.updates("tool_call").len(), 1);
}

#[tokio::test]
async fn a_message_that_was_never_sent_is_sent_by_trying_again() {
    let mut editor = Editor::greeted([Reply::Say(say("Hello."))]).await;
    editor.refuse_connection.store(true, Ordering::SeqCst);
    let session = editor.session().await;
    let failed = editor.turn(&session, "Hi there").await;
    assert!(failed.outcome.is_err());
    assert!(editor.provider.requests.lock().unwrap().is_empty());

    editor.refuse_connection.store(false, Ordering::SeqCst);
    let retry = json!({
        "sessionId": session, "prompt": [], "_meta": { "codevello/retry": true },
    });
    let done = editor.call("session/prompt", retry).await;
    assert_eq!(done.text("agent_message_chunk"), "Hello.");
    assert_eq!(editor.told(0), "Hi there");
}

#[tokio::test]
async fn a_turn_streams_the_answer_and_ends() {
    let thought = ChatResponse {
        thinking: Some("Let me see.".into()),
        ..say("Hello **there**.")
    };
    let mut editor = Editor::start([Reply::Say(thought)]);

    let greeting = editor.greet(json!({})).await;
    assert_eq!(greeting["protocolVersion"], 1);
    assert_eq!(greeting["agentInfo"]["name"], "codevello");
    assert_eq!(greeting["agentInfo"]["version"], "0.0.0-test");
    let capabilities = &greeting["agentCapabilities"];
    assert_eq!(capabilities["promptCapabilities"]["embeddedContext"], true);
    assert_eq!(
        capabilities["_meta"]["codevello/extensions"]["connections"],
        1
    );

    let params = json!({ "cwd": editor.work(), "mcpServers": [] });
    let opened = editor.call("session/new", params).await;
    let session = opened.result()["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(opened.result()["modes"]["currentModeId"], "ask");
    let options = opened.result()["configOptions"].as_array().unwrap();
    let ids: Vec<&str> = options.iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["mode", "model"]);

    let turn = editor.turn(&session, "hi").await;

    assert_eq!(turn.result()["stopReason"], "end_turn");
    assert_eq!(turn.text("agent_thought_chunk"), "Let me see.");
    assert_eq!(turn.text("agent_message_chunk"), "Hello **there**.");
    let usage = turn.updates("usage_update");
    assert_eq!(usage.last().unwrap()["used"], 42);
    assert!(usage.last().unwrap()["size"].as_u64().unwrap() > 0);
    assert_eq!(turn.asked, [] as [Value; 0]);
    assert_eq!(editor.told(0), "hi");
    editor.hang_up().await.unwrap();
}

#[tokio::test]
async fn an_approved_edit_shows_both_texts_and_is_written() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;

    let turn = editor.turn(&session, "raise the timeout").await;

    let [asked] = turn.asked.as_slice() else {
        panic!("expected exactly one request: {:?}", turn.asked);
    };
    assert_eq!(asked["method"], "session/request_permission");
    let params = &asked["params"];
    assert_eq!(params["sessionId"], session.as_str());
    let shown = &params["toolCall"]["content"][0];
    let path = editor.work().join("guide.md");
    assert_eq!(shown["type"], "diff");
    assert_eq!(shown["path"], path.to_string_lossy().as_ref());
    assert_eq!(shown["oldText"], "timeout = 30\n");
    assert_eq!(shown["newText"], "timeout = 60\n");
    // In `ask` mode every change is asked for, so "for the session" would be a lie.
    let options = params["options"].as_array().unwrap();
    let offered: Vec<&str> = options
        .iter()
        .map(|option| option["optionId"].as_str().unwrap())
        .collect();
    assert_eq!(offered, ["allow-once", "deny"]);

    let started = turn.updates("tool_call");
    assert_eq!(started[0]["kind"], "edit");
    assert_eq!(started[0]["toolCallId"], params["toolCall"]["toolCallId"]);
    let finished = turn.updates("tool_call_update");
    let last = finished.last().unwrap();
    assert_eq!(last["status"], "completed");
    assert_eq!(last["content"][0]["newText"], "timeout = 60\n");
    assert_eq!(turn.result()["stopReason"], "end_turn");
    assert_eq!(editor.guide(), "timeout = 60\n");
}

/// A model may number its calls from one in every answer, as the scripted one does.
#[tokio::test]
async fn a_call_id_the_model_repeats_is_a_new_call_for_the_editor() {
    let replies = [
        edit_guide(),
        Reply::Say(say("Left as it is.")),
        edit_guide(),
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(deny);
    let session = editor.session().await;

    let first = editor.turn(&session, "raise the timeout").await;
    let second = editor.turn(&session, "try again").await;

    let id = |turn: &Finished| turn.updates("tool_call")[0]["toolCallId"].clone();
    assert_ne!(id(&first), id(&second));
    // Within one call, every message names the same id.
    for turn in [&first, &second] {
        assert_eq!(turn.asked[0]["params"]["toolCall"]["toolCallId"], id(turn));
        let finished = turn.updates("tool_call_update");
        assert_eq!(finished.last().unwrap()["toolCallId"], id(turn));
    }
}

#[tokio::test]
async fn anything_but_an_offered_approval_writes_nothing() {
    let answers: [Answer; 5] = [
        Some(deny),
        Some(|| json!({ "outcome": { "outcome": "cancelled" } })),
        // Not on offer for a file in `ask` mode, so it cannot be taken.
        Some(|| json!({ "outcome": { "outcome": "selected", "optionId": "allow-session" } })),
        Some(|| json!({ "outcome": { "outcome": "selected", "optionId": "yes" } })),
        Some(|| json!({})),
    ];
    for answer in answers {
        let mut editor = Editor::greeted([edit_guide()]).await;
        editor.answer = answer;
        let session = editor.session().await;

        let turn = editor.turn(&session, "raise the timeout").await;

        assert_eq!(turn.asked.len(), 1);
        let finished = turn.updates("tool_call_update");
        assert_eq!(finished.last().unwrap()["status"], "failed");
        assert_eq!(turn.result()["stopReason"], "end_turn");
        assert_eq!(editor.guide(), "timeout = 30\n");
        assert!(editor.told(1).contains("rejected"), "{}", editor.told(1));
    }
}

#[tokio::test]
async fn read_only_refuses_a_change_without_asking() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let choose = |value: &str| json!({ "sessionId": session, "configId": "mode", "value": value });

    let unknown = editor
        .call("session/set_config_option", choose("yolo"))
        .await;
    assert_eq!(unknown.error_code(), -32602);
    let chosen = editor
        .call("session/set_config_option", choose("read-only"))
        .await;
    assert_eq!(
        chosen.result()["configOptions"][0]["currentValue"],
        "read-only"
    );
    assert_eq!(
        chosen.updates("current_mode_update")[0]["currentModeId"],
        "read-only"
    );

    let turn = editor.turn(&session, "raise the timeout").await;

    assert!(turn.asked.is_empty(), "{:?}", turn.asked);
    let finished = turn.updates("tool_call_update");
    assert_eq!(finished.last().unwrap()["status"], "failed");
    assert_eq!(editor.guide(), "timeout = 30\n");
}

#[tokio::test]
async fn the_mode_can_be_set_the_older_way_and_the_editor_is_told() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;

    let set = json!({ "sessionId": session, "modeId": "auto-edit" });
    let changed = editor.call("session/set_mode", set).await;

    // An editor that still knows this mode gets the stricter one that asks, and is told.
    let options = &changed.updates("config_option_update")[0]["configOptions"];
    assert_eq!(options[0]["currentValue"], "ask");
    let mode = changed.updates("current_mode_update");
    assert_eq!(mode[0]["currentModeId"], "ask");
    assert_eq!(changed.updates("notice")[0]["title"], "Mode changed to ask");
    let unknown = json!({ "sessionId": session, "modeId": "yolo" });
    let refused = editor.call("session/set_mode", unknown).await;
    assert_eq!(refused.error_code(), -32602);
}

#[tokio::test]
async fn a_cancelled_turn_says_so_and_the_session_goes_on() {
    let mut editor = Editor::greeted([Reply::Hang]).await;
    let session = editor.session().await;

    let stalled = editor.prompt(&session, "hi").await;
    let second = editor.turn(&session, "and this").await;
    assert_eq!(second.error_code(), -32600, "one prompt at a time");
    editor.model_asked(1).await;
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    let cancelled = editor.finish(stalled).await;
    let next = editor.turn(&session, "again").await;

    assert_eq!(cancelled.result()["stopReason"], "cancelled");
    assert_eq!(next.result()["stopReason"], "end_turn");
    assert_eq!(next.text("agent_message_chunk"), "done");
}

#[tokio::test]
async fn a_request_can_be_cancelled_by_its_id() {
    let mut editor = Editor::greeted([Reply::Hang]).await;
    let session = editor.session().await;

    let stalled = editor.prompt(&session, "hi").await;
    editor
        .notify("$/cancel_request", json!({ "requestId": stalled + 100 }))
        .await;
    editor
        .notify("$/cancel_request", json!({ "requestId": stalled }))
        .await;

    let cancelled = editor.finish(stalled).await;
    assert_eq!(cancelled.result()["stopReason"], "cancelled");
}

#[tokio::test]
async fn cancelling_while_an_approval_is_open_writes_nothing() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    // The request stays open, as it does while the user looks at the diff.
    editor.answer = None;
    let session = editor.session().await;

    let turn = editor.prompt(&session, "raise the timeout").await;
    let asked = loop {
        let message = editor.read().await;
        if message["method"] == "session/request_permission" {
            break message;
        }
    };
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    let cancelled = editor.finish(turn).await;
    // An editor answers the open request once it has cancelled; by then nobody waits for it.
    let late = json!({ "outcome": { "outcome": "selected", "optionId": "allow-once" } });
    editor
        .send(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": late }))
        .await;
    let next = editor.turn(&session, "again").await;

    assert_eq!(cancelled.result()["stopReason"], "cancelled");
    assert_eq!(next.result()["stopReason"], "end_turn");
    assert_eq!(editor.guide(), "timeout = 30\n");
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_shows_its_output_while_it_runs_and_when_it_ended() {
    let command = json!({ "command": "echo one; sleep 0.4; echo two; exit 3" });
    let mut editor = Editor::greeted([call("run_shell", command)]).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let turn = editor.turn(&session, "go").await;

    let id = &turn.updates("tool_call")[0]["toolCallId"];
    let updates = turn.updates("tool_call_update");
    let printed: Vec<_> = updates
        .iter()
        .filter(|update| update["rawOutput"]["output"].is_string())
        .collect();
    let [live, .., ended] = printed[..] else {
        panic!("{updates:?}");
    };
    let block =
        |text: &str| json!({ "type": "content", "content": { "type": "text", "text": text } });
    assert_eq!(
        **live,
        json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "content": [block("```\none\n```")],
            "rawOutput": { "output": "one\n" },
        })
    );
    assert_eq!(ended["status"], "failed");
    let content = json!([block("```\none\ntwo\n```"), block("exit code 3")]);
    assert_eq!(ended["content"], content);
    let raw = json!({ "summary": "exit code 3", "output": "one\ntwo\n" });
    assert_eq!(ended["rawOutput"], raw);
}

/// Whether the process is still there, asked the way a shell would.
#[cfg(unix)]
fn alive(pid: &str) -> bool {
    let probe = std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status();
    probe.unwrap().success()
}

/// A turn whose command has started and written its process id to `pid`.
#[cfg(unix)]
async fn with_running_command() -> (Editor, String, i64, String) {
    let command = json!({ "command": "echo $$ > pid; sleep 600" });
    let mut editor = Editor::greeted([call("run_shell", command)]).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let turn = editor.prompt(&session, "wait").await;
    let asked = loop {
        let message = editor.read().await;
        if message.get("id").is_some() {
            break message;
        }
    };
    assert_eq!(
        asked["params"]["toolCall"]["content"][0]["content"]["text"],
        "echo $$ > pid; sleep 600"
    );
    editor
        .send(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": allow_once() }))
        .await;
    // Only the file tells that the command runs: the agent has nothing to say until it ends.
    let file = editor.work().join("pid");
    let started = async {
        loop {
            let written = fs::read_to_string(&file).unwrap_or_default();
            if written.ends_with('\n') {
                break written.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let pid = tokio::time::timeout(PATIENCE, started).await;
    let pid = pid.expect("the command did not start");
    assert!(alive(&pid));
    (editor, session, turn, pid)
}

#[cfg(unix)]
async fn gone(pid: &str) -> bool {
    for _ in 0..200 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

#[cfg(unix)]
#[tokio::test]
async fn cancel_stops_the_command_the_turn_started() {
    let (mut editor, session, turn, pid) = with_running_command().await;

    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    let cancelled = editor.finish(turn).await;

    assert_eq!(cancelled.result()["stopReason"], "cancelled");
    assert!(gone(&pid).await, "the command outlived its turn");
}

#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_connection_stops_the_command_too() {
    let (editor, _session, _turn, pid) = with_running_command().await;

    editor.hang_up().await.unwrap();

    assert!(gone(&pid).await, "the command outlived the editor");
}

#[tokio::test]
async fn the_end_of_the_connection_ends_a_stalled_turn() {
    let mut editor = Editor::greeted([Reply::Hang]).await;
    let session = editor.session().await;
    editor.prompt(&session, "hi").await;

    editor.hang_up().await.unwrap();
}

#[tokio::test]
async fn broken_messages_are_answered_and_the_connection_survives() {
    let mut editor = Editor::start([]);
    let early = editor.call("session/new", json!({ "cwd": "/" })).await;
    assert_eq!(early.error_code(), -32600, "nothing before `initialize`");
    editor.greet(json!({})).await;

    // (line, code)
    let cases = [
        ("this is not json", -32700),
        ("{\"jsonrpc\":\"2.0\",\"id\":1", -32700),
        ("[]", -32600),
        ("42", -32600),
        ("{\"jsonrpc\":\"2.0\",\"id\":7}", -32600),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"initialize\"}",
            -32600,
        ),
    ];
    for (line, code) in cases {
        editor.write(line).await;
        let answer = editor.read().await;
        assert_eq!(answer["error"]["code"], code, "{line}: {answer}");
    }
    let long = "x".repeat(MAX_MESSAGE_BYTES + 1);
    editor.write(&long).await;
    let answer = editor.read().await;
    assert_eq!(answer["error"]["code"], -32600);
    assert!(answer["id"].is_null());

    // (method, params, code)
    let requests = [
        ("session/fork", json!({}), -32601),
        ("session/list", json!({ "cwd": "relative" }), -32602),
        ("session/list", json!({ "cursor": "2" }), -32602),
        ("_codevello/no/such", json!({}), -32601),
        ("_other/method", json!({}), -32601),
        ("session/new", json!({}), -32602),
        ("session/new", json!({ "cwd": "relative" }), -32602),
        ("session/new", json!([1, 2]), -32602),
        (
            "session/prompt",
            json!({ "sessionId": "sess_none", "prompt": [] }),
            -32002,
        ),
        ("session/set_mode", json!({ "sessionId": 7 }), -32602),
    ];
    for (method, params, code) in requests {
        let answer = editor.call(method, params.clone()).await;
        assert_eq!(answer.error_code(), code, "{method} {params}");
    }
    // Neither an unknown notification nor an answer nobody waits for is answered.
    editor.notify("session/unknown", json!({})).await;
    editor.write("").await;
    editor
        .send(json!({ "jsonrpc": "2.0", "id": 99, "result": {} }))
        .await;

    let session = editor.session().await;
    let turn = editor.turn(&session, "still there?").await;
    assert_eq!(turn.result()["stopReason"], "end_turn");
    editor.hang_up().await.unwrap();
}

fn question() -> Reply {
    let options = json!([
        { "label": "Postgres", "description": "What production runs." },
        { "label": "SQLite" },
    ]);
    call(
        "ask_user",
        json!({ "question": "Which database?", "options": options }),
    )
}

#[tokio::test]
async fn a_question_is_asked_as_a_form_and_the_answer_reaches_the_model() {
    // (the form's content, what the model is told)
    let cases = [
        (json!({ "choice": "SQLite" }), "SQLite"),
        (
            json!({ "choice": "SQLite", "answer": " Neither, use files. " }),
            "Neither, use files.",
        ),
    ];
    for (content, answer) in cases {
        let mut editor = Editor::greeted([question()]).await;
        let session = editor.session().await;
        let id = editor.prompt(&session, "set up storage").await;
        let asked = loop {
            let message = editor.read().await;
            if message.get("id").is_some() {
                break message;
            }
        };
        assert_eq!(asked["method"], "elicitation/create");
        let params = &asked["params"];
        assert_eq!(params["mode"], "form");
        assert_eq!(params["message"], "Which database?");
        let choices = &params["requestedSchema"]["properties"]["choice"]["oneOf"];
        assert_eq!(choices[0]["const"], "Postgres");
        let described = &params["_meta"]["codevello/question"]["options"];
        assert_eq!(described[0]["description"], "What production runs.");

        let result = json!({ "action": "accept", "content": content });
        editor
            .send(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": result }))
            .await;
        let turn = editor.finish(id).await;

        assert_eq!(turn.result()["stopReason"], "end_turn");
        assert!(editor.told(1).contains(answer), "{}", editor.told(1));
    }
}

/// The title and the outcome of the call hold only the beginning of each, so a chat that is
/// opened again is told the question and the answer in full beside them.
#[tokio::test]
async fn a_chat_opened_again_shows_a_question_and_its_answer_in_full() {
    let long = format!("Which database should the project use? {}", "x".repeat(80));
    let own = format!("Neither of them. {}", "y".repeat(80));
    // (the editor's reply, the answer that is kept)
    let cases = [
        (
            json!({ "action": "accept", "content": { "answer": own } }),
            json!(own),
        ),
        (json!({ "action": "decline" }), Value::Null),
    ];
    for (reply, kept) in cases {
        let options = json!([{ "label": "Postgres" }, { "label": "SQLite" }]);
        let asks = call("ask_user", json!({ "question": long, "options": options }));
        let mut editor = Editor::greeted([asks]).await;
        let session = editor.session().await;
        let id = editor.prompt(&session, "set up storage").await;
        let asked = loop {
            let message = editor.read().await;
            if message.get("id").is_some() {
                break message;
            }
        };
        let started = asked["params"]["toolCallId"].clone();
        assert!(started.is_string(), "the form names its call: {asked}");
        editor
            .send(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": reply }))
            .await;
        editor.finish(id).await;
        editor
            .call("session/close", json!({ "sessionId": session }))
            .await
            .result();

        let reopened = editor.reopen("session/load", &session).await;
        let calls = reopened.updates("tool_call");
        let call = calls
            .iter()
            .find(|call| call["name"] == "ask_user")
            .expect("the question is replayed");
        let told = &call["_meta"]["codevello/question"];
        assert_eq!(told["question"], long);
        assert_eq!(told["answer"], kept);
        editor.hang_up().await.unwrap();
    }
}

#[tokio::test]
async fn an_editor_without_forms_is_not_asked_and_one_without_notices_reads_them_as_text() {
    let cut_off = ChatResponse {
        truncated: true,
        ..say("An answer that ends mid")
    };
    let mut editor = Editor::start([question(), Reply::Say(cut_off)]);
    editor.greet(json!({})).await;
    let session = editor.session().await;

    let turn = editor.turn(&session, "set up storage").await;

    assert!(turn.asked.is_empty(), "{:?}", turn.asked);
    assert_eq!(turn.updates("notice").len(), 0);
    let answer = turn.text("agent_message_chunk");
    assert!(answer.contains("> **Answer cut off.**"), "{answer}");
}

#[tokio::test]
async fn an_editor_with_notices_gets_them_beside_the_answer() {
    let cut_off = ChatResponse {
        truncated: true,
        ..say("An answer that ends mid")
    };
    let mut editor = Editor::greeted([Reply::Say(cut_off)]).await;
    let session = editor.session().await;

    let turn = editor.turn(&session, "go on").await;

    let notices = turn.updates("notice");
    assert_eq!(notices[0]["severity"], "warning");
    assert_eq!(notices[0]["title"], "Answer cut off");
    assert_eq!(turn.text("agent_message_chunk"), "An answer that ends mid");
}

#[tokio::test]
async fn text_the_editor_supplies_is_attached_only_for_a_readable_file() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let uri = |name: &str| {
        let path = editor.work().join(name);
        url::Url::from_file_path(path).unwrap().to_string()
    };
    let embedded = |name: &str, text: &str| json!({ "type": "resource", "resource": { "uri": uri(name), "text": text } });
    let prompt = json!([
        { "type": "text", "text": "explain" },
        embedded("guide.md#L1-L1", "timeout = 31 (unsaved)"),
        embedded(".env", "TOKEN=hidden"),
        { "type": "resource_link", "uri": uri("guide.md"), "name": "guide.md" },
        { "type": "audio", "data": "", "mimeType": "audio/wav" },
    ]);

    let params = json!({ "sessionId": session, "prompt": prompt });
    let turn = editor.call("session/prompt", params).await;

    assert_eq!(turn.result()["stopReason"], "end_turn");
    let told = editor.told(0);
    assert!(told.contains("timeout = 31 (unsaved)"), "{told}");
    assert!(told.contains("guide.md#L1-L1"), "{told}");
    assert!(
        told.contains("timeout = 30"),
        "the linked file is read: {told}"
    );
    assert!(!told.contains("hidden"), "{told}");
    // One for the protected file, one for the recording, which this agent cannot read.
    let notices = turn.updates("notice");
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert_eq!(notices[0]["title"], "Not attached");
    let refused = notices[0]["description"].as_str().unwrap();
    assert!(refused.starts_with(".env: protected file"), "{refused}");
}

#[tokio::test]
async fn a_connection_is_tested_and_saved_and_its_key_goes_only_to_the_store() {
    let key = ["sk", "test", "0123456789abcdef"].join("-");
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let connection = json!({
        "name": "team",
        "provider": "openai_compatible",
        "baseUrl": "https://ai.example.internal/v1/",
        "model": "small",
    });
    let submitted = |extra: Value| {
        let mut params = json!({ "sessionId": session, "connection": connection });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        params
    };

    let tested = editor
        .call(
            "_codevello/connections/test",
            submitted(json!({ "apiKey": key })),
        )
        .await;
    assert_eq!(tested.result()["ok"], true, "{:?}", tested.outcome);
    assert_eq!(tested.result()["models"], json!(["small", "large"]));
    assert_eq!(
        editor.secrets.get_secret("profile:team").unwrap(),
        None,
        "a test stores nothing"
    );

    let extra = json!({ "apiKey": key, "models": ["small", "large"] });
    let saved = editor
        .call("_codevello/connections/save", submitted(extra))
        .await;

    let listed = saved.result();
    assert_eq!(listed["active"], "team");
    let team = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["name"] == "team")
        .unwrap();
    assert_eq!(team["hasKey"], true);
    assert_eq!(team["baseUrl"], "https://ai.example.internal/v1");
    assert_eq!(team["dataBoundary"], "external");
    assert_eq!(team["dataBoundaryLabel"], "Cloud");
    assert_eq!(
        editor
            .secrets
            .get_secret("profile:team")
            .unwrap()
            .as_deref(),
        Some(key.as_str())
    );
    let options = &saved.updates("config_option_update")[0]["configOptions"];
    assert_eq!(options[1]["currentValue"], "team::small");

    let config = fs::read_to_string(editor.dir.path().join("config/config.toml")).unwrap();
    assert!(config.contains("[profiles.team]"), "{config}");
    assert!(!config.contains(&key), "the key is in the configuration");
    let written = editor.lines.join("\n");
    assert!(!written.contains(&key), "the key came back over the wire");

    let choose = json!({ "sessionId": session, "configId": "model", "value": "team::large" });
    let chosen = editor.call("session/set_config_option", choose).await;
    assert_eq!(
        chosen.result()["configOptions"][1]["currentValue"],
        "team::large"
    );
    let unknown = json!({ "sessionId": session, "configId": "model", "value": "team::huge" });
    let refused = editor.call("session/set_config_option", unknown).await;
    assert_eq!(refused.error_code(), -32602);
}

#[tokio::test]
async fn a_connection_that_cannot_be_used_is_not_saved() {
    let mut editor = Editor::greeted([]).await;
    // (name, base URL, model)
    let cases = [
        ("demo", "https://ai.example.internal/v1", "small"),
        ("team", "file:///etc/passwd", "small"),
        ("team", "https://ai.example.internal/v1", ""),
        ("../team", "https://ai.example.internal/v1", "small"),
    ];
    for (name, base_url, model) in cases {
        let connection = json!({
            "name": name, "provider": "openai_compatible", "baseUrl": base_url, "model": model,
        });
        let params = json!({ "connection": connection });
        let refused = editor.call("_codevello/connections/save", params).await;
        assert_eq!(refused.error_code(), -32602, "{name} {base_url} {model}");
    }
    assert!(!editor.dir.path().join("config/config.toml").exists());
}

fn named<'a>(listed: &'a Value, name: &str) -> &'a Value {
    let connections = listed["connections"].as_array().unwrap();
    let found = connections.iter().find(|entry| entry["name"] == name);
    found.unwrap_or(&Value::Null)
}

fn team() -> Value {
    json!({
        "name": "team",
        "provider": "openai_compatible",
        "baseUrl": "https://ai.example.internal/v1",
        "model": "o3",
    })
}

#[tokio::test]
async fn the_reasoning_effort_is_chosen_like_the_model_and_sent_with_the_next_request() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let save = json!({ "sessionId": session, "connection": team() });
    let saved = editor.call("_codevello/connections/save", save).await;
    let options = &saved.updates("config_option_update")[0]["configOptions"];
    assert_eq!(options[2]["id"], "thought_level");
    assert_eq!(options[2]["category"], "thought_level");
    assert_eq!(options[2]["currentValue"], "default");

    let choose =
        |value: &str| json!({ "sessionId": session, "configId": "thought_level", "value": value });
    let refused = editor
        .call("session/set_config_option", choose("max"))
        .await;
    assert_eq!(refused.error_code(), -32602, "o3 does not know it");
    let chosen = editor
        .call("session/set_config_option", choose("high"))
        .await;
    assert_eq!(chosen.result()["configOptions"][2]["currentValue"], "high");

    let prompt = json!({ "sessionId": session, "prompt": [{ "type": "text", "text": "hi" }] });
    editor.call("session/prompt", prompt.clone()).await;
    editor
        .call("session/set_config_option", choose("default"))
        .await;
    editor.call("session/prompt", prompt).await;
    let requests = editor.provider.requests.lock().unwrap();
    let efforts: Vec<_> = requests.iter().map(|request| request.effort).collect();
    assert_eq!(efforts, [Some(Effort::High), None]);
}

#[tokio::test]
async fn a_connection_keeps_what_a_form_leaves_out_and_never_shows_a_header_value() {
    let mut editor = Editor::greeted([]).await;
    let mut connection = team();
    connection["maxTokens"] = 16_000.into();
    connection["wireApi"] = "responses".into();
    connection["extraHeaders"] = json!({ "X-Team": "header-secret" });
    let saved = editor
        .call(
            "_codevello/connections/save",
            json!({ "connection": connection }),
        )
        .await;
    let shown = named(saved.result(), "team");
    assert_eq!(shown["extraHeaders"], json!(["X-Team"]));
    assert_eq!(
        shown["contextWindow"],
        Value::Null,
        "nothing was configured"
    );
    assert_eq!(shown["modelDetails"][0]["contextWindow"], 200_000);
    assert_eq!(shown["managed"], false);

    let change =
        json!({ "name": "team", "extraHeaders": { "X-Team": null }, "idleTimeoutSecs": 900 });
    let saved = editor
        .call(
            "_codevello/connections/save",
            json!({ "connection": change }),
        )
        .await;
    let shown = named(saved.result(), "team");
    assert_eq!(
        (&shown["maxTokens"], &shown["wireApi"]),
        (&json!(16_000), &json!("responses"))
    );
    assert_eq!(shown["effectiveIdleTimeoutSecs"], 900);
    let config = fs::read_to_string(editor.dir.path().join("config/config.toml")).unwrap();
    assert!(
        config.contains("header-secret"),
        "the value is kept: {config}"
    );
    assert!(!editor.lines.join("\n").contains("header-secret"));
}

#[tokio::test]
async fn a_connection_is_renamed_chosen_and_deleted_along_with_its_key() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let save = |connection: Value, activate: bool| json!({ "connection": connection, "apiKey": "test-key-0123456789", "activate": activate });
    let method = "_codevello/connections/save";
    editor.call(method, save(team(), true)).await.result();
    let mut other = team();
    other["name"] = "other".into();
    let listed = editor.call(method, save(other, false)).await;
    assert_eq!(
        listed.result()["active"],
        "team",
        "saved without choosing it"
    );

    let rename = |to: &str| json!({ "name": "team", "newName": to });
    let taken = editor
        .call("_codevello/connections/rename", rename("other"))
        .await;
    assert_eq!(taken.error_code(), -32602);
    let renamed = editor
        .call("_codevello/connections/rename", rename("blue"))
        .await;
    assert_eq!(renamed.result()["active"], "blue");
    assert!(named(renamed.result(), "team").is_null());
    assert_eq!(named(renamed.result(), "blue")["hasKey"], true);
    assert_eq!(named(renamed.result(), "blue")["label"], "blue");
    assert_eq!(editor.secrets.get_secret("profile:team").unwrap(), None);
    let options = &renamed.updates("config_option_update")[0]["configOptions"];
    assert_eq!(
        options[1]["currentValue"], "blue::o3",
        "the session follows"
    );

    let params = json!({ "sessionId": session, "name": "other" });
    let chosen = editor.call("_codevello/connections/activate", params).await;
    assert_eq!(chosen.result()["active"], "other");
    let deleted = editor
        .call("_codevello/connections/delete", json!({ "name": "other" }))
        .await;
    assert_eq!(
        deleted.result()["active"],
        "blue",
        "another one takes its place"
    );
    assert_eq!(editor.secrets.get_secret("profile:other").unwrap(), None);
    for name in ["demo", "nobody"] {
        let refused = editor
            .call("_codevello/connections/delete", json!({ "name": name }))
            .await;
        assert_eq!(refused.error_code(), -32602, "{name}");
    }
}

#[tokio::test]
async fn a_connection_of_the_organisation_is_marked_and_cannot_be_changed() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("work")).unwrap();
    fs::create_dir_all(dir.path().join("org")).unwrap();
    let org = "[profiles.company]\nprovider = \"openai_compatible\"\n\
               base_url = \"https://ai.example.internal/v1\"\nmodel = \"o3\"\n";
    fs::write(dir.path().join("org/config.toml"), org).unwrap();
    let mut editor = Editor::beside(&Arc::new(dir), []).await;

    let listed = editor.call("_codevello/connections/list", json!({})).await;
    assert_eq!(named(listed.result(), "company")["managed"], true);
    let save = |extra: Value| {
        let mut connection = json!({ "name": "company" });
        let fields = extra.as_object().unwrap().clone();
        connection.as_object_mut().unwrap().extend(fields);
        json!({ "connection": connection })
    };
    let moved = save(json!({ "baseUrl": "https://elsewhere.example/v1" }));
    let refused = editor.call("_codevello/connections/save", moved).await;
    assert_eq!(refused.error_code(), -32602);
    let own_choice = save(json!({ "model": "o4-mini", "reasoningEffort": "low" }));
    let saved = editor.call("_codevello/connections/save", own_choice).await;
    assert_eq!(named(saved.result(), "company")["model"], "o4-mini");
    let rename = json!({ "name": "company", "newName": "mine" });
    let refused = editor.call("_codevello/connections/rename", rename).await;
    assert_eq!(refused.error_code(), -32602);
    let refused = editor
        .call(
            "_codevello/connections/delete",
            json!({ "name": "company" }),
        )
        .await;
    assert_eq!(refused.error_code(), -32602);
}

#[tokio::test]
async fn a_test_says_what_works_what_does_not_and_what_to_do() {
    let statuses = |report: &Value| {
        let checks = report["checks"].as_array().unwrap().iter();
        let checks = checks.map(|check| format!("{} {}", check["id"], check["status"]));
        checks.collect::<Vec<_>>().join(", ").replace('"', "")
    };
    let calls_tool = || call("report_ready", json!({ "status": "ok" }));
    let no_tools = "\"auto\" tool choice requires --enable-auto-tool-choice";
    // (replies, usable, statuses, part of the suggestion)
    let cases = [
        (vec![calls_tool()], true, "answer ok, tools ok", ""),
        (
            vec![Reply::Say(say("ready"))],
            true,
            "answer ok, tools warning",
            "supports tool calls",
        ),
        (
            vec![Reply::Refuse(no_tools), Reply::Say(say("ok"))],
            true,
            "answer ok, tools failed",
            "--enable-auto-tool-choice",
        ),
        (
            vec![
                Reply::Refuse("no such model"),
                Reply::Refuse("no such model"),
            ],
            false,
            "answer failed",
            "",
        ),
    ];
    for (replies, usable, expected, advice) in cases {
        let mut editor = Editor::greeted(replies).await;
        let params = json!({ "connection": team() });
        let tested = editor.call("_codevello/connections/test", params).await;
        let report = tested.result();
        assert_eq!(report["ok"], usable, "{report}");
        assert_eq!(report["status"], if usable { "ok" } else { "failed" });
        assert_eq!(statuses(report), expected);
        let suggestion = report["suggestion"].as_str().unwrap_or_default();
        assert!(suggestion.contains(advice), "{report}");
        assert_eq!(suggestion.is_empty(), advice.is_empty(), "{report}");
        assert_eq!(report["models"], json!(["small", "large"]));
        assert_eq!(report["modelDetails"][0]["id"], "small");
    }
}

#[tokio::test]
async fn a_test_without_a_model_says_what_there_is_to_choose_from() {
    // (what the endpoint lists, status, ok, models, status of the list)
    let models: &[&str] = &["small", "large"];
    let cases = [
        (
            Listing::Models(&["small", "large"]),
            "chooseModel",
            Value::Null,
            models,
            "listed",
        ),
        (
            Listing::None,
            "chooseModel",
            Value::Null,
            &[],
            "unsupported",
        ),
        (Listing::Refuse, "failed", json!(false), &[], "failed"),
    ];
    for (listing, status, ok, models, list) in cases {
        let mut editor = Editor::greeted([]).await;
        *editor.provider.listing.lock().unwrap() = listing;
        let mut connection = team();
        connection["model"] = "".into();
        let params = json!({ "connection": connection });
        let tested = editor.call("_codevello/connections/test", params).await;
        let report = tested.result();
        assert_eq!((&report["status"], &report["ok"]), (&json!(status), &ok));
        assert_eq!(report["error"].is_null(), status != "failed", "{report}");
        assert_eq!(report["models"], json!(models));
        assert_eq!(report["checks"], json!([]));
        assert_eq!(report["modelList"]["status"], list);
        assert!(editor.provider.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn files_are_found_by_name_without_the_protected_ones() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    fs::create_dir_all(editor.work().join("src")).unwrap();
    fs::write(editor.work().join("src/guide_test.rs"), "").unwrap();

    let search = |query: &str| json!({ "sessionId": session, "query": query });
    let found = editor
        .call("_codevello/files/search", search("guide"))
        .await;
    let hidden = editor.call("_codevello/files/search", search("env")).await;

    let paths: Vec<&str> = found.result()["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["guide.md", "src/guide_test.rs"]);
    assert_eq!(hidden.result()["files"], json!([]));
}

#[tokio::test]
async fn a_closed_session_is_gone_and_its_turn_is_stopped() {
    let mut editor = Editor::greeted([Reply::Hang]).await;
    let session = editor.session().await;
    let stalled = editor.prompt(&session, "hi").await;

    let close = editor
        .request("session/close", json!({ "sessionId": session }))
        .await;
    // The two answers may come in either order.
    let (first, second) = (editor.read().await, editor.read().await);
    let by_id = |id: i64| {
        [&first, &second]
            .into_iter()
            .find(|m| m["id"] == id)
            .unwrap()
            .clone()
    };

    assert_eq!(by_id(stalled)["result"]["stopReason"], "cancelled");
    assert_eq!(by_id(close)["result"], json!({}));
    let gone = editor.turn(&session, "again").await;
    assert_eq!(gone.error_code(), -32002);
}

/// Each update's kind with the text or title it carries.
fn told(updates: &[Value]) -> Vec<(&str, &str)> {
    let told = updates.iter().filter_map(|update| {
        let text = update["content"]["text"].as_str();
        let text = text.or(update["title"].as_str())?;
        Some((update["sessionUpdate"].as_str().unwrap(), text))
    });
    told.collect()
}

/// The roles of the model's `index`th request behind the system prompt.
fn roles(editor: &Editor, index: usize) -> Vec<MessageRole> {
    let requests = editor.provider.requests.lock().unwrap();
    let messages = requests[index].messages.iter().skip(1);
    messages.map(|message| message.role).collect()
}

#[tokio::test]
async fn a_conversation_is_listed_replayed_and_continued_after_a_restart() {
    let mut editor = Editor::greeted([edit_guide(), Reply::Say(say("Raised it."))]).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let turn = editor
        .turn(&session, "Raise the timeout\nin the guide")
        .await;
    let title = "Raise the timeout";
    assert_eq!(turn.updates("session_info_update")[0]["title"], title);
    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();

    let mut editor = Editor::beside(&dir, []).await;
    let listed = editor
        .call("session/list", json!({ "cwd": editor.work() }))
        .await;
    let [entry] = listed.result()["sessions"].as_array().unwrap().as_slice() else {
        panic!("expected one session: {:?}", listed.outcome);
    };
    assert_eq!(entry["sessionId"], session.as_str());
    assert_eq!(entry["title"], title);
    assert_eq!(entry["cwd"], editor.work().to_string_lossy().as_ref());
    let loaded = editor.reopen("session/load", &session).await;

    assert_eq!(
        told(&loaded.updates),
        [
            ("user_message_chunk", "Raise the timeout\nin the guide"),
            ("tool_call", "Edit guide.md"),
            ("agent_message_chunk", "Raised it."),
            ("session_info_update", title),
        ]
    );
    let call = loaded.updates("tool_call")[0];
    assert_eq!(call["status"], "completed");
    assert_eq!(call["kind"], "edit");
    assert_eq!(call["rawOutput"]["summary"], "guide.md (+1 -1)");
    let change = &call["_meta"]["codevello/change"];
    assert_eq!(change["path"], "guide.md");
    assert_eq!(
        (&change["additions"], &change["deletions"]),
        (&json!(1), &json!(1))
    );
    let file = editor.work().join("guide.md");
    assert_eq!(
        call["locations"][0]["path"],
        file.to_string_lossy().as_ref()
    );
    assert_eq!(loaded.updates("usage_update")[0]["used"], 42);
    assert!(loaded.asked.is_empty(), "{:?}", loaded.asked);
    assert_eq!(loaded.result()["modes"]["currentModeId"], "ask");
    assert_eq!(loaded.result()["configOptions"][0]["id"], "mode");

    let next = editor.turn(&session, "and now?").await;

    assert_eq!(next.text("agent_message_chunk"), "done");
    assert_eq!(next.updates("session_info_update").len(), 0, "one title");
    let expected = [User, Assistant, Tool, Assistant, User];
    assert_eq!(roles(&editor, 0), expected);
    assert_eq!(editor.told(0), "and now?");
}

#[tokio::test]
async fn resuming_continues_without_telling_the_conversation_again() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.turn(&session, "remember 7").await;
    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();

    let mut editor = Editor::beside(&dir, []).await;
    let resumed = editor.reopen("session/resume", &session).await;
    editor.turn(&session, "which number?").await;

    let kinds: Vec<&Value> = resumed
        .updates
        .iter()
        .map(|update| &update["sessionUpdate"])
        .collect();
    assert_eq!(kinds, ["session_info_update", "usage_update"]);
    let requests = editor.provider.requests.lock().unwrap();
    assert_eq!(requests[0].messages[1].content, "remember 7");
}

/// An approval is part of the process that got it, not of the conversation.
#[tokio::test]
async fn an_approval_for_the_session_ends_with_the_program() {
    fn allow_session() -> Value {
        json!({ "outcome": { "outcome": "selected", "optionId": "allow-session" } })
    }
    let run = || call("run_shell", json!({ "command": "echo hi" }));
    let done = || Reply::Say(say("ran"));
    let mut editor = Editor::greeted([run(), done(), run(), done()]).await;
    editor.answer = Some(allow_session);
    let session = editor.session().await;
    assert_eq!(editor.turn(&session, "run it").await.asked.len(), 1);
    assert_eq!(editor.turn(&session, "again").await.asked.len(), 0);
    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();

    let mut editor = Editor::beside(&dir, [run()]).await;
    let loaded = editor.reopen("session/load", &session).await;
    let turn = editor.turn(&session, "once more").await;

    assert_eq!(loaded.result()["modes"]["currentModeId"], "ask");
    assert_eq!(turn.asked.len(), 1, "the command has to be asked for again");
    assert_eq!(turn.updates("tool_call_update")[0]["status"], "failed");
}

#[tokio::test]
async fn the_auto_mode_edits_at_once_warns_and_does_not_come_back_with_the_conversation() {
    let push = call("run_shell", json!({ "command": "git push" }));
    let mut editor = Editor::greeted([edit_guide(), push]).await;
    let session = editor.session().await;
    let choose = json!({ "sessionId": session, "configId": "mode", "value": "auto" });

    let chosen = editor.call("session/set_config_option", choose).await;

    let option = &chosen.result()["configOptions"][0];
    assert_eq!(option["currentValue"], "auto");
    let warning = option["options"][2]["_meta"]["codevello/warning"].as_str();
    assert!(warning.unwrap().contains("no sandbox"));
    assert_eq!(chosen.updates("notice")[0]["title"], "Auto mode is on");

    let turn = editor.turn(&session, "raise the timeout and push").await;
    let [asked] = turn.asked.as_slice() else {
        panic!("only the push has to ask: {:?}", turn.asked)
    };
    let asked = &asked["params"];
    assert_eq!(asked["toolCall"]["rawInput"]["command"], "git push");
    let reason = asked["toolCall"]["_meta"]["codevello/reason"].as_str();
    assert!(reason.unwrap().contains("another machine"));
    let options = asked["options"].as_array().unwrap().iter();
    let ids: Vec<&Value> = options.map(|option| &option["optionId"]).collect();
    assert_eq!(ids, ["allow-once", "deny"]);
    assert_eq!(editor.guide(), "timeout = 60\n");

    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();
    let mut editor = Editor::beside(&dir, []).await;
    let loaded = editor.reopen("session/load", &session).await;
    assert_eq!(loaded.result()["modes"]["currentModeId"], "ask");
}

#[tokio::test]
async fn a_conversation_made_read_only_is_read_only_when_it_is_opened_again() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.turn(&session, "hi").await;
    let set = json!({ "sessionId": session, "modeId": "read-only" });
    editor.call("session/set_mode", set).await;
    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();

    let mut editor = Editor::beside(&dir, []).await;
    let loaded = editor.reopen("session/load", &session).await;

    assert_eq!(loaded.result()["modes"]["currentModeId"], "read-only");
}

/// The window goes while the user still looks at the diff.
#[tokio::test]
async fn a_call_that_was_open_when_the_program_ended_is_cancelled_and_answered_for_the_model() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    editor.prompt(&session, "raise the timeout").await;
    while editor.read().await["method"] != "session/request_permission" {}
    let dir = editor.dir.clone();
    // What is on disk now is all that a program killed at this point leaves behind.
    let killed = fs::read(editor.saved(&session)).unwrap();
    let path = editor.saved(&session);
    editor.hang_up().await.unwrap();
    let ended = fs::read(&path).unwrap();

    for left_behind in [killed, ended] {
        fs::write(&path, left_behind).unwrap();
        let mut editor = Editor::beside(&dir, []).await;
        let loaded = editor.reopen("session/load", &session).await;
        assert!(loaded.asked.is_empty(), "{:?}", loaded.asked);
        let call = loaded.updates("tool_call")[0];
        assert_eq!(call["status"], "failed");
        assert_eq!(call["_meta"]["codevello/cancelled"], true);

        let next = editor.turn(&session, "never mind").await;

        assert_eq!(next.result()["stopReason"], "end_turn");
        assert_eq!(roles(&editor, 0), [User, Assistant, Tool, User]);
        assert_eq!(editor.guide(), "timeout = 30\n");
        editor.hang_up().await.unwrap();
    }
}

#[tokio::test]
async fn a_conversation_opens_only_in_its_own_project_and_only_by_a_plain_id() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.turn(&session, "hi").await;
    let close = json!({ "sessionId": session });
    editor.call("session/close", close).await;
    let other = editor.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::copy(editor.saved(&session), other.join("stolen.json")).unwrap();

    let elsewhere = json!({ "cwd": other, "mcpServers": [], "sessionId": session });
    let refused = editor.call("session/load", elsewhere.clone()).await;
    assert_eq!(refused.error_code(), -32602);
    let error = refused.outcome.as_ref().unwrap_err();
    assert_eq!(error["data"]["reason"], "other_project");
    assert!(refused.updates.is_empty(), "{:?}", refused.updates);
    let listed = editor.call("session/list", json!({ "cwd": other })).await;
    assert_eq!(listed.result()["sessions"], json!([]));

    for (id, code) in [
        ("../../other/stolen", -32602),
        ("", -32602),
        ("sess_none", -32002),
    ] {
        let refused = editor.reopen("session/load", id).await;
        assert_eq!(refused.error_code(), code, "{id}");
    }
    // Open here, it is still not to be had from another project.
    editor.reopen("session/load", &session).await.result();
    let refused = editor.call("session/load", elsewhere).await;
    assert_eq!(refused.error_code(), -32602);
    let turn = editor.turn(&session, "still there?").await;
    assert_eq!(turn.result()["stopReason"], "end_turn");
}

#[tokio::test]
async fn a_damaged_conversation_is_reported_and_can_be_deleted() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.turn(&session, "hi").await;
    let close = json!({ "sessionId": session });
    editor.call("session/close", close).await;
    let path = editor.saved(&session);
    let whole = fs::read_to_string(&path).unwrap();
    let odd_history = whole.replace("\"messages\": [", "\"messages\": [7, ");

    for broken in [&whole[..whole.len() / 2], "", &odd_history] {
        fs::write(&path, broken).unwrap();
        let refused = editor.reopen("session/load", &session).await;
        let error = refused.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "damaged");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("is damaged"), "{message}");
    }
    let delete = json!({ "sessionId": session });
    let deleted = editor.call("session/delete", delete).await;
    assert_eq!(deleted.result(), &json!({}));
    assert!(!path.exists());
}

#[tokio::test]
async fn two_windows_keep_their_conversations_apart() {
    let mut here = Editor::greeted([]).await;
    let mut there = Editor::beside(&here.dir, []).await;
    let (mine, yours) = (here.session().await, there.session().await);
    here.turn(&mine, "from here").await;
    there.turn(&yours, "from there").await;
    assert_eq!(here.titles().await, ["from there", "from here"]);

    let elsewhere = json!({ "sessionId": mine, "cwd": here.dir.path(), "mcpServers": [] });
    let refused = there.call("session/load", elsewhere).await;
    let error = refused.outcome.unwrap_err();
    assert_eq!(error["data"]["reason"], "other_project");
    // Asked together, because each waits a while before it gives up.
    let load = json!({ "sessionId": mine, "cwd": here.work(), "mcpServers": [] });
    there.request("session/load", load.clone()).await;
    let delete = json!({ "sessionId": mine });
    there.request("session/delete", delete).await;
    for _ in 0..2 {
        let refused = there.read().await;
        assert_eq!(refused["error"]["data"]["reason"], "in_use", "{refused}");
    }

    // A window that reloads asks while the old program is still ending.
    let waiting = there.request("session/load", load).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    here.hang_up().await.unwrap();
    let loaded = there.finish(waiting).await;
    assert_eq!(loaded.text("user_message_chunk"), "from here");
    let next = there.turn(&mine, "go on").await;
    assert_eq!(next.result()["stopReason"], "end_turn");
}

#[tokio::test]
async fn a_view_that_comes_back_opens_the_session_it_still_has() {
    let mut editor = Editor::greeted([Reply::Say(say("one")), Reply::Hang]).await;
    let session = editor.session().await;
    let unsaved = editor.reopen("session/load", &session).await;
    assert_eq!(unsaved.error_code(), -32002, "nothing was said yet");
    editor.turn(&session, "hi").await;

    let loaded = editor.reopen("session/load", &session).await;
    assert_eq!(loaded.text("agent_message_chunk"), "one");

    let stalled = editor.prompt(&session, "again").await;
    let busy = editor.reopen("session/load", &session).await;
    assert_eq!(busy.error_code(), -32600, "it is still answering");
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    let cancelled = editor.finish(stalled).await;
    assert_eq!(cancelled.result()["stopReason"], "cancelled");
}

#[tokio::test]
async fn a_deleted_conversation_does_not_come_back_with_its_ending_turn() {
    let mut editor = Editor::greeted([Reply::Say(say("one")), Reply::Hang]).await;
    let session = editor.session().await;
    editor.turn(&session, "hi").await;
    let path = editor.saved(&session);
    assert!(path.exists());

    let stalled = editor.prompt(&session, "again").await;
    let delete = json!({ "sessionId": session });
    let deleting = editor.request("session/delete", delete.clone()).await;
    // The two answers may come in either order.
    let mut answered = Vec::new();
    while answered.len() < 2 {
        let message = editor.read().await;
        if message.get("method").is_none() {
            assert!(message.get("error").is_none(), "{message}");
            answered.push(message["id"].as_i64().unwrap());
        }
    }
    answered.sort_unstable();
    assert_eq!(answered, [stalled, deleting]);

    let again = editor.call("session/delete", delete).await;
    assert_eq!(again.result(), &json!({}));
    assert_eq!(editor.titles().await, [] as [&str; 0]);
    assert_eq!(
        editor.reopen("session/load", &session).await.error_code(),
        -32002
    );
    editor.hang_up().await.unwrap();
    assert!(!path.exists());
}

#[tokio::test]
async fn a_saved_conversation_holds_no_secret_and_no_attached_file() {
    let mut editor = Editor::greeted([]).await;
    // Assembled here so that no secret scanner takes the sample for a real key.
    let key = ["ghp_", "abcdefghijkl", "mnopqrstuvwx"].concat();
    let session = editor.session().await;
    let guide = url::Url::from_file_path(editor.work().join("guide.md"))
        .unwrap()
        .to_string();
    let prompt = json!([
        { "type": "text", "text": format!("use {key}") },
        { "type": "resource", "resource": { "uri": guide, "text": "unsaved text" } },
    ]);
    let params = json!({ "sessionId": session, "prompt": prompt });
    let turn = editor.call("session/prompt", params).await;
    let info = turn.updates("session_info_update")[0];
    assert_eq!(info["title"], "use [REDACTED]");

    let saved = fs::read_to_string(editor.saved(&session)).unwrap();
    assert!(!saved.contains(&key), "{saved}");
    let loaded = editor.reopen("session/load", &session).await;

    let said = loaded.updates("user_message_chunk");
    assert_eq!(said.len(), 2);
    assert_eq!(said[0]["content"]["text"], "use [REDACTED]");
    assert_eq!(said[1]["content"]["type"], "resource_link");
    assert_eq!(said[1]["content"]["uri"], guide);
    assert_eq!(said[1]["content"]["name"], "guide.md");
    assert_eq!(said[0]["messageId"], said[1]["messageId"]);
}

#[tokio::test]
async fn a_long_list_comes_in_pages() {
    let mut editor = Editor::greeted([]).await;
    let store = SessionStore::new(
        editor.dir.path().join("config/sessions"),
        SecretRedactor::new(),
    );
    for n in 0..60 {
        let workspace = editor.work().display().to_string();
        let mut record = SessionRecord::new(workspace, "demo".into(), "model".into());
        let message = SavedMessage::new("user", format!("chat {n}"));
        record.messages.push(message);
        store.save(&record).unwrap();
    }

    let first = editor.call("session/list", json!({})).await;
    let cursor = first.result()["nextCursor"].as_str().unwrap();
    let second = editor
        .call("session/list", json!({ "cursor": cursor }))
        .await;

    assert!(second.result().get("nextCursor").is_none());
    let titles: Vec<&Value> = [&first, &second]
        .into_iter()
        .flat_map(|page| page.result()["sessions"].as_array().unwrap())
        .map(|session| &session["title"])
        .collect();
    let expected: Vec<String> = (0..60).rev().map(|n| format!("chat {n}")).collect();
    assert_eq!(titles, expected.iter().collect::<Vec<_>>());
}

/// The terminal saves what was said and no history of its own.
#[tokio::test]
async fn a_conversation_from_the_terminal_continues_from_its_texts() {
    let mut editor = Editor::greeted([]).await;
    let store = SessionStore::new(
        editor.dir.path().join("config/sessions"),
        SecretRedactor::new(),
    );
    let workspace = editor.work().display().to_string();
    let mut record = SessionRecord::new(workspace, "gone".into(), "model".into());
    for (role, text) in [("user", "hello"), ("assistant", "hi")] {
        record.messages.push(SavedMessage::new(role, text));
    }
    store.save(&record).unwrap();

    let loaded = editor.reopen("session/load", &record.id).await;
    editor.turn(&record.id, "go on").await;

    assert_eq!(loaded.text("agent_message_chunk"), "hi");
    let notice = &loaded.updates("notice")[0]["description"];
    assert!(notice.as_str().unwrap().contains("`gone`"), "{notice}");
    assert_eq!(roles(&editor, 0), [User, Assistant, User]);
}

#[tokio::test]
async fn a_conversation_that_cannot_be_saved_goes_on_and_says_so_once() {
    let mut editor = Editor::greeted([]).await;
    let config = editor.dir.path().join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("sessions"), "in the way").unwrap();
    let session = editor.session().await;

    let first = editor.turn(&session, "hi").await;
    let second = editor.turn(&session, "again").await;

    assert_eq!(first.text("agent_message_chunk"), "done");
    let notices = first.updates("notice");
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0]["title"], "Conversation not saved");
    assert_eq!(second.updates("notice").len(), 0);
}
