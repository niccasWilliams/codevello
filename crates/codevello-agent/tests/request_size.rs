//! What a turn sends to the model, measured with a fixed script: read, search, edit, test.
//!
//! `cargo test -p codevello-agent --test request_size -- --nocapture` prints every request.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use async_trait::async_trait;
use codevello_agent::{AgentEngine, AgentEvent, ApprovalDecision, Connection};
use codevello_core::{
    BrandIdentity, ConfigPaths, ContextBundle, ModelProfile, PermissionMode, PolicyEngine,
    SecretRedactor, UserPreferences,
};
use codevello_llm::{
    ChatRequest, ChatResponse, LlmError, LlmProvider, ModelInfo, StreamEvent, ToolCall,
};
use codevello_mcp::{AuditLogger, McpManager};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, RwLock};

type Script = Vec<Vec<(&'static str, Value)>>;

/// Plays `script`, one round after the other, and keeps each request as text.
struct Player {
    script: Script,
    /// The rounds of the turn that is running.
    round: Mutex<usize>,
    requests: Mutex<Vec<String>>,
}

#[async_trait]
impl LlmProvider for Player {
    async fn stream_chat(
        &self,
        request: ChatRequest,
        _: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        self.requests.lock().unwrap().push(as_text(&request));
        let round = std::mem::replace(&mut *self.round.lock().unwrap(), 0);
        let id = self.requests.lock().unwrap().len();
        let calls = self.script.get(round).cloned().unwrap_or_default();
        let calls = calls.into_iter().enumerate();
        let tool_calls: Vec<ToolCall> = calls
            .map(|(index, (name, arguments))| ToolCall {
                id: format!("call-{id}-{index}"),
                name: name.into(),
                arguments,
                argument_error: None,
            })
            .collect();
        if !tool_calls.is_empty() {
            *self.round.lock().unwrap() = round + 1;
        }
        let content = if tool_calls.is_empty() { "Done." } else { "" };
        Ok(ChatResponse {
            content: content.into(),
            tool_calls,
            ..ChatResponse::default()
        })
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(Vec::new())
    }
}

/// The request in the order providers read it: tools, system prompt, messages.
fn as_text(request: &ChatRequest) -> String {
    let mut text = String::new();
    for tool in &request.tools {
        let _ = writeln!(
            text,
            "{} {} {}",
            tool.name, tool.description, tool.parameters
        );
    }
    for message in &request.messages {
        let _ = writeln!(text, "{:?} {}", message.role, message.content);
        for call in &message.tool_calls {
            let _ = writeln!(text, "{} {}", call.name, call.arguments);
        }
    }
    text
}

/// A module of `functions` functions of five lines each.
fn module(name: &str, functions: usize, task: usize) -> String {
    let function = |n: usize| {
        format!(
            "/// Returns the {name} total for entry {n}, version {task}.\n\
             pub fn {name}_{n}(entries: &[Entry]) -> u64 {{\n    \
             entries.iter().map(|entry| entry.amount * {n}).sum()\n}}\n\n"
        )
    };
    (0..functions).map(function).collect()
}

fn read(path: &str) -> (&'static str, Value) {
    ("read_file", json!({ "path": path }))
}

fn edit(path: &str, old: &str, new: &str) -> (&'static str, Value) {
    let arguments = json!({ "path": path, "old_text": old, "new_text": new });
    ("edit_file", arguments)
}

/// A test run that prints one line per test, as most runners do.
fn test_run() -> (&'static str, Value) {
    let command = if cfg!(windows) {
        "Get-Content results.txt"
    } else {
        "cat results.txt"
    };
    ("run_shell", json!({ "command": command }))
}

fn script() -> Script {
    let page = |start: usize| {
        let arguments = json!({ "path": "src/ledger.rs", "start_line": start });
        ("read_file", arguments)
    };
    vec![
        vec![("list_files", json!({}))],
        vec![read("src/invoice.rs"), read("src/payment.rs")],
        vec![("grep_search", json!({ "pattern": "entry.amount \\* 7" }))],
        vec![page(1)],
        vec![page(251)],
        vec![edit(
            "src/invoice.rs",
            "entry.amount * 7)",
            "entry.net * 7)",
        )],
        vec![edit(
            "src/payment.rs",
            "entry.amount * 7)",
            "entry.net * 7)",
        )],
        vec![test_run()],
        // Not in the file: the model remembers another indentation.
        vec![edit(
            "src/ledger.rs",
            "pub fn ledger_7(entries: &[Entry]) -> u64 {\n  entries.iter()",
            "x",
        )],
        vec![read("src/payment.rs")],
        vec![read("src/payment.rs")],
        vec![edit("src/ledger.rs", "entry.amount * 7)", "entry.net * 7)")],
        vec![test_run()],
        vec![read("web/bundle.js")],
        vec![read("src/customer.rs")],
        vec![read("src/report.rs")],
        vec![edit("src/report.rs", "entry.amount * 9)", "entry.net * 9)")],
        vec![test_run()],
        vec![read("src/customer.rs")],
        vec![edit(
            "src/customer.rs",
            "entry.amount * 9)",
            "entry.net * 9)",
        )],
        vec![test_run()],
        vec![],
    ]
}

/// The project as the user gives out the task with that number.
fn fill(root: &Path, task: usize) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("web")).unwrap();
    let modules = [
        ("invoice", 40),
        ("payment", 45),
        ("ledger", 95),
        ("customer", 60),
        ("report", 48),
    ];
    for (name, functions) in modules {
        let path = root.join(format!("src/{name}.rs"));
        fs::write(path, module(name, functions, task)).unwrap();
    }
    let bundle = "function a(b){return b+1};".repeat(3_000);
    fs::write(root.join("web/bundle.js"), bundle).unwrap();
    let results = (0..160).map(|n| format!("test ledger::tests::v{task}_case_{n} ... ok\n"));
    fs::write(root.join("results.txt"), results.collect::<String>()).unwrap();
}

/// Bytes at the start of `next` that a provider has already seen in `previous`.
fn shared(previous: &str, next: &str) -> usize {
    let pairs = previous.bytes().zip(next.bytes());
    pairs.take_while(|(a, b)| a == b).count()
}

/// Plays `script` for one task after the other in the same conversation and returns how many
/// bytes the requests had in all.
async fn bytes_sent(script: &Script, tasks: usize) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let mcp = McpManager::empty(AuditLogger::new(false, dir.path().join("audit.jsonl")));
    let policy = PolicyEngine::new(root.clone(), PermissionMode::AskOnWrite, true, false);
    let paths = ConfigPaths::new(dir.path().join("user"), None);
    let mut engine = AgentEngine::new(
        BrandIdentity::default(),
        "project".into(),
        ContextBundle::load(&root, &paths, &UserPreferences::default()),
        Arc::new(RwLock::new(policy)),
        Arc::new(RwLock::new(mcp)),
        SecretRedactor::new(),
    );
    let player = Arc::new(Player {
        script: script.clone(),
        round: Mutex::default(),
        requests: Mutex::default(),
    });
    let connection = Connection::with_provider(player.clone(), &ModelProfile::default());

    for task in 0..tasks {
        fill(&root, task);
        run_task(&mut engine, &connection).await;
    }

    let requests = player.requests.lock().unwrap();
    assert_eq!(requests.len(), tasks * script.len());
    let mut previous = "";
    let (mut sent, mut repeated) = (0, 0);
    for (round, request) in requests.iter().enumerate() {
        let known = shared(previous, request);
        println!(
            "request {:>2}: {:>7} bytes, {:>7} of them as before",
            round + 1,
            request.len(),
            known
        );
        sent += request.len();
        repeated += known;
        previous = request;
    }
    println!("in all: {sent} bytes, {repeated} of them as before");
    sent
}

async fn run_task(engine: &mut AgentEngine, connection: &Connection) {
    let (tx, mut rx) = mpsc::channel(32);
    let approve = async {
        while let Some(event) = rx.recv().await {
            match event {
                AgentEvent::ApprovalRequested(request) => {
                    let _ = request.responder.send(ApprovalDecision::AllowOnce);
                }
                AgentEvent::QuestionAsked(question) => {
                    panic!("the script is no loop: {}", question.question)
                }
                AgentEvent::Error(error) => panic!("{error}"),
                _ => {}
            }
        }
    };
    let prompt = "Use the net amount where the factor is 7 or 9.";
    tokio::join!(engine.run_turn(prompt.into(), connection, tx), approve);
}

/// The limits are what was measured, rounded up: a change that sends more has to say why. The last
/// one did for short words to the user between the steps, and the reminder of a silent model.
#[tokio::test]
async fn long_turns_stay_within_their_budget() {
    let whole = script();
    let ordinary = whole
        .iter()
        .filter(|round| **round != [read("web/bundle.js")]);
    let ordinary: Script = ordinary.cloned().collect();
    // (what, script, tasks, most bytes)
    let cases = [
        ("one task", &ordinary, 1, 1_250_000),
        ("one task that opens a bundled file", &whole, 1, 1_340_000),
        ("four tasks in one conversation", &ordinary, 4, 7_050_000),
    ];
    for (what, script, tasks, limit) in cases {
        println!("{what}:");
        let sent = bytes_sent(script, tasks).await;
        assert!(sent < limit, "{what}: {sent} bytes");
    }
}
