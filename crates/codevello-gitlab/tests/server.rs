//! Talks to the server the way an editor does.
#![allow(
    clippy::unwrap_used,
    clippy::needless_pass_by_value,
    clippy::format_push_string
)] // Helpers of tests, read best plainly.

mod support;

use codevello_gitlab::origin::{Answer, Origin, Question, Refusal, ServerVariable, What};
use codevello_gitlab::server::serve;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use support::{git, repo, write, World, STOREFRONT};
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
        Self::with_origin(folder, options, None)
    }

    fn with_origin(folder: &Path, options: Value, origin: Option<Arc<dyn Origin>>) -> Self {
        let (from_editor, input) = std::io::pipe().unwrap();
        let (output, to_editor) = std::io::pipe().unwrap();
        let mut editor = Self {
            input: Some(input),
            output: BufReader::new(output),
            server: thread::spawn(move || serve(from_editor, to_editor, origin)),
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

    /// Waits until the server has something to say about `method`.
    fn told(&mut self, method: &str) -> Value {
        loop {
            let message = if self.published.is_empty() {
                self.read()
            } else {
                self.published.remove(0)
            };
            if message["method"] == method {
                return message["params"].clone();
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
    let mut world = World::new();
    let platform = world.move_platform();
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
    let settings = json!({ "codevello": { "gitlab": { "roots": [platform] } } });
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

/// A GitLab server that answers when a test says so, and only to who is signed in.
#[derive(Default)]
struct Far {
    state: Mutex<(bool, bool, Vec<Question>)>,
    changed: Condvar,
}

impl Far {
    fn set(&self, answers: bool, signed_in: bool) {
        let mut state = self.state.lock().unwrap();
        (state.0, state.1) = (answers, signed_in);
        self.changed.notify_all();
    }

    fn asked(&self) -> Vec<Question> {
        self.state.lock().unwrap().2.clone()
    }
}

const FAR: &str = "spec:\n  inputs:\n    target:\n      description: Where it goes\n      options: [near, far]\n    level:\n      default: 3\n---\ninclude:\n  - local: /shared/base.yml\nfar-lint:\n  extends: .far-base\n";

impl Origin for Far {
    fn look_up(&self, question: &Question) -> Result<Answer, Refusal> {
        let mut state = self.state.lock().unwrap();
        state.2.push(question.clone());
        let state = self.changed.wait_while(state, |state| !state.0).unwrap();
        if !state.1 {
            return Err(Refusal {
                why: "You are not signed in to git.example.com. Sign in to GitLab.".to_owned(),
                everything: true,
            });
        }
        Ok(match &question.what {
            What::Version(Some(name)) if ["0.2.0", "0.2"].contains(&name.as_str()) => {
                Answer::Version {
                    commit: "c".repeat(40),
                    name: "0.2.0".to_owned(),
                }
            }
            What::Version(None) => Answer::Version {
                commit: "d".repeat(40),
                name: "trunk".to_owned(),
            },
            What::File { path, .. } if path == "templates/lint.yml" => Answer::File(FAR.into()),
            What::File { path, .. } if path == "shared/base.yml" => {
                Answer::File(".far-base:\n  script: [x]\n".into())
            }
            What::Versions => Answer::Names(vec!["0.2.0".to_owned(), "0.3.0".to_owned()]),
            What::Projects => Answer::Names(vec!["platform/tools/components".to_owned()]),
            What::Environments => Answer::Names(vec!["canary".to_owned()]),
            What::Variables => Answer::Variables(vec![ServerVariable {
                name: "DEPLOY_KEY".to_owned(),
                group: Some("shop".to_owned()),
                scope: "*".to_owned(),
                ..ServerVariable::default()
            }]),
            _ => Answer::Nothing,
        })
    }
}

fn far_pipeline(version: &str) -> String {
    format!("include:\n  - component: $CI_SERVER_FQDN/platform/tools/components/lint@{version}\n    inputs:\n      \n")
}

#[test]
fn a_version_that_is_not_here_is_read_from_the_server_without_making_anybody_wait() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let settings = json!({ "roots": [world.path("platform")], "keywordsElsewhere": true });
    let far = Arc::new(Far::default());
    let options = json!({ "sources": true, "settings": settings });
    let mut editor = Editor::with_origin(&shop, options, Some(far.clone()));
    editor.open(&uri, &far_pipeline("0.2.0"));
    let labels = |answer: &Value| -> Vec<String> {
        let items = answer["items"].as_array().unwrap().iter();
        items
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect()
    };
    // While the server says nothing, the copy on this machine is the best guess.
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        let answer = editor.at("completion", &uri, 3, 6);
        if !far.asked().is_empty() {
            break answer;
        }
        assert!(Instant::now() < deadline, "the server is asked");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(labels(&first), ["stage"]);
    assert_eq!(first["isIncomplete"], true);
    let shown = editor.at("hover", &uri, 1, 50);
    let shown = shown["contents"]["value"].as_str().unwrap().to_owned();
    assert!(
        shown.contains("is being read from the GitLab server"),
        "{shown}"
    );

    far.set(true, true);
    let again = editor.told("codevello/suggestAgain");
    assert_eq!(again["position"], json!({ "line": 3, "character": 6 }));
    let second = editor.at("completion", &uri, 3, 6);
    assert_eq!(labels(&second), ["target", "level"]);
    assert_eq!(second["isIncomplete"], false);

    // Now it is certain what the file needs, and what it includes itself is known as well.
    let text = format!("{}build:\n  extends: .far-bass\n", far_pipeline("0.2.0"));
    editor.change(&uri, 2, &text);
    let found = loop {
        let found = editor.findings(&uri);
        if found.len() == 2 {
            break found;
        }
    };
    assert_eq!(found[0]["code"], "input-missing");
    assert!(found[1]["message"]
        .as_str()
        .unwrap()
        .contains("'.far-base'"));
    let shown = editor.at("hover", &uri, 1, 50);
    let shown = shown["contents"]["value"].as_str().unwrap().to_owned();
    assert!(
        shown.contains("Read at `0.2.0`, from the GitLab server"),
        "{shown}"
    );
    let places = editor.at("definition", &uri, 1, 50);
    let place = places[0]["uri"].as_str().unwrap();
    assert!(place.starts_with("codevello-gitlab:/platform/tools/components@cccccccc/templates"));
    let asked = far.asked();
    let mut once = asked.clone();
    once.dedup();
    assert_eq!(once, asked, "every question is asked once");
    editor.stop();
}

#[test]
fn a_project_that_is_not_here_at_all_is_read_from_the_server() {
    let mut world = World::new();
    world.move_platform();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, true);
    // Without the setting for other folders, only the project itself is known.
    let mut editor = Editor::with_origin(&shop, json!({ "sources": true }), Some(far));
    editor.open(&uri, &far_pipeline("0.2.0"));
    let found = editor.findings(&uri);
    assert_eq!(
        (found.len(), &found[0]["code"]),
        (1, &json!("input-missing"))
    );
    let answer = editor.at("completion", &uri, 3, 6);
    assert_eq!(answer["items"][0]["label"], "target");
    assert_eq!(answer["items"][0]["detail"], "string, required");
    let missing = far_pipeline("0.3.0");
    editor.change(&uri, 2, &missing);
    let message = loop {
        let found = editor.findings(&uri);
        if let Some(message) = found.first().and_then(|one| one["message"].as_str()) {
            break message.to_owned();
        }
    };
    assert!(message.contains("no version '0.3.0'"), "{message}");
    editor.stop();
}

#[test]
fn a_branch_that_is_checked_out_counts_with_its_changes_whatever_the_server_has() {
    let world = World::new();
    let components = world.path("platform/tools/components");
    // Nothing says any more which branch is the default one, and it has an unusual name.
    git(&components, &["checkout", "--quiet", "-b", "trunk"]);
    git(
        &components,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    write(
        &components,
        &[("templates/lint.yml", "spec:\n  inputs:\n    fresh:\n---\n")],
    );
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, true);
    let options = json!({ "settings": { "roots": [world.path("platform")] } });
    let mut editor = Editor::with_origin(&shop, options, Some(far));
    let text = "include:\n  - project: platform/tools/components\n    file: /templates/lint.yml\n";
    editor.open(&uri, text);
    let found = editor.findings(&uri);
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains("'fresh'"), "{message}");
    editor.stop();
}

#[test]
fn half_a_version_is_not_asked_for_and_a_partial_one_is() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, true);
    let options = json!({ "settings": { "roots": [world.path("platform")] } });
    let mut editor = Editor::with_origin(&shop, options, Some(far.clone()));
    for (nth, version) in (1..).zip(["0", "0.", "0.2"]) {
        let text = far_pipeline(version);
        if nth == 1 {
            editor.open(&uri, &text);
        } else {
            editor.change(&uri, nth, &text);
        }
        editor.at("completion", &uri, 1, 60);
    }
    assert_eq!(editor.findings(&uri)[0]["code"], "input-missing");
    let versions: Vec<_> = far.asked().into_iter().map(|one| one.what).collect();
    assert_eq!(versions[0], What::Version(Some("0.2".to_owned())));
    editor.stop();
}

#[test]
fn without_a_sign_in_it_is_said_what_to_do_and_a_sign_in_helps_at_once() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, false);
    let settings = json!({ "roots": [world.path("platform")] });
    let options = json!({ "settings": settings });
    let mut editor = Editor::with_origin(&shop, options, Some(far.clone()));
    editor.open(&uri, &far_pipeline("0.2.0"));
    let found = editor.findings(&uri);
    assert_eq!(
        (found.len(), &found[0]["code"]),
        (1, &json!("include-not-read"))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains("Sign in to GitLab"), "{message}");
    assert!(
        message.contains("'main', which is checked out"),
        "{message}"
    );

    far.set(true, true);
    editor.tell(
        "workspace/didChangeConfiguration",
        json!({ "settings": settings }),
    );
    while editor.findings(&uri).first().map(|one| one["code"].clone())
        != Some("input-missing".into())
    {}

    // Switched off, nobody is asked and the note of before is back.
    let off = json!({ "roots": [world.path("platform")], "askServer": false });
    editor.tell(
        "workspace/didChangeConfiguration",
        json!({ "settings": off }),
    );
    editor.change(&uri, 2, &far_pipeline("0.2"));
    while editor.findings(&uri).first().map(|one| one["code"].clone())
        != Some("include-not-read".into())
    {}
    let other = What::Version(Some("0.2".to_owned()));
    assert!(far.asked().iter().all(|one| one.what != other));
    editor.stop();
}

#[test]
fn a_new_line_opens_a_list_in_a_job_and_not_between_jobs() {
    let world = World::new();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let options = json!({ "settings": { "roots": [world.path("platform")] } });
    let mut editor = Editor::start(&shop, options);
    // Once this is found, the repositories are known.
    editor.open(&uri, "x:\n  stage: nope\n");
    editor.findings(&uri);
    let text = format!("{}build:\n  \n\n", far_pipeline("2.3.0"));
    editor.change(&uri, 2, &text);
    let mut count = |line: usize, character: usize, trigger: &str| {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
            "context": { "triggerKind": 2, "triggerCharacter": trigger },
        });
        let answer = editor.ask("textDocument/completion", params);
        answer["items"].as_array().unwrap().len()
    };
    assert_eq!(count(3, 6, "\n"), 1);
    assert!(count(5, 2, "\n") > 10);
    assert_eq!(count(6, 0, "\n"), 0);
    assert!(count(6, 0, " ") > 3);
    editor.stop();
}

#[test]
fn an_editor_with_commands_gets_lines_to_click_and_choices() {
    let mut world = World::new();
    world.move_platform();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, true);
    let options = json!({ "commands": true });
    let mut editor = Editor::with_origin(&shop, options, Some(far.clone()));
    let text = far_pipeline("0.2.0");
    editor.open(&uri, &text);
    let document = json!({ "uri": uri });
    let lenses = loop {
        editor.told("codevello/lensesChanged");
        let lenses = editor.ask("textDocument/codeLens", json!({ "textDocument": document }));
        if lenses.as_array().is_some_and(|lenses| lenses.len() == 1) {
            break lenses;
        }
    };
    assert_eq!(
        lenses[0]["command"]["title"],
        "1 required input missing: target"
    );
    let fill = &lenses[0]["command"]["arguments"];
    assert_eq!(fill[1], json!({ "line": 2, "character": 11 }));
    assert_eq!(fill[2], "\n  target: ${1|near,far|}");
    let character = text.lines().nth(1).unwrap().find("0.2.0").unwrap();
    let place = json!({ "line": 1, "character": character });
    let params = json!({ "textDocument": document, "position": place });
    // The versions were asked for with the lines above the includes, and may take a moment longer.
    let choices = loop {
        let choices = editor.ask("codevello/choices", params.clone());
        if choices["items"][0]["newText"] == "0.3.0" {
            break choices;
        }
        editor.told("codevello/lensesChanged");
    };
    assert_eq!(choices["items"][0]["newText"], "0.3.0");
    assert_eq!(choices["current"], "0.2.0");
    let range = json!({ "start": place, "end": place });
    let params = json!({ "textDocument": document, "range": range });
    let actions = editor.ask("textDocument/codeAction", params);
    assert_eq!(actions[0]["title"], "Add the required input");
    assert_eq!(actions[1]["command"]["command"], "codevello.gitlab.choose");
    let opens = |line: usize, character: usize| json!({ "textDocument": document, "position": { "line": line, "character": character } });
    assert_eq!(editor.ask("codevello/opens", opens(3, 6)), true);
    assert_eq!(editor.ask("codevello/opens", opens(4, 0)), false);
    editor.stop();
}

#[test]
fn names_of_variables_projects_and_environments_come_from_the_server() {
    let mut world = World::new();
    world.move_platform();
    let shop = world.path("shop/storefront");
    let uri = address(&shop.join(".gitlab-ci.yml"));
    let far = Arc::new(Far::default());
    far.set(true, true);
    let mut editor = Editor::with_origin(&shop, json!({}), Some(far));
    let text = "x:\n  script: [echo $]\n  environment: \n  image: $DEPLOY_KEY\ninclude:\n  - component: \n";
    editor.open(&uri, text);
    let mut listed = |line: usize, character: usize, wanted: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let answer = editor.at("completion", &uri, line, character);
            let items = answer["items"].as_array().unwrap();
            if let Some(item) = items.iter().find(|item| item["label"] == wanted) {
                break item.clone();
            }
            assert!(Instant::now() < deadline, "{wanted} in {items:?}");
            thread::sleep(Duration::from_millis(50));
        }
    };
    let key = listed(1, 17, "DEPLOY_KEY");
    assert_eq!(key["detail"], "set for the group shop");
    assert_eq!(key["textEdit"]["newText"], "$DEPLOY_KEY");
    assert_eq!(listed(2, 15, "canary")["detail"], "exists in GitLab");
    let project = listed(5, 15, "platform/tools/components");
    assert_eq!(
        project["textEdit"]["newText"],
        "$CI_SERVER_FQDN/platform/tools/components/"
    );
    let shown = editor.at("hover", &uri, 3, 14);
    let shown = shown["contents"]["value"].as_str().unwrap();
    assert!(
        shown.contains("Set in GitLab for the group shop"),
        "{shown}"
    );
    assert!(shown.contains("Its value is not read"), "{shown}");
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
