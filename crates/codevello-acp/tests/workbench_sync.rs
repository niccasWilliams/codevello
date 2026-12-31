//! A checkout against its server, through the protocol: an editor, a repository with a remote
//! in a temporary folder, and a small GitLab that says what that remote has right now.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

#[path = "../../codevello-forge/tests/support/mod.rs"]
#[allow(dead_code, reason = "made for the tests of codevello-forge")]
mod support;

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
use support::{not_found, ok, token, Answer, Fake};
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
                        [init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n\
                        [tag]\n\tgpgSign = false\n";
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

/// The branches or tags of the repository behind the server, as its API lists them.
fn listed(server: &Path, below: &str) -> Value {
    let format = "--format=%(refname:strip=2)%00%(objectname)%00%(*objectname)";
    let text = git(server, &["for-each-ref", format, below]);
    let one = |line: &str| {
        let mut fields = line.split('\0');
        let (name, object) = (fields.next()?, fields.next()?);
        let commit = fields.next().filter(|commit| !commit.is_empty());
        Some(json!({
            "name": name, "target": object, "protected": false,
            "commit": { "id": commit.unwrap_or(object), "title": "A commit" },
        }))
    };
    text.lines().filter_map(one).collect()
}

/// What makes one server differ from the next.
#[derive(Clone)]
struct Kind {
    /// The role of the user in the project.
    level: u64,
    tag_rules: Value,
    /// Says nothing when asked for the branches.
    silent: bool,
}

impl Default for Kind {
    fn default() -> Self {
        Self {
            level: 40,
            tag_rules: json!([]),
            silent: false,
        }
    }
}

/// A GitLab in front of the bare repository at `server`.
fn gitlab(server: PathBuf, kind: Kind) -> Fake {
    Fake::start(move |request| match request.what().as_str() {
        "GET /personal_access_tokens/self" => {
            ok(json!({ "scopes": ["api"], "user_id": 3, "expires_at": "2999-01-01" }))
        }
        "GET /user" => ok(json!({ "id": 3, "username": "sam" })),
        "GET /projects/platform%2Fapp" => ok(json!({
            "id": 7, "path_with_namespace": "platform/app", "default_branch": "main",
            "web_url": "https://git.example.com/platform/app",
            "permissions": { "project_access": { "access_level": kind.level } },
        })),
        "GET /projects/7/repository/branches" if kind.silent => Answer::Silence,
        "GET /projects/7/repository/branches" => ok(listed(&server, "refs/heads")),
        "GET /projects/7/repository/tags" => ok(listed(&server, "refs/tags")),
        "GET /projects/7/protected_tags" => ok(kind.tag_rules.clone()),
        "GET /projects/7/protected_branches" => ok(json!([])),
        _ => not_found(),
    })
}

struct Editor {
    dir: TempDir,
    fake: Fake,
    to_agent: DuplexStream,
    from_agent: Lines<BufReader<DuplexStream>>,
    next_id: i64,
}

impl Editor {
    /// An editor on a clone of a repository with `0.1.0` and `0.2.0`, whose remote is a
    /// project on a small GitLab. Git itself reaches the repository behind it in a folder.
    async fn start(kind: Kind) -> Self {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q", "--bare", "server.git"]);
        git(&root, &["clone", "-q", "server.git", "work"]);
        let (server, work) = (root.join("server.git"), root.join("work"));
        fs::write(work.join("guide.md"), "timeout = 30\n").unwrap();
        git(&work, &["add", "guide.md"]);
        git(&work, &["commit", "-q", "-m", "Start"]);
        git(&work, &["tag", "0.1.0"]);
        git(
            &work,
            &["tag", "--annotate", "--message", "Second", "0.2.0"],
        );
        git(
            &work,
            &["push", "-q", "-u", "origin", "main", "0.1.0", "0.2.0"],
        );

        let fake = gitlab(server.clone(), kind);
        let address = format!("{}/platform/app.git", fake.url());
        git(&work, &["remote", "set-url", "origin", &address]);
        // As an address, a folder of Windows is written with the slashes Git has everywhere.
        let folder = server.to_str().unwrap().replace('\\', "/");
        let behind = format!("url.{folder}.insteadOf");
        git(&work, &["config", &behind, &address]);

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
            fake,
            to_agent,
            from_agent: BufReader::new(from_agent).lines(),
            next_id: 0,
        };
        let greeting = json!({ "protocolVersion": 1, "clientCapabilities": {} });
        editor.send("initialize", greeting).await.unwrap();
        editor
    }

    fn work(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path()).unwrap().join("work")
    }

    fn server(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path())
            .unwrap()
            .join("server.git")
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

    async fn sign_in(&mut self, host: &str) -> Value {
        let request = json!({ "host": host, "token": token() });
        self.call("gitlab/signIn", request).await.unwrap()
    }

    async fn sync(&mut self) -> Value {
        self.call("git/sync", json!({})).await.unwrap()
    }

    /// Looks at a change and makes it.
    async fn run(&mut self, action: &Value) -> Result<Value, Value> {
        let shown = self.call("actions/preview", action.clone()).await.unwrap();
        assert_eq!(shown["preview"]["blocked"], Value::Null, "{shown}");
        let request = json!({ "id": shown["id"] });
        self.call("actions/run", request).await
    }
}

/// The rows of the group in `state`, with the sentence above them.
fn group<'a>(groups: &'a Value, state: &str) -> (&'a str, Vec<&'a Value>) {
    let all = groups.as_array().unwrap().iter();
    let found = all.clone().find(|group| group["state"] == state);
    let Some(found) = found else {
        return ("", Vec::new());
    };
    let rows = found["entries"].as_array().unwrap().iter().collect();
    (found["text"].as_str().unwrap(), rows)
}

fn way<'a>(row: &'a Value, label: &str) -> &'a Value {
    let ways = row["ways"].as_array().unwrap();
    let found = ways.iter().find(|way| way["label"] == label);
    &found.unwrap_or_else(|| panic!("no way {label} in {row}"))["action"]
}

#[tokio::test]
async fn a_tag_that_is_only_here_is_seen_once_signed_in_and_pushed_by_a_click() {
    let mut editor = Editor::start(Kind::default()).await;
    let (work, server) = (editor.work(), editor.server());
    git(
        &work,
        &["tag", "--annotate", "--message", "First of all", "1.0.0"],
    );

    // Without a sign-in the server is not asked, and nothing is said to be the same.
    let sync = editor.sync().await;
    assert_eq!(sync["basis"], "lastFetch");
    assert_eq!(sync["unseen"]["reason"], "signed_out");
    assert_eq!(
        (&sync["tags"], &sync["differences"]),
        (&json!([]), &json!(0))
    );
    assert!(sync["lastFetch"].is_string() || sync["lastFetch"].is_null());
    assert!(!sync.to_string().contains("the same here"), "{sync}");
    assert!(
        editor.fake.requests().is_empty(),
        "a remote alone is not asked"
    );

    let url = editor.fake.url();
    assert_eq!(editor.sign_in(&url).await["signedIn"], true);
    let refs = git(&work, &["for-each-ref"]);
    let sync = editor.sync().await;
    assert_eq!(sync["basis"], "server");
    assert_eq!(sync["remote"], "origin");
    let (text, only_here) = group(&sync["tags"], "onlyHere");
    assert_eq!(text, "1 tag is only here");
    assert_eq!(only_here[0]["name"], "1.0.0");
    let (text, same) = group(&sync["tags"], "same");
    assert_eq!(text, "2 tags are the same here and on the server");
    assert_eq!(same.len(), 2);
    assert_eq!(sync["differences"], 1);
    assert_eq!(
        git(&work, &["for-each-ref"]),
        refs,
        "looking changes nothing"
    );

    let push = way(only_here[0], "Push");
    let shown = editor.call("actions/preview", push.clone()).await.unwrap();
    assert_eq!(shown["preview"]["care"], "shared");
    let said = shown["preview"]["steps"][0]["text"].as_str().unwrap();
    assert!(
        said.contains("`1.0.0`") && said.contains("`origin`"),
        "{said}"
    );
    let request = json!({ "id": shown["id"] });
    editor.call("actions/run", request).await.unwrap();
    let there = git(&server, &["rev-parse", "refs/tags/1.0.0"]);
    assert_eq!(there, git(&work, &["rev-parse", "refs/tags/1.0.0"]));

    // Asked again at once, the server is asked again and not remembered.
    let sync = editor.sync().await;
    assert_eq!(sync["differences"], 0, "{sync}");
    assert_eq!(group(&sync["tags"], "same").1.len(), 3);
    assert_eq!(editor.fake.changes(), [""; 0], "the API is only read");
}

#[tokio::test]
async fn a_tag_that_differs_shows_both_sides_and_is_taken_only_by_choice() {
    let mut editor = Editor::start(Kind::default()).await;
    let (work, server) = (editor.work(), editor.server());
    fs::write(work.join("more.md"), "more\n").unwrap();
    git(&work, &["add", "more.md"]);
    git(&work, &["commit", "-q", "-m", "More"]);
    git(&work, &["tag", "--force", "0.1.0"]);
    let (mine, theirs) = (
        git(&work, &["rev-parse", "0.1.0"]),
        git(&server, &["rev-parse", "0.1.0"]),
    );
    let url = editor.fake.url();
    editor.sign_in(&url).await;
    let sync = editor.sync().await;
    let (text, differs) = group(&sync["tags"], "differs");
    assert_eq!(text, "1 tag names another commit on the server");
    let row = differs[0];
    assert_eq!(
        (&row["here"]["commit"], &row["there"]["commit"]),
        (&json!(mine), &json!(theirs))
    );
    assert_eq!(row["here"]["subject"], "More");
    let replace = way(row, "Replace on the Server\u{2026}");
    assert_eq!(replace["kind"], "gitlab.replaceVersion");

    editor.run(way(row, "Use the Server's")).await.unwrap();
    assert_eq!(git(&work, &["rev-parse", "0.1.0"]), theirs);
    assert_eq!(git(&server, &["rev-parse", "0.1.0"]), theirs);
    let kept = git(&work, &["for-each-ref", "refs/codevello/backup"]);
    assert!(kept.starts_with(&mine), "{kept}");
}

#[tokio::test]
async fn a_branch_is_compared_with_the_server_and_not_with_its_copy() {
    let mut editor = Editor::start(Kind::default()).await;
    let (work, server) = (editor.work(), editor.server());
    // Somebody deletes a branch and makes another; nothing of that was fetched.
    git(
        &work,
        &[
            "push",
            "-q",
            "origin",
            "main:refs/heads/done",
            "main:refs/heads/old",
        ],
    );
    git(&work, &["branch", "-q", "--track", "done", "origin/done"]);
    git(&server, &["update-ref", "-d", "refs/heads/done"]);
    git(&server, &["branch", "theirs", "main"]);
    let url = editor.fake.url();
    editor.sign_in(&url).await;
    let sync = editor.sync().await;
    let (text, gone) = group(&sync["branches"], "gone");
    assert_eq!(text, "1 branch was deleted on the server");
    assert_eq!(gone[0]["name"], "done");
    let (_, only_there) = group(&sync["branches"], "onlyThere");
    let names: Vec<&Value> = only_there.iter().map(|row| &row["name"]).collect();
    assert_eq!(names, ["old", "theirs"]);

    let theirs = only_there[1];
    editor.run(way(theirs, "Fetch")).await.unwrap();
    assert_eq!(
        git(&work, &["rev-parse", "theirs"]),
        git(&server, &["rev-parse", "theirs"])
    );
    assert_eq!(git(&work, &["branch", "--show-current"]), "main");
}

#[tokio::test]
async fn a_repository_cannot_have_the_token_sent_to_its_own_server() {
    let mut editor = Editor::start(Kind::default()).await;
    let trusted = gitlab(editor.server(), Kind::default());
    // Signed in elsewhere: the server of this repository gets nothing.
    assert_eq!(editor.sign_in(&trusted.url()).await["signedIn"], false);
    let asked = trusted.requests().len();
    let sync = editor.sync().await;
    assert_eq!(sync["basis"], "lastFetch");
    assert_eq!(sync["unseen"]["reason"], "signed_out");
    assert!(editor.fake.requests().is_empty());
    assert_eq!(
        trusted.requests().len(),
        asked,
        "nor is the other one asked"
    );
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_not_taken_for_agreement() {
    let kind = Kind {
        silent: true,
        ..Kind::default()
    };
    let mut editor = Editor::start(kind).await;
    let url = editor.fake.url();
    editor.sign_in(&url).await;
    let sync = editor.sync().await;
    assert_eq!(sync["basis"], "lastFetch", "{sync}");
    assert_eq!(sync["unseen"]["reason"], "offline", "{sync}");
    assert_eq!(sync["tags"], json!([]));
    assert_eq!(sync["differences"], 0);
    let (text, _) = group(&sync["branches"], "same");
    assert_eq!(text, "1 branch was the same when last fetched");
}

#[tokio::test]
async fn a_protected_tag_says_who_may_create_it_and_is_not_offered_to_others() {
    let rules = json!([{ "name": "*", "create_access_levels": [
        { "access_level": 40, "access_level_description": "Maintainers" }
    ] }]);
    let kind = Kind {
        level: 30,
        tag_rules: rules,
        ..Kind::default()
    };
    let mut editor = Editor::start(kind).await;
    git(&editor.work(), &["tag", "1.0.0"]);
    let url = editor.fake.url();
    editor.sign_in(&url).await;
    let sync = editor.sync().await;
    let (_, only_here) = group(&sync["tags"], "onlyHere");
    let row = only_here[0];
    assert_eq!(
        row["protected"],
        "Protected on the server. Who may create it: Maintainers."
    );
    let labels: Vec<&Value> = (row["ways"].as_array().unwrap().iter())
        .map(|way| &way["label"])
        .collect();
    assert_eq!(labels, ["Delete Here"]);
    assert!(row["note"].as_str().unwrap().contains("refuse"));
}
