//! Which models a connection offers, found out by the program itself.

use super::*;

const TEAM: &str = "active_profile = \"team\"\n[profiles.team]\n\
    base_url = \"https://ai.example.internal/v1\"\nmodel = \"small\"\n\
    available_models = [\"mine\"]\n";

impl Editor {
    /// A user with a connection, whose program may ask it for its models.
    async fn curious(listing: Listing) -> Self {
        let editor = Self::start([]);
        editor.write_config("org", "");
        editor.write_config("config", TEAM);
        *editor.provider.listing.lock().unwrap() = listing;
        editor.with_every_capability().await
    }

    /// The next options the program sends on its own.
    async fn options(&mut self) -> Value {
        loop {
            let message = self.read().await;
            let update = &message["params"]["update"];
            if update["sessionUpdate"] == "config_option_update" {
                return update["configOptions"].clone();
            }
        }
    }

    async fn options_with(&mut self, model: &str) -> Value {
        loop {
            let options = self.options().await;
            if offered(&options).iter().any(|offered| offered == model) {
                return options;
            }
        }
    }

    fn times_listed(&self) -> usize {
        self.provider.listed.load(Ordering::SeqCst)
    }

    /// Makes the last answer of the endpoint older than the program accepts.
    fn age_models(&self) {
        let path = self.dir.path().join("config/models.json");
        let mut catalog: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        catalog["connections"]["team"]["checked_at"] = "2020-01-01T00:00:00Z".into();
        fs::write(path, catalog.to_string()).unwrap();
    }
}

fn group(options: &Value) -> &Value {
    let groups = options[1]["options"].as_array().unwrap();
    groups
        .iter()
        .find(|group| group["group"] == "team")
        .unwrap()
}

/// The models of the connection, each with `*` where it is new.
fn offered(options: &Value) -> Vec<String> {
    let models = group(options)["options"].as_array().unwrap().iter();
    let name = |model: &Value| {
        let mark = if model["_meta"]["codevello/model"]["isNew"] == true {
            "*"
        } else {
            ""
        };
        format!("{}{mark}", model["name"].as_str().unwrap())
    };
    models.map(name).collect()
}

fn list(options: &Value) -> &Value {
    &group(options)["_meta"]["codevello/modelList"]
}

#[tokio::test]
async fn models_appear_by_themselves_are_new_until_seen_and_go_without_a_word() {
    let mut editor = Editor::curious(Listing::Models(&["small", "large"])).await;
    let session = editor.session().await;
    let options = editor.options().await;
    assert_eq!(offered(&options), ["small", "mine", "large"]);
    assert_eq!(list(&options)["source"], "server");
    assert_eq!(list(&options)["status"], "listed");
    assert_eq!(list(&options)["checkedAt"], list(&options)["listedAt"]);
    let config = editor.config_text();
    assert_eq!(config, TEAM, "found, not chosen");

    editor.turn(&session, "hi").await.result();
    let again = editor.session().await;
    editor.turn(&again, "hi").await.result();
    assert_eq!(editor.times_listed(), 1, "it is not asked again so soon");

    *editor.provider.listing.lock().unwrap() = Listing::Models(&["next", "newer"]);
    editor.age_models();
    editor.prompt(&session, "hi").await;
    // Both chats hear it.
    for _ in 0..2 {
        let options = editor.options_with("next*").await;
        assert_eq!(offered(&options), ["small", "mine", "next*", "newer*"]);
        assert_eq!(options[1]["currentValue"], "team::small", "never switched");
    }
    assert_eq!(editor.times_listed(), 2);
}

#[tokio::test]
async fn a_new_model_loses_its_mark_when_it_was_seen_or_chosen() {
    let mut editor = Editor::curious(Listing::Models(&["small"])).await;
    let session = editor.session().await;
    editor.options().await;
    *editor.provider.listing.lock().unwrap() = Listing::Models(&["small", "a", "b"]);
    let refresh = json!({ "sessionId": session });
    let refreshed = editor.own("models/refresh", refresh.clone()).await;
    let options = &refreshed.result()["configOptions"];
    assert_eq!(offered(options), ["small", "mine", "a*", "b*"]);

    let seen = editor
        .own("models/seen", json!({ "models": ["team::a"] }))
        .await;
    let options = &seen.updates("config_option_update")[0]["configOptions"];
    assert_eq!(offered(options), ["small", "mine", "a", "b*"]);

    let choose = json!({ "sessionId": session, "configId": "model", "value": "team::b" });
    let chosen = editor.call("session/set_config_option", choose).await;
    let options = &chosen.result()["configOptions"];
    assert_eq!(offered(options), ["b", "mine", "small", "a"]);

    // Dropped by the endpoint while it is in use: the chat stays with it, also when reopened.
    *editor.provider.listing.lock().unwrap() = Listing::Models(&["small"]);
    let refreshed = editor.own("models/refresh", refresh).await;
    let options = &refreshed.result()["configOptions"];
    assert_eq!(offered(options), ["b", "mine", "small"]);
    editor.turn(&session, "hi").await.result();
    let text = editor.config_text().replace("\"b\"", "\"small\"");
    editor.write_config("config", &text);
    let dir = editor.dir.clone();
    editor.hang_up().await.unwrap();
    let mut later = Editor::beside(&dir, []).await;
    let reopened = later.reopen("session/resume", &session).await;
    let options = &reopened.result()["configOptions"];
    assert_eq!(options[1]["currentValue"], "team::b");
}

#[tokio::test]
async fn no_chat_waits_for_the_list_and_no_failure_disturbs_one() {
    let mut editor = Editor::curious(Listing::Hang).await;
    let session = editor.session().await;
    let answered = editor.turn(&session, "hi").await;
    assert_eq!(answered.result()["stopReason"], "end_turn");
    // Asked beside the chat, so on a busy machine the answer may be there before the question.
    let asked = async {
        while editor.times_listed() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(30), asked).await;
    waited.expect("the list is asked for");
    assert_eq!(editor.times_listed(), 1);
    let ended = std::time::Instant::now();
    editor.hang_up().await.unwrap();
    assert!(
        ended.elapsed() < Duration::from_secs(3),
        "nobody waits for it"
    );

    for (listing, status) in [(Listing::Refuse, "failed"), (Listing::None, "unsupported")] {
        let mut editor = Editor::curious(listing).await;
        let session = editor.session().await;
        let options = editor.options().await;
        assert_eq!(offered(&options), ["small", "mine"]);
        assert_eq!(list(&options)["status"], status);
        assert_eq!(list(&options)["source"], "configured");
        assert!(list(&options)["message"].is_string());
        let answered = editor.turn(&session, "hi").await;
        assert_eq!(answered.updates("session_notice"), Vec::<&Value>::new());
        assert_eq!(editor.times_listed(), 1, "{status}");
    }
}

#[tokio::test]
async fn several_windows_and_restarts_ask_once() {
    let mut first = Editor::curious(Listing::Models(&["small", "large"])).await;
    first.session().await;
    first.options().await;
    let dir = first.dir.clone();

    let mut second = Editor::beside(&dir, []).await;
    let params = json!({ "cwd": second.work(), "mcpServers": [] });
    let opened = second.call("session/new", params).await;
    let options = &opened.result()["configOptions"];
    assert_eq!(
        offered(options),
        ["small", "mine", "large"],
        "known at once"
    );
    let session = opened.result()["sessionId"].as_str().unwrap().to_owned();
    second.turn(&session, "hi").await.result();
    first.hang_up().await.unwrap();
    let mut restarted = Editor::beside(&dir, []).await;
    let session = restarted.session().await;
    restarted.turn(&session, "hi").await.result();
    assert_eq!((second.times_listed(), restarted.times_listed()), (0, 0));
}

#[tokio::test]
async fn discovery_can_be_switched_off_by_the_user_and_the_organisation() {
    let mut editor = Editor::curious(Listing::Models(&["small", "large"])).await;
    let off = json!({ "key": "discoverModels", "value": false });
    editor.own("settings/set", off).await.result();
    let session = editor.session().await;
    editor.turn(&session, "hi").await.result();
    assert_eq!(editor.times_listed(), 0);
    let refreshed = editor
        .own("models/refresh", json!({ "sessionId": session }))
        .await;
    let options = &refreshed.result()["configOptions"];
    assert_eq!(
        offered(options),
        ["small", "mine", "large"],
        "asked by the user"
    );

    editor.write_config("org", NO_DISCOVERY);
    let on = json!({ "key": "discoverModels", "value": true });
    let refused = editor.own("settings/set", on).await;
    assert_eq!(
        refused.outcome.unwrap_err()["data"]["reason"],
        "organization"
    );
}

#[tokio::test]
async fn azure_is_not_asked_and_says_what_to_enter() {
    let mut editor = Editor::curious(Listing::Models(&["base-model"])).await;
    let azure = TEAM.replace("base_url", "provider = \"azure_openai\"\nbase_url");
    editor.write_config("config", &azure);
    let session = editor.session().await;
    editor.turn(&session, "hi").await.result();
    let listed = editor.own("connections/list", json!({})).await;
    let team = named(listed.result(), "team");
    assert_eq!(team["modelList"]["status"], "deployments");
    let message = team["modelList"]["message"].as_str().unwrap();
    assert!(message.contains("deployment"), "{message}");
    assert_eq!(team["models"], json!(["mine"]));
    assert_eq!(editor.times_listed(), 0);
}

#[tokio::test]
async fn what_a_test_listed_is_not_written_down_as_the_users_own() {
    let mut editor = Editor::curious(Listing::Models(&["small", "large"])).await;
    let connection = json!({ "name": "team" });
    let tested = editor
        .own("connections/test", json!({ "connection": connection }))
        .await;
    assert_eq!(tested.result()["modelList"]["status"], "listed");
    let models = json!(["small", "large", "typed"]);
    let save = json!({ "connection": connection, "models": models });
    let saved = editor.own("connections/save", save).await;
    let team = named(saved.result(), "team");
    assert_eq!(team["models"], json!(["mine", "typed"]));
    let ids = team["modelDetails"].as_array().unwrap().iter();
    let ids: Vec<_> = ids.map(|model| model["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["small", "mine", "typed", "large"]);
    assert!(!editor.config_text().contains("large"));
}

#[tokio::test]
async fn models_the_user_entered_can_be_removed_but_not_the_one_in_use() {
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", TEAM);
    let session = editor.session().await;
    let save = |connection: Value| json!({ "sessionId": session, "connection": connection });
    let entered = json!({ "name": "team", "models": ["mine", " typed ", "", "typed"] });
    let saved = editor.own("connections/save", save(entered)).await;
    let team = named(saved.result(), "team");
    assert_eq!(team["models"], json!(["mine", "typed", "small"]));

    let left = json!({ "name": "team", "models": ["typed"] });
    let saved = editor.own("connections/save", save(left)).await;
    let team = named(saved.result(), "team");
    assert_eq!(team["models"], json!(["typed", "small"]), "one is in use");
    let options = &saved.updates("config_option_update")[0]["configOptions"];
    assert_eq!(offered(options), ["small", "typed"]);
    assert!(!editor.config_text().contains("mine"));

    let other = json!({ "name": "team", "maxTokens": 4096 });
    let saved = editor.own("connections/save", save(other)).await;
    let team = named(saved.result(), "team");
    assert_eq!(team["models"], json!(["typed", "small"]), "left out, kept");
    let broken = json!({ "name": "team", "models": ["a\nb"] });
    let refused = editor.own("connections/save", save(broken)).await;
    assert_eq!(refused.error_code(), -32602);
}
