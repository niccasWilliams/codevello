//! MCP servers managed from the editor, with a small MCP server on this machine.

use super::*;
use codevello_mcp::secret_account;
use std::collections::BTreeMap;
use std::time::Instant;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};

const KEY: &str = "hush-hush-value-1";

/// A remote MCP server with a tool that reads and one that writes.
struct Remote {
    url: String,
    /// The `Authorization` header of each request, empty where there was none.
    seen: Arc<Mutex<Vec<String>>>,
    /// Lets nobody in for as long as it is set.
    shut: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Remote {
    /// Lets in whoever sends `Authorization: <accepted>`, or everybody without it.
    async fn start(accepted: Option<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, shut) = (seen.clone(), Arc::new(AtomicBool::new(false)));
        let is_shut = shut.clone();
        let task = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let accepted = if is_shut.load(Ordering::SeqCst) {
                    Some("nobody")
                } else {
                    accepted
                };
                tokio::spawn(answer_http(stream, accepted, log.clone()));
            }
        });
        Self {
            url: format!("{origin}/mcp"),
            seen,
            shut,
            task,
        }
    }

    fn token_url(&self) -> String {
        self.url.replace("/mcp", "/token")
    }
}

async fn answer_http(
    mut stream: TcpStream,
    accepted: Option<&'static str>,
    log: Arc<Mutex<Vec<String>>>,
) {
    let mut read = Vec::new();
    let (head, body) = loop {
        let mut chunk = [0; 4096];
        let Ok(count @ 1..) = stream.read(&mut chunk).await else {
            return;
        };
        read.extend_from_slice(&chunk[..count]);
        let text = String::from_utf8_lossy(&read).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        if body.len() >= header(head, "content-length").parse().unwrap_or(0) {
            break (head.to_owned(), body.to_owned());
        }
    };
    let (status, answer) = if head.starts_with("POST /token") {
        let tokens = json!({ "access_token": "granted", "token_type": "Bearer" });
        ("200 OK", tokens.to_string())
    } else {
        let sent = header(&head, "authorization");
        log.lock().unwrap().push(sent.clone());
        if accepted.is_some_and(|accepted| accepted != sent) {
            ("401 Unauthorized", String::new())
        } else {
            answer_mcp(&serde_json::from_str(&body).unwrap_or_default())
        }
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

fn header(head: &str, name: &str) -> String {
    let mut lines = head.lines().filter_map(|line| line.split_once(':'));
    let found = lines.find(|(found, _)| found.eq_ignore_ascii_case(name));
    found.map_or_else(String::new, |(_, value)| value.trim().to_owned())
}

fn answer_mcp(request: &Value) -> (&'static str, String) {
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({ "protocolVersion": "2025-06-18", "capabilities": {} }),
        "tools/list" => json!({ "tools": [
            { "name": "find", "description": "Finds pages" },
            { "name": "drop", "annotations": { "destructiveHint": true } },
        ] }),
        "tools/call" => json!({ "content": [{ "type": "text", "text": "done there" }] }),
        method if method.starts_with("notifications/") => return ("202 Accepted", String::new()),
        _ => {
            let error = json!({ "code": -32601, "message": "unknown" });
            let answer = json!({ "jsonrpc": "2.0", "id": request["id"], "error": error });
            return ("200 OK", answer.to_string());
        }
    };
    let answer = json!({ "jsonrpc": "2.0", "id": request["id"], "result": result });
    ("200 OK", answer.to_string())
}

impl Editor {
    pub(super) async fn own(&mut self, method: &str, params: Value) -> Finished {
        self.call(&format!("_codevello/{method}"), params).await
    }

    /// Reads until a notification `method` satisfies `wanted`, starting with those that came
    /// already, and returns its parameters.
    async fn await_told(&mut self, method: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let method = format!("_codevello/{method}");
        loop {
            let mut told = std::mem::take(&mut self.told).into_iter();
            let found = told.find(|m| m["method"] == method.as_str() && wanted(&m["params"]));
            if let Some(found) = found {
                self.told = told.collect();
                return found["params"].clone();
            }
            let message = self.read().await;
            self.keep_own(&message);
        }
    }

    pub(super) async fn await_state(&mut self, name: &str, state: &str) -> Value {
        let wanted = |params: &Value| params["name"] == name && params["server"]["state"] == state;
        self.await_told("mcp/changed", wanted).await["server"].clone()
    }

    async fn servers(&mut self, session: &str) -> Vec<Value> {
        let listed = self.own("mcp/list", json!({ "sessionId": session })).await;
        listed.result()["servers"].as_array().unwrap().clone()
    }

    pub(super) fn config_file(&self) -> PathBuf {
        self.dir.path().join("config/config.toml")
    }

    pub(super) fn config_text(&self) -> String {
        fs::read_to_string(self.config_file()).unwrap_or_default()
    }

    pub(super) fn write_config(&self, name: &str, text: &str) {
        let dir = self.dir.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), text).unwrap();
    }

    fn secret(&self, server: &str, name: &str) -> Option<String> {
        self.secrets
            .get_secret(&secret_account(server, name))
            .unwrap()
    }
}

fn remote_draft(url: &str) -> Value {
    json!({
        "name": "docs", "transport": "http", "url": url, "readOnly": true,
        "headers": [
            { "name": "Authorization", "value": format!("Bearer {KEY}") },
            { "name": "X-Team", "value": "web" },
        ],
    })
}

const ACCEPTED: &str = "Bearer hush-hush-value-1";

#[tokio::test]
async fn a_remote_server_is_added_changed_and_removed_without_its_key_ever_coming_back() {
    let remote = Remote::start(Some(ACCEPTED)).await;
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", "# mine\nfuture = 1\n");
    let session = editor.session().await;

    let draft = remote_draft(&remote.url);
    let saved = editor
        .own("mcp/save", json!({ "sessionId": session, "server": draft }))
        .await;
    assert_eq!(saved.result()["saved"], true, "{}", saved.result());
    let shown = editor.await_state("docs", "connected").await;

    let text = editor.config_text();
    assert!(text.starts_with("# mine\nfuture = 1\n"), "{text}");
    assert!(text.contains("${secret:Authorization}"), "{text}");
    assert!(!text.contains(KEY));
    assert_eq!(
        editor.secret("docs", "Authorization").as_deref(),
        Some(ACCEPTED)
    );
    assert_eq!(
        shown["headers"],
        json!([
            { "name": "Authorization", "value": null, "secret": true, "stored": true },
            { "name": "X-Team", "value": "web", "secret": false },
        ])
    );
    let tools = shown["tools"].as_array().unwrap().iter();
    let tools: Vec<_> = tools
        .map(|t| (t["name"].as_str(), t["access"].as_str()))
        .collect();
    assert_eq!(
        tools,
        [(Some("drop"), Some("write")), (Some("find"), Some("read"))]
    );
    assert!(shown["toolTokens"].as_u64().unwrap() > 10);
    assert_eq!(remote.seen.lock().unwrap().last().unwrap(), ACCEPTED);

    // Renamed, with the key left alone.
    let mut draft = draft;
    draft["name"] = "handbook".into();
    draft["headers"][0] = json!({ "name": "Authorization" });
    let request = json!({
        "sessionId": session, "server": draft, "originalName": "docs",
        "revision": shown["revision"],
    });
    let renamed = editor.own("mcp/save", request.clone()).await;
    assert_eq!(renamed.result()["saved"], true, "{}", renamed.result());
    editor.await_state("handbook", "connected").await;
    assert_eq!(editor.secret("docs", "Authorization"), None);
    assert_eq!(
        editor.secret("handbook", "Authorization").as_deref(),
        Some(ACCEPTED)
    );
    let names: Vec<_> = editor.servers(&session).await;
    assert_eq!(names.len(), 1);

    // The stored key is not sent to another address without being entered again.
    draft["url"] = "https://elsewhere.example/mcp".into();
    let request = json!({ "server": draft, "originalName": "handbook" });
    let moved = editor.own("mcp/save", request).await;
    let error = moved.outcome.unwrap_err();
    assert_eq!(error["data"]["reason"], "address_changed");
    assert_eq!(error["data"]["names"], json!(["Authorization"]));

    let deleted = editor
        .own(
            "mcp/delete",
            json!({ "sessionId": session, "name": "handbook" }),
        )
        .await;
    assert!(deleted.outcome.is_ok());
    assert_eq!(editor.secret("handbook", "Authorization"), None);
    assert_eq!(editor.servers(&session).await, [] as [Value; 0]);
    assert_eq!(editor.config_text(), "# mine\nfuture = 1\n");
    let sent = editor.lines.join("\n");
    assert!(!sent.contains(KEY), "{sent}");
}

#[tokio::test]
async fn a_chat_opens_at_once_beside_a_server_that_never_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let mut editor = Editor::greeted([]).await;
    editor.write_config(
        "config",
        &format!(
            "[mcp_servers.slow]\ntype = \"streamable_http\"\nurl = \"{url}\"\n\
             [mcp_servers.broken]\ntype = \"stdio\"\ncommand = \"no-such-mcp-program\"\n\
             [mcp_servers.off]\nenabled = false\ntype = \"stdio\"\ncommand = \"unused\"\n"
        ),
    );

    let started = Instant::now();
    let session = editor.session().await;
    assert!(started.elapsed() < Duration::from_secs(5));

    let broken = editor.await_state("broken", "error").await;
    assert_eq!(broken["problem"]["code"], "programNotFound");
    assert_eq!(broken["problem"]["action"], "edit");
    assert!(broken["problem"]["nextStep"].as_str().unwrap().len() > 10);
    let servers = editor.servers(&session).await;
    let states: BTreeMap<_, _> = servers
        .iter()
        .map(|server| {
            (
                server["name"].as_str().unwrap(),
                server["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        BTreeMap::from([
            ("broken", "error"),
            ("off", "disabled"),
            ("slow", "starting")
        ])
    );

    // Switching it off ends the attempt, and the next turn does not wait for it.
    let off = json!({ "sessionId": session, "name": "slow", "enabled": false });
    let off = editor.own("mcp/set_enabled", off).await;
    assert_eq!(off.result()["server"]["state"], "disabled");
    let turn = editor.turn(&session, "hi").await;
    assert_eq!(turn.result()["stopReason"], "end_turn");
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[tokio::test]
async fn a_program_is_started_only_after_the_user_saw_all_of_it() {
    let mut editor = Editor::greeted([]).await;
    let session = editor.session().await;
    let server = json!({
        "name": "local", "transport": "stdio", "command": "no-such-mcp-program",
        "args": ["--root", "${workspace}", "--api-key", KEY],
        "env": [{ "name": "MODE", "value": "fast" }, { "name": "DB_PASSWORD", "value": KEY }],
    });
    let request = json!({ "sessionId": session, "server": server });

    let asked = editor.own("mcp/save", request.clone()).await;
    let tested = editor.own("mcp/test", request.clone()).await;

    let launch = json!({
        "command": "no-such-mcp-program",
        "args": ["--root", "${workspace}", "--api-key", "${secret:api-key}"],
        "env": { "MODE": "fast", "DB_PASSWORD": "${secret:DB_PASSWORD}" },
    });
    for answer in [&asked, &tested] {
        assert_eq!(answer.result()["confirm"]["launch"], launch);
        assert_eq!(answer.result()["confirm"]["program"], Value::Null);
    }
    assert_eq!(asked.result()["saved"], false);
    assert_eq!(editor.config_text(), "");
    assert_eq!(editor.secret("local", "api-key"), None);

    // What was confirmed is not what is to be started.
    let mut other = request.clone();
    other["confirmed"] = launch.clone();
    other["server"]["args"][1] = "/".into();
    let other = editor.own("mcp/save", other).await;
    assert_eq!(other.result()["saved"], false);

    let mut agreed = request;
    agreed["confirmed"] = launch;
    let tested = editor.own("mcp/test", agreed.clone()).await;
    assert_eq!(tested.result()["ok"], false);
    assert_eq!(tested.result()["problem"]["code"], "programNotFound");
    assert_eq!(editor.config_text(), "", "a test saves nothing");
    assert_eq!(editor.secret("local", "api-key"), None);
    let saved = editor.own("mcp/save", agreed).await;
    assert_eq!(saved.result()["saved"], true);
    assert_eq!(editor.secret("local", "api-key").as_deref(), Some(KEY));
    editor.await_state("local", "error").await;
    assert!(!editor.config_text().contains(KEY));
    assert!(!editor.lines.join("\n").contains(KEY));
}

#[tokio::test]
async fn a_test_connects_with_what_was_typed_and_keeps_none_of_it() {
    let remote = Remote::start(Some(ACCEPTED)).await;
    let mut editor = Editor::greeted([]).await;

    let good = json!({ "server": remote_draft(&remote.url) });
    let good = editor.own("mcp/test", good).await;
    let mut wrong = remote_draft(&remote.url);
    wrong["headers"][0]["value"] = "Bearer wrong-value-22".into();
    let wrong = editor.own("mcp/test", json!({ "server": wrong })).await;

    assert_eq!(good.result()["ok"], true, "{}", good.result());
    assert_eq!(good.result()["tools"].as_array().unwrap().len(), 2);
    assert_eq!(wrong.result()["ok"], false);
    assert_eq!(wrong.result()["state"], "signInRequired");
    assert_eq!(wrong.result()["problem"]["action"], "edit");
    assert_eq!(editor.config_text(), "");
    assert_eq!(editor.secret("docs", "Authorization"), None);
    let sent = editor.lines.join("\n");
    assert!(!sent.contains(KEY) && !sent.contains("wrong-value-22"));
}

#[tokio::test]
async fn a_pasted_configuration_is_previewed_and_saved_on_request() {
    let remote = Remote::start(None).await;
    let mut editor = Editor::greeted([]).await;
    editor.write_config(
        "config",
        "[mcp_servers.taken]\ntype = \"stdio\"\ncommand = \"unused\"\nenabled = false\n",
    );
    let before = editor.config_text();
    let session = editor.session().await;
    let text = json!({ "mcpServers": {
        "web": { "url": remote.url, "headers": { "X-Api-Key": KEY } },
        "asks": { "url": remote.url, "headers": { "X-Token": "${input:tok}" } },
        "local": { "command": "no-such-mcp-program", "args": ["-y"], "env": { "A_TOKEN": KEY } },
        "taken": { "command": "other" },
        "old": { "type": "sse", "url": "https://mcp.example/sse" },
    } })
    .to_string();

    let preview = editor
        .own("mcp/preview_import", json!({ "text": text }))
        .await;
    let preview = preview.result()["servers"].as_array().unwrap().clone();
    let of = |name: &str| {
        preview
            .iter()
            .find(|server| server["name"] == name)
            .unwrap()
    };
    let statuses = ["web", "asks", "local", "taken", "old"].map(|name| of(name)["status"].clone());
    assert_eq!(
        statuses,
        ["ready", "needsValues", "ready", "exists", "unsupported"]
    );
    assert_eq!(of("web")["toCredentialStore"], json!(["X-Api-Key"]));
    assert_eq!(of("asks")["missing"][0]["name"], "tok");
    assert_eq!(editor.config_text(), before, "a preview saves nothing");
    let confirm = of("local")["confirm"]["launch"].clone();
    assert_eq!(confirm["env"]["A_TOKEN"], "${secret:A_TOKEN}");

    let chosen = json!([
        { "name": "web" },
        { "name": "asks", "as": "asked", "values": { "tok": "entered-value-9" } },
        { "name": "local", "confirmed": confirm, "enabled": false },
        { "name": "taken" },
        { "name": "old" },
    ]);
    let request = json!({ "sessionId": session, "text": text, "servers": chosen });
    let saved = editor.own("mcp/save_import", request).await;
    let results = saved.result()["results"].as_array().unwrap();
    let outcomes: Vec<_> = results
        .iter()
        .map(|result| result["saved"] == true)
        .collect();
    assert_eq!(outcomes, [true, true, true, false, false], "{results:?}");
    assert_eq!(results[3]["error"]["reason"], "name_taken");

    editor.await_state("asked", "connected").await;
    assert_eq!(editor.secret("web", "X-Api-Key").as_deref(), Some(KEY));
    assert_eq!(
        editor.secret("asked", "tok").as_deref(),
        Some("entered-value-9")
    );
    let config = editor.config_text();
    for secret in [KEY, "entered-value-9"] {
        assert!(!config.contains(secret));
        assert!(!editor.lines.join("\n").contains(secret));
    }
}

#[tokio::test]
async fn servers_of_the_organisation_can_only_be_switched_off() {
    let mut editor = Editor::greeted([]).await;
    drop(editor.to_agent.take());
    editor.write_config(
        "org",
        "[mcp_servers.wiki]\ntype = \"stdio\"\ncommand = \"no-such-mcp-program\"\n\
         [mcp_servers.closed]\ntype = \"stdio\"\ncommand = \"unused\"\nenabled = false\n",
    );
    let mut editor = Editor::beside(&editor.dir, []).await;
    let session = editor.session().await;

    let servers = editor.servers(&session).await;
    let wiki = servers.iter().find(|s| s["name"] == "wiki").unwrap();
    assert_eq!(wiki["source"], "organization");
    assert_eq!(wiki["editable"], false);
    assert_eq!(wiki["canToggle"], true);
    let draft = json!({ "name": "wiki", "transport": "stdio", "command": "mine" });
    let refused = [
        (
            "mcp/save",
            json!({ "server": draft, "originalName": "wiki" }),
        ),
        ("mcp/delete", json!({ "name": "wiki" })),
        (
            "mcp/set_enabled",
            json!({ "name": "closed", "enabled": true }),
        ),
    ];
    for (method, request) in refused {
        let error = editor.own(method, request).await.outcome.unwrap_err();
        assert_eq!(error["data"]["reason"], "organization", "{method}");
    }
    let taken = editor.own("mcp/save", json!({ "server": draft })).await;
    assert_eq!(taken.outcome.unwrap_err()["data"]["reason"], "name_taken");

    let off = json!({ "sessionId": session, "name": "wiki", "enabled": false });
    let off = editor.own("mcp/set_enabled", off).await;
    assert_eq!(off.result()["server"]["state"], "disabled");
    let written: String = editor.config_text().split_whitespace().collect();
    assert_eq!(written, "[mcp_servers.wiki]enabled=false");
}

#[tokio::test]
async fn a_change_made_in_another_window_is_not_overwritten() {
    let mut editor = Editor::greeted([]).await;
    let server = "type = \"stdio\"\ncommand = \"unused\"\nenabled = false\n";
    editor.write_config("config", &format!("[mcp_servers.a]\n{server}"));
    let listed = editor.own("mcp/list", json!({})).await;
    let shown = listed.result()["servers"][0].clone();
    editor.write_config(
        "config",
        &format!("[mcp_servers.a]\n{server}description = \"theirs\"\n[mcp_servers.b]\n{server}"),
    );

    let draft = json!({
        "name": "a", "transport": "stdio", "command": "unused", "enabled": false,
        "description": "ours",
    });
    let mut request =
        json!({ "server": draft, "originalName": "a", "revision": shown["revision"] });
    let stale = editor.own("mcp/save", request.clone()).await;
    assert_eq!(
        stale.outcome.unwrap_err()["data"]["reason"],
        "changed_elsewhere"
    );
    assert!(editor.config_text().contains("theirs"));

    let listed = editor.own("mcp/list", json!({})).await;
    request["revision"] = listed.result()["servers"][0]["revision"].clone();
    let saved = editor.own("mcp/save", request).await;
    assert_eq!(saved.result()["saved"], true);
    let config = editor.config_text();
    assert!(
        config.contains("ours") && config.contains("[mcp_servers.b]"),
        "{config}"
    );
}

impl Editor {
    /// Reads until all of `requests` are answered and `docs` was told to be in `state`, and
    /// returns what was last said of `docs`, by a notification or by a list. While `release`
    /// holds something back, it is let go once nothing more comes.
    async fn last_word(
        &mut self,
        mut requests: Vec<i64>,
        state: &str,
        release: std::sync::mpsc::Sender<()>,
    ) -> String {
        let (mut release, mut last, mut came) = (Some(release), String::new(), false);
        while !(requests.is_empty() && came) {
            let quiet = Duration::from_millis(300);
            let message = if release.is_none() {
                self.read().await
            } else if let Ok(message) = tokio::time::timeout(quiet, self.read()).await {
                message
            } else {
                release = None;
                continue;
            };
            if message.get("method").is_none() {
                requests.retain(|id| message["id"] != *id);
            }
            let said = match message["method"].as_str() {
                Some("_codevello/mcp/changed") => &message["params"]["server"]["state"],
                _ => &message["result"]["servers"][0]["state"],
            };
            if let Some(said) = said.as_str() {
                said.clone_into(&mut last);
                came |= last == state;
            }
        }
        last
    }

    /// A chat with the server `docs` connected, which has a stored key.
    async fn with_docs(
        replies: impl IntoIterator<Item = Reply>,
        remote: &Remote,
    ) -> (Self, String) {
        let mut editor = Self::greeted(replies).await;
        let session = editor.session().await;
        let request = json!({ "sessionId": session, "server": remote_draft(&remote.url) });
        editor.own("mcp/save", request).await;
        editor.await_state("docs", "connected").await;
        (editor, session)
    }
}

#[tokio::test]
async fn what_is_told_last_of_a_server_is_how_it_is() {
    let remote = Remote::start(Some(ACCEPTED)).await;
    let find = call("mcp__docs__find", json!({}));
    let (mut editor, session) = Editor::with_docs([find], &remote).await;

    // A call finds the server shut. While that is on its way to the editor, it connects again.
    let (told, release) = editor.secrets.hold(secret_account("docs", "Authorization"));
    remote.shut.store(true, Ordering::SeqCst);
    let turn = editor.prompt(&session, "find it").await;
    told.await.unwrap();
    remote.shut.store(false, Ordering::SeqCst);
    let at = json!({ "sessionId": session, "name": "docs" });
    let again = editor.request("_codevello/mcp/reconnect", at).await;

    let last = editor.last_word(vec![turn, again], "connected", release);
    assert_eq!(last.await, "connected");
}

#[tokio::test]
async fn a_list_of_servers_never_comes_after_news_it_does_not_have() {
    let remote = Remote::start(Some(ACCEPTED)).await;
    let (mut editor, session) = Editor::with_docs([], &remote).await;

    let (looked, release) = editor.secrets.hold(secret_account("docs", "Authorization"));
    let at = json!({ "sessionId": session });
    let listed = editor.request("_codevello/mcp/list", at).await;
    looked.await.unwrap();
    let off = json!({ "sessionId": session, "name": "docs", "enabled": false });
    let off = editor.request("_codevello/mcp/set_enabled", off).await;

    let last = editor.last_word(vec![listed, off], "disabled", release);
    assert_eq!(last.await, "disabled");
}

#[tokio::test]
async fn an_approval_for_the_session_ends_with_the_server_it_was_given_for() {
    let (first, second) = (Remote::start(None).await, Remote::start(None).await);
    let drop_page = || call("mcp__docs__drop", json!({}));
    let mut editor = Editor::greeted([drop_page(), drop_page()]).await;
    let config =
        |url: &str| format!("[mcp_servers.docs]\ntype = \"streamable_http\"\nurl = \"{url}\"\n");
    editor.write_config("config", &config(&first.url));
    let session = editor.session().await;
    editor.await_state("docs", "connected").await;

    // While the question is open, the name goes to another server.
    editor.answer = None;
    let turn = editor.prompt(&session, "drop it").await;
    let asked = loop {
        let message = editor.read().await;
        if message["method"] == "session/request_permission" {
            break message;
        }
    };
    let server = json!({ "name": "docs", "transport": "http", "url": second.url });
    let request = json!({ "sessionId": session, "server": server, "originalName": "docs" });
    let saved = editor.own("mcp/save", request).await;
    assert_eq!(saved.result()["saved"], true);
    editor.await_state("docs", "connected").await;
    let calls_before = second.seen.lock().unwrap().len();
    let for_session = json!({ "outcome": { "outcome": "selected", "optionId": "allow-session" } });
    let options = asked["params"]["options"].as_array().unwrap();
    assert!(
        options
            .iter()
            .any(|option| option["optionId"] == "allow-session"),
        "{options:?}"
    );
    editor
        .send(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": for_session }))
        .await;
    editor.answer = Some(deny);
    let finished = editor.finish(turn).await;

    assert_eq!(finished.asked.len(), 1, "the second call asks again");
    assert_eq!(second.seen.lock().unwrap().len(), calls_before);
}

fn oauth_server(remote: &Remote) -> String {
    format!(
        "[mcp_servers.docs]\ntype = \"streamable_http\"\nurl = \"{}\"\n\
         [mcp_servers.docs.oauth]\nclient_id = \"editor\"\n\
         authorization_url = \"https://login.example/authorize\"\ntoken_url = \"{}\"\n",
        remote.url,
        remote.token_url()
    )
}

#[tokio::test]
async fn signing_in_leads_through_the_browser_the_editor_opens() {
    let remote = Remote::start(Some("Bearer granted")).await;
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", &oauth_server(&remote));
    let session = editor.session().await;
    let shown = editor.await_state("docs", "signInRequired").await;
    assert_eq!(shown["problem"]["action"], "signIn");
    assert_eq!(shown["signedIn"], false);

    let begun = editor.own("mcp/login", json!({ "name": "docs" })).await;
    let page = begun.result()["authorizationUrl"].as_str().unwrap();
    assert!(
        page.starts_with("https://login.example/authorize?"),
        "{page}"
    );
    let page = url::Url::parse(page).unwrap();
    let query: BTreeMap<String, String> = page.query_pairs().into_owned().collect();
    let port = begun.result()["callbackPort"].as_u64().unwrap();
    assert!(query["redirect_uri"].contains(&port.to_string()));

    // What the browser does once the user has signed in.
    let mut back = url::Url::parse(&query["redirect_uri"]).unwrap();
    back.query_pairs_mut()
        .append_pair("code", "one-time")
        .append_pair("state", &query["state"]);
    let host = format!("{}:{port}", back.host_str().unwrap());
    let mut browser = TcpStream::connect(&host).await.unwrap();
    let path = &back[url::Position::BeforePath..];
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    browser.write_all(request.as_bytes()).await.unwrap();

    let ended = editor.await_told("mcp/login_finished", |_| true).await;
    assert_eq!(
        ended,
        json!({ "name": "docs", "outcome": "signedIn", "message": null })
    );
    let shown = editor.await_state("docs", "connected").await;
    assert_eq!(shown["signedIn"], true);

    let out = json!({ "sessionId": session, "name": "docs" });
    assert!(editor.own("mcp/logout", out).await.outcome.is_ok());
    let shown = editor.await_state("docs", "signInRequired").await;
    assert_eq!(shown["signedIn"], false);
    assert!(!editor.lines.join("\n").contains("granted"));
}

#[tokio::test]
async fn a_sign_in_can_be_cancelled() {
    let remote = Remote::start(Some("Bearer granted")).await;
    let mut editor = Editor::greeted([]).await;
    editor.write_config("config", &oauth_server(&remote));

    let begun = editor.own("mcp/login", json!({ "name": "docs" })).await;
    let port = begun.result()["callbackPort"].as_u64().unwrap();
    let cancelled = editor
        .own("mcp/cancel_login", json!({ "name": "docs" }))
        .await;

    assert_eq!(cancelled.result()["cancelled"], true);
    let ended = editor.await_told("mcp/login_finished", |_| true).await;
    assert_eq!(ended["outcome"], "cancelled");
    let gone = TcpStream::connect(format!("127.0.0.1:{port}")).await;
    assert!(gone.is_err(), "nobody listens any more");
    let again = editor
        .own("mcp/cancel_login", json!({ "name": "docs" }))
        .await;
    assert_eq!(again.result()["cancelled"], false);
}
