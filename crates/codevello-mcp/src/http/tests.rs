use super::*;
use crate::testing::{json_reply, reply, serve};
use codevello_auth::{Grant, MemorySecretStore};
use codevello_core::UtcTime;
use std::time::Duration;
use tokio::net::TcpListener;

fn client(url: &str, oauth: bool, store: &MemorySecretStore) -> StreamableHttpMcpClient {
    let headers = BTreeMap::from([("x-team".to_owned(), "platform".to_owned())]);
    let config = OAuthConfig {
        client_id: "client-1".into(),
        ..OAuthConfig::default()
    };
    let server = HttpServer {
        url,
        headers: &headers,
        oauth: oauth.then_some(&config),
        allow_insecure_http: false,
    };
    let store = Arc::new(store.clone());
    StreamableHttpMcpClient::new("docs".into(), server, store, SecretRedactor::new()).unwrap()
}

/// Tokens issued for the server at `url`.
fn token(url: &str, access_token: &str) -> OAuthTokenBundle {
    OAuthTokenBundle {
        access_token: access_token.into(),
        token_type: "Bearer".into(),
        expires_at: Some(UtcTime::in_seconds(3600)),
        grant: Grant {
            mcp_url: url.into(),
            client_id: "client-1".into(),
            ..Grant::default()
        },
        ..OAuthTokenBundle::default()
    }
}

fn store_expired_token(
    store: &MemorySecretStore,
    url: &str,
    refresh: Option<&str>,
    token_url: &str,
) {
    let mut expired = token(url, "expired");
    expired.refresh_token = refresh.map(str::to_owned);
    expired.expires_at = Some(UtcTime::now());
    expired.grant.token_url = token_url.to_owned();
    expired.save_to_store(store, "docs").unwrap();
}

#[tokio::test]
async fn the_session_is_repeated_until_a_reset_with_token_and_configured_headers() {
    let ok = |headers| json_reply(headers, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
    let (url, requests) = serve(vec![
        ok("Mcp-Session-Id: session-1\r\n"),
        reply("202 Accepted", "", ""),
        reply("202 Accepted", "", ""),
    ])
    .await;
    let store = MemorySecretStore::default();
    token(&url, "access-token-1")
        .save_to_store(&store, "docs")
        .unwrap();
    let client = client(&url, true, &store);
    let extra = [("mcp-method".to_owned(), "a".to_owned())];

    client.request("a", json!({}), &extra).await.unwrap();
    client.notify("b", &[]).await.unwrap();
    client.reset().await.unwrap();
    client.notify("c", &[]).await.unwrap();

    let requests = requests.await.unwrap();
    let requests: Vec<String> = requests.iter().map(|r| r.to_ascii_lowercase()).collect();
    let session = |request: &String| request.contains("mcp-session-id: session-1");
    let sessions: Vec<bool> = requests.iter().map(session).collect();
    assert_eq!(sessions, [false, true, false]);
    assert!(requests[0].contains("mcp-method: a"));
    for request in &requests {
        assert!(request.contains("authorization: bearer access-token-1"));
        assert!(request.contains("x-team: platform"));
    }
}

#[tokio::test]
async fn event_stream_replies_are_read_across_chunks_and_past_other_messages() {
    let events = [
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":9,\"result\":{}}\n\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"found\":\"y",
        "es\"}}\n\n",
    ];
    let (url, _requests) = serve(vec![events.map(str::to_owned).to_vec()]).await;
    let client = client(&url, false, &MemorySecretStore::default());

    let result = client.request("ping", json!({}), &[]).await.unwrap();

    assert_eq!(result, json!({ "found": "yes" }));
}

#[tokio::test]
async fn http_failures_map_to_the_right_error() {
    // Joined here so the source holds no string that reads like a real key.
    let made_up_key = ["sk-", "proj-", "1234567890", "abcdef1234"].concat();
    let leaky = json!({ "code": -32000, "message": format!("denied for {made_up_key}") });
    let rpc_error = json!({ "jsonrpc": "2.0", "id": 1, "error": leaky }).to_string();
    // (reply, resulting error)
    let cases = [
        (
            reply("401 Unauthorized", "", ""),
            "MCP server 'docs' requires sign-in: the server answered HTTP 401 Unauthorized",
        ),
        (
            reply("500 Internal Server Error", "", "stack trace"),
            "MCP connection failed: HTTP 500 Internal Server Error",
        ),
        (
            json_reply("", "<html>"),
            "MCP protocol error: the reply is not a JSON-RPC response",
        ),
        (
            json_reply("", &rpc_error),
            "MCP tool error (-32000): denied for [REDACTED]",
        ),
    ];
    for (reply, expected) in cases {
        let (url, _requests) = serve(vec![reply]).await;
        let client = client(&url, false, &MemorySecretStore::default());
        let err = client
            .request("tools/list", json!({}), &[])
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), expected);
    }
}

#[tokio::test]
async fn oauth_servers_need_a_stored_token_and_tls() {
    let store = MemorySecretStore::default();
    let client = client("http://127.0.0.1:9/mcp", true, &store);
    let err = client
        .request("tools/list", json!({}), &[])
        .await
        .unwrap_err();
    assert!(matches!(err, McpError::AuthRequired { .. }), "{err}");

    let oauth = OAuthConfig::default();
    // Joined here, so that the source holds no address with a login in it, which a secret
    // scanner cannot tell from a leaked one.
    let with_login = ["http://user:private", "mcp.example.com/mcp?key=private"].join("@");
    let plain = StreamableHttpMcpClient::new(
        "docs".into(),
        HttpServer {
            url: &with_login,
            headers: &BTreeMap::new(),
            oauth: Some(&oauth),
            allow_insecure_http: true,
        },
        Arc::new(store),
        SecretRedactor::new(),
    );
    let message = plain.err().unwrap().to_string();
    assert!(message.contains("http://mcp.example.com/mcp:"), "{message}");
    assert!(!message.contains("private"), "{message}");
}

#[tokio::test]
async fn redirects_are_reported_and_nothing_reaches_their_target() {
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", target.local_addr().unwrap());
    let location = format!("Location: {origin}/elsewhere?key=1\r\n");
    let redirect = || reply("307 Temporary Redirect", &location, "");

    let (url, _requests) = serve(vec![redirect()]).await;
    let plain = client(&url, false, &MemorySecretStore::default());
    let err = plain.request("ping", json!({}), &[]).await.unwrap_err();
    let expected = format!("redirects to {origin},");
    assert!(err.to_string().contains(&expected), "{err}");

    // The token endpoint must not pass the refresh token on either.
    let (token_url, token_requests) = serve(vec![redirect()]).await;
    let store = MemorySecretStore::default();
    store_expired_token(&store, &url, Some("refresh-token-1"), &token_url);
    let signed_in = client(&url, true, &store);
    assert!(signed_in.request("ping", json!({}), &[]).await.is_err());
    assert!(token_requests.await.unwrap()[0].contains("refresh-token-1"));

    let contacted = tokio::time::timeout(Duration::from_millis(100), target.accept()).await;
    assert!(contacted.is_err(), "the redirect target was contacted");
}

#[tokio::test]
async fn oversized_http_replies_are_refused() {
    let endless = "x".repeat(MAX_MESSAGE_BYTES + 1);
    let replies = [
        json_reply("", &endless),
        reply("200 OK", "Content-Type: text/event-stream\r\n", &endless),
    ];
    for reply in replies {
        let (url, _requests) = serve(vec![reply]).await;
        let client = client(&url, false, &MemorySecretStore::default());
        let err = client.request("ping", json!({}), &[]).await.unwrap_err();
        assert!(err.to_string().contains("more than 16 MiB"), "{err}");
    }
}

#[tokio::test]
async fn an_unreachable_token_endpoint_is_not_reported_as_an_expired_session() {
    // (refresh token, reported reason)
    let cases = [
        (None, "the session expired"),
        (Some("refresh-token-1"), "error sending request"),
    ];
    for (refresh_token, expected) in cases {
        let store = MemorySecretStore::default();
        store_expired_token(
            &store,
            "http://127.0.0.1:9/mcp",
            refresh_token,
            "http://127.0.0.1:9/token",
        );
        let client = client("http://127.0.0.1:9/mcp", true, &store);
        let err = client.request("ping", json!({}), &[]).await.unwrap_err();
        assert!(err.to_string().contains(expected), "{err}");
    }
}

#[tokio::test]
async fn network_errors_name_their_cause_but_not_the_key_in_the_url() {
    let url = "http://127.0.0.1:9/mcp?key=private";
    let client = client(url, false, &MemorySecretStore::default());
    let err = client.request("ping", json!({}), &[]).await.unwrap_err();
    let message = err.to_string();
    assert!(message.contains("tcp connect error"), "{message}");
    assert!(!message.contains("private"), "{message}");
}

#[tokio::test]
async fn headers_reach_another_machine_in_clear_only_with_permission() {
    let some = BTreeMap::from([("x-api-key".to_owned(), "k".to_owned())]);
    let none = BTreeMap::new();
    // (address, headers, permission, accepted)
    let cases = [
        ("http://mcp.example.com/mcp", &some, false, false),
        ("http://mcp.example.com/mcp", &some, true, true),
        ("http://mcp.example.com/mcp", &none, false, true),
        ("http://user:pw@mcp.example.com/mcp", &none, false, false),
        ("https://mcp.example.com/mcp", &some, false, true),
        ("http://127.0.0.1:8080/mcp", &some, false, true),
    ];
    for (url, headers, allow_insecure_http, accepted) in cases {
        let server = HttpServer {
            url,
            headers,
            oauth: None,
            allow_insecure_http,
        };
        let checked = checked(server);
        assert_eq!(checked.is_ok(), accepted, "{url}");
        if let Err(error) = checked {
            assert!(error.to_string().contains("allow_insecure_http"), "{error}");
        }
    }
}

#[tokio::test]
async fn a_rejected_token_is_renewed_once_and_then_given_up() {
    let unauthorized = || reply("401 Unauthorized", "", "");
    let accepted = || json_reply("", r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
    // (answers after the renewal, the request succeeds)
    for (second, succeeds) in [(accepted(), true), (unauthorized(), false)] {
        let (url, requests) = serve(vec![unauthorized(), second]).await;
        let renewed = r#"{"access_token":"access-token-2"}"#;
        let (token_url, renewals) = serve(vec![json_reply("", renewed)]).await;
        let store = MemorySecretStore::default();
        let mut stored = token(&url, "access-token-1");
        stored.refresh_token = Some("refresh-token-1".into());
        stored.grant.token_url = token_url;
        stored.save_to_store(&store, "docs").unwrap();
        let client = client(&url, true, &store);

        let outcome = client.request("ping", json!({}), &[]).await;

        assert_eq!(outcome.is_ok(), succeeds, "{outcome:?}");
        if let Err(error) = outcome {
            assert!(matches!(error, McpError::AuthRequired { .. }), "{error}");
        }
        // `serve` ends with its last reply, so these are all the requests there were.
        let requests = requests.await.unwrap();
        assert!(requests[0].contains("access-token-1"));
        assert!(requests[1].contains("access-token-2"));
        assert_eq!(renewals.await.unwrap().len(), 1);
        let kept = OAuthTokenBundle::load_from_store(&store, "docs").unwrap();
        assert_eq!(kept.access_token, "access-token-2");
        assert_eq!(kept.refresh_token.as_deref(), Some("refresh-token-1"));
    }
}

#[tokio::test]
async fn a_token_for_another_server_is_not_sent() {
    let (url, mut requests) = serve(vec![reply("200 OK", "", "")]).await;
    let store = MemorySecretStore::default();
    token("https://mcp.example.com/mcp", "access-token-1")
        .save_to_store(&store, "docs")
        .unwrap();

    let error = client(&url, true, &store)
        .request("ping", json!({}), &[])
        .await
        .unwrap_err();

    assert!(matches!(error, McpError::AuthRequired { .. }), "{error}");
    let contacted = tokio::time::timeout(Duration::from_millis(50), &mut requests).await;
    assert!(contacted.is_err(), "the server was contacted");
}

#[tokio::test]
async fn missing_permissions_are_told_from_an_expired_session() {
    let scoped = "WWW-Authenticate: Bearer error=\"insufficient_scope\", scope=\"read write\"\r\n";
    let plain = "WWW-Authenticate: Bearer error=\"insufficient_scope\"\r\n";
    // (challenge, granted, signed in with OAuth, permissions to ask for)
    let cases = [
        (scoped, "read", true, Some("read write")),
        (scoped, "write read", true, None),
        (scoped, "read", false, None),
        (plain, "read", true, None),
        ("", "read", true, None),
    ];
    for (challenge, granted, oauth, wanted) in cases {
        let (url, requests) = serve(vec![reply("403 Forbidden", challenge, "")]).await;
        let store = MemorySecretStore::default();
        let mut stored = token(&url, "access-token-1");
        stored.scope = Some(granted.into());
        stored.save_to_store(&store, "docs").unwrap();

        let client = client(&url, oauth, &store);
        let error = client.request("ping", json!({}), &[]).await.unwrap_err();

        let asks =
            matches!(&error, McpError::AuthRequired { detail, .. } if detail.contains("write"));
        assert_eq!(asks, wanted.is_some(), "{error}");
        assert_eq!(
            matches!(error, McpError::Forbidden { .. }),
            wanted.is_none()
        );
        let kept = OAuthTokenBundle::load_from_store(&store, "docs").unwrap();
        assert_eq!(kept.missing_scope.as_deref(), wanted);
        assert_eq!(requests.await.unwrap().len(), 1, "a refusal is not retried");
    }
}

#[tokio::test]
async fn the_challenge_for_signing_in_is_read_without_a_token() {
    let header = "WWW-Authenticate: Bearer resource_metadata=\"https://a.example/m\"\r\n";
    // (reply, metadata address)
    let cases = [
        (
            reply("401 Unauthorized", header, ""),
            Some("https://a.example/m"),
        ),
        (reply("401 Unauthorized", "", ""), None),
        (reply("200 OK", header, ""), None),
    ];
    for (reply, expected) in cases {
        let (url, requests) = serve(vec![reply]).await;
        let server = HttpServer {
            url: &url,
            headers: &BTreeMap::new(),
            oauth: None,
            allow_insecure_http: false,
        };
        let challenge = sign_in_challenge(server, SecretRedactor::new())
            .await
            .unwrap();
        let metadata = challenge.and_then(|challenge| challenge.resource_metadata);
        assert_eq!(metadata.as_deref(), expected);
        let request = requests.await.unwrap()[0].to_ascii_lowercase();
        assert!(!request.contains("authorization"));
    }
}
