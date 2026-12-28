//! Talks to the server the way an editor does.
#![allow(
    clippy::unwrap_used,
    clippy::needless_pass_by_value,
    clippy::format_push_string
)] // Helpers of tests, read best plainly.

mod support;

use codevello_gitlab::server::serve;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write};
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use support::{repo, write, World, STOREFRONT};
use url::Url;

struct Editor {
    input: Option<PipeWriter>,
    output: BufReader<PipeReader>,
    server: JoinHandle<std::io::Result<()>>,
    next: i64,
    /// Findings that arrived while something else was waited for.
    published: Vec<Value>,
}

fn address(path: &Path) -> String {
    Url::from_file_path(path).unwrap().into()
}

impl Editor {
    fn start(folder: &Path, options: Value) -> Self {
        let (from_editor, input) = std::io::pipe().unwrap();
        let (output, to_editor) = std::io::pipe().unwrap();
        let mut editor = Self {
            input: Some(input),
            output: BufReader::new(output),
            server: thread::spawn(move || serve(from_editor, to_editor)),
            next: 1,
            published: Vec::new(),
        };
        let folders = json!([{ "uri": address(folder), "name": "x" }]);
        let answer = editor.ask(
            "initialize",
            json!({ "workspaceFolders": folders, "initializationOptions": options }),
        );
        assert_eq!(answer["capabilities"]["hoverProvider"], true);
        editor.tell("initialized", json!({}));
        editor
    }

    fn write(&mut self, message: &Value) {
        let body = message.to_string();
        let input = self.input.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }

    fn read(&mut self) -> Value {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(
                self.output.read_line(&mut line).unwrap(),
                0,
                "the server is gone"
            );
            match line.trim_end().split_once(": ") {
                Some((_, value)) => length = value.parse().unwrap(),
                None => break,
            }
        }
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.read();
            if message["id"] == id {
                return if message["error"].is_null() {
                    message["result"].clone()
                } else {
                    message["error"].clone()
                };
            }
            self.published.push(message);
        }
    }

    fn open(&mut self, uri: &str, text: &str) {
        let document = json!({ "uri": uri, "languageId": "yaml", "version": 1, "text": text });
        self.tell("textDocument/didOpen", json!({ "textDocument": document }));
    }

    fn change(&mut self, uri: &str, version: i64, text: &str) {
        let document = json!({ "uri": uri, "version": version });
        self.tell(
            "textDocument/didChange",
            json!({ "textDocument": document, "contentChanges": [{ "text": text }] }),
        );
    }

    fn at(&mut self, what: &str, uri: &str, line: usize, character: usize) -> Value {
        let position = json!({ "line": line, "character": character });
        self.ask(
            &format!("textDocument/{what}"),
            json!({ "textDocument": { "uri": uri }, "position": position }),
        )
    }

    /// The next findings for `uri`.
    fn findings(&mut self, uri: &str) -> Vec<Value> {
        loop {
            let message = if self.published.is_empty() {
                self.read()
            } else {
                self.published.remove(0)
            };
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
            {
                return message["params"]["diagnostics"].as_array().unwrap().clone();
            }
        }
    }

    fn stop(mut self) {
        assert_eq!(self.ask("shutdown", Value::Null), Value::Null);
        self.tell("exit", Value::Null);
        self.server.join().unwrap().unwrap();
    }
}

#[test]
fn an_editor_gets_suggestions_findings_and_sources() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let options = json!({ "sources": true, "suggestAgain": "again", "settings": { "roots": [world.path("platform")] } });
    let mut editor = Editor::start(&shop, options);
    let broken = STOREFRONT.replace("extends: .python-test", "extends: .python-tset");
    editor.open(&uri, &broken);
    let found = editor.findings(&uri);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["code"], "unknown-job");
    assert_eq!(
        found[0]["message"],
        "There is no job or template '.python-tset' in this pipeline. Did you mean '.python-test'?"
    );
    assert_eq!(
        found[0]["range"]["start"],
        json!({ "line": 22, "character": 11 })
    );

    editor.change(&uri, 2, STOREFRONT);
    assert_eq!(editor.findings(&uri), [] as [Value; 0]);

    let answer = editor.at("completion", &uri, 22, 11);
    let items = answer["items"].as_array().unwrap();
    let python = items
        .iter()
        .find(|item| item["label"] == ".python")
        .unwrap();
    assert_eq!(python["textEdit"]["newText"], ".python");
    assert_eq!(python["textEdit"]["range"]["end"]["character"], 23);

    // The template is defined at a tag, which is no file on disk.
    let places = editor.at("definition", &uri, 22, 15);
    let place = places[0]["uri"].as_str().unwrap();
    assert!(
        place.starts_with("codevello-gitlab:/platform/ci-modules@"),
        "{place}"
    );
    let id: u64 = Url::parse(place).unwrap().query().unwrap().parse().unwrap();
    let source = editor.ask("codevello/source", json!({ "id": id }));
    assert_eq!(source["text"], support::PYTHON);
    assert_eq!(
        editor.ask("codevello/source", json!({ "id": 9_999_999 })),
        Value::Null
    );
    assert_eq!(editor.ask("textDocument/rename", json!({}))["code"], -32601);
    editor.stop();
}

#[test]
fn a_broken_message_and_the_end_of_input_are_no_problem() {
    let world = World::new();
    let shop = world.path("shop/payments");
    let mut editor = Editor::start(&shop, Value::Null);
    let input = editor.input.as_mut().unwrap();
    input.write_all(b"Content-Length: 5\r\n\r\n{nope").unwrap();
    let uri = address(&shop.join(".gitlab-ci.yml"));
    editor.open(&uri, "build:\n  script: x\n  \n");
    let items = editor.at("completion", &uri, 2, 2);
    assert!(items["items"].as_array().unwrap().len() > 10);
    // Neither an open file nor one this server knows.
    assert_eq!(editor.at("hover", "untitled:x", 0, 0), Value::Null);
    assert_eq!(
        editor.at("hover", &address(&shop.join("no.yml")), 0, 0),
        Value::Null
    );
    drop(editor.input.take());
    editor.server.join().unwrap().unwrap();
}

#[test]
fn settings_and_folders_can_change_while_it_runs() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let mut editor = Editor::start(&shop, json!({}));
    editor.open(&uri, STOREFRONT);
    let found = editor.findings(&uri);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0]["message"]
        .as_str()
        .unwrap()
        .contains("codevello.gitlab.roots"));
    let settings = json!({ "codevello": { "gitlab": { "roots": [world.path("platform")] } } });
    editor.tell(
        "workspace/didChangeConfiguration",
        json!({ "settings": settings }),
    );
    assert_eq!(editor.findings(&uri), [] as [Value; 0]);
    editor.stop();
}

#[test]
fn keywords_are_left_to_another_extension_only_in_files_it_knows() {
    let world = World::new();
    let shop = world.path("shop/payments");
    let options = json!({ "settings": { "keywordsElsewhere": true } });
    let mut editor = Editor::start(&shop, options);
    for (name, expected) in [(".gitlab-ci.yml", false), ("jobs.yml", true)] {
        let uri = address(&shop.join(name));
        editor.open(&uri, "build:\n  script: x\n  \n");
        let answer = editor.at("completion", &uri, 2, 2);
        assert_eq!(
            !answer["items"].as_array().unwrap().is_empty(),
            expected,
            "{name}"
        );
    }
    editor.stop();
}

/// Four hundred included files in fifty repositories, and a pipeline of a thousand jobs. The
/// limits are far above what was measured, so that a busy machine does not fail the test.
#[test]
fn suggestions_are_there_at_once_in_a_large_group() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let mut entry = String::from("stages: [build, test]\ninclude:\n");
    for nth in 0..50 {
        let files: Vec<(String, String)> = (0..8)
            .map(|file| {
                let jobs: Vec<String> = (0..3)
                    .map(|job| format!("# Job {job}\n.t{nth}-{file}-{job}:\n  image: x/y:{job}\n  variables: {{A{nth}: \"1\", B: \"2\"}}\n  script:\n    - echo one\n    - echo two\n"))
                    .collect();
                (format!("ci/{file}.yml"), jobs.concat())
            })
            .collect();
        let borrowed: Vec<_> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let folder = root
            .join(format!("group{}", nth % 5))
            .join(format!("module{nth}"));
        repo(
            &folder,
            &format!("https://git.example.com/group{}/module{nth}.git", nth % 5),
            &borrowed,
        );
        for (path, _) in &files {
            entry.push_str(&format!(
                "  - project: group{}/module{nth}\n    file: /{path}\n",
                nth % 5
            ));
        }
    }
    let app = root.join("apps/shop");
    repo(
        &app,
        "https://git.example.com/apps/shop.git",
        &[("x.md", "x")],
    );
    for nth in 0..200 {
        entry.push_str(&format!(
            "job{nth}:\n  extends: .t{}-1-1\n  script: [x]\n",
            nth % 50
        ));
    }
    entry += "last:\n  extends: ";
    write(&app, &[(".gitlab-ci.yml", &entry)]);
    let uri = address(&app.join(".gitlab-ci.yml"));
    let start = Instant::now();
    let mut editor = Editor::start(&root, Value::Null);
    // Findings are only sent where there are some, so there is one to wait for.
    editor.open(&uri, &format!("{entry}\n  stage: nope\n"));
    let line = entry.lines().count() - 1;
    let findings = editor.findings(&uri);
    let first = start.elapsed();
    assert_eq!(findings.len(), 1, "{findings:?}");
    let mut slowest = Duration::ZERO;
    for typed in 1..=10 {
        let text = format!("{entry}{}", &".t49-1-1xx"[..typed]);
        let start = Instant::now();
        editor.change(&uri, i64::try_from(typed).unwrap() + 1, &text);
        let answer = editor.at("completion", &uri, line, 11 + typed);
        slowest = slowest.max(start.elapsed());
        assert_eq!(answer["items"].as_array().unwrap().len(), 1400);
    }
    println!("ready after {first:?}, slowest suggestion after {slowest:?}");
    assert!(
        first < Duration::from_secs(20) && slowest < Duration::from_secs(4),
        "{first:?} {slowest:?}"
    );
    editor.stop();
}
