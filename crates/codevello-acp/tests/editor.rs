//! The protocol end to end: an editor on one side of a pipe, the agent with a scripted model
//! on the other.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use async_trait::async_trait;
use codevello_acp::{serve, Host, MAX_MESSAGE_BYTES};
use codevello_agent::Connection;
use codevello_auth::{MemorySecretStore, SecretStore};
use codevello_core::{BrandIdentity, ConfigPaths, SecretRedactor};
use codevello_llm::{
    ChatRequest, ChatResponse, LlmError, LlmProvider, ModelInfo, StreamEvent, TokenUsage, ToolCall,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Long enough for a loaded machine, short enough that a hanging test fails.
const PATIENCE: Duration = Duration::from_secs(20);
const PIPE_BYTES: usize = 64 * 1024;

enum Reply {
    Say(ChatResponse),
    /// The model never answers, as a request to a stalled endpoint does not.
    Hang,
}

/// Plays its replies in order and records every request. Once they are used up it answers
/// `done`.
#[derive(Default)]
struct Scripted {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<ChatRequest>>,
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

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let model = |id: &str| ModelInfo {
            id: id.to_owned(),
            owned_by: None,
        };
        Ok(vec![model("small"), model("large")])
    }
}

fn say(content: &str) -> ChatResponse {
    ChatResponse {
        content: content.into(),
        usage: TokenUsage {
            prompt_tokens: 40,
            completion_tokens: 2,
            total_tokens: 42,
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

/// The editor's side of the pipe, in a workspace containing `guide.md` and `.env`.
struct Editor {
    dir: TempDir,
    to_agent: Option<DuplexStream>,
    from_agent: Lines<BufReader<DuplexStream>>,
    served: JoinHandle<std::io::Result<()>>,
    provider: Arc<Scripted>,
    secrets: MemorySecretStore,
    next_id: i64,
    /// Every line the agent wrote, as it wrote it.
    lines: Vec<String>,
    answer: Answer,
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

        let provider = Arc::new(Scripted {
            replies: Mutex::new(replies.into_iter().collect()),
            ..Scripted::default()
        });
        let redactor = SecretRedactor::new();
        let secrets = MemorySecretStore::new(redactor.clone());
        let scripted = provider.clone();
        let host = Host {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(dir.path().join("config"), None),
            secrets: Arc::new(secrets.clone()),
            redactor,
            connect: Arc::new(move |profile, _key, _redactor| {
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
            answer: Some(deny),
        }
    }

    /// An agent that knows an editor with every capability.
    async fn greeted(replies: impl IntoIterator<Item = Reply>) -> Self {
        let mut editor = Self::start(replies);
        let capabilities = json!({
            "session": { "notices": {}, "compaction": {} },
            "elicitation": { "form": {} },
        });
        editor.greet(capabilities).await;
        editor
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
            if message.get("id").is_none() {
                assert_eq!(message["method"], "session/update", "{message}");
                updates.push(message["params"]["update"].clone());
                continue;
            }
            if let Some(result) = self.answer {
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result() });
                self.send(answer).await;
            }
            asked.push(message);
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Finished {
        let id = self.request(method, params).await;
        self.finish(id).await
    }

    /// Opens a session in the workspace and returns its id.
    async fn session(&mut self) -> String {
        let params = json!({ "cwd": self.work(), "mcpServers": [] });
        let opened = self.call("session/new", params).await;
        opened.result()["sessionId"].as_str().unwrap().to_owned()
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

    let options = &changed.updates("config_option_update")[0]["configOptions"];
    assert_eq!(options[0]["currentValue"], "auto-edit");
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
        ("session/list", json!({}), -32601),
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
        { "type": "image", "data": "", "mimeType": "image/png" },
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
    // One for the protected file, one for the picture, which this agent cannot read.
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
