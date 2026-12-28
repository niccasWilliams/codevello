//! Branches through the protocol: an editor on one side of a pipe, a repository on the other.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_acp::{serve, Host};
use codevello_auth::MemorySecretStore;
use codevello_core::{BrandIdentity, ConfigPaths, SecretRedactor};
use codevello_llm::LlmError;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const PATIENCE: Duration = Duration::from_secs(30);

/// Settings of nobody: what is set on the machine must not decide how a test ends.
fn isolate() {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = tempfile::tempdir().unwrap();
        let global = home.path().join("gitconfig");
        let settings = "[user]\n\tname = Jo Doe\n\temail = jo@example.com\n\
                        [init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n";
        fs::write(&global, settings).unwrap();
        fs::write(home.path().join("nothing"), "").unwrap();
        std::env::set_var("GIT_CONFIG_GLOBAL", &global);
        std::env::set_var("GIT_CONFIG_SYSTEM", home.path().join("nothing"));
        home
    });
}

fn git(folder: &Path, arguments: &[&str]) -> String {
    let run = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    let why = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "git {arguments:?}: {why}");
    String::from_utf8(run.stdout).unwrap().trim().to_owned()
}

struct Editor {
    dir: TempDir,
    to_agent: DuplexStream,
    from_agent: Lines<BufReader<DuplexStream>>,
    next_id: i64,
}

impl Editor {
    /// An editor on a clone of a repository with one commit on `main`.
    async fn start() -> Self {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-q", "--bare", "server.git"]);
        git(root, &["clone", "-q", "server.git", "work"]);
        let work = root.join("work");
        fs::write(work.join("guide.md"), "timeout = 30\n").unwrap();
        git(&work, &["add", "guide.md"]);
        git(&work, &["commit", "-q", "-m", "Start"]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);

        let redactor = SecretRedactor::new();
        let host = Host {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(root.join("config"), Some(root.join("org"))),
            secrets: Arc::new(MemorySecretStore::new(redactor.clone())),
            redactor,
            connect: Arc::new(|_, _, _| Err(LlmError::Unauthorized(401))),
            version: "0.0.0-test",
        };
        let (to_agent, input) = tokio::io::duplex(64 * 1024);
        let (output, from_agent) = tokio::io::duplex(64 * 1024);
        tokio::spawn(serve(host, input, output));
        let mut editor = Self {
            dir,
            to_agent,
            from_agent: BufReader::new(from_agent).lines(),
            next_id: 0,
        };
        let greeting = json!({ "protocolVersion": 1, "clientCapabilities": {} });
        editor.send("initialize", greeting).await.unwrap();
        editor
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    async fn call(&mut self, method: &str, mut params: Value) -> Result<Value, Value> {
        params["cwd"] = json!(self.work());
        self.send(&format!("_codevello/{method}"), params).await
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let line = format!("{message}\n");
        self.to_agent.write_all(line.as_bytes()).await.unwrap();
        loop {
            let line = tokio::time::timeout(PATIENCE, self.from_agent.next_line());
            let line = line.await.expect("an answer in time").unwrap().unwrap();
            let mut answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == id && answer.get("method").is_none() {
                return match answer.get("error") {
                    Some(error) => Err(error.clone()),
                    None => Ok(answer["result"].take()),
                };
            }
        }
    }
}

#[tokio::test]
async fn the_answers_have_the_shapes_of_the_contract() {
    let mut editor = Editor::start().await;
    let status = editor.call("git/status", json!({})).await.unwrap();
    assert_eq!(status["branch"], "main");
    assert_eq!(status["defaultBranch"], "main");
    assert_eq!(
        status["upstream"],
        json!({ "name": "origin/main", "ahead": 0, "behind": 0, "gone": false })
    );
    assert_eq!(
        status["changes"],
        json!({ "staged": 0, "unstaged": 0, "untracked": 0, "conflicted": 0 })
    );
    assert!(status["next"][0]["action"]["kind"].is_string());

    let branches = editor.call("git/branches", json!({})).await.unwrap();
    let first = &branches[0];
    assert_eq!(
        (&first["name"], &first["merged"]),
        (&json!("main"), &json!(true))
    );
    assert!(first["lastCommit"].is_string());

    let answer = editor.call("git/strategy", json!({})).await.unwrap();
    assert_eq!(answer["origin"], "guessed");
    assert_eq!(answer["detected"]["startFrom"], "main");
    assert_eq!(answer["presets"][0]["mergeRequest"]["removeBranch"], true);
    assert!(editor.call("git/nothing", json!({})).await.is_err());
}

#[tokio::test]
async fn a_change_is_shown_then_made() {
    let mut editor = Editor::start().await;
    let request =
        json!({ "kind": "git.newBranch", "template": "feature/{text}", "text": "New button" });
    let shown = editor.call("actions/preview", request).await.unwrap();
    assert_eq!(shown["preview"]["title"], "Create `feature/new-button`");
    assert_eq!(shown["preview"]["care"], "safe");
    assert_eq!(git(&editor.work(), &["branch", "--show-current"]), "main");

    let run = json!({ "id": shown["id"] });
    let done = editor.call("actions/run", run.clone()).await.unwrap();
    assert_eq!(done, json!({ "text": "You are on `feature/new-button`." }));
    assert_eq!(
        git(&editor.work(), &["branch", "--show-current"]),
        "feature/new-button"
    );
    let again = editor.call("actions/run", run).await.unwrap_err();
    assert_eq!(again["data"]["reason"], "expired");
}

#[tokio::test]
async fn what_changed_meanwhile_is_refused_with_its_reason() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    fs::write(work.join("guide.md"), "timeout = 60\n").unwrap();
    let request = json!({ "kind": "git.takeRemote" });
    let shown = editor.call("actions/preview", request).await.unwrap();
    assert_eq!(shown["preview"]["confirm"], "main");
    let mut run = json!({ "id": shown["id"] });
    let untyped = editor.call("actions/run", run.clone()).await.unwrap_err();
    assert_eq!(untyped["data"]["reason"], "unconfirmed");

    git(&work, &["commit", "-q", "-am", "Meanwhile"]);
    run["confirm"] = json!("main");
    let error = editor.call("actions/run", run).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "changed");
    assert_eq!(
        fs::read_to_string(work.join("guide.md")).unwrap(),
        "timeout = 60\n"
    );
}

#[tokio::test]
async fn a_strategy_is_kept_in_the_users_own_settings() {
    let mut editor = Editor::start().await;
    let strategy =
        json!({ "kind": "trunk", "name": "Ours", "stages": ["main"], "startFrom": "main" });
    let mut request =
        json!({ "kind": "git.saveStrategy", "strategy": strategy, "origin": "shared" });
    let refused = editor
        .call("actions/preview", request.clone())
        .await
        .unwrap_err();
    assert_eq!(refused["data"]["reason"], "blocked");

    request["origin"] = json!("private");
    let shown = editor.call("actions/preview", request).await.unwrap();
    let run = json!({ "id": shown["id"] });
    editor.call("actions/run", run).await.unwrap();
    let answer = editor.call("git/strategy", json!({})).await.unwrap();
    assert_eq!(
        (&answer["origin"], &answer["strategy"]["name"]),
        (&json!("private"), &json!("Ours"))
    );
    assert!(editor.dir.path().join("config/strategies.json").is_file());
    assert_eq!(git(&editor.work(), &["status", "--porcelain"]), "");
}
