//! What the user writes while a turn runs, and commands that go on beside it.

use super::*;

const SLEEP: &str = if cfg!(windows) {
    "Write-Output up; Start-Sleep 60"
} else {
    "echo up; echo $$ > pid; sleep 60"
};

impl Editor {
    /// Sends `text` as a message that may wait, under the id `name`.
    async fn queue(&mut self, session: &str, name: &str, text: &str) -> i64 {
        let prompt = json!([{ "type": "text", "text": text }]);
        self.queue_blocks(session, name, prompt).await
    }

    async fn queue_blocks(&mut self, session: &str, name: &str, prompt: Value) -> i64 {
        let meta = json!({ "codevello/queue": name });
        let params = json!({ "sessionId": session, "prompt": prompt, "_meta": meta });
        self.request("session/prompt", params).await
    }

    /// Reads until `is_last`, answering what the agent asks, and returns all of it.
    async fn read_until(&mut self, is_last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut all = Vec::new();
        loop {
            let message = self.read().await;
            let asks = message.get("id").is_some() && message.get("method").is_some();
            if asks && !self.shows(&message).await {
                let answer = self.answer.unwrap()();
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": answer });
                self.send(answer).await;
            }
            let done = is_last(&message);
            all.push(message);
            if done {
                return all;
            }
        }
    }

    async fn read_until_answered(&mut self, id: i64) -> Vec<Value> {
        self.read_until(|message| answers(message, id)).await
    }

    /// A turn that waits for the approval of an edit, which is returned with it.
    async fn turn_with_question(&mut self, session: &str) -> (i64, Value) {
        let turn = self.prompt(session, "edit the guide").await;
        (turn, self.question().await)
    }

    async fn withdraw(&mut self, session: &str, name: &str) -> i64 {
        let params = json!({ "sessionId": session, "id": name });
        self.request("_codevello/messages/withdraw", params).await
    }
}

fn answers(message: &Value, id: i64) -> bool {
    message["id"] == id && message.get("method").is_none()
}

fn answer(all: &[Value], id: i64) -> &Value {
    let answer = all.iter().find(|message| answers(message, id));
    &answer.expect("it was not answered")["result"]
}

/// What became of the waiting messages, as `(id, state)`.
fn changes(all: &[Value]) -> Vec<(&str, &str)> {
    let changed = |message: &&Value| message["method"] == "_codevello/messages/changed";
    all.iter()
        .filter(changed)
        .map(|message| {
            let params = &message["params"];
            (
                params["id"].as_str().unwrap(),
                params["state"].as_str().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_message_sent_during_a_turn_is_read_by_it() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    let (turn, question) = editor.turn_with_question(&session).await;
    let message = editor.queue(&session, "m1", "only the timeout").await;
    editor.choose(&question, "allow-once").await;
    let all = editor.read_until_answered(turn).await;

    assert_eq!(changes(&all), [("m1", "taken")]);
    let taken = answer(&all, message);
    assert_eq!(taken["stopReason"], "end_turn");
    assert_eq!(taken["_meta"]["codevello/message"], "taken");
    assert_eq!(answer(&all, turn)["stopReason"], "end_turn");
    assert_eq!(editor.told(1), "only the timeout");
    assert_eq!(roles(&editor, 1).last(), Some(&User));

    // The conversation has it where the model read it.
    let loaded = editor.reopen("session/load", &session).await;
    let kinds: Vec<&str> = loaded
        .updates
        .iter()
        .map(|update| update["sessionUpdate"].as_str().unwrap())
        .filter(|kind| *kind != "session_info_update" && *kind != "usage_update")
        .collect();
    let user = "user_message_chunk";
    assert_eq!(kinds, [user, "tool_call", user, "agent_message_chunk"]);
}

#[tokio::test]
async fn what_the_turn_did_not_read_starts_the_next_one_in_order() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    let (turn, question) = editor.turn_with_question(&session).await;
    // A command needs a turn of its own, and what is behind it stays behind it.
    let compact = editor.queue(&session, "m1", "/compact").await;
    let after = editor.queue(&session, "m2", "and then?").await;
    editor.choose(&question, "allow-once").await;
    let all = editor.read_until_answered(after).await;

    let place = |wanted: &dyn Fn(&Value) -> bool| all.iter().position(wanted).unwrap();
    let started = |name: &'static str| {
        move |message: &Value| {
            message["method"] == "_codevello/messages/changed"
                && message["params"]["id"] == name
                && message["params"]["state"] == "started"
        }
    };
    let order = [
        place(&|message| answers(message, turn)),
        place(&started("m1")),
        place(&|message| answers(message, compact)),
        place(&started("m2")),
        place(&|message| answers(message, after)),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(answer(&all, after).get("_meta").is_none(), "its own turn");
    assert_eq!(editor.told(2), "and then?");
}

#[tokio::test]
async fn a_message_can_be_taken_back_until_it_is_read() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    let (turn, question) = editor.turn_with_question(&session).await;
    let first = editor.queue(&session, "m1", "one").await;
    let second = editor.queue(&session, "m2", "two").await;
    let withdraw = editor.withdraw(&session, "m1").await;
    let mut all = editor.read_until_answered(withdraw).await;
    assert_eq!(answer(&all, withdraw)["withdrawn"], true);
    editor
        .notify("$/cancel_request", json!({ "requestId": second }))
        .await;
    all.extend(editor.read_until_answered(second).await);
    for id in [first, second] {
        assert_eq!(answer(&all, id)["stopReason"], "cancelled");
        assert_eq!(answer(&all, id)["_meta"]["codevello/message"], "withdrawn");
    }

    let third = editor.queue(&session, "m3", "three").await;
    editor.choose(&question, "allow-once").await;
    let all = editor.read_until_answered(turn).await;
    assert_eq!(changes(&all), [("m3", "taken")]);
    assert_eq!(answer(&all, third)["_meta"]["codevello/message"], "taken");
    assert_eq!(editor.told(1), "three");
    let withdraw = editor.withdraw(&session, "m3").await;
    let all = editor.read_until_answered(withdraw).await;
    assert_eq!(answer(&all, withdraw)["withdrawn"], false);
}

#[tokio::test]
async fn stopping_or_a_failure_returns_what_was_waiting() {
    let failing = Reply::Refuse("out of order");
    let mut editor = Editor::greeted([edit_guide(), edit_guide(), failing]).await;
    let session = editor.session().await;
    let (turn, _question) = editor.turn_with_question(&session).await;
    let waiting = editor.queue(&session, "m1", "one").await;
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    let all = editor.read_until_answered(waiting).await;
    assert_eq!(answer(&all, turn)["stopReason"], "cancelled");
    assert_eq!(
        answer(&all, waiting)["_meta"]["codevello/message"],
        "returned"
    );

    let (turn, question) = editor.turn_with_question(&session).await;
    // Behind a command, so the turn does not read it.
    let compact = editor.queue(&session, "m1", "/compact").await;
    let waiting = editor.queue(&session, "m2", "two").await;
    editor.choose(&question, "allow-once").await;
    let all = editor.read_until_answered(waiting).await;
    assert!(all
        .iter()
        .any(|m| answers(m, turn) && m.get("error").is_some()));
    for id in [compact, waiting] {
        assert_eq!(answer(&all, id)["_meta"]["codevello/message"], "returned");
    }
    assert_eq!(changes(&all), []);
}

#[tokio::test]
async fn a_prompt_without_an_id_is_refused_as_before_and_ids_are_not_used_twice() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    // With nothing running, an id changes nothing.
    let (_turn, _question) = editor.turn_with_question(&session).await;
    let refused = editor.turn(&session, "one").await;
    assert_eq!(refused.error_code(), -32600);
    editor.queue(&session, "m1", "two").await;
    let twice = editor.queue(&session, "m1", "three").await;
    assert_eq!(editor.finish(twice).await.error_code(), -32602);
    let nameless = editor.queue(&session, "", "four").await;
    assert_eq!(editor.finish(nameless).await.error_code(), -32602);
}

#[tokio::test]
async fn a_waiting_message_brings_its_files_along() {
    let mut editor = Editor::greeted([edit_guide()]).await;
    let session = editor.session().await;
    let (turn, question) = editor.turn_with_question(&session).await;
    let uri = url::Url::from_file_path(editor.work().join("guide.md")).unwrap();
    let prompt = json!([
        { "type": "text", "text": "look" },
        { "type": "resource_link", "uri": uri.to_string(), "name": "guide.md" },
    ]);
    editor.queue_blocks(&session, "m1", prompt).await;
    editor.choose(&question, "allow-once").await;
    editor.read_until_answered(turn).await;
    let told = editor.told(1);
    assert!(
        told.contains("look") && told.contains("timeout = 60"),
        "{told}"
    );
}

fn in_background() -> Reply {
    call("run_shell", json!({ "command": SLEEP, "background": true }))
}

/// A session with a command running in the background, in an editor that is told of it.
async fn with_background() -> (Editor, String) {
    let capabilities = json!({ "_meta": { "codevello/extensions": { "commands": 1 } } });
    let mut editor = Editor::start([in_background()]);
    editor.greet(capabilities).await;
    editor.answer = Some(allow_once);
    let session = editor.session().await;
    let turn = editor.prompt(&session, "start it").await;
    editor.read_until_answered(turn).await;
    (editor, session)
}

fn state(message: &Value) -> Option<&str> {
    let changed = message["method"] == "_codevello/commands/changed";
    let state = message["params"]["commands"][0]["state"].as_str();
    state.filter(|_| changed)
}

#[tokio::test]
async fn commands_are_shown_listed_and_stopped() {
    let (mut editor, session) = with_background().await;
    let shown = |message: &Value| message["params"]["commands"][0]["lastLine"] == "up";
    let at = json!({ "sessionId": session });
    let listed = editor.request("_codevello/commands/list", at).await;
    let mut all = editor.read_until_answered(listed).await;
    let command = answer(&all, listed)["commands"][0].clone();
    assert_eq!(
        (&command["id"], &command["state"]),
        (&json!("c1"), &json!("running"))
    );
    assert_eq!(command["command"], SLEEP);
    assert!(command["startedAt"].is_string() && command["endedAt"].is_null());
    if !shown(&json!({ "params": { "commands": [command] } })) {
        all.extend(editor.read_until(shown).await);
    }

    let one = json!({ "sessionId": session, "id": "c1" });
    let output = editor
        .request("_codevello/commands/output", one.clone())
        .await;
    let all = editor.read_until_answered(output).await;
    assert!(answer(&all, output)["output"]
        .as_str()
        .unwrap()
        .starts_with("up"));

    let stop = editor.request("_codevello/commands/stop", one).await;
    let all = editor.read_until_answered(stop).await;
    let stopped = answer(&all, stop);
    assert_eq!(stopped["stopped"], true);
    assert_eq!(stopped["commands"][0]["state"], "stoppedByUser");
    if !all.iter().any(|m| state(m) == Some("stoppedByUser")) {
        editor
            .read_until(|m| state(m) == Some("stoppedByUser"))
            .await;
    }

    let other = json!({ "sessionId": session, "id": "c7" });
    let unknown = editor.request("_codevello/commands/stop", other).await;
    let all = editor.read_until_answered(unknown).await;
    assert_eq!(
        all.last().unwrap()["error"]["data"]["reason"],
        "unknown_command"
    );

    let turn = editor.prompt(&session, "and now?").await;
    editor.read_until_answered(turn).await;
    assert!(editor.told(2).contains("stopped by the user"));
}

#[cfg(unix)]
async fn pid(editor: &Editor) -> String {
    let file = editor.work().join("pid");
    let started = async {
        loop {
            let written = fs::read_to_string(&file).unwrap_or_default();
            if written.ends_with('\n') {
                break written.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let started = tokio::time::timeout(PATIENCE, started).await;
    started.expect("the command did not start")
}

/// It survives the end of its turn and a view that comes back, and nothing else.
#[cfg(unix)]
#[tokio::test]
async fn a_command_lives_as_long_as_its_chat() {
    let (mut editor, session) = with_background().await;
    let pid = pid(&editor).await;
    let params = json!({ "sessionId": session, "cwd": editor.work(), "mcpServers": [] });
    let resumed = editor.request("session/resume", params).await;
    editor.read_until_answered(resumed).await;
    let still_shown = |message: &Value| state(message) == Some("running");
    editor.read_until(still_shown).await;
    assert!(alive(&pid));

    let at = json!({ "sessionId": session });
    let closed = editor.request("session/close", at).await;
    editor.read_until_answered(closed).await;
    assert!(gone(&pid).await, "the command outlived its chat");
}

#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_connection_ends_commands_in_the_background() {
    let (editor, _session) = with_background().await;
    let pid = pid(&editor).await;
    editor.hang_up().await.unwrap();
    assert!(gone(&pid).await, "the command outlived the editor");
}
