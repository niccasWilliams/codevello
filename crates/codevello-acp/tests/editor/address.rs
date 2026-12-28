//! A credential goes only to the address it was given for.

use super::*;

const TEAM: &str = "active_profile = \"team\"\n[profiles.team]\n\
    base_url = \"https://ai.example.internal/v1\"\nmodel = \"small\"\n";

#[tokio::test]
async fn a_stored_credential_never_goes_to_another_address() {
    let mut editor = Editor::greeted([]).await;
    let headers = "[profiles.team.extra_headers]\nX-Team = \"old-header\"\n";
    editor.write_config("config", &format!("{TEAM}{headers}"));
    editor
        .secrets
        .set_secret("profile:team", "old-key-0123")
        .unwrap();
    let session = editor.session().await;
    let to = |url: &str, more: Value| {
        let mut connection = json!({ "name": "team", "baseUrl": url });
        let mut request = json!({});
        for (field, value) in more.as_object().unwrap() {
            let inside = field == "extraHeaders" || field == "authType";
            let target = if inside {
                &mut connection
            } else {
                &mut request
            };
            target[field.as_str()] = value.clone();
        }
        request["connection"] = connection;
        request
    };
    let elsewhere = [
        "http://ai.example.internal/v1",
        "https://ai.example.internal:8443/v1",
        "https://ai.example.org/v1",
    ];
    // (what else is sent, whether the key is asked for, headers that are)
    let cases = [
        (json!({}), true, json!(["X-Team"])),
        (json!({ "authType": "none" }), true, json!(["X-Team"])),
        (
            json!({ "apiKey": "new-key-0123" }),
            false,
            json!(["X-Team"]),
        ),
        (
            json!({ "removeKey": true, "extraHeaders": { "X-Team": null } }),
            false,
            json!(["X-Team"]),
        ),
        (json!({ "extraHeaders": {} }), true, json!([])),
    ];
    for method in ["connections/test", "connections/save"] {
        for url in elsewhere {
            for (more, key, names) in &cases {
                let refused = editor.own(method, to(url, more.clone())).await;
                let error = refused.outcome.unwrap_err();
                assert_eq!(error["data"]["reason"], "address_changed", "{more}");
                assert_eq!(error["data"]["apiKey"], *key, "{more}");
                assert_eq!(error["data"]["names"], *names, "{more}");
            }
        }
    }
    assert!(
        editor.provider.opened.lock().unwrap().is_empty(),
        "nothing was sent"
    );
    assert!(!editor.config_text().contains("example.org"));

    let same = to("https://ai.example.internal:443/v2", json!({}));
    assert_eq!(
        editor.own("connections/test", same).await.result()["ok"],
        true
    );
    let new = json!({ "apiKey": "new-key-0123", "extraHeaders": { "X-Team": "new-header" } });
    let new = to("https://ai.example.org/v1", new);
    editor.own("connections/test", new.clone()).await.result();
    editor.own("connections/save", new).await.result();
    editor.turn(&session, "hi").await.result();
    for (url, key, headers) in editor.provider.opened.lock().unwrap().iter() {
        let old = url.contains("ai.example.internal");
        let expected = if old { "old" } else { "new" };
        assert_eq!(
            key.as_deref(),
            Some(&*format!("{expected}-key-0123")),
            "{url}"
        );
        assert_eq!(headers, &[format!("{expected}-header")], "{url}");
    }
    let stored = |entry: &str| editor.secrets.get_secret(entry).unwrap();
    assert_eq!(stored("profile:team"), None, "removed with the old address");
    assert_eq!(stored("profile:team#2").as_deref(), Some("new-key-0123"));
    let written = editor.lines.join("\n");
    assert!(!written.contains("-key-0123") && !written.contains("-header\""));

    let without = json!({ "removeKey": true, "extraHeaders": {} });
    let saved = editor
        .own("connections/save", to("http://localhost:1/v1", without))
        .await;
    assert_eq!(named(saved.result(), "team")["hasKey"], false);
    let stored = |entry: &str| editor.secrets.get_secret(entry).unwrap();
    assert_eq!(
        (stored("profile:team"), stored("profile:team#2")),
        (None, None)
    );
}
