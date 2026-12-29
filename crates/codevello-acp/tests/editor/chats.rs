//! Several chats over one connection: how many there may be, what they know of each other, and
//! that none of them does anything to another.

use super::*;

const MAX_OPEN: usize = 12;
const MAX_RUNNING: usize = 4;

fn reason(refused: &Finished) -> (&str, &str) {
    let error = refused.outcome.as_ref().unwrap_err();
    let reason = error["data"]["reason"].as_str().unwrap();
    (reason, error["message"].as_str().unwrap())
}

fn write_guide(content: &str) -> Reply {
    let write = json!({ "path": "guide.md", "content": content });
    call("write_file", write)
}

fn read_guide() -> Reply {
    call("read_file", json!({ "path": "guide.md" }))
}

fn same_file(question: &Value) -> &Value {
    &question["params"]["toolCall"]["_meta"]["codevello/sameFile"]
}

impl Editor {
    /// Several sessions, each with a turn the model does not answer.
    async fn stalled(&mut self, count: usize) -> Vec<(String, i64)> {
        let mut stalled = Vec::new();
        for _ in 0..count {
            let session = self.session().await;
            let before = self.provider.requests.lock().unwrap().len();
            let turn = self.prompt(&session, "wait").await;
            self.model_asked(before + 1).await;
            stalled.push((session, turn));
        }
        stalled
    }

    async fn stop(&mut self, session: &str, turn: i64) {
        self.notify("session/cancel", json!({ "sessionId": session }))
            .await;
        let stopped = self.finish(turn).await;
        assert_eq!(stopped.result()["stopReason"], "cancelled");
    }

    async fn close(&mut self, session: &str) {
        let at = json!({ "sessionId": session });
        self.call("session/close", at).await.result();
    }

    async fn auto(&mut self, session: &str) {
        let auto = json!({ "sessionId": session, "modeId": "auto" });
        self.call("session/set_mode", auto).await.result();
    }

    /// A session in a directory of the workspace.
    async fn session_in(&mut self, name: &str) -> String {
        let params = json!({ "cwd": self.work().join(name), "mcpServers": [] });
        let opened = self.call("session/new", params).await;
        opened.result()["sessionId"].as_str().unwrap().to_owned()
    }
}

#[tokio::test]
async fn the_editor_is_told_how_many_chats_there_may_be() {
    let mut editor = Editor::start([]);
    let greeting = editor.greet(json!({})).await;
    let meta = &greeting["agentCapabilities"]["_meta"];
    assert_eq!(meta["codevello/extensions"]["chats"], 1);
    let limits = json!({ "maxOpen": MAX_OPEN, "maxRunning": MAX_RUNNING });
    assert_eq!(meta["codevello/chats"], limits);
}

#[tokio::test]
async fn one_chat_too_many_is_refused_and_a_closed_one_makes_room() {
    let mut editor = Editor::greeted([]).await;
    let first = editor.session().await;
    editor.turn(&first, "keep me").await.result();
    // What cannot be opened takes no place.
    let nowhere = json!({ "cwd": editor.work().join("nowhere"), "mcpServers": [] });
    let failed = editor.call("session/new", nowhere).await;
    assert!(failed.outcome.is_err());

    // Asked for at once, so that all of them are being opened at the same time.
    let mut asked = Vec::new();
    for _ in 0..MAX_OPEN {
        let new = json!({ "cwd": editor.work(), "mcpServers": [] });
        asked.push(editor.request("session/new", new).await);
    }
    let (mut opened, mut refused) = (Vec::new(), Vec::new());
    while opened.len() + refused.len() < MAX_OPEN {
        let message = editor.read().await;
        if message.get("method").is_some() {
            continue;
        }
        assert!(asked.contains(&message["id"].as_i64().unwrap()));
        match message["result"]["sessionId"].as_str() {
            Some(session) => opened.push(session.to_owned()),
            None => refused.push(message["error"].clone()),
        }
    }
    assert_eq!(opened.len(), MAX_OPEN - 1);
    assert_eq!(refused[0]["data"]["reason"], "too_many_chats");
    let why = "12 chats are open, which is the limit. Close one to open another.";
    assert_eq!(refused[0]["message"], why);

    // A view that comes back has its place already; a conversation from the list has none.
    for _ in 0..2 {
        editor.reopen("session/load", &first).await.result();
    }
    editor.close(&first).await;
    let _last = editor.session().await;
    let full = editor.reopen("session/load", &first).await;
    assert_eq!(reason(&full).0, "too_many_chats");
    editor.close(&opened[0]).await;
    editor.reopen("session/load", &first).await.result();
}

#[tokio::test]
async fn one_answer_too_many_is_refused_and_leaves_no_trace() {
    let mut replies = vec![Reply::Refuse("not today")];
    replies.extend((0..MAX_RUNNING).map(|_| Reply::Hang));
    let mut editor = Editor::greeted(replies).await;
    let failed = editor.session().await;
    editor.turn(&failed, "first try").await.outcome.unwrap_err();
    let fresh = editor.session().await;
    let stalled = editor.stalled(MAX_RUNNING).await;

    let before = editor.lines.len();
    let refused = editor.turn(&fresh, "me too").await;
    let why = "4 chats are answering already, which is the limit. Wait for one to finish, or \
               stop one.";
    assert_eq!(reason(&refused), ("too_many_running", why));
    let mut since = editor.lines[before..].iter();
    assert!(!since.any(|line| line.contains(&fresh)), "nothing is told");
    assert!(!editor.saved(&fresh).exists(), "nothing was said there");
    let compact = editor.turn(&fresh, "/compact").await;
    assert_eq!(reason(&compact).0, "too_many_running");
    let again = json!({
        "sessionId": failed, "prompt": [], "_meta": { "codevello/retry": true },
    });
    let refused = editor.call("session/prompt", again.clone()).await;
    assert_eq!(reason(&refused).0, "too_many_running");
    // The running ones can still be written to.
    let (session, turn) = &stalled[0];
    let waits = json!({
        "sessionId": session, "prompt": [{ "type": "text", "text": "and this" }],
        "_meta": { "codevello/queue": "m1" },
    });
    let waiting = editor.request("session/prompt", waits).await;
    let at = json!({ "sessionId": session, "id": "m1" });
    editor.request("_codevello/messages/withdraw", at).await;
    let withdrawn = loop {
        let message = editor.read().await;
        if message["id"] == waiting {
            break message;
        }
    };
    let meta = &withdrawn["result"]["_meta"];
    assert_eq!(meta["codevello/message"], "withdrawn", "{withdrawn}");
    editor.read().await;

    editor.stop(session, *turn).await;
    // What failed before can still be tried again, and the other chat was not held up.
    editor.call("session/prompt", again).await.result();
    editor.turn(&fresh, "me too").await.result();
    assert_eq!(editor.told(MAX_RUNNING + 2), "me too");
}

#[tokio::test]
async fn a_message_that_waits_keeps_the_place_of_its_chat_and_taking_back_needs_none() {
    let mut replies = vec![edit_guide(), Reply::Say(say("Done.")), edit_guide()];
    replies.extend((1..MAX_RUNNING).map(|_| Reply::Hang));
    replies.push(Reply::Say(say("Done.")));
    replies.push(Reply::Hang);
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let undoing = editor.session().await;
    let done = editor.turn(&undoing, "change it").await;
    let change = done.updates("tool_call_update").into_iter();
    let mut change = change.filter_map(|update| update["_meta"]["codevello/change"]["id"].as_str());
    let undo = json!({ "sessionId": undoing, "changes": [change.next().unwrap()] });

    let busy = editor.session().await;
    fs::write(editor.work().join("guide.md"), "timeout = 30\n").unwrap();
    let turn = editor.prompt(&busy, "edit").await;
    let question = editor.question().await;
    let stalled = editor.stalled(MAX_RUNNING - 1).await;
    fs::write(editor.work().join("guide.md"), "timeout = 60\n").unwrap();
    let undone = editor.call("_codevello/changes/undo", undo).await;
    assert_eq!(undone.result()["files"][0]["action"], "restore");

    let waits = json!({
        "sessionId": busy, "prompt": [{ "type": "text", "text": "/compact" }],
        "_meta": { "codevello/queue": "m1" },
    });
    let compact = editor.request("session/prompt", waits).await;
    editor.choose(&question, "allow-once").await;
    let mut answered = Vec::new();
    while answered.len() < 2 {
        let message = editor.read().await;
        if !editor.shows(&message).await && message.get("method").is_none() {
            assert!(message.get("result").is_some(), "{message}");
            answered.push(message["id"].as_i64().unwrap());
        }
    }
    assert_eq!(answered, [turn, compact]);
    // Now the place is free, and only now.
    let last = editor.prompt(&undoing, "go on").await;
    editor.model_asked(MAX_RUNNING + 4).await;
    assert_eq!(
        reason(&editor.turn(&busy, "more").await).0,
        "too_many_running"
    );
    editor.stop(&undoing, last).await;
    drop(stalled);
}

#[tokio::test]
async fn of_two_changes_to_one_file_the_second_is_made_anew() {
    let mut editor = Editor::greeted([edit_guide(), edit_guide()]).await;
    let first = editor.session().await;
    let first_turn = editor.prompt(&first, "raise the timeout").await;
    let first_asks = editor.question().await;
    assert_eq!(*same_file(&first_asks), Value::Null, "nobody else is there");
    let second = editor.session().await;
    let second_turn = editor.prompt(&second, "me too").await;
    let second_asks = editor.question().await;
    assert_eq!(second_asks["params"]["sessionId"], second.as_str());
    let other = |state: &str| {
        json!({ "path": "guide.md", "chats": [
            { "sessionId": first, "title": "raise the timeout", "state": state },
        ] })
    };
    assert_eq!(*same_file(&second_asks), other("waiting"));

    editor.choose(&first_asks, "allow-once").await;
    editor.finish(first_turn).await.result();
    fs::write(editor.work().join("guide.md"), "timeout = 60 # 30\n").unwrap();
    editor.choose(&second_asks, "allow-once").await;
    let turn = editor.finish(second_turn).await;
    let failed = turn.updates("tool_call_update");
    assert!(failed.iter().any(|update| update["status"] == "failed"));
    assert_eq!(editor.guide(), "timeout = 60 # 30\n");
    let requests = editor.provider.requests.lock().unwrap().len();
    let told = editor.told(requests - 1);
    assert!(told.contains("read it again"), "{told}");

    // Proposed again, the question is about the file as it is now.
    editor.provider.replies.lock().unwrap().push_back(call(
        "edit_file",
        json!({ "path": "guide.md", "old_text": "# 30", "new_text": "# was 30" }),
    ));
    let again = editor.prompt(&second, "again").await;
    let question = editor.question().await;
    assert_eq!(*same_file(&question), other("changed"));
    let diff = &question["params"]["toolCall"]["content"][0];
    assert_eq!(diff["oldText"], "timeout = 60 # 30\n");
    editor.choose(&question, "allow-once").await;
    editor.finish(again).await.result();
    assert_eq!(editor.guide(), "timeout = 60 # was 30\n");

    // Closed, the other chat has nothing to do with the file any more, and one's own changes
    // were never worth a word.
    editor.close(&first).await;
    editor
        .provider
        .replies
        .lock()
        .unwrap()
        .push_back(edit_guide());
    let alone = editor.prompt(&second, "once more").await;
    let question = editor.question().await;
    assert_eq!(*same_file(&question), Value::Null);
    editor.choose(&question, "deny").await;
    editor.finish(alone).await.result();
}

#[tokio::test]
async fn the_same_file_is_known_from_another_project_and_after_opening_again() {
    let edit = |path: &str, from: &str, to: &str| {
        let edit = json!({ "path": path, "old_text": from, "new_text": to });
        call("edit_file", edit)
    };
    let replies = [
        edit("src/app.ts", "1", "2"),
        Reply::Say(say("Done.")),
        edit("app.ts", "2", "3"),
        Reply::Say(say("Done.")),
        edit("app.ts", "2", "3"),
    ];
    let mut editor = Editor::greeted(replies).await;
    fs::create_dir_all(editor.work().join("src")).unwrap();
    fs::write(editor.work().join("src/app.ts"), "let a = 1;\n").unwrap();
    editor.answer = Some(allow_once);
    let whole = editor.session().await;
    editor.turn(&whole, "fix it").await.result();
    let part = editor.session_in("src").await;
    let expected = json!({ "path": "app.ts", "chats": [
        { "sessionId": whole, "title": "fix it", "state": "changed" },
    ] });

    editor.answer = Some(deny);
    let asked = editor.turn(&part, "and here").await.asked;
    assert_eq!(*same_file(&asked[0]), expected);
    editor.reopen("session/load", &whole).await.result();
    // Text in the editor that is not saved is asked about first, and is somebody's, too.
    editor
        .open
        .insert("app.ts".into(), "let a = 2; //\n".into());
    let asked = editor.turn(&part, "again").await.asked;
    let meta = &asked[0]["params"]["toolCall"]["_meta"];
    assert_eq!(meta["codevello/unsaved"]["path"], "app.ts");
    assert_eq!(*same_file(&asked[0]), expected);
}

#[tokio::test]
async fn a_file_written_from_memory_does_not_undo_what_another_chat_wrote() {
    let replies = [
        read_guide(),
        Reply::Say(say("Read.")),
        edit_guide(),
        Reply::Say(say("Done.")),
        write_guide("timeout = 30\nretries = 3\n"),
        Reply::Say(say("Oh.")),
        write_guide("nothing left\n"),
        read_guide(),
        write_guide("timeout = 60\nretries = 3\n"),
        write_guide("timeout = 60\nretries = 4\n"),
    ];
    let mut editor = Editor::greeted(replies).await;
    let (first, second) = (editor.session().await, editor.session().await);
    for session in [&first, &second] {
        editor.auto(session).await;
    }
    editor.turn(&first, "read it").await.result();
    editor.turn(&second, "raise it").await.result();
    assert_eq!(editor.guide(), "timeout = 60\n");

    editor.turn(&first, "add the retries").await.result();
    assert_eq!(editor.guide(), "timeout = 60\n", "the change is gone");
    let told = editor.told(5);
    assert!(told.contains("was changed since you last saw it"), "{told}");

    // Nor does one that never looked. After reading it may, and then as often as it likes.
    let third = editor.session().await;
    editor.auto(&third).await;
    editor.turn(&third, "start over").await.result();
    let told = editor.told(7);
    assert!(told.contains("have not read it"), "{told}");
    assert_eq!(editor.guide(), "timeout = 60\nretries = 4\n");
}

#[tokio::test]
async fn taking_back_leaves_what_another_chat_wrote_since() {
    let again = json!({ "path": "guide.md", "old_text": "60", "new_text": "90" });
    let replies = [
        edit_guide(),
        Reply::Say(say("Done.")),
        call("edit_file", again),
    ];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let (first, second) = (editor.session().await, editor.session().await);
    let done = editor.turn(&first, "raise it").await;
    let ids = done.updates("tool_call_update").into_iter();
    let mut ids = ids.filter_map(|update| update["_meta"]["codevello/change"]["id"].as_str());
    let undo = json!({ "sessionId": first, "changes": [ids.next().unwrap()] });
    editor.turn(&second, "more").await.result();

    let kept = editor.call("_codevello/changes/undo", undo).await;
    let file = &kept.result()["files"][0];
    assert_eq!(file["action"], "keep", "{file}");
    assert_eq!(editor.guide(), "timeout = 90\n");
}

#[tokio::test]
async fn what_is_allowed_in_one_chat_is_asked_for_in_the_other() {
    fn allow_session() -> Value {
        json!({ "outcome": { "outcome": "selected", "optionId": "allow-session" } })
    }
    let run = || call("run_shell", json!({ "command": "echo hi" }));
    let done = || Reply::Say(say("ran"));
    let mut editor = Editor::greeted([run(), done(), run(), done(), run(), done()]).await;
    editor.answer = Some(allow_session);
    let (first, second) = (editor.session().await, editor.session().await);
    assert_eq!(editor.turn(&first, "run it").await.asked.len(), 1);
    assert_eq!(editor.turn(&first, "again").await.asked.len(), 0);
    assert_eq!(editor.turn(&second, "run it").await.asked.len(), 1);

    editor.auto(&first).await;
    let opened = editor.reopen("session/load", &second).await;
    assert_eq!(opened.result()["modes"]["currentModeId"], "ask");
}

#[tokio::test]
async fn every_chat_answers_under_its_own_name() {
    let replies = [edit_guide(), edit_guide()];
    let mut editor = Editor::greeted(replies).await;
    let (first, second) = (editor.session().await, editor.session().await);
    let first_turn = editor.prompt(&first, "one").await;
    let first_asks = editor.question().await;
    let second_turn = editor.prompt(&second, "two").await;
    let second_asks = editor.question().await;
    {
        let mut replies = editor.provider.replies.lock().unwrap();
        replies.push_back(Reply::Say(say("second")));
        replies.push_back(Reply::Say(say("first")));
    }
    editor.choose(&second_asks, "deny").await;
    editor.model_asked(3).await;
    editor.choose(&first_asks, "deny").await;
    let mut said = BTreeMap::new();
    let mut open = vec![first_turn, second_turn];
    while !open.is_empty() {
        let message = editor.read().await;
        if message.get("method").is_none() {
            open.retain(|turn| message["id"] != *turn);
        }
        let params = &message["params"];
        if params["update"]["sessionUpdate"] == "agent_message_chunk" {
            let text = params["update"]["content"]["text"].as_str().unwrap();
            said.insert(text.to_owned(), params["sessionId"].clone());
        }
    }
    let expected = [("first", &first), ("second", &second)];
    let expected = expected.map(|(text, session)| (text.to_owned(), json!(session)));
    assert_eq!(said, BTreeMap::from(expected));
}

#[tokio::test]
async fn each_chat_keeps_its_model_when_a_connection_is_saved() {
    let team = "active_profile = \"team\"\n[profiles.team]\n\
        base_url = \"https://ai.example.internal/v1\"\nmodel = \"small\"\n\
        available_models = [\"large\", \"huge\"]\n";
    let editor = Editor::start([]);
    editor.write_config("config", team);
    let mut editor = editor.with_every_capability().await;
    let (first, second) = (editor.session().await, editor.session().await);
    for (session, model) in [(&first, "team::large"), (&second, "team::small")] {
        let choice = json!({ "sessionId": session, "configId": "model", "value": model });
        let set = editor.request("session/set_config_option", choice).await;
        editor.finish(set).await.result();
    }
    let save = |model: &str| {
        json!({ "sessionId": first, "connection": {
            "name": "team", "provider": "openai_compatible",
            "baseUrl": "https://ai.example.internal/v1", "model": model, "label": "The team",
        } })
    };
    editor
        .call("_codevello/connections/save", save("large"))
        .await
        .result();
    for session in [&first, &second] {
        editor.turn(session, "hi").await.result();
    }
    // Chosen in the form of the first chat, it holds there and nowhere else.
    editor
        .call("_codevello/connections/save", save("huge"))
        .await
        .result();
    for session in [&first, &second] {
        editor.turn(session, "hi").await.result();
    }
    let requests = editor.provider.requests.lock().unwrap();
    let asked: Vec<&str> = requests.iter().map(|r| r.model.as_str()).collect();
    assert_eq!(asked, ["large", "small", "huge", "small"]);
}

#[tokio::test]
async fn a_chat_that_was_closed_can_be_opened_again_whatever_an_endpoint_does() {
    let editor = Editor::start([]);
    editor.write_config("org", "");
    let team = "active_profile = \"team\"\n[profiles.team]\n\
        base_url = \"https://ai.example.internal/v1\"\nmodel = \"small\"\n";
    editor.write_config("config", team);
    *editor.provider.listing.lock().unwrap() = Listing::Hang;
    let mut editor = editor.with_every_capability().await;
    let session = editor.session().await;
    editor.turn(&session, "hi").await.result();
    let listed = async {
        while editor.provider.listed.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, listed).await.unwrap();

    editor.close(&session).await;
    editor.reopen("session/load", &session).await.result();
}

/// A view that is closed before its chat has appeared.
#[tokio::test]
async fn a_chat_closed_while_it_is_opened_does_not_stay_open() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.turn(&session, "keep me").await.result();
    for method in ["session/close", "session/delete"] {
        let load = json!({ "sessionId": session, "cwd": editor.work(), "mcpServers": [] });
        let load = editor.request("session/load", load).await;
        let at = json!({ "sessionId": session });
        let end = editor.request(method, at).await;
        let mut answers = BTreeMap::new();
        while answers.len() < 2 {
            let message = editor.read().await;
            if message.get("method").is_none() {
                answers.insert(message["id"].as_i64().unwrap(), message);
            }
        }
        assert!(
            answers[&end].get("result").is_some(),
            "{method}: {answers:?}"
        );
        assert!(
            answers[&load].get("error").is_some(),
            "{method}: {answers:?}"
        );
        let gone = editor.turn(&session, "still there?").await;
        gone.outcome.unwrap_err();
        if method == "session/close" {
            editor.reopen("session/load", &session).await.result();
        }
    }
    assert!(!editor.saved(&session).exists());
}

/// A local MCP server in a few lines of shell, which notes its process id in a file.
#[cfg(unix)]
const SERVER: &str = r#"
echo $$ > "$1"
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"initialize"'*) result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"docs","version":"1"}}' ;;
    *'"tools/list"'*) result='{"tools":[]}' ;;
    *'"id"'*) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"unknown"}}\n' "$id"; continue ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

#[cfg(unix)]
impl Editor {
    /// Opens a chat with the server above and waits until it is connected.
    async fn with_server(&mut self, method: &str, session: Option<&str>) -> (String, String) {
        let file = self.work().join("server.pid");
        let _ = fs::remove_file(&file);
        let server = json!({
            "name": "docs", "command": "sh", "args": ["-c", SERVER, "server", file], "env": [],
        });
        let mut params = json!({ "cwd": self.work(), "mcpServers": [server] });
        if let Some(session) = session {
            params["sessionId"] = session.into();
        }
        let opened = self.call(method, params).await;
        let new = opened.result()["sessionId"].as_str().map(str::to_owned);
        let session = new.or(session.map(str::to_owned)).unwrap();
        self.await_state("docs", "connected").await;
        let pid = fs::read_to_string(file).unwrap().trim().to_owned();
        assert!(alive(&pid));
        (session, pid)
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_servers_of_a_chat_end_with_it_and_with_no_other() {
    let mut editor = Editor::greeted([]).await;
    let (first, of_first) = editor.with_server("session/new", None).await;
    let (second, of_second) = editor.with_server("session/new", None).await;
    assert_ne!(of_first, of_second, "each chat has its own");
    editor.turn(&first, "keep me").await.result();
    editor.turn(&second, "keep me").await.result();

    let (_, again) = editor.with_server("session/load", Some(&first)).await;
    assert!(gone(&of_first).await, "the chat was opened again");
    editor.close(&first).await;
    assert!(gone(&again).await, "the chat was closed");
    assert!(alive(&of_second));
    let at = json!({ "sessionId": second });
    editor.call("session/delete", at).await.result();
    assert!(gone(&of_second).await, "the chat was deleted");

    let (_, last) = editor.with_server("session/new", None).await;
    editor.hang_up().await.unwrap();
    assert!(gone(&last).await, "the editor has gone");
}

#[cfg(unix)]
async fn pid_in(file: &Path) -> String {
    let started = async {
        loop {
            let written = fs::read_to_string(file).unwrap_or_default();
            if written.ends_with('\n') {
                break written.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let pid = tokio::time::timeout(PATIENCE, started).await;
    pid.expect("the command did not start")
}

#[cfg(unix)]
#[tokio::test]
async fn closing_one_chat_stops_its_commands_and_hanging_up_those_of_all() {
    let run = |name: &str, background: bool| {
        let command = format!("echo $$ > {name}; sleep 600");
        let run = json!({ "command": command, "background": background });
        call("run_shell", run)
    };
    let mut editor = Editor::greeted([]).await;
    editor.answer = Some(allow_once);
    let mut chats = Vec::new();
    for name in ["one", "two"] {
        let session = editor.session().await;
        {
            let mut replies = editor.provider.replies.lock().unwrap();
            replies.extend([run(name, true), Reply::Say(say("started"))]);
        }
        editor.turn(&session, "go").await.result();
        chats.push((session, pid_in(&editor.work().join(name)).await));
    }
    editor.close(&chats[0].0).await;
    assert!(gone(&chats[0].1).await, "it outlived its chat");
    assert!(alive(&chats[1].1), "it belongs to the other chat");

    let mut running = vec![chats[1].1.clone()];
    for name in ["three", "four", "five"] {
        let session = editor.session().await;
        let reply = run(name, false);
        editor.provider.replies.lock().unwrap().push_back(reply);
        editor.prompt(&session, "go").await;
        let question = editor.question().await;
        editor.choose(&question, "allow-once").await;
        running.push(pid_in(&editor.work().join(name)).await);
    }
    editor.hang_up().await.unwrap();
    for pid in running {
        assert!(gone(&pid).await, "it outlived the editor");
    }
}

/// The view asks for the chat again, and just then somebody edits the configuration.
#[cfg(unix)]
#[tokio::test]
async fn a_chat_that_cannot_be_opened_again_stays_as_it_was() {
    let command = json!({ "command": "echo $$ > running; sleep 600", "background": true });
    let replies = [call("run_shell", command), Reply::Say(say("started"))];
    let mut editor = Editor::greeted(replies).await;
    editor.answer = Some(allow_once);
    let (session, server) = editor.with_server("session/new", None).await;
    editor.turn(&session, "go").await.result();
    let command = pid_in(&editor.work().join("running")).await;
    let mut others = Vec::new();
    for _ in 1..MAX_OPEN {
        others.push(editor.session().await);
    }

    let saved = editor.saved(&session);
    let whole = fs::read_to_string(&saved).unwrap();
    for reason in ["config_invalid", "damaged"] {
        match reason {
            "damaged" => fs::write(&saved, &whole[..whole.len() / 2]).unwrap(),
            _ => editor.write_config("config", "active_profile = "),
        }
        for method in ["session/load", "session/resume"] {
            let refused = editor.reopen(method, &session).await;
            assert_eq!(self::reason(&refused).0, reason);
        }
        editor.write_config("config", "");
        assert!(alive(&command), "{reason}: the command was ended");
        assert!(alive(&server), "{reason}: the server was ended");
        let new = json!({ "cwd": editor.work(), "mcpServers": [] });
        let full = editor.call("session/new", new).await;
        assert_eq!(self::reason(&full).0, "too_many_chats", "it has its place");
        editor.turn(&session, "still there?").await.result();
        let kept = fs::read_to_string(&saved).unwrap();
        assert!(kept.contains("still there?"), "it is saved as before");
    }

    editor.reopen("session/load", &session).await.result();
    assert!(gone(&server).await);
    assert!(alive(&command));
    editor.close(&session).await;
    assert!(gone(&command).await);
}
