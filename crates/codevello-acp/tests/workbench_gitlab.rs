//! The area `gitlab` of the workbench: an editor on one side, a small GitLab on the other.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

#[path = "../../codevello-forge/tests/support/mod.rs"]
#[allow(dead_code, reason = "made for the tests of codevello-forge")]
mod support;

use codevello_acp::{serve, Host};
use codevello_auth::{MemorySecretStore, SecretStore};
use codevello_core::{BrandIdentity, ConfigPaths, SecretRedactor};
use codevello_llm::LlmError;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{not_found, ok, token, Answer, Fake, Request};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const PATIENCE: Duration = Duration::from_secs(30);
const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Editor {
    dir: TempDir,
    to_agent: DuplexStream,
    from_agent: Lines<BufReader<DuplexStream>>,
    secrets: MemorySecretStore,
    next_id: i64,
    /// Everything the agent wrote.
    said: String,
}

impl Editor {
    /// An editor on a repository with this remote.
    async fn on(remote: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().join("work/.git");
        fs::create_dir_all(&git).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        fs::write(
            git.join("config"),
            format!("[remote \"origin\"]\n\turl = {remote}\n"),
        )
        .unwrap();
        let org = dir.path().join("org");
        fs::create_dir_all(&org).unwrap();
        fs::write(
            org.join("config.toml"),
            "[security]\ndiscover_models = false\n",
        )
        .unwrap();
        let redactor = SecretRedactor::new();
        let secrets = MemorySecretStore::new(redactor.clone());
        let host = Host {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(dir.path().join("config"), Some(org)),
            secrets: Arc::new(secrets.clone()),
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
            secrets,
            next_id: 0,
            said: String::new(),
        };
        let hello = json!({ "protocolVersion": 1, "clientCapabilities": {} });
        editor.send("initialize", hello).await.unwrap();
        editor
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let line = format!("{message}\n");
        self.to_agent.write_all(line.as_bytes()).await.unwrap();
        loop {
            let line = tokio::time::timeout(PATIENCE, self.from_agent.next_line()).await;
            let line = line.expect("the agent wrote nothing").unwrap().unwrap();
            self.said.push_str(&line);
            let answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == id && answer.get("method").is_none() {
                let error = answer.get("error").cloned();
                return error.map_or_else(|| Ok(answer["result"].clone()), Err);
            }
        }
    }

    async fn ask(&mut self, action: &str, mut params: Value) -> Result<Value, Value> {
        params["cwd"] = json!(self.dir.path().join("work"));
        self.send(&format!("_codevello/{action}"), params).await
    }

    async fn sign_in(&mut self, fake: &Fake) -> Value {
        let request = json!({ "host": fake.url(), "token": token() });
        self.ask("gitlab/signIn", request).await.unwrap()
    }

    async fn preview(&mut self, request: Value) -> (Value, Value) {
        let answer = self.ask("actions/preview", request).await.unwrap();
        (answer["id"].clone(), answer["preview"].clone())
    }

    async fn run(&mut self, id: &Value, confirm: Option<&str>) -> Result<Value, Value> {
        let request = json!({ "id": id, "confirm": confirm });
        self.ask("actions/run", request).await
    }

    fn config(&self, name: &str) -> PathBuf {
        self.dir.path().join("config").join(name)
    }
}

/// What every server here has: a user, a token with `scope` and the project.
fn base(request: &Request, scope: &str) -> Answer {
    match request.what().as_str() {
        "GET /personal_access_tokens/self" => {
            ok(json!({ "scopes": [scope], "user_id": 3, "expires_at": "2999-01-01" }))
        }
        "GET /user" => ok(json!({ "id": 3, "username": "sam" })),
        "GET /projects/platform%2Fapp" => ok(json!({
            "id": 7, "path_with_namespace": "platform/app", "default_branch": "main",
            "web_url": "https://git.example.com/platform/app",
            "permissions": { "project_access": { "access_level": 40 } },
        })),
        _ => not_found(),
    }
}

#[tokio::test]
async fn signing_in_and_out_leaves_no_trace_of_the_token() {
    let fake = Fake::start(|request| base(request, "read_api"));
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    let status = editor.ask("gitlab/status", json!({})).await.unwrap();
    assert_eq!(status["signedIn"], false);
    assert_eq!(status["features"].as_array().unwrap().len(), 7);
    assert!(
        fake.requests().is_empty(),
        "a remote alone must not be asked"
    );

    let status = editor.sign_in(&fake).await;
    assert_eq!(status["signedIn"], true, "{status}");
    assert_eq!(
        (&status["user"], &status["project"]),
        (&json!("sam"), &json!("platform/app"))
    );
    let features = status["features"].as_array().unwrap().iter();
    let available = features.filter(|one| one["available"] == true).count();
    assert_eq!(available, 4);
    assert!(status["tokenPage"].as_str().unwrap().contains("scopes=api"));
    let file = fs::read_to_string(editor.config("gitlab.json")).unwrap();
    assert!(!file.contains(&token()) && !editor.said.contains(&token()));

    let status = editor
        .ask("gitlab/signOut", json!({ "host": fake.url() }))
        .await
        .unwrap();
    assert_eq!(status["signedIn"], false);
    let account = format!("gitlab:{}", fake.url());
    assert_eq!(editor.secrets.get_secret(&account).unwrap(), None);
    let refused = editor.ask("gitlab/pipelines", json!({})).await.unwrap_err();
    assert_eq!(refused["data"]["reason"], "signed_out");
}

#[tokio::test]
async fn a_repository_cannot_send_the_token_to_its_own_server() {
    let trusted = Fake::start(|request| base(request, "api"));
    let hostile = Fake::start(|request| base(request, "api"));
    let mut editor = Editor::on(&format!("{}/platform/app.git", hostile.url())).await;
    let status = editor.sign_in(&trusted).await;
    assert_eq!(status["signedIn"], false, "{status}");
    for action in ["gitlab/pipelines", "gitlab/refs", "gitlab/mergeRequests"] {
        let refused = editor.ask(action, json!({})).await.unwrap_err();
        assert_eq!(refused["data"]["reason"], "signed_out");
    }
    assert!(hostile.requests().is_empty());
}

#[tokio::test]
async fn an_unencrypted_server_gets_no_token() {
    let mut editor = Editor::on("http://git.example.com/platform/app.git").await;
    let request = json!({ "host": "http://git.example.com", "token": token() });
    let refused = editor.ask("gitlab/signIn", request).await.unwrap_err();
    assert_eq!(refused["data"]["reason"], "address", "{refused}");
    assert!(!editor.said.contains(&token()));
}

#[tokio::test]
async fn an_ssh_remote_with_another_name_is_believed_if_the_project_is_there() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/pipelines" => ok(json!([
            { "id": 9, "status": "failed", "ref": "main", "sha": NEW, "created_at": "2026-01-01" }
        ])),
        _ => base(request, "read_api"),
    });
    let mut editor = Editor::on("ssh://git@ssh.example.com:2222/platform/app.git").await;
    editor.sign_in(&fake).await;
    let runs = editor
        .ask("gitlab/pipelines", json!({ "limit": 5 }))
        .await
        .unwrap();
    assert_eq!(
        (&runs[0]["id"], &runs[0]["state"]),
        (&json!(9), &json!("failed"))
    );

    let mut other = Editor::on("git@ssh.example.com:platform/unknown.git").await;
    assert_eq!(other.sign_in(&fake).await["signedIn"], false);
}

/// A server with one job in this state, in this environment.
fn with_job(state: &'static str, environment: &'static str, scope: &'static str) -> Fake {
    let started = AtomicBool::new(false);
    Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/jobs/5" => {
            let state = if started.load(Ordering::SeqCst) {
                "running"
            } else {
                state
            };
            ok(
                json!({ "id": 5, "name": "roll out", "stage": "last", "status": state,
                       "ref": "main", "commit": { "id": NEW } }),
            )
        }
        "GET /projects/7/deployments" => ok(json!([
            { "deployable": { "id": 5 }, "environment": { "name": environment } }
        ])),
        "POST /projects/7/jobs/5/play" | "POST /projects/7/jobs/5/retry" => {
            started.store(true, Ordering::SeqCst);
            Answer::Json(
                201,
                json!({ "id": 5, "web_url": "https://git.example.com/j/5" }),
            )
        }
        _ => base(request, scope),
    })
}

#[tokio::test]
async fn a_job_for_production_asks_for_its_name() {
    let fake = with_job("manual", "eu/production", "api");
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let request = json!({ "kind": "gitlab.runManualJob", "job": 5 });
    let (first, preview) = editor.preview(request.clone()).await;
    let (second, _) = editor.preview(request).await;
    assert_eq!(
        (&preview["care"], &preview["confirm"]),
        (&json!("danger"), &json!("roll out"))
    );
    assert!(editor.run(&first, None).await.is_err());
    assert_eq!(fake.changes(), [""; 0]);
    let done = editor.run(&first, Some("roll out")).await.unwrap();
    assert_eq!(done["url"], "https://git.example.com/j/5");
    let refused = editor.run(&second, Some("roll out")).await.unwrap_err();
    assert_eq!(refused["data"]["reason"], "changed");
    assert_eq!(fake.changes(), ["POST /projects/7/jobs/5/play"]);
}

#[tokio::test]
async fn a_token_for_reading_is_told_what_it_lacks_before_a_change() {
    let fake = with_job("failed", "test", "read_api");
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let request = json!({ "kind": "gitlab.retryJob", "job": 5 });
    let (id, preview) = editor.preview(request).await;
    assert_eq!(preview["care"], "shared");
    assert!(preview["blocked"].as_str().unwrap().contains("scope api"));
    assert!(editor.run(&id, None).await.is_err());
    assert_eq!(fake.changes(), [""; 0]);
}

#[tokio::test]
async fn a_pipeline_is_canceled_and_the_answer_is_not_believed_blindly() {
    let canceled = AtomicBool::new(false);
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/pipelines/9" => {
            let state = if canceled.load(Ordering::SeqCst) {
                "canceled"
            } else {
                "running"
            };
            ok(json!({ "id": 9, "status": state, "ref": "main", "sha": NEW }))
        }
        "GET /projects/7/pipelines/9/jobs" => {
            ok(json!([{ "id": 5, "name": "deploy", "stage": "last", "status": "running" }]))
        }
        "POST /projects/7/pipelines/9/cancel" => {
            canceled.store(true, Ordering::SeqCst);
            ok(json!({ "id": 9, "status": "running" }))
        }
        _ => base(request, "api"),
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let request = json!({ "kind": "gitlab.cancelPipeline", "pipeline": 9 });
    let (id, preview) = editor.preview(request).await;
    assert!(
        preview["warnings"].to_string().contains("half done"),
        "{preview}"
    );
    let done = editor.run(&id, None).await.unwrap();
    assert_eq!(done["text"], "Pipeline 9 is canceled.");
}

#[tokio::test]
async fn a_merge_request_is_created_once_and_found_the_next_time() {
    let open = AtomicBool::new(false);
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/merge_requests" if open.load(Ordering::SeqCst) => ok(json!([
            { "iid": 4, "source_project_id": 7, "target_branch": "main", "web_url": "u" }
        ])),
        "GET /projects/7/merge_requests" => ok(json!([])),
        "GET /projects/7/repository/branches/feature%2Fx" => {
            ok(json!({ "commit": { "id": NEW, "title": "Add x" }, "protected": false }))
        }
        "GET /projects/7/repository/branches/main" => {
            ok(json!({ "commit": { "id": OLD, "title": "Before" }, "protected": true }))
        }
        "POST /projects/7/merge_requests" => {
            assert_eq!(request.body["title"], "Draft: Add x");
            assert_eq!(request.body["remove_source_branch"], true);
            open.store(true, Ordering::SeqCst);
            Answer::Json(201, json!({ "iid": 4, "web_url": "u" }))
        }
        _ => base(request, "api"),
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let request =
        json!({ "kind": "gitlab.createMergeRequest", "draft": true, "removeBranch": true });
    let (id, preview) = editor.preview(request.clone()).await;
    assert_eq!(preview["blocked"], Value::Null, "{preview}");
    editor.run(&id, None).await.unwrap();
    let (id, preview) = editor.preview(request).await;
    assert_eq!(
        (&preview["care"], &preview["button"]),
        (&json!("safe"), &json!("Open !4"))
    );
    assert_eq!(editor.run(&id, None).await.unwrap()["url"], "u");
    assert_eq!(fake.changes().len(), 1);
}

#[tokio::test]
async fn replacing_a_version_that_stops_halfway_can_be_finished() {
    let (tag, refuses) = (
        Arc::new(Mutex::new(Some(OLD))),
        Arc::new(AtomicBool::new(true)),
    );
    let (now, refusing, package) = (tag.clone(), refuses.clone(), AtomicBool::new(true));
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/repository/tags/v1.4.0" => match *now.lock().unwrap() {
            Some(commit) => ok(json!({ "name": "v1.4.0", "commit": { "id": commit },
                "protected": false, "release": { "description": "What is new" } })),
            None => not_found(),
        },
        "GET /projects/7/repository/tags" => ok(json!([{ "name": "v1.4.0" }])),
        "GET /projects/7/protected_tags" | "GET /projects/7/pipelines"
            if !request.asks(&format!("sha={NEW}")) =>
        {
            ok(json!([]))
        }
        "GET /projects/7/pipelines" => ok(json!([
            { "id": 90, "status": "running", "ref": "v1.4.0", "sha": NEW, "web_url": "p" }
        ])),
        "GET /projects/7/packages" if package.load(Ordering::SeqCst) => ok(json!([
            { "id": 21, "name": "sdk", "version": "1.4.0", "package_type": "pypi" }
        ])),
        "GET /projects/7/packages" => ok(json!([])),
        "GET /projects/7/packages/21" if package.load(Ordering::SeqCst) => {
            ok(json!({ "id": 21, "last_downloaded_at": "2026-02-03" }))
        }
        "DELETE /projects/7/packages/21" => {
            package.store(false, Ordering::SeqCst);
            Answer::Raw(204, Vec::new(), Vec::new())
        }
        "DELETE /projects/7/repository/tags/v1.4.0" => {
            *now.lock().unwrap() = None;
            Answer::Raw(204, Vec::new(), Vec::new())
        }
        "POST /projects/7/repository/tags" if refusing.load(Ordering::SeqCst) => {
            Answer::Json(400, json!({ "message": "Target is busy" }))
        }
        "POST /projects/7/repository/tags" => {
            *now.lock().unwrap() = Some(NEW);
            Answer::Json(201, json!({}))
        }
        what if what.starts_with("GET /projects/7/repository/commits/") => {
            ok(json!({ "id": NEW, "title": "Fix the client" }))
        }
        _ => base(request, "api"),
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let request = json!({ "kind": "gitlab.replaceVersion", "tag": "v1.4.0", "commit": "bbbbbbbb" });
    let (id, preview) = editor.preview(request).await;
    assert_eq!(preview["blocked"], Value::Null, "{preview}");
    assert_eq!(
        (&preview["care"], &preview["confirm"]),
        (&json!("danger"), &json!("v1.4.0"))
    );
    assert!(preview["warnings"][0]
        .as_str()
        .unwrap()
        .contains("publish v1.4.1"));
    assert!(preview["warnings"].to_string().contains("2026-02-03"));
    // The gentler way is one click away.
    let gentle = &preview["alternative"];
    assert_eq!(gentle["kind"], "git.newTag");
    assert_eq!(
        (&gentle["name"], &gentle["on"]),
        (&json!("v1.4.1"), &json!(NEW))
    );
    assert!(gentle["label"].is_string());

    let stopped = editor.run(&id, Some("v1.4.0")).await.unwrap_err();
    assert_eq!(stopped["data"]["reason"], "incomplete", "{stopped}");
    assert_eq!(stopped["data"]["done"].as_array().unwrap().len(), 2);
    let left = stopped["data"]["left"].as_array().unwrap();
    assert_eq!(left.len(), 1);
    let record = fs::read_to_string(editor.config("gitlab-replacements.json")).unwrap();
    assert!(record.contains("What is new") && record.contains(OLD));

    refuses.store(false, Ordering::SeqCst);
    let (id, preview) = editor.preview(stopped["data"]["resume"].clone()).await;
    assert_eq!(preview["blocked"], Value::Null, "{preview}");
    assert!(preview["title"].as_str().unwrap().starts_with("Finish"));
    assert!(preview.get("alternative").is_none(), "half of it is done");
    let done = editor.run(&id, Some("v1.4.0")).await.unwrap();
    assert_eq!(done["url"], "p", "{done}");
    assert_eq!(*tag.lock().unwrap(), Some(NEW));
    let count = |what: &str| fake.changes().iter().filter(|one| *one == what).count();
    assert_eq!(count("DELETE /projects/7/packages/21"), 1);
    assert_eq!(count("DELETE /projects/7/repository/tags/v1.4.0"), 1);
    assert_eq!(count("POST /projects/7/repository/tags"), 2);
    assert!(!editor.said.contains(&token()));
}

#[tokio::test]
async fn a_look_that_takes_too_long_can_be_called_off() {
    let fake = Fake::start(|request| {
        if request.what() == "GET /projects/7/pipelines" {
            // Longer than any test waits.
            std::thread::sleep(PATIENCE * 4);
        }
        base(request, "read_api")
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let params = json!({ "cwd": editor.dir.path().join("work") });
    for message in [
        json!({ "jsonrpc": "2.0", "id": 900, "method": "_codevello/gitlab/pipelines", "params": params }),
        json!({ "jsonrpc": "2.0", "method": "$/cancel_request", "params": { "requestId": 900 } }),
    ] {
        let line = format!("{message}\n");
        editor.to_agent.write_all(line.as_bytes()).await.unwrap();
    }
    let line = tokio::time::timeout(PATIENCE, editor.from_agent.next_line()).await;
    let answer: Value = serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap();
    assert_eq!(answer["id"], 900);
    assert_eq!(answer["error"]["code"], -32800, "{answer}");
    assert_eq!(answer["error"]["data"]["reason"], "cancelled");
}

#[tokio::test]
async fn what_a_pipeline_would_change_is_told_without_a_value() {
    let log = "  # azurerm_key_vault.keys must be replaced\n-/+ resource \"azurerm_key_vault\" \"keys\" {\n      ~ name = \"invented-value\" -> \"b\" # forces replacement\n    }\n\nPlan: 1 to add, 0 to change, 1 to destroy.\n";
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/pipelines/1/jobs" => {
            ok(json!([{ "id": 5, "name": "plan:prod", "stage": "test", "status": "success" }]))
        }
        "GET /projects/7/pipelines/1/trigger_jobs" => ok(json!([])),
        "GET /projects/7/jobs/5/trace" => Answer::Raw(200, vec![], log.as_bytes().to_vec()),
        _ => base(request, "read_api"),
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let answer = editor.ask("gitlab/plan", json!({ "pipeline": 1 })).await;
    let plan = answer.unwrap()["plans"][0].clone();
    assert_eq!(plan["environment"]["production"], true);
    let change = &plan["changes"][0];
    assert_eq!(change["action"], "replace");
    assert_eq!(change["typeName"], "Key vault");
    assert_eq!(change["moreAttributes"], 0);
    assert!(change["danger"].is_string());
    let attribute =
        json!({ "name": "name", "forcesReplacement": true, "sensitive": false, "known": true });
    assert_eq!(change["attributes"], json!([attribute]));
    assert!(!editor.said.contains("invented-value"));
    for wrong in [json!({}), json!({ "pipeline": 1, "job": 5 })] {
        assert!(editor.ask("gitlab/plan", wrong).await.is_err());
    }
}

/// A server with one run that has a job waiting for a press, and this role in the project.
fn with_role(level: u64) -> Fake {
    Fake::start(move |request| match request.what().as_str() {
        "GET /projects/platform%2Fapp" => ok(json!({
            "id": 7, "path_with_namespace": "platform/app", "default_branch": "main",
            "web_url": "https://git.example.com/platform/app",
            "permissions": { "project_access": { "access_level": level } },
        })),
        "GET /projects/7/pipelines/9" => ok(json!({
            "id": 9, "status": "manual", "ref": "main", "sha": NEW, "source": "web",
            "user": { "name": "Robin Example", "username": "robin" },
        })),
        "GET /projects/7/pipelines/9/jobs" => {
            ok(json!([{ "id": 5, "name": "roll out", "stage": "last", "status": "manual" }]))
        }
        "GET /projects/7/jobs/5" => ok(
            json!({ "id": 5, "name": "roll out", "stage": "last", "status": "manual",
                    "ref": "main", "commit": { "id": NEW } }),
        ),
        "GET /projects/7/deployments" => ok(json!([])),
        _ => base(request, "api"),
    })
}

#[tokio::test]
async fn somebody_who_may_not_start_jobs_is_told_why_with_the_run_and_before_a_change() {
    let fake = with_role(20);
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let run = editor.ask("gitlab/pipeline", json!({ "id": 9 })).await;
    let run = run.unwrap();
    let why = run["cannotRun"].as_str().unwrap();
    assert!(
        why.contains("Reporter") && why.contains("Developer"),
        "{why}"
    );
    assert_eq!(
        (&run["by"], &run["source"]),
        (&json!("Robin Example"), &json!("web"))
    );
    let job = &run["stages"][0]["jobs"][0];
    assert_eq!(job["why"], "Waits for somebody to start it.");
    // An editor that offers the button anyway gets no further than the preview.
    let request = json!({ "kind": "gitlab.runManualJob", "job": 5 });
    let (id, preview) = editor.preview(request).await;
    assert_eq!(preview["blocked"], run["cannotRun"]);
    assert!(editor.run(&id, None).await.is_err());
    assert_eq!(fake.changes(), [""; 0]);

    let fake = with_role(30);
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let run = editor.ask("gitlab/pipeline", json!({ "id": 9 })).await;
    assert!(run.unwrap().get("cannotRun").is_none());
}

#[tokio::test]
async fn a_log_is_looked_through_as_it_is_shown_and_its_colours_are_places_beside_the_text() {
    let log = format!(
        "\x1b[0Ksection_start:10:step_script\r\x1b[0K\x1b[32;1m$ make test\x1b[0;m\n\
         export DEPLOY_TOKEN={}\n\
         \x1b[31merror: two tests failed\x1b[0m\n\
         \x1b[0Ksection_end:52:step_script\r\x1b[0K\x1b[31;1mERROR: Job failed: exit code 1\x1b[0;m\n",
        token()
    );
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/jobs/5" => ok(
            json!({ "id": 5, "name": "unit", "stage": "test", "status": "failed",
                    "failure_reason": "script_failure" }),
        ),
        "GET /projects/7/jobs/5/trace" => Answer::Raw(200, vec![], log.as_bytes().to_vec()),
        _ => base(request, "read_api"),
    });
    let mut editor = Editor::on(&format!("{}/platform/app.git", fake.url())).await;
    editor.sign_in(&fake).await;
    let whole = editor.ask("gitlab/log", json!({ "job": 5 })).await.unwrap();
    let step = &whole["steps"][0];
    assert_eq!(
        (&step["title"], &step["seconds"]),
        (&json!("The script"), &json!(42))
    );

    let found = editor
        .ask("gitlab/log", json!({ "job": 5, "find": "FAILED" }))
        .await;
    let found = found.unwrap();
    assert_eq!(found["found"], 2, "{found}");
    let sections = found["sections"].as_array().unwrap();
    assert!(sections.iter().all(|section| section["reason"] == "found"));
    let first = &sections[0];
    assert_eq!(first["lines"][0], "error: two tests failed");
    let mark = &first["marks"][0];
    assert_eq!(mark["kind"], "error");
    assert_eq!(mark["runs"], json!([{ "from": 0, "to": 23, "fg": 1 }]));

    // What was taken out of a line cannot be looked for, and no escape sequence gets through.
    let hidden = editor
        .ask("gitlab/log", json!({ "job": 5, "find": token() }))
        .await;
    assert_eq!(hidden.unwrap()["found"], 0);
    assert!(!editor.said.contains(&token()));
    assert!(!editor.said.contains("\\u001b"), "{}", editor.said);
}
