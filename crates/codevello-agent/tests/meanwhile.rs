//! What happens at the same time: calls side by side, commands in the background, and messages
//! the user writes while a turn runs. Nothing here waits for a fixed time to pass.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use async_trait::async_trait;
use codevello_agent::{
    AgentEngine, AgentEvent, ApprovalDecision, Connection, HostAnswer, HostTool, HostTools, Inbox,
    Prompt,
};
use codevello_core::{
    BrandIdentity, ContextBundle, ModelProfile, PermissionMode, PolicyEngine, SecretRedactor,
};
use codevello_llm::{
    ChatMessage, ChatRequest, ChatResponse, LlmError, LlmProvider, MessageRole, ModelInfo,
    StreamEvent, ToolCall, ToolDefinition,
};
use codevello_mcp::{AuditLogger, McpManager};
use codevello_tools::BackgroundState;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::{tempdir, TempDir};
use tokio::sync::{mpsc, Barrier, Notify, RwLock};

/// Only reached by a test that fails.
const LONG: Duration = Duration::from_secs(60);
const SLEEP: &str = if cfg!(windows) {
    "Start-Sleep 60"
} else {
    "sleep 60"
};

async fn soon<T>(what: impl Future<Output = T>) -> T {
    let done = tokio::time::timeout(LONG, what).await;
    done.expect("it takes far too long")
}

/// Plays its answers in order, then says `Done.`
#[derive(Default)]
struct Model {
    answers: Mutex<VecDeque<ChatResponse>>,
    requests: Mutex<Vec<ChatRequest>>,
}

#[async_trait]
impl LlmProvider for Model {
    async fn stream_chat(
        &self,
        request: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        assert_well_formed(&request.messages);
        self.requests.lock().unwrap().push(request);
        let answer = self.answers.lock().unwrap().pop_front();
        let answer = answer.unwrap_or_else(|| ChatResponse {
            content: "Done.".into(),
            ..ChatResponse::default()
        });
        let _ = tx
            .send(StreamEvent::TextDelta(answer.content.clone()))
            .await;
        Ok(answer)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(Vec::new())
    }
}

/// Every call has exactly one result, in the order of the calls, and nothing comes in between.
fn assert_well_formed(history: &[ChatMessage]) {
    let mut open: VecDeque<&str> = VecDeque::new();
    for message in history {
        if message.role == MessageRole::Tool {
            assert_eq!(message.tool_call_id.as_deref(), open.pop_front());
        } else {
            assert!(open.is_empty(), "unanswered calls: {open:?}");
            open.extend(message.tool_calls.iter().map(|call| call.id.as_str()));
        }
    }
    assert!(open.is_empty(), "unanswered calls: {open:?}");
}

fn calls(calls: &[(&str, &str, Value)]) -> ChatResponse {
    let calls = calls.iter().map(|(id, name, arguments)| ToolCall {
        id: (*id).into(),
        name: (*name).into(),
        arguments: arguments.clone(),
        argument_error: None,
    });
    ChatResponse {
        tool_calls: calls.collect(),
        ..ChatResponse::default()
    }
}

fn read(id: &'static str) -> (&'static str, &'static str, Value) {
    (id, "read_file", json!({ "path": "guide.md" }))
}

fn start(id: &'static str, command: &str) -> (&'static str, &'static str, Value) {
    let arguments = json!({ "command": command, "background": true });
    (id, "run_shell", arguments)
}

/// `meet` ends once as many calls of it run as the barrier wants, `never` does not end, and
/// `propose` hands something over.
struct Host {
    barrier: Barrier,
    running: Mutex<(usize, usize)>,
}

impl Host {
    fn new(together: usize) -> Arc<Self> {
        Arc::new(Self {
            barrier: Barrier::new(together),
            running: Mutex::default(),
        })
    }
}

#[async_trait]
impl HostTools for Host {
    async fn offered(&self) -> Vec<HostTool> {
        ["meet", "never", "propose"]
            .into_iter()
            .map(|name| HostTool {
                definition: ToolDefinition {
                    name: name.into(),
                    description: String::new(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "at": { "type": "string" } },
                    }),
                },
                server: None,
                in_order: name == "propose",
            })
            .collect()
    }

    fn summary(&self, name: &str, _arguments: &Value) -> String {
        name.to_owned()
    }

    async fn call(&self, name: &str, _arguments: &Value) -> Result<HostAnswer, String> {
        if name == "never" {
            std::future::pending::<()>().await;
        }
        if name == "meet" {
            {
                let mut running = self.running.lock().unwrap();
                running.0 += 1;
                running.1 = running.1.max(running.0);
            }
            self.barrier.wait().await;
            self.running.lock().unwrap().0 -= 1;
        }
        Ok(HostAnswer {
            content: format!("{name} is over"),
            ..HostAnswer::default()
        })
    }
}

/// Messages a test has put there, and those that were taken.
#[derive(Default)]
struct Mailbox {
    waiting: Mutex<Vec<String>>,
    arrived: Notify,
}

impl Mailbox {
    fn write(&self, text: &str) {
        self.waiting.lock().unwrap().push(text.to_owned());
        self.arrived.notify_one();
    }

    fn left(&self) -> Vec<String> {
        self.waiting.lock().unwrap().clone()
    }
}

#[async_trait]
impl Inbox for Mailbox {
    async fn arrived(&self) {
        while self.left().is_empty() {
            self.arrived.notified().await;
        }
    }

    async fn take(&self, _engine: &AgentEngine) -> Vec<Prompt> {
        tokio::task::yield_now().await;
        let taken = std::mem::take(&mut *self.waiting.lock().unwrap());
        taken.into_iter().map(Prompt::from).collect()
    }
}

struct Chat {
    dir: TempDir,
    engine: AgentEngine,
    model: Arc<Model>,
    connection: Connection,
    mailbox: Arc<Mailbox>,
    host: Arc<Host>,
    policy: Arc<RwLock<PolicyEngine>>,
}

/// An event as the tests look at it: what happened, and to which call.
type Seen = (&'static str, String);

impl Chat {
    fn new(answers: impl IntoIterator<Item = ChatResponse>) -> Self {
        Self::with_host(Host::new(1), answers)
    }

    fn with_host(host: Arc<Host>, answers: impl IntoIterator<Item = ChatResponse>) -> Self {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("guide.md"), "timeout = 30\n").unwrap();
        let mode = PermissionMode::AskOnWrite;
        let policy = PolicyEngine::new(dir.path().to_path_buf(), mode, true, true);
        let policy = Arc::new(RwLock::new(policy));
        let audit = AuditLogger::new(false, dir.path().join("audit.jsonl"));
        let mut engine = AgentEngine::new(
            BrandIdentity::default(),
            "demo".into(),
            ContextBundle::default(),
            policy.clone(),
            Arc::new(RwLock::new(McpManager::empty(audit))),
            SecretRedactor::new(),
        );
        let mailbox = Arc::new(Mailbox::default());
        engine.set_inbox(mailbox.clone());
        engine.set_host_tools(host.clone());
        let model = Arc::new(Model {
            answers: Mutex::new(answers.into_iter().collect()),
            ..Model::default()
        });
        Self {
            dir,
            engine,
            connection: Connection::with_provider(model.clone(), &ModelProfile::default()),
            model,
            mailbox,
            host,
            policy,
        }
    }

    /// Runs a turn, allows everything, and stops it as soon as `stop` says so for an event.
    /// Returns what was seen, and whether the turn came to its end.
    async fn turn(
        &mut self,
        prompt: &str,
        mut stop: impl FnMut(&Seen, &Mailbox) -> bool,
    ) -> (Vec<Seen>, bool) {
        // No room: the turn does not get ahead of what was seen of it.
        let (tx, mut rx) = mpsc::channel(1);
        let mailbox = self.mailbox.clone();
        let mut seen = Vec::new();
        let watch = async {
            while let Some(event) = rx.recv().await {
                let event = match event {
                    AgentEvent::ToolStarted { call_id, .. } => ("started", call_id),
                    AgentEvent::ToolFinished { call_id, .. } => ("finished", call_id),
                    AgentEvent::MessagesTaken => ("taken", String::new()),
                    AgentEvent::TextDelta(text) => ("text", text),
                    AgentEvent::Error(error) => ("error", error),
                    AgentEvent::ApprovalRequested(request) => {
                        let _ = request.responder.send(ApprovalDecision::AllowOnce);
                        ("asked", request.call_id)
                    }
                    AgentEvent::TurnCompleted => ("completed", String::new()),
                    _ => ("other", String::new()),
                };
                let is_over = stop(&event, &mailbox);
                seen.push(event);
                if is_over {
                    return true;
                }
            }
            false
        };
        let turn = self.engine.run_turn(prompt.into(), &self.connection, tx);
        let both = async {
            tokio::pin!(turn);
            tokio::pin!(watch);
            tokio::select! {
                stopped = &mut watch => stopped,
                () = &mut turn => watch.await,
            }
        };
        let stopped = soon(both).await;
        (seen, !stopped)
    }

    async fn whole(&mut self, prompt: &str) -> Vec<Seen> {
        self.turn(prompt, |_, _| false).await.0
    }

    fn requests(&self) -> Vec<ChatRequest> {
        self.model.requests.lock().unwrap().clone()
    }

    /// The results of the last request that asked with any.
    fn results(&self) -> Vec<String> {
        let requests = self.requests();
        let messages = &requests.last().unwrap().messages;
        let results = messages.iter().filter(|m| m.role == MessageRole::Tool);
        results.map(|m| m.content.clone()).collect()
    }
}

#[tokio::test]
async fn calls_that_only_read_run_side_by_side_and_answer_in_order() {
    let answer = calls(&[
        ("a", "meet", json!({ "at": "a" })),
        read("b"),
        ("c", "meet", json!({ "at": "c" })),
        ("d", "meet", json!({ "at": "d" })),
    ]);
    // One after the other the first `meet` would wait for ever.
    let mut chat = Chat::with_host(Host::new(3), [answer]);
    let seen = chat.whole("go").await;

    let ended = seen.iter().filter(|(what, _)| *what == "finished");
    assert_eq!(ended.count(), 4);
    let results = chat.results();
    assert_eq!(results[0], "meet is over");
    assert!(results[1].contains("timeout = 30"));
}

#[tokio::test]
async fn only_a_few_run_at_once() {
    let ids = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let answer = calls(&ids.map(|id| (id, "meet", json!({ "at": id }))));
    let mut chat = Chat::with_host(Host::new(6), [answer]);
    chat.whole("go").await;
    assert_eq!(chat.results().len(), 12);
    assert_eq!(*chat.host.running.lock().unwrap(), (0, 6));
}

#[tokio::test]
async fn what_changes_or_hands_over_something_is_a_barrier() {
    let edit = json!({ "path": "guide.md", "old_text": "30", "new_text": "60" });
    let mut chat = Chat::new([calls(&[
        read("a"),
        ("b", "edit_file", edit),
        read("c"),
        ("d", "propose", json!({})),
        read("e"),
    ])]);
    let seen = chat.whole("go").await;
    let results = chat.results();
    assert!(results[0].contains("timeout = 30"), "{}", results[0]);
    assert!(results[2].contains("timeout = 60"), "{}", results[2]);

    let of_calls =
        |(what, id): &Seen| (*what == "started" || *what == "finished").then(|| id.clone());
    let order: String = seen.iter().filter_map(of_calls).collect();
    assert_eq!(order, "aabbccddee");
    assert!(seen.contains(&("asked", "b".to_owned())));
}

#[tokio::test]
async fn calls_with_the_same_id_do_not_run_at_once() {
    let mut chat = Chat::new([calls(&[read("a"), read("a")])]);
    let seen = chat.whole("go").await;
    let of_calls = |(what, id): &Seen| (!id.is_empty() && id == "a").then_some(*what);
    let order: Vec<_> = seen.iter().filter_map(of_calls).collect();
    assert_eq!(order, ["started", "finished", "started", "finished"]);
}

#[tokio::test]
async fn stopping_ends_all_and_keeps_what_was_done() {
    let answer = calls(&[
        ("a", "never", json!({})),
        read("b"),
        ("c", "never", json!({})),
    ]);
    let mut chat = Chat::new([answer]);
    let stop = |event: &Seen, _: &Mailbox| *event == ("finished", "b".to_owned());
    assert!(!chat.turn("go", stop).await.1);

    let saved = chat.engine.saved_history().messages;
    assert_eq!(saved.last().unwrap().tool_call_id.as_deref(), Some("b"));
    chat.whole("go on").await;
    let results = chat.results();
    assert!(results[0].starts_with("Interrupted"), "{}", results[0]);
    assert!(results[1].contains("timeout = 30"), "{}", results[1]);
    assert!(results[2].starts_with("Interrupted"), "{}", results[2]);
}

/// A turn with everything in it, stopped after its first, second, third … event.
#[tokio::test]
async fn a_turn_can_be_stopped_anywhere_and_loses_no_message() {
    for stop_after in 1.. {
        let look = json!({ "wait_secs": 0 });
        let mut chat = Chat::new([
            calls(&[read("a"), read("b"), start("c", SLEEP)]),
            calls(&[("d", "background", look), read("e")]),
        ]);
        let mut count = 0;
        let stop = |event: &Seen, mailbox: &Mailbox| {
            if *event == ("finished", "a".to_owned()) {
                mailbox.write("and be quick");
            }
            count += 1;
            count == stop_after
        };
        let (seen, finished) = chat.turn("go", stop).await;
        assert!(!seen.iter().any(|(what, _)| *what == "error"), "{seen:?}");

        let written = seen.contains(&("finished", "a".to_owned()));
        let history = chat.engine.history();
        let read = history.iter().filter(|m| m.content == "and be quick");
        let places = read.count() + chat.mailbox.left().len();
        assert_eq!(places, usize::from(written), "stopped after {stop_after}");

        // The provider of the tests looks at every request.
        chat.whole("go on").await;
        // Stopping the turn does not stop what runs in the background.
        let was_started = seen.contains(&("finished", "c".to_owned()));
        if was_started {
            assert_eq!(chat.engine.background().running(), 1);
        }
        if finished {
            assert!(stop_after > 15, "{seen:?}");
            return;
        }
    }
}

#[tokio::test]
async fn a_message_is_read_before_the_next_request_and_as_the_users_words() {
    let mut chat = Chat::new([calls(&[read("a"), read("b")])]);
    let mut written = false;
    let write = |event: &Seen, mailbox: &Mailbox| {
        if !written && event.0 == "started" {
            written = true;
            mailbox.write("only the timeout");
            mailbox.write("and be quick");
        }
        false
    };
    let (seen, _) = chat.turn("go", write).await;
    assert_eq!(seen.iter().filter(|(what, _)| *what == "taken").count(), 1);

    let requests = chat.requests();
    let messages = &requests[1].messages;
    let end: Vec<_> = messages.iter().rev().take(4).map(|m| m.role).collect();
    let (user, tool) = (MessageRole::User, MessageRole::Tool);
    assert_eq!(end, [user, user, tool, tool]);
    assert_eq!(messages.last().unwrap().content, "and be quick");
}

#[tokio::test]
async fn a_message_that_comes_with_the_last_answer_is_left_for_the_next_turn() {
    let mut chat = Chat::new([]);
    let write = |event: &Seen, mailbox: &Mailbox| {
        if event.0 == "text" {
            mailbox.write("one more thing");
        }
        false
    };
    let (seen, _) = chat.turn("go", write).await;
    assert!(!seen.iter().any(|(what, _)| *what == "taken"));
    assert_eq!(chat.mailbox.left(), ["one more thing"]);
    assert_eq!(chat.requests().len(), 1);
}

#[tokio::test]
async fn a_command_goes_on_beside_the_turn_and_its_end_is_told_with_other_results() {
    let mut chat = Chat::new([
        calls(&[start("a", "echo built")]),
        calls(&[("b", "background", json!({ "ids": ["c1"] }))]),
        calls(&[start("c", "echo again")]),
    ]);
    let commands = chat.engine.background();
    let seen = chat.whole("go").await;
    assert!(seen.contains(&("asked", "a".to_owned())), "the policy asks");
    let results = chat.results();
    assert!(results[0].contains("in the background as c1"));
    let told: String = results[..2].concat();
    assert!(
        told.contains("ended with exit code 0") && told.contains("built"),
        "{told}"
    );

    // The second one may end during the turn or after it; it is told once either way.
    soon(commands.ended(&["c2".to_owned()])).await;
    chat.whole("and now?").await;
    chat.whole("really?").await;
    let requests = chat.requests();
    let all: Vec<_> = requests.last().unwrap().messages.iter().collect();
    let told = all
        .iter()
        .filter(|m| m.content.contains("c2 (`echo again`)"));
    assert_eq!(told.count(), 1);
}

#[tokio::test]
async fn an_end_between_two_turns_is_told_in_front_of_the_next_message_without_output() {
    let mut chat = Chat::new([calls(&[start("a", SLEEP)])]);
    chat.whole("go").await;
    let commands = chat.engine.background();
    commands.stop("c1", BackgroundState::StoppedByUser);
    soon(commands.ended(&["c1".to_owned()])).await;

    chat.whole("and now?").await;
    let requests = chat.requests();
    let last = requests.last().unwrap().messages.last().unwrap();
    assert_eq!(last.role, MessageRole::User);
    assert!(last
        .content
        .starts_with("[A note from the program, not from the user:"));
    assert!(last.content.contains("stopped by the user"));
    assert!(last.content.ends_with("\n\nand now?"), "{}", last.content);
}

#[tokio::test]
async fn a_message_ends_a_wait() {
    let mut chat = Chat::new([
        calls(&[start("a", SLEEP)]),
        calls(&[("b", "background", json!({ "wait_secs": 1800 }))]),
    ]);
    let write = |event: &Seen, mailbox: &Mailbox| {
        if *event == ("started", "b".to_owned()) {
            mailbox.write("stop waiting");
        }
        false
    };
    chat.turn("go", write).await;
    let results = chat.results();
    assert!(results[1].contains("c1") && results[1].contains("running for"));
    assert!(results[1].contains("the user has written something"));
    let requests = chat.requests();
    let last = requests.last().unwrap().messages.last().unwrap();
    assert_eq!(last.content, "stop waiting");
}

#[tokio::test]
async fn the_model_can_stop_a_command_and_hears_of_a_wrong_id() {
    let mut chat = Chat::new([
        calls(&[start("a", SLEEP)]),
        calls(&[
            ("b", "background", json!({ "ids": ["c1"], "stop": true })),
            ("c", "background", json!({ "ids": ["c9"] })),
            ("d", "background", json!({ "stop": true })),
        ]),
    ]);
    chat.whole("go").await;
    let results = chat.results();
    assert!(
        results[1].contains("stopped as you asked"),
        "{}",
        results[1]
    );
    assert!(results[2].contains("no background command c9"));
    assert!(results[3].contains("which commands to stop"));
    assert_eq!(chat.engine.background().running(), 0);
}

#[tokio::test]
async fn asking_again_and_again_is_pointed_to_waiting() {
    let look = || calls(&[("l", "background", json!({ "wait_secs": 0 }))]);
    let mut chat = Chat::new([calls(&[start("a", SLEEP)]), look(), look()]);
    chat.whole("go").await;
    let results = chat.results();
    assert!(results.last().unwrap().contains("Leave out `wait_secs`"));
}

#[tokio::test]
async fn a_conversation_opened_again_does_not_use_an_id_twice() {
    let mut chat = Chat::new([calls(&[start("a", SLEEP)])]);
    chat.whole("go").await;
    let saved = chat.engine.saved_history();
    let mut again = Chat::new([calls(&[
        ("b", "background", json!({ "ids": ["c1"] })),
        start("c", SLEEP),
    ])]);
    again.engine.restore(saved);
    again.whole("go on").await;
    let results = again.results();
    assert!(
        results[1].contains("no background command c1"),
        "{}",
        results[1]
    );
    assert!(
        results[2].contains("in the background as c2"),
        "{}",
        results[2]
    );
}

#[tokio::test]
async fn a_new_conversation_starts_without_the_old_commands() {
    let mut chat = Chat::new([calls(&[start("a", SLEEP)])]);
    chat.whole("go").await;
    assert_eq!(chat.engine.background().running(), 1);
    chat.engine.clear_history();
    assert_eq!(chat.engine.background().list(), []);
}

/// An edit that was prepared while a command in the background changed the same file.
#[tokio::test]
async fn an_edit_does_not_overwrite_what_changed_while_the_user_was_asked() {
    let edit = json!({ "path": "guide.md", "old_text": "30", "new_text": "60" });
    let mut chat = Chat::new([calls(&[("a", "edit_file", edit)])]);
    let guide = chat.dir.path().join("guide.md");
    // Stands for the command: `asked` comes after the diff was made.
    let mut answered = false;
    let (tx, mut rx) = mpsc::channel(1);
    let watch = async {
        while let Some(event) = rx.recv().await {
            if let AgentEvent::ApprovalRequested(request) = event {
                fs::write(&guide, "timeout = 45\n").unwrap();
                let _ = request.responder.send(ApprovalDecision::AllowOnce);
                answered = true;
            }
        }
    };
    let turn = chat.engine.run_turn("go".into(), &chat.connection, tx);
    soon(async { tokio::join!(turn, watch) }).await;
    assert!(answered);
    assert_eq!(fs::read_to_string(&guide).unwrap(), "timeout = 45\n");
}

fn page(id: &'static str, from: usize, lines: usize) -> (&'static str, &'static str, Value) {
    let page = json!({ "path": "long.txt", "start_line": from, "max_lines": lines });
    (id, "read_file", page)
}

/// Longer than one page of `read_file`.
fn long_file() -> String {
    let lines: Vec<String> = (1..=700).map(|line| format!("line {line}\n")).collect();
    lines.concat()
}

#[tokio::test]
async fn a_file_is_replaced_as_a_whole_only_once_all_of_it_was_read() {
    let write = |id| {
        (
            id,
            "write_file",
            json!({ "path": "long.txt", "content": "short\n" }),
        )
    };
    let whole = json!({ "path": "long.txt" });
    let edit = json!({ "path": "long.txt", "old_text": "line 7\n", "new_text": "seven\n7\n" });
    for mode in [PermissionMode::AskOnWrite, PermissionMode::Auto] {
        let mut chat = Chat::new([
            calls(&[write("unread")]),
            // Cut by the limit of a page.
            calls(&[("page", "read_file", whole.clone())]),
            calls(&[write("part")]),
            // What was read stays known around an edit, one line further down.
            calls(&[("edit", "edit_file", edit.clone())]),
            calls(&[page("rest", 602, 50), page("end", 660, 600)]),
            calls(&[write("gap")]),
            calls(&[page("missing", 652, 8)]),
            calls(&[write("all")]),
            // What it wrote itself it knows.
            calls(&[write("own")]),
        ]);
        {
            let mut policy = chat.policy.write().await;
            policy.set_allow_auto_mode(true);
            policy.set_mode(mode).unwrap();
        }
        let file = chat.dir.path().join("long.txt");
        fs::write(&file, long_file()).unwrap();
        chat.whole("go").await;
        let results = chat.results();
        for (at, words) in [
            (0, "have not read it"),
            (2, "lines 601 to 700"),
            (2, "start_line=601"),
            (2, "`edit_file`"),
            (6, "lines 652 to 659"),
        ] {
            assert!(
                results[at].contains(words),
                "{mode:?} {at}: {}",
                results[at]
            );
        }
        for at in [3, 8, 9] {
            assert!(
                !results[at].contains("not replaced"),
                "{at}: {}",
                results[at]
            );
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "short\n");
    }
}

/// Reading on does not help here, so the model must not be sent to try.
#[tokio::test]
async fn a_line_too_long_to_be_shown_is_not_lost_with_the_file() {
    let write = json!({ "path": "wide.txt", "content": "short\n" });
    let mut chat = Chat::new([
        calls(&[("a", "read_file", json!({ "path": "wide.txt" }))]),
        calls(&[("b", "write_file", write)]),
    ]);
    let text = format!("one\n{}\nthree\n", "x".repeat(5_000));
    let file = chat.dir.path().join("wide.txt");
    fs::write(&file, &text).unwrap();
    chat.whole("go").await;
    let told = &chat.results()[1];
    assert!(told.contains("line 2 is too long"), "{told}");
    assert!(
        told.contains("`edit_file`") && !told.contains("start_line"),
        "{told}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

#[tokio::test]
async fn a_hidden_value_is_never_overwritten_with_what_stands_for_it() {
    // In two parts, so that no scanner takes it for a real one.
    let key = ["sk-", "invented0123456789abcd"].concat();
    let text = format!("# [REDACTED] is what a log shows\napi_key = \"{key}\"\ntimeout = 30\n");
    let shown = text.replace(&key, "[REDACTED]");
    let write = |content: &str| {
        let write = json!({ "path": "app.conf", "content": content });
        ("write", "write_file", write)
    };
    let edit = |old: &str, new: &str| {
        let edit = json!({ "path": "app.conf", "old_text": old, "new_text": new });
        ("edit", "edit_file", edit)
    };
    let fresh = json!({ "path": "new.conf", "content": "api_key = \"[REDACTED]\"\n" });
    for mode in [PermissionMode::AskOnWrite, PermissionMode::Auto] {
        let mut chat = Chat::new([
            calls(&[("read", "read_file", json!({ "path": "app.conf" }))]),
            calls(&[write(&shown.replace("30", "60"))]),
            // As many as before, but not in the same place.
            calls(&[write("api_key = \"[REDACTED]\"\ntimeout = 60\n")]),
            calls(&[edit("timeout = 30", "timeout = 60\nold = \"[REDACTED]\"")]),
            calls(&[edit(
                "api_key = \"[REDACTED]\"\ntimeout = 30",
                "timeout = 60",
            )]),
            calls(&[("new", "write_file", fresh.clone())]),
            calls(&[edit("# [REDACTED] is what", "# So [REDACTED] is what")]),
            calls(&[edit("timeout = 30", "timeout = 60")]),
        ]);
        {
            let mut policy = chat.policy.write().await;
            policy.set_allow_auto_mode(true);
            policy.set_mode(mode).unwrap();
        }
        let file = chat.dir.path().join("app.conf");
        fs::write(&file, &text).unwrap();
        chat.whole("go").await;
        let results = chat.results();
        assert!(
            results[0].contains("api_key = \"[REDACTED]"),
            "{}",
            results[0]
        );
        for told in &results[1..=5] {
            assert!(
                told.contains("a hidden value looks like"),
                "{mode:?}: {told}"
            );
        }
        for told in &results[1..=4] {
            assert!(told.contains("around"), "{told}");
        }
        assert!(!chat.dir.path().join("new.conf").exists());
        // The words themselves were there already, and may be written about.
        let expected = text.replace("# [", "# So [").replace("30", "60");
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    }
}
