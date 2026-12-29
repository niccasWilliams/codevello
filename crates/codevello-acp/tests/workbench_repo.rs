//! The repository part of the workbench over the protocol, as an editor asks for it.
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
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

struct Editor {
    dir: TempDir,
    to_agent: DuplexStream,
    from_agent: Lines<BufReader<DuplexStream>>,
    next: i64,
}

impl Editor {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            // As much of a repository as is needed to be one.
            ("work/shop/storefront/.git/HEAD", "ref: refs/heads/main\n"),
            (
                "work/shop/storefront/.git/config",
                "[remote \"origin\"]\n\turl = git@git.example.com:shop/storefront.git\n",
            ),
            (
                "work/shop/storefront/.gitlab-ci.yml",
                "unit:\n  image: python:3.12\n  script: [pytest]\n",
            ),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let redactor = SecretRedactor::new();
        let host = Host {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(dir.path().join("config"), None),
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
            next: 0,
        };
        let greeting = json!({ "protocolVersion": 1, "clientCapabilities": {} });
        editor.call("initialize", greeting).await.unwrap();
        editor
    }

    fn work(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path().join("work")).unwrap()
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next += 1;
        let id = self.next;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let line = format!("{message}\n");
        self.to_agent.write_all(line.as_bytes()).await.unwrap();
        loop {
            let line = self.from_agent.next_line().await.unwrap().unwrap();
            let mut answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == id {
                return match answer.get("error") {
                    Some(error) => Err(error.clone()),
                    None => Ok(answer["result"].take()),
                };
            }
        }
    }

    /// Calls a method of the workbench for the repository.
    async fn ask(&mut self, method: &str, mut params: Value) -> Result<Value, Value> {
        params["cwd"] = json!(self.work().join("shop/storefront"));
        self.call(&format!("_codevello/{method}"), params).await
    }

    async fn act(&mut self, action: Value) -> Result<Value, Value> {
        let prepared = self.ask("actions/preview", action).await?;
        self.ask("actions/run", json!({ "id": prepared["id"] }))
            .await
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[tokio::test]
async fn an_editor_saves_rules_sees_the_error_and_settles_it() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    let before = editor.ask("repo/overview", json!({})).await.unwrap();
    assert_eq!(before["project"], "shop/storefront");
    assert_eq!(before["findings"], json!([]));

    let rules = json!({ "internet": "no", "registries": ["registry.example.com"] });
    let save = json!({ "kind": "repo.saveEnvironment", "folder": work, "rules": rules });
    let done = editor.act(save.clone()).await.unwrap();
    assert!(done["text"].as_str().unwrap().contains("saved"));
    let environment = editor.ask("repo/environment", json!({})).await.unwrap();
    assert_eq!(environment["rules"], rules);
    // The same again has nothing to do, and cannot be run.
    let again = editor.act(save).await.unwrap_err();
    assert_eq!(again["data"]["reason"], "blocked");

    let pipeline = editor.ask("repo/pipeline", json!({})).await.unwrap();
    assert_eq!(pipeline["findings"][0]["id"], "image-not-reachable");
    assert_eq!(pipeline["findings"][0]["place"]["line"], 2);
    let versions = editor.ask("repo/versions", json!({})).await.unwrap();
    let id = &versions["uses"][0]["id"];
    let image = "registry.example.com/python:3.12";
    let change = json!({ "kind": "repo.changeVersion", "use": id, "image": image });
    editor.act(change.clone()).await.unwrap();
    let file = work.join("shop/storefront/.gitlab-ci.yml");
    let text = format!("unit:\n  image: {image}\n  script: [pytest]\n");
    assert_eq!(read(&file), text);
    let gone = editor.act(change).await.unwrap_err();
    assert_eq!(gone["data"]["reason"], "changed");

    let after = editor.ask("repo/overview", json!({})).await.unwrap();
    assert_eq!(after["findings"], json!([]));
    editor
        .act(json!({ "kind": "repo.shareProfile" }))
        .await
        .unwrap();
    let shared = read(&work.join("shop/storefront/.codevello/repository.json"));
    assert!(shared.contains("registry.example.com"), "{shared}");
}

#[tokio::test]
async fn both_maps_answer_and_nonsense_is_refused() {
    let mut editor = Editor::start().await;
    for scope in ["repository", "folder"] {
        let map = editor
            .ask("repo/map", json!({ "scope": scope }))
            .await
            .unwrap();
        assert_eq!(map["scope"], scope);
        let id = "repository:git.example.com/shop/storefront";
        let nodes = map["nodes"].as_array().unwrap();
        assert!(nodes.iter().any(|node| node["id"] == id), "{map}");
    }
    let nowhere = json!({ "scope": "folder", "folder": "not/absolute" });
    let error = editor.ask("repo/map", nowhere).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");
    let rules = json!({ "registries": ["a b"] });
    let bad = json!({ "kind": "repo.saveEnvironment", "folder": editor.work(), "rules": rules });
    let error = editor.act(bad).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");
    assert!(editor.ask("repo/nothing", json!({})).await.is_err());
    let unknown = json!({ "kind": "repo.nothing" });
    assert!(editor.act(unknown).await.is_err());
}

#[tokio::test]
async fn the_terraform_of_a_repository_answers() {
    let mut editor = Editor::start().await;
    let empty = editor.ask("repo/terraform", json!({})).await.unwrap();
    assert_eq!(empty["modules"], json!([]));
    let file = editor.work().join("shop/storefront/main.tf");
    fs::write(file, "resource \"azurerm_subnet\" \"a\" {}\n").unwrap();
    let answer = editor.ask("repo/terraform", json!({})).await.unwrap();
    let stack = &answer["modules"][0];
    assert_eq!(stack["id"], "stack:git.example.com/shop/storefront");
    assert_eq!(stack["roleCertainty"], "guessed");
    assert_eq!(stack["groups"][0]["types"][0]["type"], "azurerm_subnet");
}
