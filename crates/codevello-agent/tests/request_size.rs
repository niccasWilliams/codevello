//! What a turn sends to the model, measured with fixed scripts: read, search, edit, test, and look
//! at what builds and Terraform print.
//!
//! `cargo test -p codevello-agent --test request_size -- --nocapture` prints every request,
//! what each tool adds to all of them, and what they cost where a provider caches.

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
use std::collections::BTreeMap;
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
    /// Bytes of the results of each tool, in all requests together.
    results: Mutex<BTreeMap<String, usize>>,
}

#[async_trait]
impl LlmProvider for Player {
    async fn stream_chat(
        &self,
        request: ChatRequest,
        _: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        self.requests.lock().unwrap().push(as_text(&request));
        let calls = request.messages.iter().flat_map(|m| &m.tool_calls);
        let names: BTreeMap<_, _> = calls.map(|call| (&call.id, &call.name)).collect();
        for message in &request.messages {
            if let Some(name) = message.tool_call_id.as_ref().and_then(|id| names.get(id)) {
                let mut results = self.results.lock().unwrap();
                *results.entry((*name).clone()).or_default() += message.content.len();
            }
        }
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

/// A command that prints what is in `file`.
fn prints(file: &str) -> (&'static str, Value) {
    let program = if cfg!(windows) { "Get-Content" } else { "cat" };
    (
        "run_shell",
        json!({ "command": format!("{program} {file}") }),
    )
}

/// A test run that prints one line per test, as most runners do.
fn test_run() -> (&'static str, Value) {
    prints("results.txt")
}

/// Work whose results are mostly what commands print.
fn printing_script() -> Script {
    vec![
        vec![read("src/invoice.rs")],
        vec![prints("suite.txt")],
        vec![edit(
            "src/invoice.rs",
            "entry.amount * 7)",
            "entry.net * 7)",
        )],
        vec![read("src/invoice.rs")],
        vec![prints("suite.txt")],
        vec![prints("plan.txt")],
        vec![edit(
            "src/invoice.rs",
            "entry.amount * 9)",
            "entry.net * 9)",
        )],
        vec![prints("plan.txt")],
        vec![],
    ]
}

/// 800 tests of which one in the middle failed, in a run that says so only there.
fn suite() -> String {
    let test = |n: usize| {
        let result = if n == 400 { "FAILED" } else { "ok" };
        format!("test ledger::tests::the_total_of_case_{n}_is_right ... {result}\n")
    };
    (0..800).map(test).collect()
}

/// What Terraform prints, which colours its output for a pipe as well.
fn plan() -> String {
    let refreshed = (0..80).map(|n| {
        format!("\u{1b}[0m\u{1b}[1maws_s3_bucket.b{n}: Refreshing state... [id=b-{n}]\u{1b}[0m\n")
    });
    let line = "      \u{1b}[32m+\u{1b}[0m\u{1b}[0m";
    let created = (0..8).map(|n| {
        let known = ["arn", "id", "policy", "region", "website_domain"];
        let known = known.map(|name| format!("{line} {name} = (known after apply)\n"));
        format!(
            "\u{1b}[1m  # aws_s3_bucket.new{n}\u{1b}[0m will be created\n{}",
            known.concat()
        )
    });
    refreshed.chain(created).collect()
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
    fs::write(root.join("suite.txt"), suite()).unwrap();
    fs::write(root.join("plan.txt"), plan()).unwrap();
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
        results: Mutex::default(),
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
    // Anthropic: a tenth for what is read from the cache, a quarter more for what is written.
    let cost = repeated / 10 + (sent - repeated) / 4 * 5;
    println!("costs as much as {cost} bytes without a cache");
    for (tool, bytes) in player.results.lock().unwrap().iter() {
        println!("{tool:>12}: {:>2} %", bytes * 100 / sent);
    }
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

/// The limits are what was measured, rounded up: a change that sends more has to say why.
#[tokio::test]
async fn long_turns_stay_within_their_budget() {
    let whole = script();
    let ordinary = whole
        .iter()
        .filter(|round| **round != [read("web/bundle.js")]);
    let ordinary: Script = ordinary.cloned().collect();
    // (what, script, tasks, most bytes)
    let printing = printing_script();
    let cases = [
        ("builds and plans", &printing, 1, 190_000),
        ("one task", &ordinary, 1, 1_170_000),
        ("one task that opens a bundled file", &whole, 1, 1_250_000),
        ("four tasks in one conversation", &ordinary, 4, 6_550_000),
    ];
    for (what, script, tasks, limit) in cases {
        println!("{what}:");
        let sent = bytes_sent(script, tasks).await;
        assert!(sent < limit, "{what}: {sent} bytes");
    }
}
