//! General settings, the context and compacting, from the editor.

use super::*;

impl Editor {
    async fn setting(&mut self, session: &str, key: &str) -> Value {
        let request = json!({ "sessionId": session });
        let all = self.own("settings/get", request).await;
        let settings = all.result()["settings"].as_array().unwrap();
        settings.iter().find(|s| s["key"] == key).unwrap().clone()
    }

    async fn set(&mut self, session: &str, key: &str, value: Value) -> Finished {
        let request = json!({ "sessionId": session, "key": key, "value": value });
        self.own("settings/set", request).await
    }

    fn system_prompt(&self) -> String {
        let requests = self.provider.requests.lock().unwrap();
        let messages = &requests.last().unwrap().messages;
        messages[0].content.clone()
    }
}

#[tokio::test]
async fn a_setting_changes_the_running_chat_and_keeps_the_file_as_it_was() {
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", "# mine\n[preferences]\nfuture = 1 # stays\n");
    let session = editor.session().await;
    editor.turn(&session, "hi").await;
    assert!(!editor
        .system_prompt()
        .contains("Talk to the user in Finnish"));

    let set = editor.set(&session, "language", "Finnish".into()).await;
    assert_eq!(set.result()["applies"], "nextMessage");
    let setting = &set.result()["setting"];
    assert_eq!(setting["value"], "Finnish");
    assert_eq!(
        (&setting["source"], &setting["default"]),
        (&json!("user"), &json!("auto"))
    );
    editor.turn(&session, "again").await;
    assert!(editor
        .system_prompt()
        .contains("Talk to the user in Finnish"));
    let config = editor.config_text();
    assert!(
        config.contains("# mine") && config.contains("future = 1 # stays"),
        "{config}"
    );

    let reset = editor.set(&session, "language", Value::Null).await;
    assert_eq!(reset.result()["setting"]["value"], "auto");
    assert_eq!(reset.result()["setting"]["source"], "default");
    assert!(!editor.config_text().contains("Finnish"));

    for (key, value) in [
        ("language", json!("two\nlines")),
        ("responseStyle", json!("")),
        ("defaultMode", json!("anything-goes")),
        ("allowShellCommands", json!("yes")),
    ] {
        let error = editor.set(&session, key, value).await.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "invalid_value", "{key}");
    }
}

#[tokio::test]
async fn no_chat_can_be_set_to_start_in_the_auto_mode() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let setting = editor.setting(&session, "defaultMode").await;
    let offered = setting["options"].as_array().unwrap().iter();
    let offered: Vec<&str> = offered.map(|mode| mode["id"].as_str().unwrap()).collect();
    assert_eq!(offered, ["read-only", "ask"]);

    let refused = editor.set(&session, "defaultMode", "auto".into()).await;
    let error = refused.outcome.unwrap_err();
    assert_eq!(error["data"]["reason"], "invalid_value");
    assert_eq!(editor.config_text(), "", "nothing was saved");

    // Written by hand, it is shown as what a new chat makes of it.
    editor.write_config("config", "[security]\ndefault_mode = \"auto\"\n");
    let setting = editor.setting(&session, "defaultMode").await;
    assert_eq!(setting["value"], "ask");
}

#[tokio::test]
async fn what_the_organisation_requires_cannot_be_loosened() {
    let editor = Editor::start([]);
    editor.write_config(
        "org",
        "[security]\nallow_shell_commands = false\n[preferences]\nlanguage = \"English\"\n",
    );
    let mut editor = Editor::beside(&editor.dir, []).await;
    let session = editor.session().await;

    let shell = editor.setting(&session, "allowShellCommands").await;
    assert_eq!(
        (&shell["value"], &shell["editable"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(shell["source"], "organization");
    assert!(shell["lockedReason"].is_string());
    let refused = editor
        .set(&session, "allowShellCommands", true.into())
        .await;
    assert_eq!(
        refused.outcome.unwrap_err()["data"]["reason"],
        "organization"
    );
    let audit = editor.set(&session, "auditMcpCalls", false.into()).await;
    assert_eq!(
        audit.result()["setting"]["value"],
        false,
        "not required, so free"
    );

    let language = editor.setting(&session, "language").await;
    assert_eq!(
        (&language["source"], &language["editable"]),
        (&json!("organization"), &json!(true))
    );
}

#[tokio::test]
async fn turning_the_auto_mode_off_takes_it_from_open_chats() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let setting = editor.setting(&session, "allowAutoMode").await;
    assert_eq!(
        (&setting["value"], &setting["source"], &setting["editable"]),
        (&json!(true), &json!("default"), &json!(true))
    );
    let auto = json!({ "sessionId": session, "configId": "mode", "value": "auto" });
    let chosen = editor.call("session/set_config_option", auto.clone()).await;
    assert!(chosen.outcome.is_ok());

    let off = editor.set(&session, "allowAutoMode", false.into()).await;

    assert_eq!(off.result()["setting"]["source"], "user");
    assert_eq!(off.result()["applies"], "now");
    let mode = off.updates("current_mode_update");
    assert_eq!(mode[0]["currentModeId"], "ask");
    let options = &off.updates("config_option_update")[0]["configOptions"][0];
    assert_eq!(options["currentValue"], "ask");
    assert_eq!(options["options"].as_array().unwrap().len(), 2);
    let refused = editor.call("session/set_config_option", auto.clone()).await;
    let error = refused.outcome.unwrap_err();
    assert_eq!(error["code"], -32602);
    assert!(error["message"].as_str().unwrap().contains("turned off"));

    let on = editor.set(&session, "allowAutoMode", true.into()).await;
    let options = &on.updates("config_option_update")[0]["configOptions"][0];
    assert_eq!(options["currentValue"], "ask", "allowed, not switched on");
    assert_eq!(options["options"][2]["value"], "auto");
}

#[tokio::test]
async fn the_organisation_can_turn_the_auto_mode_off() {
    {
        let org = "allow_auto_mode = false";
        let editor = Editor::start([]);
        editor.write_config("org", &format!("[security]\n{org}\n"));
        editor.write_config("config", "[security]\nallow_auto_mode = true\n");
        let mut editor = Editor::beside(&editor.dir, []).await;
        let session = editor.session().await;

        let setting = editor.setting(&session, "allowAutoMode").await;
        assert_eq!(
            (&setting["value"], &setting["source"], &setting["editable"]),
            (&json!(false), &json!("organization"), &json!(false)),
            "{org}"
        );
        assert!(setting["lockedReason"].is_string());
        let refused = editor.set(&session, "allowAutoMode", true.into()).await;
        let error = refused.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "organization", "{org}");
    }
}

/// Someone who wants every change confirmed gets that in the auto mode too.
#[tokio::test]
async fn the_organisation_can_have_every_change_confirmed_in_the_auto_mode() {
    let editor = Editor::start([]);
    editor.write_config("org", "[security]\nrequire_diff_confirmation = true\n");
    editor.write_config("config", "[security]\nrequire_diff_confirmation = false\n");
    let mut editor = Editor::beside(&editor.dir, [edit_guide()]).await;
    let session = editor.session().await;
    let setting = editor.setting(&session, "requireDiffConfirmation").await;
    assert_eq!(
        (&setting["value"], &setting["editable"]),
        (&json!(true), &json!(false))
    );
    let auto = json!({ "sessionId": session, "modeId": "auto" });
    editor.call("session/set_mode", auto).await;

    let turn = editor.turn(&session, "raise the timeout").await;

    let [asked] = turn.asked.as_slice() else {
        panic!("the change has to be shown: {:?}", turn.asked)
    };
    let options = asked["params"]["options"].as_array().unwrap().iter();
    let ids: Vec<&Value> = options.map(|option| &option["optionId"]).collect();
    assert_eq!(ids, ["allow-once", "deny"]);
}

#[tokio::test]
async fn a_configured_mode_that_was_retired_asks_and_says_so_once() {
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", "[security]\ndefault_mode = \"auto_edit\"\n");
    let session = editor.session().await;
    let turn = editor.turn(&session, "hi").await;
    let notices = turn.updates("notice");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["title"], "Mode changed to ask");
    let setting = editor.setting(&session, "defaultMode").await;
    assert_eq!(setting["value"], "ask");
}

#[tokio::test]
async fn the_knowledge_folder_is_checked_before_it_is_saved() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let docs = editor.dir.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("release.md"), "# How we release\n").unwrap();
    let missing = editor.dir.path().join("missing");

    let check = json!({
        "sessionId": session, "key": "knowledgeFolder", "value": docs, "check": true,
    });
    let checked = editor.own("settings/set", check).await;
    assert_eq!(checked.result()["folder"]["documents"], 1);
    assert_eq!(editor.config_text(), "", "a check saves nothing");
    let refused = editor
        .set(&session, "knowledgeFolder", json!(missing))
        .await;
    assert_eq!(
        refused.outcome.unwrap_err()["data"]["reason"],
        "folder_not_found"
    );

    let set = editor.set(&session, "knowledgeFolder", json!(docs)).await;
    assert_eq!(set.result()["setting"]["folder"]["exists"], true);
    editor.turn(&session, "hi").await;
    assert!(editor.system_prompt().contains("How we release"));
}

#[tokio::test]
async fn instructions_are_created_to_be_opened_and_read_again_when_changed() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let request = json!({ "id": "instructions" });

    let prepared = editor.own("settings/prepare_file", request.clone()).await;
    assert_eq!(prepared.result()["created"], true);
    let path = PathBuf::from(prepared.result()["path"].as_str().unwrap());
    assert_ne!(fs::read_to_string(&path).unwrap(), "");
    fs::write(&path, "Always mention the tide.").unwrap();
    let again = editor.own("settings/prepare_file", request).await;
    assert_eq!(again.result()["created"], false);
    editor.turn(&session, "hi").await;

    assert!(editor.system_prompt().contains("Always mention the tide."));
}

#[tokio::test]
async fn a_chat_that_read_the_file_earlier_undoes_nothing_when_it_saves() {
    let team = "[profiles.team]\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"small\"\n";
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", &format!("active_profile = \"team\"\n{team}"));
    let session = editor.session().await;
    let theirs = "max_tokens = 777 # theirs\n[profiles.other]\nmodel = \"theirs\"\n";
    editor.write_config(
        "config",
        &format!("active_profile = \"team\"\n{team}{theirs}"),
    );

    let refreshed = json!({ "sessionId": session });
    let refreshed = editor.own("models/refresh", refreshed).await;
    assert!(refreshed.outcome.is_ok());
    let chosen = json!({ "sessionId": session, "configId": "model", "value": "team::large" });
    let chosen = editor.call("session/set_config_option", chosen).await;
    assert!(chosen.outcome.is_ok());
    let connection = json!({ "name": "team", "label": "Ours" });
    let saved = json!({ "sessionId": session, "connection": connection });
    let saved = editor.own("connections/save", saved).await;

    assert!(saved.outcome.is_ok(), "{:?}", saved.outcome);
    let config = editor.config_text();
    for kept in [
        "max_tokens = 777 # theirs",
        "[profiles.other]",
        "\"large\"",
        "\"Ours\"",
    ] {
        assert!(config.contains(kept), "{kept} in {config}");
    }
}

#[tokio::test]
async fn a_mistake_in_the_file_is_located_without_quoting_it() {
    let mut editor = Editor::greeted([]).await;
    editor.write_config(
        "config",
        "theme = \"ember\"\nkey = \"plain-secret-7\" oops\n",
    );

    for method in ["settings/get", "mcp/list", "connections/list"] {
        let error = editor.own(method, json!({})).await.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "config_invalid", "{method}");
        assert_eq!(error["data"]["line"], 2, "{method}");
    }
    let set = editor.own(
        "settings/set",
        json!({ "key": "language", "value": "Finnish" }),
    );
    assert!(set.await.outcome.is_err());
    assert!(
        editor.config_text().contains("oops"),
        "left for the user to repair"
    );
    assert!(!editor.lines.join("\n").contains("plain-secret-7"));
}

#[tokio::test]
async fn the_context_is_broken_down_also_while_a_turn_runs() {
    let mut editor = Editor::greeted([Reply::Say(say("Hello there.")), Reply::Hang]).await;
    fs::write(editor.work().join("AGENTS.md"), "Use tabs.\n").unwrap();
    let session = editor.session().await;
    let request = json!({ "sessionId": session });
    let kinds = |context: &Value| -> Vec<String> {
        let parts = context["parts"].as_array().unwrap().iter();
        parts
            .map(|part| part["kind"].as_str().unwrap().to_owned())
            .collect()
    };

    let empty = editor.own("context/get", request.clone()).await;
    let empty = empty.result();
    assert_eq!(empty["reportedTokens"], Value::Null);
    let fixed = kinds(empty);
    for expected in ["systemPrompt", "projectRules", "builtinTools"] {
        assert!(fixed.iter().any(|kind| kind == expected), "{fixed:?}");
    }
    let parts = empty["parts"].as_array().unwrap().iter();
    let sum: u64 = parts.map(|part| part["tokens"].as_u64().unwrap()).sum();
    assert_eq!(empty["estimatedTokens"], sum);

    editor.turn(&session, "hi @guide.md").await;
    let turn = editor.prompt(&session, "and now a second question").await;
    editor.model_asked(2).await;
    let running = editor.own("context/get", request).await;
    let running = running.result();
    assert_eq!(running["reportedTokens"], 42);
    let of = |kind: &str| {
        let parts = running["parts"].as_array().unwrap();
        parts
            .iter()
            .find(|part| part["kind"] == kind)
            .unwrap()
            .clone()
    };
    assert_eq!(of("userMessages")["count"], 2);
    assert_eq!(of("attachedFiles")["count"], 1);
    assert_eq!(of("answers")["group"], "conversation");
    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    editor.finish(turn).await;
}

/// A turn that reads 13 long files, which is enough to shorten the results of the first ones.
/// A model that `thinks` keeps them until its turn is over.
async fn reads_long_files(thinks: bool, last: Reply) -> Editor {
    let read = |file: usize| ChatResponse {
        tool_calls: vec![ToolCall {
            id: format!("call-{file}"),
            name: "read_file".into(),
            arguments: json!({ "path": format!("{file}.txt") }),
            argument_error: None,
        }],
        replay: thinks.then(|| Replay {
            model: "small".into(),
            prefix: 1,
            blocks: Vec::new(),
        }),
        ..say("")
    };
    let replies = (0..13).map(|file| Reply::Say(read(file))).chain([last]);
    let editor = Editor::greeted(replies).await;
    for file in 0..13 {
        let line = format!("{file} {}\n", "x".repeat(97));
        fs::write(editor.work().join(format!("{file}.txt")), line.repeat(300)).unwrap();
    }
    editor
}

impl Editor {
    /// The results of tools in the last request: how many, and about how many tokens.
    fn results_sent(&self) -> (usize, usize) {
        let requests = self.provider.requests.lock().unwrap();
        let messages = requests.last().unwrap().messages.iter();
        let results = messages.filter(|message| message.role == MessageRole::Tool);
        let sizes: Vec<usize> = results.map(|m| m.content.chars().count()).collect();
        (sizes.len(), sizes.iter().sum::<usize>().div_ceil(4))
    }

    /// The same as [`Self::results_sent`], as the context has it, and what is reported.
    async fn results_shown(&mut self, session: &str) -> ((usize, usize), Value) {
        let request = json!({ "sessionId": session });
        let context = self.own("context/get", request).await;
        let context = context.result();
        let mut parts = context["parts"].as_array().unwrap().iter();
        let results = parts.find(|part| part["kind"] == "toolResults");
        let number = |field: &str| {
            let number = results.map_or(0, |part| part[field].as_u64().unwrap());
            usize::try_from(number).unwrap()
        };
        (
            (number("count"), number("tokens")),
            context["reportedTokens"].clone(),
        )
    }
}

#[tokio::test]
async fn the_context_shows_results_as_short_as_the_running_turn_sent_them() {
    let mut editor = reads_long_files(false, Reply::Hang).await;
    let session = editor.session().await;
    let turn = editor.prompt(&session, "read them all").await;
    editor.files_read_until_asked(14).await;

    let sent = editor.results_sent();
    assert!(
        sent.0 == 13 && sent.1 < 90_000,
        "three are short in {sent:?}"
    );
    // The model is asked while the last events are still on their way to the editor.
    let caught_up = async {
        while editor.results_shown(&session).await != (sent, Value::Null) {
            tokio::task::yield_now().await;
        }
    };
    let caught_up = tokio::time::timeout(PATIENCE, caught_up).await;
    assert!(caught_up.is_ok(), "never shown as {sent:?}, uncounted");

    editor
        .notify("session/cancel", json!({ "sessionId": session }))
        .await;
    editor.finish(turn).await;
}

#[tokio::test]
async fn the_context_shows_what_the_next_message_will_send_not_what_the_last_one_did() {
    let mut editor = reads_long_files(true, Reply::Say(say("All read."))).await;
    let session = editor.session().await;
    editor.turn(&session, "read them all").await;
    let before = editor.results_sent();

    let (shown, reported) = editor.results_shown(&session).await;
    assert!(shown.1 < before.1, "{shown:?} after {before:?}");
    assert_eq!(reported, Value::Null, "the count was for the longer one");
    let again = editor.results_shown(&session).await;
    assert_eq!(again.0, shown, "looking changes nothing");

    editor.turn(&session, "go on").await;
    assert_eq!(editor.results_sent(), shown);
    let (_, reported) = editor.results_shown(&session).await;
    assert_eq!(reported, 42);
}

#[tokio::test]
async fn compact_shortens_the_conversation_without_becoming_part_of_it() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;

    let nothing = editor.turn(&session, "/compact").await;
    assert_eq!(nothing.result()["stopReason"], "end_turn");
    assert_eq!(nothing.updates("notice")[0]["title"], "Nothing to compact");
    assert!(editor.provider.requests.lock().unwrap().is_empty());

    for _ in 0..6 {
        editor.turn(&session, "tell me more").await;
    }
    let done = editor.turn(&session, " /compact ").await;
    assert_eq!(done.result()["stopReason"], "end_turn");
    let [compacted] = done.updates("compaction_update")[..] else {
        panic!("expected one entry: {:?}", done.updates);
    };
    let detail = compacted["_meta"]["codevello/detail"].as_str().unwrap();
    assert!(detail.starts_with("As you asked"), "{detail}");
    assert!(done.updates("usage_update")[0]["used"].as_u64().unwrap() > 0);

    editor.turn(&session, "go on").await;
    let requests = editor.provider.requests.lock().unwrap();
    let last = &requests.last().unwrap().messages;
    assert!(last.len() < 12, "{} messages", last.len());
    assert!(last
        .iter()
        .all(|message| message.content.trim() != "/compact"));
}

#[tokio::test]
async fn the_description_of_the_protocol_names_methods_that_exist() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/editor-protocol.md");
    let page = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let examples: Vec<&str> = page.split("```json\n").skip(1).collect();
    assert!(examples.len() > 40);
    for example in examples {
        let example = example.split("```").next().unwrap();
        serde_json::from_str::<Value>(example).expect(example);
    }

    let mut editor = Editor::greeted([]).await;
    let headings = page
        .lines()
        .filter(|line| line.starts_with("### `_codevello/"));
    let methods: Vec<&str> = headings
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .collect();
    assert_eq!(methods.len(), 30);
    for method in methods {
        let answer = editor.call(method, json!({})).await;
        let code = answer.outcome.err().map(|error| error["code"].clone());
        assert_ne!(code, Some(json!(-32601)), "{method}");
    }
}
