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
    // Beside the rules: what the files name around the jobs, and what the rules make of it.
    let hub = &environment["around"]["places"][0];
    assert_eq!(hub["name"], "docker.io");
    assert_eq!(hub["reach"], "no");
    let failing = &environment["around"]["findings"][0];
    assert_eq!(failing["id"], "image-not-reachable");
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

fn git(folder: &Path, arguments: &[&str]) {
    let run = std::process::Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "core.autocrlf=false", "-c", "init.templateDir="])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", folder.join("no-such-configuration"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{arguments:?}: {error}");
}

/// A template that uses a component, and the component.
fn platform(work: &Path) {
    let lint = "spec:\n---\nlint:\n  script: [ruff check]\n";
    let pipeline = "include:\n  - component: $CI_SERVER_FQDN/platform/components/lint@1.0.0\n\ntypes:\n  script: [mypy src]\n";
    for (project, path, text) in [
        ("components", "templates/lint.yml", lint),
        ("service-template", ".gitlab-ci.yml", pipeline),
    ] {
        let folder = work.join("platform").join(project);
        let file = folder.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
        git(&folder, &["init", "--quiet", "--initial-branch=main"]);
        let address = format!("git@git.example.com:platform/{project}.git");
        git(&folder, &["remote", "add", "origin", &address]);
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "-m", "First"]);
        git(&folder, &["tag", "1.0.0"]);
    }
}

fn node<'a>(map: &'a Value, name: &str) -> &'a str {
    let nodes = map["nodes"].as_array().unwrap();
    let found = nodes
        .iter()
        .find(|node| node["id"].as_str().unwrap().starts_with(name));
    found.unwrap_or_else(|| panic!("{name} is not in {map:#}"))["id"]
        .as_str()
        .unwrap()
}

#[tokio::test]
async fn a_template_is_named_and_its_distance_becomes_a_task() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    platform(&work);
    let roots = json!([work]);
    let read = json!({ "roots": roots });
    let kind = editor.ask("repo/template", read.clone()).await.unwrap();
    assert!(kind.get("template").is_none(), "{kind}");
    let error = editor.ask("repo/distance", read.clone()).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "blocked");

    let name = json!({ "project": "platform/service-template", "host": "git.example.com" });
    let save = json!({ "kind": "repo.saveTemplate", "folder": work, "for": kind["kind"], "template": name });
    editor.act(save).await.unwrap();
    let found = editor.ask("repo/distance", read.clone()).await.unwrap();
    let ids: Vec<_> = found["differences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["id"])
        .collect();
    assert!(ids.contains(&&json!("check:types|missing")), "{ids:?}");

    let align =
        json!({ "kind": "repo.align", "differences": ["check:types|missing"], "roots": roots });
    let shown = editor.ask("actions/preview", align.clone()).await.unwrap();
    let tasks = &shown["preview"]["tasks"];
    assert_eq!(tasks[0]["cwd"], json!(work.join("shop").join("storefront")));
    assert!(tasks[0]["prompt"].as_str().unwrap().contains("mypy src"));
    let done = editor
        .ask("actions/run", json!({ "id": shown["id"] }))
        .await
        .unwrap();
    assert_eq!(&done["tasks"], tasks, "what was shown is what is asked");

    // The template changed between the look and the click.
    let shown = editor.ask("actions/preview", align.clone()).await.unwrap();
    let pipeline = work.join("platform/service-template/.gitlab-ci.yml");
    let text = fs::read_to_string(&pipeline).unwrap();
    fs::write(&pipeline, text.replace("mypy src", "mypy --strict src")).unwrap();
    let error = editor
        .ask("actions/run", json!({ "id": shown["id"] }))
        .await
        .unwrap_err();
    assert_eq!(error["data"]["reason"], "changed");

    let keep = json!({ "kind": "repo.keepDifference", "difference": "check:types|missing", "reason": "Plain scripts" });
    editor.act(keep).await.unwrap();
    let found = editor.ask("repo/distance", read).await.unwrap();
    assert_eq!(found["intended"][0]["reason"], "Plain scripts");
    let error = editor.act(align).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "blocked");

    let share = json!({ "kind": "repo.shareProfile", "intended": true, "templates": { "application": name } });
    editor.act(share).await.unwrap();
    let shared =
        fs::read_to_string(work.join("shop/storefront/.codevello/repository.json")).unwrap();
    let shared: Value = serde_json::from_str(&shared).unwrap();
    assert_eq!(shared["intended"][0]["difference"], "check:types|missing");
    assert_eq!(shared["templates"]["application"], name);
}

#[tokio::test]
async fn a_module_is_added_or_handed_over_to_one_chat_for_each_repository() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    platform(&work);
    let roots = json!([work]);
    let map = editor
        .ask(
            "repo/map",
            json!({ "scope": "folder", "folder": work, "roots": roots }),
        )
        .await
        .unwrap();
    let module = node(&map, "component:").to_owned();
    let asked = json!({ "module": module, "roots": roots });
    let about = editor.ask("repo/module", asked).await.unwrap();
    assert_eq!(
        (&about["newest"], &about["direct"]),
        (&json!("1.0.0"), &json!(true)),
        "{about:#}"
    );
    assert_eq!(about["users"][0]["project"], "platform/service-template");

    let targets = [
        work.join("shop").join("storefront"),
        work.join("platform").join("service-template"),
    ];
    let install =
        json!({ "kind": "repo.install", "module": module, "roots": roots, "targets": targets });
    let shown = editor.ask("actions/preview", install).await.unwrap();
    let preview = &shown["preview"];
    assert_eq!(preview["tasks"].as_array().unwrap().len(), 1, "{preview:#}");
    let steps = preview["steps"].to_string();
    assert!(
        steps.contains("No task for platform/service-template"),
        "{steps}"
    );
    let nowhere = json!({ "kind": "repo.install", "module": module, "roots": roots, "targets": [work.join("shop")] });
    let error = editor.ask("actions/preview", nowhere).await.unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");

    let add = json!({ "kind": "repo.addInclude", "module": module, "roots": roots });
    editor.act(add.clone()).await.unwrap();
    let text = fs::read_to_string(work.join("shop/storefront/.gitlab-ci.yml")).unwrap();
    assert!(
        text.starts_with(
            "include:\n  - component: $CI_SERVER_FQDN/platform/components/lint@1.0.0\n"
        ),
        "{text}"
    );
    let shown = editor.ask("actions/preview", add).await.unwrap();
    assert!(shown["preview"]["blocked"].is_string(), "it is there now");
}

#[tokio::test]
async fn a_new_repository_gets_its_folder_only_on_a_click() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    platform(&work);
    let folder = work.join("shop").join("billing");
    let start = json!({ "kind": "repo.startFromTemplate", "folder": folder, "roots": [work],
        "with": work.join("platform").join("service-template") });
    let shown = editor.ask("actions/preview", start).await.unwrap();
    assert!(!folder.exists());
    let done = editor
        .ask("actions/run", json!({ "id": shown["id"] }))
        .await
        .unwrap();
    assert!(folder.is_dir());
    assert_eq!(done["tasks"][0]["cwd"], json!(folder));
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

#[tokio::test]
async fn a_module_of_terraform_is_always_handed_over() {
    let mut editor = Editor::start().await;
    let work = editor.work();
    for (path, text) in [
        (".git/HEAD", "ref: refs/heads/main\n"),
        (
            ".git/config",
            "[remote \"origin\"]\n\turl = git@git.example.com:platform/tf-hub.git\n",
        ),
        ("main.tf", "variable \"name\" {}\n"),
    ] {
        let path = work.join("platform/tf-hub").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let module = "module:git.example.com/platform/tf-hub";
    let ask = |kind: &str| json!({ "kind": kind, "module": module, "roots": [work] });
    let about = json!({ "module": module, "roots": [work] });
    let about = editor.ask("repo/module", about).await.unwrap();
    assert_eq!(
        (&about["kind"], &about["direct"]),
        (&json!("terraform"), &json!(false))
    );
    let error = editor.ask("actions/preview", ask("repo.addInclude")).await;
    let error = error.unwrap_err();
    assert!(
        error["message"].as_str().unwrap().contains("repo.install"),
        "{error}"
    );
    let shown = editor.ask("actions/preview", ask("repo.install")).await;
    let task = &shown.unwrap()["preview"]["tasks"][0];
    let prompt = task["prompt"].as_str().unwrap();
    assert!(prompt.contains("Do not run `terraform apply`"), "{prompt}");
}
