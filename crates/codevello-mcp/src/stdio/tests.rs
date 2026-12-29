use super::*;
#[cfg(unix)]
use serde_json::json;

fn dirs(root: &tempfile::TempDir) -> StdioDirs {
    let root = root.path().canonicalize().unwrap();
    StdioDirs {
        start: root.join("config"),
        workspace: root.join("workspace"),
    }
}

/// A shell script in the role of a server, with `timeout` for each exchange.
#[cfg(unix)]
fn script(source: &str, timeout: Duration) -> (tempfile::TempDir, StdioMcpClient) {
    let root = tempfile::tempdir().unwrap();
    let args = ["-c".to_owned(), source.to_owned()];
    let (env, redactor) = (BTreeMap::new(), SecretRedactor::new());
    let mut client = StdioMcpClient::spawn("sh", &args, &env, &dirs(&root), redactor).unwrap();
    client.timeout = timeout;
    (root, client)
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_server_gets_a_clean_environment_and_interleaved_output_is_skipped() {
    // The parent process (cargo test) has CARGO_PKG_NAME set; the child must not see it.
    let script = r#"read -r request
echo 'starting up'
echo '{"jsonrpc":"2.0","method":"notifications/message"}'
echo '{"jsonrpc":"2.0","id":1,"method":"roots/list"}'
printf '{"jsonrpc":"2.0","id":1,"result":{"leaked":"%s","extra":"%s","request":%s}}\n' \
  "$CARGO_PKG_NAME" "$EXTRA" "$request"
read -r request
echo '{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"unknown"}}'
"#;
    let env = BTreeMap::from([("EXTRA".to_owned(), "configured".to_owned())]);
    let args = ["-c".to_owned(), script.to_owned()];
    let root = tempfile::tempdir().unwrap();
    let client =
        StdioMcpClient::spawn("sh", &args, &env, &dirs(&root), SecretRedactor::new()).unwrap();

    let result = client
        .request("ping", json!({ "n": 1 }), &[])
        .await
        .unwrap();
    assert_eq!(result["leaked"], "");
    assert_eq!(result["extra"], "configured");
    assert_eq!(
        result["request"],
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "n": 1 } })
    );

    let err = client.request("nope", json!({}), &[]).await.unwrap_err();
    assert!(
        matches!(err, McpError::RpcError { code: -32601, .. }),
        "{err}"
    );
    let closed = client
        .request("after-exit", json!({}), &[])
        .await
        .unwrap_err();
    assert!(matches!(closed, McpError::Closed), "{closed}");
}

#[tokio::test]
async fn unknown_programs_fail_to_spawn_with_a_clear_error() {
    let root = tempfile::tempdir().unwrap();
    let spawned = StdioMcpClient::spawn(
        "definitely-not-an-installed-mcp-server",
        &[],
        &BTreeMap::new(),
        &dirs(&root),
        SecretRedactor::new(),
    );
    let Err(McpError::Start { program, .. }) = spawned else {
        panic!("spawn should fail");
    };
    assert_eq!(program, "definitely-not-an-installed-mcp-server");
}

/// As in an editor started from the desktop, whose search path knows nothing of nvm.
#[cfg(unix)]
#[tokio::test]
async fn a_launcher_of_a_version_manager_starts_with_the_programs_beside_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join(".nvm/versions/node/v22.4.0/bin");
    fs::create_dir_all(&bin).unwrap();
    let answer = r#"{"jsonrpc":"2.0","id":1,"result":{"node":"beside"}}"#;
    let node = format!("#!/bin/sh\nread -r request\necho '{answer}'\nread -r request\n");
    for (name, source) in [("npx", "#!/usr/bin/env node\n"), ("node", node.as_str())] {
        let draft = root.path().join(name);
        fs::write(&draft, source).unwrap();
        fs::set_permissions(&draft, fs::Permissions::from_mode(0o755)).unwrap();
        // By another process: one that a test beside this starts in the moment of writing holds
        // the file open too, and what is open for writing cannot be run.
        let mut copy = std::process::Command::new("cp");
        let copied = copy.arg("-p").arg(&draft).arg(&bin).status().unwrap();
        assert!(copied.success());
    }
    let home = root.path().to_str().unwrap().to_owned();
    let env = BTreeMap::from([
        ("HOME".to_owned(), home.clone()),
        ("NVM_DIR".to_owned(), format!("{home}/.nvm")),
        ("PATH".to_owned(), "${workspace}/bin:/nowhere".to_owned()),
    ]);
    let redactor = SecretRedactor::new();
    let client = StdioMcpClient::spawn("npx", &[], &env, &dirs(&root), redactor).unwrap();
    let result = client.request("ping", json!({}), &[]).await.unwrap();
    assert_eq!(result, json!({ "node": "beside" }));
}

#[test]
fn a_relative_start_directory_is_refused() {
    let dirs = StdioDirs {
        start: ".relative-config".into(),
        workspace: PathBuf::new(),
    };
    assert!(dirs.prepared_start().is_err());
    assert!(!dirs.start.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_server_starts_outside_the_workspace_and_learns_its_path_on_request() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs(&root);
    let script = r#"read -r request
printf '{"id":1,"result":["%s","%s","%s"]}\n' "$(cd "$1" && pwd -P)" "$2" "$SOURCES"
"#;
    let args = ["-c", script, "sh", ".", "--root=${workspace}"].map(str::to_owned);
    let env = BTreeMap::from([("SOURCES".to_owned(), "${workspace}/src".to_owned())]);
    let client = StdioMcpClient::spawn("sh", &args, &env, &dirs, SecretRedactor::new()).unwrap();

    let seen = client.request("ping", json!({}), &[]).await.unwrap();

    let (start, workspace) = (dirs.start.display(), dirs.workspace.display());
    let expected = [
        start.to_string(),
        format!("--root={workspace}"),
        format!("{workspace}/src"),
    ];
    assert_eq!(seen, json!(expected));
}

#[cfg(unix)]
#[tokio::test]
async fn chatter_does_not_extend_the_deadline_and_late_answers_are_skipped() {
    let source = r#"read -r request
for i in 1 2 3 4 5 6 7 8; do echo working; sleep 0.1; done
echo '{"id":1,"result":"late"}'
read -r request
echo '{"id":2,"result":"in time"}'
"#;
    let (_root, mut client) = script(source, Duration::from_millis(300));

    let err = client.request("slow", json!({}), &[]).await.unwrap_err();
    assert!(err.to_string().contains("timed out"), "{err}");

    client.timeout = RESPONSE_TIMEOUT;
    assert_eq!(
        client.request("next", json!({}), &[]).await.unwrap(),
        "in time"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_connection_cut_off_inside_a_message_is_not_used_again() {
    // Larger than a pipe's buffer, so a server that never reads blocks the write.
    let large = json!("x".repeat(1024 * 1024));
    let endless = r"read -r request; head -c 17000000 /dev/zero | tr '\0' x";
    // (server, request parameters, time limit, first error)
    let cases = [
        (
            "exec sleep 60",
            large,
            Duration::from_millis(300),
            "timed out",
        ),
        (endless, json!({}), RESPONSE_TIMEOUT, "more than 16 MiB"),
    ];
    for (source, params, limit, expected) in cases {
        let (_root, client) = script(source, limit);

        let first = client.request("first", params, &[]).await.unwrap_err();
        assert!(first.to_string().contains(expected), "{first}");
        let second = client.request("second", json!({}), &[]).await.unwrap_err();
        assert!(second.to_string().contains("broke off"), "{second}");
    }
}

/// Most servers are started by a launcher such as `npx`, and are its child.
#[cfg(unix)]
#[tokio::test]
async fn what_a_launcher_started_ends_with_the_client() {
    let source = r#"sleep 60 <&- >&- 2>&- &
read -r _
printf '{"jsonrpc":"2.0","id":1,"result":%s}\n' "$!"
wait
"#;
    let (_root, client) = script(source, RESPONSE_TIMEOUT);
    let child = client.request("ping", json!({}), &[]).await.unwrap();
    let alive = || {
        let child = child.to_string();
        let mut look = std::process::Command::new("ps");
        let state = look.args(["-o", "stat=", "-p", &child]).output().unwrap();
        let state = String::from_utf8(state.stdout).unwrap();
        !state.trim().is_empty() && !state.starts_with('Z')
    };
    assert!(alive());
    drop(client);
    let ended = async {
        while alive() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(10), ended).await;
    ended.expect("the server outlived the client");
}
