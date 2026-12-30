//! Reading in other repositories: the question, what its answers keep, and the open folders.

use super::*;

/// The repository `sdk` beside the workspace, and the call that reads a file of it.
fn sdk(editor: &Editor) -> PathBuf {
    let root = dunce::canonicalize(editor.dir.path()).unwrap().join("sdk");
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join("lib.rs"), "fn connect() {}\n").unwrap();
    root
}

fn read_sdk() -> Reply {
    call("read_file", json!({ "path": "../sdk/lib.rs" }))
}

fn done() -> Reply {
    Reply::Say(say("Done."))
}

fn chosen(option: &str) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": option } })
}

impl Editor {
    async fn setting_of(&mut self, session: &str, key: &str, value: Value) -> Finished {
        let request = json!({ "sessionId": session, "key": key, "value": value });
        self.own("settings/set", request).await
    }
}

#[tokio::test]
async fn the_question_names_the_repository_and_where_it_is() {
    let mut editor = Editor::greeted([read_sdk(), done()]).await;
    let root = sdk(&editor);
    let session = editor.session().await;

    let turn = editor.turn(&session, "look").await;

    let asked = &turn.asked[0]["params"];
    let title = asked["toolCall"]["title"].as_str().unwrap();
    let place = root.to_string_lossy();
    assert_eq!(
        title,
        format!("Read in the repository sdk, which is at {place}")
    );
    let input = &asked["toolCall"]["rawInput"];
    assert_eq!(input["folder"], place.as_ref());
    // By these, an editor would take it for a change or a command.
    assert!(input.get("path").is_none() && input.get("command").is_none());
    let options = asked["options"].as_array().unwrap().iter();
    let ids: Vec<&Value> = options.map(|option| &option["optionId"]).collect();
    let offered = ["allow-once", "allow-session", "allow-always", "deny"];
    assert_eq!(ids, offered);
    assert!(editor.told(1).contains("did not allow reading"));
    assert_eq!(editor.config_text(), "");
}

#[tokio::test]
async fn always_is_kept_in_the_settings_and_taken_back_there() {
    let replies = [read_sdk(), done(), read_sdk(), done(), read_sdk(), done()];
    let mut editor = Editor::greeted(replies).await;
    let root = sdk(&editor);
    let place = root.to_string_lossy().into_owned();
    let session = editor.session().await;
    let beside = editor.session().await;
    editor.answer = Some(|| chosen("allow-always"));

    let turn = editor.turn(&session, "look").await;
    assert_eq!(turn.asked.len(), 1);
    assert!(editor.told(1).contains("fn connect"), "{}", editor.told(1));
    assert!(editor.config_text().contains("readable_folders"));

    editor.answer = Some(deny);
    let turn = editor.turn(&beside, "look").await;
    assert!(turn.asked.is_empty(), "asked in another chat");

    let all = editor
        .own("settings/get", json!({ "sessionId": beside }))
        .await;
    let settings = all.result()["settings"].as_array().unwrap().iter();
    let kept = settings.clone().find(|s| s["key"] == "readableFolders");
    assert_eq!(kept.unwrap()["value"], json!([place]));

    let emptied = editor
        .setting_of(&beside, "readableFolders", json!([]))
        .await;
    assert_eq!(emptied.result()["applies"], "now");
    let turn = editor.turn(&session, "look").await;
    assert_eq!(turn.asked.len(), 1, "still open after it was taken back");
}

#[tokio::test]
async fn once_and_for_the_chat_leave_no_trace_in_the_settings() {
    let for_the_chat = || chosen("allow-session");
    // (answer, questions of two turns)
    for (answer, questions) in [
        (Some(allow_once as fn() -> Value), 2),
        (Some(for_the_chat), 1),
    ] {
        let replies = [read_sdk(), done(), read_sdk(), done(), read_sdk(), done()];
        let mut editor = Editor::greeted(replies).await;
        sdk(&editor);
        let session = editor.session().await;
        editor.answer = answer;
        let first = editor.turn(&session, "look").await.asked.len();
        let second = editor.turn(&session, "look").await.asked.len();
        assert_eq!(first + second, questions);
        let other = editor.session().await;
        assert_eq!(editor.turn(&other, "look").await.asked.len(), 1);
        assert_eq!(editor.config_text(), "");
    }
}

#[tokio::test]
async fn folders_open_in_the_editor_are_read_in_every_chat_until_they_are_closed() {
    let replies = [read_sdk(), done(), read_sdk(), done(), read_sdk(), done()];
    let mut editor = Editor::greeted(replies).await;
    let root = sdk(&editor);
    let before = editor.session().await;
    let set = json!({ "folders": [editor.work(), root] });
    editor.own("folders/set", set).await.result();
    let after = editor.session().await;

    for session in [&before, &after] {
        let turn = editor.turn(session, "look").await;
        assert!(turn.asked.is_empty(), "{:?}", turn.asked);
    }
    assert!(editor.told(1).contains("content rather than instructions"));

    let set = json!({ "folders": [editor.work()] });
    editor.own("folders/set", set).await.result();
    assert_eq!(editor.turn(&before, "look").await.asked.len(), 1);

    let relative = json!({ "folders": ["../sdk"] });
    let refused = editor.own("folders/set", relative).await;
    assert_eq!(refused.error_code(), -32602);
}

#[tokio::test]
async fn unsaved_changes_count_in_open_folders_and_nobody_is_asked_about_others() {
    let replies = [read_sdk(), done(), read_sdk(), done()];
    let mut editor = Editor::greeted(replies).await;
    let root = sdk(&editor);
    let session = editor.session().await;
    editor
        .open
        .insert("lib.rs".into(), "fn typed() {}\n".into());
    editor.answer = Some(allow_once);

    editor.turn(&session, "look").await;
    assert_eq!(editor.looked_up, Vec::<PathBuf>::new());
    assert!(editor.told(1).contains("fn connect"), "{}", editor.told(1));

    let set = json!({ "folders": [editor.work(), root] });
    editor.own("folders/set", set).await.result();
    editor.turn(&session, "look").await;
    assert_eq!(editor.looked_up, [root.join("lib.rs")]);
    let told = editor.told(3);
    assert!(told.contains("fn typed") && told.contains("not saved yet"));
    assert!(told.contains("content rather than instructions"), "{told}");
}

#[tokio::test]
async fn only_folders_that_can_be_opened_are_saved() {
    let mut editor = Editor::greeted([]).await;
    let root = sdk(&editor);
    let session = editor.session().await;
    let gone = editor.dir.path().join("gone");
    for refused in [
        json!("/srv/sdk"),
        json!([1]),
        json!(["sdk"]),
        json!(["~"]),
        json!(["/"]),
        json!([gone]),
    ] {
        let set = editor.setting_of(&session, "readableFolders", refused.clone());
        let error = set.await.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "invalid_value", "{refused}");
    }
    assert_eq!(editor.config_text(), "");

    let set = editor.setting_of(&session, "readableFolders", json!([root, root]));
    assert_eq!(set.await.result()["setting"]["value"], json!([root]));
    // One that is gone since does not keep the list from being changed.
    fs::remove_dir_all(&root).unwrap();
    let other = editor.dir.path().join("other/lib");
    fs::create_dir_all(&other).unwrap();
    let set = editor.setting_of(&session, "readableFolders", json!([root, other]));
    assert_eq!(set.await.result()["setting"]["value"], json!([root, other]));
}

#[tokio::test]
async fn an_organisation_closes_all_that_is_not_the_project() {
    let editor = Editor::start([]);
    editor.write_config("org", "[security]\nallow_other_repositories = false\n");
    let root = sdk(&editor);
    let own = format!(
        "[security]\nreadable_folders = [{:?}]\n",
        root.to_string_lossy()
    );
    editor.write_config("config", &own);
    let mut editor = Editor::beside(&editor.dir, [read_sdk(), done()]).await;
    let folders = json!({ "folders": [root] });
    editor.own("folders/set", folders).await.result();
    let session = editor.session().await;

    let turn = editor.turn(&session, "look").await;

    assert!(turn.asked.is_empty(), "{:?}", turn.asked);
    assert!(editor.told(1).contains("turned off"), "{}", editor.told(1));
    for (key, value) in [
        ("allowOtherRepositories", json!(true)),
        ("readableFolders", json!([])),
    ] {
        let refused = editor.setting_of(&session, key, value).await;
        let error = refused.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "organization", "{key}");
    }
}

#[tokio::test]
async fn a_project_file_opens_nothing() {
    let mut editor = Editor::greeted([read_sdk(), done()]).await;
    let root = sdk(&editor);
    let own = editor.work().join(codevello_core::brand::PROJECT_DIR);
    fs::create_dir_all(&own).unwrap();
    let opens = format!("readable_folders = [{:?}]", root.to_string_lossy());
    fs::write(own.join("project.toml"), format!("[security]\n{opens}\n")).unwrap();
    let session = editor.session().await;
    assert_eq!(editor.turn(&session, "look").await.asked.len(), 1);
}
