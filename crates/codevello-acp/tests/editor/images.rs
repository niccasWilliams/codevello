//! Images and files the user drops into the chat.

use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

const GIF: &[u8] = b"GIF89a\x08\0\x08\0\0\0\0\x2c\0\0\0\0\x08\0\x08\0\0\x02\x01\0\0\x3b";
const TINY_GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x01\0\0\x3b";

fn image(name: &str) -> Value {
    json!({
        "type": "image",
        "data": STANDARD.encode(GIF),
        // Wrong on purpose: the content counts.
        "mimeType": "image/png",
        "uri": format!("attachment:///{name}"),
    })
}

fn said(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn uri(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().to_string()
}

/// A file as the user drops it.
fn dropped(path: &Path) -> Value {
    json!({ "type": "resource_link", "uri": uri(path), "name": "x", "_meta": { "codevello/byHand": true } })
}

impl Editor {
    async fn send_blocks(&mut self, session: &str, blocks: Value) -> Finished {
        let params = json!({ "sessionId": session, "prompt": blocks });
        self.call("session/prompt", params).await
    }

    async fn retry(&mut self, session: &str, without_images: bool) -> Finished {
        let meta = json!({ "codevello/retry": true, "codevello/withoutImages": without_images });
        let params = json!({ "sessionId": session, "prompt": [], "_meta": meta });
        self.call("session/prompt", params).await
    }

    /// The images of each request so far.
    fn images_sent(&self) -> Vec<usize> {
        let requests = self.provider.requests.lock().unwrap();
        let count = |request: &ChatRequest| request.messages.iter().map(|m| m.images.len()).sum();
        requests.iter().map(count).collect()
    }

    fn sees_images(&self, sees: Option<bool>) {
        *self.provider.sees_images.lock().unwrap() = sees;
    }

    /// What the options say about the model in use.
    async fn sight(&mut self, session: &str) -> Value {
        let params = json!({ "sessionId": session, "configId": "mode", "value": "ask" });
        let set = self.call("session/set_config_option", params).await;
        let options = set.result()["configOptions"].clone();
        let current = options[1]["currentValue"].clone();
        let groups = options[1]["options"].as_array().unwrap().clone();
        let models = groups
            .iter()
            .flat_map(|group| group["options"].as_array().unwrap());
        let model = models.clone().find(|model| model["value"] == current);
        model.unwrap()["_meta"]["codevello/model"]["images"].clone()
    }

    fn image_files(&self) -> Vec<PathBuf> {
        let sessions = self.dir.path().join("config/sessions");
        let entries = fs::read_dir(sessions).into_iter().flatten().flatten();
        let dirs = entries.map(|entry| entry.path());
        let dirs = dirs.filter(|path| path.extension().is_some_and(|ending| ending == "images"));
        dirs.flat_map(|dir| fs::read_dir(dir).unwrap())
            .map(|file| file.unwrap().path())
            .collect()
    }
}

#[tokio::test]
async fn an_image_reaches_the_model_and_survives_a_reload() {
    let mut editor = Editor::start([]);
    let greeting = editor.greet(json!({ "session": { "notices": {} } })).await;
    let takes = &greeting["agentCapabilities"]["promptCapabilities"];
    assert_eq!(takes["image"], true);
    assert_eq!(takes["_meta"]["codevello/images"]["maxCount"], 10);

    let session = editor.session().await;
    let blocks = json!([
        said("What is this?"),
        image("my%20shot.gif"),
        image("again.gif")
    ]);
    let turn = editor.send_blocks(&session, blocks).await;
    assert_eq!(turn.result()["stopReason"], "end_turn");
    assert_eq!(
        editor.images_sent(),
        [1],
        "the same picture goes along once"
    );
    assert_eq!(editor.told(0), "What is this?");

    let params = json!({ "sessionId": session });
    let context = editor.own("context/get", params).await;
    let parts = context.result()["parts"].as_array().unwrap().clone();
    assert!(
        parts
            .iter()
            .any(|part| part["kind"] == "images" && part["count"] == 1),
        "{parts:?}"
    );

    let record = editor
        .dir
        .path()
        .join(format!("config/sessions/{session}.json"));
    let record = fs::read_to_string(record).unwrap();
    assert!(!record.contains(&STANDARD.encode(GIF)), "{record}");
    let files = editor.image_files();
    assert_eq!(files.len(), 1, "{files:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            (mode(&files[0]), mode(files[0].parent().unwrap())),
            (0o600, 0o700)
        );
    }

    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();
    let mut later = Editor::beside(&dir, []).await;
    let loaded = later.reopen("session/load", &session).await;
    let shown = loaded.updates("user_message_chunk");
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0]["messageId"], shown[1]["messageId"]);
    let block = &shown[1]["content"];
    assert_eq!(
        (&block["type"], &block["mimeType"]),
        (&json!("image"), &json!("image/gif"))
    );
    assert_eq!(block["data"], STANDARD.encode(GIF));
    let details = &block["_meta"]["codevello/image"];
    assert_eq!(
        (&details["name"], &details["missing"]),
        (&json!("my shot.gif"), &json!(false))
    );
    later.turn(&session, "And now?").await.result();
    assert_eq!(later.images_sent(), [1]);

    // Gone from the disk: the conversation opens all the same.
    later.hang_up().await.unwrap();
    fs::remove_file(&files[0]).unwrap();
    let mut last = Editor::beside(&dir, []).await;
    let loaded = last.reopen("session/load", &session).await;
    let block = &loaded.updates("user_message_chunk")[1]["content"];
    assert_eq!(block["type"], "text");
    assert_eq!(block["_meta"]["codevello/image"]["missing"], true);
    last.turn(&session, "And now?").await.result();
    assert_eq!(last.images_sent(), [0]);
    let requests = last.provider.requests.lock().unwrap();
    let mut told = requests[0].messages.iter().map(|message| &message.content);
    assert!(told.any(|text| text.contains("It is no longer stored")));
}

#[tokio::test]
async fn a_deleted_conversation_takes_its_images_along() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor
        .send_blocks(&session, json!([image("a.gif")]))
        .await
        .result();
    assert_eq!(editor.image_files().len(), 1);
    let deleted = editor
        .call("session/delete", json!({ "sessionId": session }))
        .await;
    deleted.result();
    assert_eq!(editor.image_files().len(), 0);
}

#[tokio::test]
async fn a_model_known_to_see_no_images_is_not_sent_any() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    editor.sees_images(Some(false));
    let blocks = json!([said("Look"), image("shot.gif")]);
    let refused = editor.send_blocks(&session, blocks).await;
    let error = refused.outcome.as_ref().unwrap_err();
    assert_eq!(error["data"]["reason"], "images_unsupported");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("does not see images"));
    assert_eq!(
        editor.images_sent(),
        [0; 0],
        "asked before anything is sent"
    );
    assert_eq!(editor.sight(&session).await, "no");

    let done = editor.retry(&session, true).await;
    assert_eq!(done.result()["stopReason"], "end_turn");
    assert_eq!(editor.images_sent(), [0]);
    let told = editor.told(0);
    assert!(
        told.starts_with("Look\n\n[Image not shown: shot.gif, GIF 8x8."),
        "{told}"
    );
}

#[tokio::test]
async fn an_endpoint_that_refuses_images_can_be_answered_without_them() {
    // (whether the model is the reason, reason, sight afterwards)
    let cases = [
        (true, "images_unsupported", "no"),
        (false, "image_refused", "unknown"),
    ];
    for (by_model, reason, sight) in cases {
        let mut editor = Editor::greeted([Reply::RefuseImages { by_model }]).await;
        let session = editor.session().await;
        let blocks = json!([said("Look"), image("shot.gif")]);
        let refused = editor.send_blocks(&session, blocks).await;
        let error = refused.outcome.as_ref().unwrap_err();
        assert_eq!(error["data"]["reason"], reason, "{error}");
        assert_eq!(editor.sight(&session).await, sight);

        editor.retry(&session, true).await.result();
        assert_eq!(editor.images_sent(), [1, 0]);
        editor.turn(&session, "Go on").await.result();
        assert_eq!(editor.images_sent(), [1, 0, 0]);
    }
}

#[tokio::test]
async fn a_file_from_anywhere_is_read_once_when_it_was_dropped() {
    let mut editor = Editor::greeted([call("read_file", json!({ "path": "PLACE" }))]).await;
    let session = editor.session().await;
    let elsewhere = dunce::canonicalize(editor.dir.path())
        .unwrap()
        .join("else where");
    fs::create_dir(&elsewhere).unwrap();
    let write = |name: &str, content: &[u8]| {
        let path = elsewhere.join(name);
        fs::write(&path, content).unwrap();
        path
    };
    let table = write("table.csv", b"a;b\n1;2\n");
    let picture = write("picture.txt", TINY_GIF);
    let secret = write(".env", b"TOKEN=hidden\n");
    let report = write("report.pdf", b"%PDF-1.7\n");
    let replies = [call(
        "read_file",
        json!({ "path": table.to_str().unwrap() }),
    )];
    *editor.provider.replies.lock().unwrap() = replies.into();

    let not_by_hand = json!({ "type": "resource_link", "uri": uri(&secret), "name": "x" });
    let blocks = json!([
        said("Explain"),
        dropped(&table),
        dropped(&picture),
        dropped(&secret),
        dropped(&report),
        not_by_hand,
    ]);
    let turn = editor.send_blocks(&session, blocks).await;

    turn.result();
    let told = editor.told(0);
    let block =
        "<attached_file path=\"table.csv (outside the project)\">\na;b\n1;2\n</attached_file>";
    assert!(told.contains(block), "{told}");
    assert!(!told.contains("hidden"), "{told}");
    assert_eq!(editor.images_sent()[0], 1);
    let notices = turn.updates("notice");
    let notices: Vec<&str> = notices
        .iter()
        .map(|n| n["description"].as_str().unwrap())
        .collect();
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(
        notices[0].starts_with(".env: this file is protected"),
        "{notices:?}"
    );
    assert!(
        notices[1].starts_with("report.pdf: PDF files cannot be read yet"),
        "{notices:?}"
    );

    // Handed over is not opened up: the model itself is refused the very same file.
    let calls = turn.updates("tool_call_update");
    assert_eq!(calls.last().unwrap()["status"], "failed", "{calls:?}");
}

#[tokio::test]
async fn a_text_without_a_file_goes_along_under_its_name() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let text = |uri: &str, text: &str| json!({ "type": "resource", "resource": { "uri": uri, "text": text } });
    let blob = json!({ "type": "resource", "resource": {
        "uri": "attachment:///old.csv", "blob": STANDARD.encode(b"Stra\xDFe\n"),
    } });
    let log = "a step went well\n".repeat(9_000) + "Error: the widget is missing\n";
    let blocks = json!([
        text("attachment:///build.log", &log),
        text("untitled:Untitled-1", "<svg/>"),
        text("attachment:///.env", "TOKEN=hidden"),
        blob,
    ]);
    let turn = editor.send_blocks(&session, blocks).await;

    turn.result();
    let told = editor.told(0);
    assert!(
        told.contains("<attached_file path=\"Untitled-1\">\n<svg/>"),
        "{told}"
    );
    assert!(
        told.contains("<attached_file path=\"old.csv\">\nStraße\n"),
        "{told}"
    );
    assert!(told.contains("Error: the widget is missing"), "{told}");
    assert!(
        told.len() < 20_000 && !told.contains("hidden"),
        "{}",
        told.len()
    );
    let notices = turn.updates("notice");
    assert_eq!(notices[0]["title"], "Not attached");
    assert_eq!(notices[1]["title"], "Attached in part");
    let cut = notices[1]["description"].as_str().unwrap();
    assert!(cut.starts_with("build.log: it has 9001 lines."), "{cut}");
}

#[tokio::test]
async fn an_unfit_image_is_named_and_the_message_goes_on() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let huge = [b"GIF89a\xFF\xFF\x08\0\0\0\0", &GIF[13..]].concat();
    let block = |data: &str| json!({ "type": "image", "data": data, "mimeType": "image/gif" });
    let blocks = json!([
        said("Look"),
        block(&STANDARD.encode(huge)),
        block(&STANDARD.encode("<svg/>")),
        block("no base64!"),
    ]);
    let turn = editor.send_blocks(&session, blocks).await;
    turn.result();
    let notices = turn.updates("notice");
    let notices: Vec<&str> = notices
        .iter()
        .map(|n| n["description"].as_str().unwrap())
        .collect();
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert!(notices[0].contains("8000"), "{notices:?}");
    assert_eq!(editor.images_sent(), [0]);
}
