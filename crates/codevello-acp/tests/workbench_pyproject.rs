//! `pyproject.toml` through the protocol: an editor on one side of a pipe, a file on the other.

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
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const SAVED: &str = "[project]\nname = \"storefront\"\nversion = \"1.0.0\"\ndependencies = [\"rich>=13\"]\n\n[tool.ruff]\nline-length = 100\n";
const PIPELINE: &str = "unit:\n  image: python:3.12\n  script: [uv sync, uv run ruff check]\n";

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
            ("work/shop/storefront/.gitlab-ci.yml", PIPELINE),
            ("work/shop/storefront/pyproject.toml", SAVED),
            ("work/shop/storefront/setup.cfg", "[metadata]\nname = x\n"),
            ("work/elsewhere/pyproject.toml", SAVED),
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

    /// Asks for the file at `path` below the folder of the repository.
    async fn read(&mut self, path: &str, text: Option<&str>) -> Result<Value, Value> {
        let cwd = self.work().join("shop/storefront");
        let mut params = json!({ "cwd": cwd, "path": cwd.join(path) });
        if let Some(text) = text {
            params["text"] = json!(text);
        }
        self.call("_codevello/repo/pyproject", params).await
    }
}

#[tokio::test]
async fn the_file_is_read_as_saved_and_as_it_is_being_typed() {
    let mut editor = Editor::start().await;
    let saved = editor.read("pyproject.toml", None).await.unwrap();
    assert_eq!(saved["about"]["name"]["text"], "storefront");
    assert_eq!(saved["about"]["version"]["line"], 3);
    assert_eq!(saved["groups"][0]["items"][0]["means"], "13 or newer");
    let uses = saved["pipeline"]["uses"].as_array().unwrap();
    let told: Vec<_> = uses
        .iter()
        .map(|one| one["does"].as_str().unwrap())
        .collect();
    assert_eq!(told, ["install", "lint"]);
    // What is typed counts before it is saved.
    let typed = SAVED.replace("1.0.0", "1.1.0");
    let answer = editor.read("pyproject.toml", Some(&typed)).await.unwrap();
    assert_eq!(answer["about"]["version"]["text"], "1.1.0");
    let half = "[project]\nname = \n";
    let answer = editor.read("pyproject.toml", Some(half)).await.unwrap();
    assert_eq!(answer["broken"]["line"], 2);
}

#[tokio::test]
async fn what_signs_in_does_not_leave_the_program() {
    let mut editor = Editor::start().await;
    let text = "[[tool.uv.index]]\nname = \"internal\"\nurl = \"https://reader:s3cr3t-value@packages.example.com/simple\"\n";
    let answer = editor.read("pyproject.toml", Some(text)).await.unwrap();
    assert_eq!(answer["sources"][0]["hidden"], true);
    assert!(!answer.to_string().contains("s3cr3t"), "{answer}");
}

#[tokio::test]
async fn only_that_one_file_of_the_open_folder_is_read() {
    let mut editor = Editor::start().await;
    for path in [
        "setup.cfg",
        "../elsewhere/pyproject.toml",
        "nowhere/pyproject.toml",
    ] {
        let error = editor.read(path, None).await.unwrap_err();
        assert_eq!(error["data"]["reason"], "invalid_value", "{path}: {error}");
    }
    let cwd = editor.work().join("shop/storefront");
    let relative = json!({ "cwd": cwd, "path": "pyproject.toml" });
    let error = editor.call("_codevello/repo/pyproject", relative).await;
    assert_eq!(error.unwrap_err()["data"]["reason"], "invalid_value");
    // A file that is not there yet can still be told from what the editor holds.
    let new = editor.read("pyproject.toml", Some("")).await.unwrap();
    assert_eq!(new["groups"], json!([]));
    let huge = "#".repeat(1024 * 1024 + 1);
    let error = editor
        .read("pyproject.toml", Some(&huge))
        .await
        .unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_not_read_through() {
    let mut editor = Editor::start().await;
    let folder = editor.work().join("shop/storefront/linked");
    fs::create_dir_all(&folder).unwrap();
    let secret = editor.work().join("elsewhere/pyproject.toml");
    std::os::unix::fs::symlink(secret, folder.join("pyproject.toml")).unwrap();
    let error = editor
        .read("linked/pyproject.toml", None)
        .await
        .unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");
}
