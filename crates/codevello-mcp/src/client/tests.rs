use super::*;
use crate::http::{HttpServer, StreamableHttpMcpClient};
use crate::testing::{json_reply, reply, serve};
use codevello_auth::MemorySecretStore;
use codevello_core::SecretRedactor;
use std::collections::BTreeMap;

const ME: (&str, &str) = ("client", "1.0");
const DISCOVERED: &str =
    r#"{"id":1,"result":{"resultType":"complete","supportedVersions":["2026-07-28"]}}"#;

fn http(url: &str) -> Arc<dyn McpTransport> {
    let server = HttpServer {
        url,
        headers: &BTreeMap::new(),
        oauth: None,
        allow_insecure_http: false,
    };
    let store = Arc::new(MemorySecretStore::default());
    let client = StreamableHttpMcpClient::new("docs".into(), server, store, SecretRedactor::new());
    Arc::new(client.unwrap())
}

fn ok(body: &str) -> Vec<String> {
    json_reply("", body)
}

fn names(list: &ToolList) -> Vec<&str> {
    list.tools.iter().map(|tool| tool.name.as_str()).collect()
}

#[tokio::test]
async fn a_modern_http_server_needs_no_handshake_and_gets_routable_requests() {
    let (url, requests) = serve(vec![
        ok(DISCOVERED),
        ok(r#"{"id":2,"result":{"ttlMs":5000,"tools":[
            {"name":"größe","inputSchema":{"type":"object","properties":
                {"region":{"type":"string","x-mcp-header":"Region"}}}},
            {"name":"bad","inputSchema":{"x-mcp-header":"Region"}}]}}"#),
        ok(r#"{"id":3,"result":{"content":[{"type":"text","text":"42"}]}}"#),
    ])
    .await;

    let client = McpClient::connect(http(&url), ME).await.unwrap();
    let list = client.list_tools().await.unwrap();
    assert_eq!(names(&list), ["größe"], "unusable annotations drop a tool");
    assert_eq!(list.fresh_for, Some(Duration::from_secs(5)));
    let result = client.call_tool(&list.tools[0], json!({ "region": "eu" }));
    assert_eq!(result.await.unwrap().text_output(), "42");

    let requests = requests.await.unwrap();
    let methods = ["server/discover", "tools/list", "tools/call"];
    for (request, method) in requests.iter().zip(methods) {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("mcp-protocol-version: 2026-07-28"), "{head}");
        assert!(head.contains(&format!("mcp-method: {method}")), "{head}");
        let meta = &serde_json::from_str::<Value>(body).unwrap()["params"]["_meta"];
        assert_eq!(
            meta["io.modelcontextprotocol/protocolVersion"],
            "2026-07-28"
        );
        assert_eq!(meta["io.modelcontextprotocol/clientInfo"]["name"], "client");
        assert_eq!(
            meta["io.modelcontextprotocol/clientCapabilities"],
            json!({})
        );
    }
    assert!(requests[2].contains("mcp-param-region: eu"));
    assert!(requests[2].contains("mcp-name: =?base64?Z3LDtsOfZQ==?="));
}

#[tokio::test]
async fn an_old_http_server_gets_the_handshake_however_it_refuses_the_probe() {
    let unknown = r#"{"id":1,"error":{"code":-32601,"message":"unknown"}}"#;
    let refusals = [
        reply("400 Bad Request", "", ""),
        reply("404 Not Found", "", "nothing here"),
        reply(
            "400 Bad Request",
            "",
            r#"{"id":null,"error":{"code":-32000,"message":"no session"}}"#,
        ),
        reply("500 Internal Server Error", "", ""),
        ok(unknown),
        // Understands the question but not the version.
        reply(
            "400 Bad Request",
            "",
            r#"{"id":1,"error":{"code":-32022,"message":"version",
            "data":{"supported":["2025-11-25"]}}}"#,
        ),
        ok(r#"{"id":1,"result":{"supportedVersions":["2025-06-18"]}}"#),
        ok(r#"{"id":1,"result":{}}"#),
    ];
    for refusal in refusals {
        let (url, requests) = serve(vec![
            refusal,
            ok(r#"{"id":2,"result":{"protocolVersion":"2025-03-26"}}"#),
            reply("202 Accepted", "", ""),
            ok(r#"{"id":3,"result":{"tools":[{"name":"search"}]}}"#),
        ])
        .await;

        let client = McpClient::connect(http(&url), ME).await.unwrap();
        let list = client.list_tools().await.unwrap();

        assert_eq!((names(&list), list.fresh_for), (vec!["search"], None));
        let requests = requests.await.unwrap();
        assert!(requests[1].contains(r#""method":"initialize""#));
        assert!(!requests[1].contains("mcp-protocol-version"));
        assert!(requests[2].contains(r#""method":"notifications/initialized""#));
        assert!(requests[3].contains("mcp-protocol-version: 2025-03-26"));
        assert!(!requests[3].contains("_meta") && !requests[3].contains("mcp-method"));
    }
}

#[tokio::test]
async fn a_server_of_both_generations_is_used_without_the_handshake() {
    let versions = r#"["2026-07-28","2025-11-25"]"#;
    let offers = [
        ok(&format!(
            r#"{{"id":1,"result":{{"supportedVersions":{versions}}}}}"#
        )),
        reply(
            "400 Bad Request",
            "",
            &format!(
                r#"{{"id":1,"error":{{"code":-32022,"message":"","data":{{"supported":{versions}}}}}}}"#
            ),
        ),
    ];
    for offer in offers {
        let (url, requests) = serve(vec![offer, ok(r#"{"id":2,"result":{"tools":[]}}"#)]).await;
        let client = McpClient::connect(http(&url), ME).await.unwrap();
        client.list_tools().await.unwrap();
        assert!(requests.await.unwrap()[1].contains("mcp-method: tools/list"));
    }
}

#[tokio::test]
async fn problems_other_than_the_generation_are_not_taken_for_an_old_server() {
    // (reply to the probe, reported)
    let cases = [
        (reply("401 Unauthorized", "", ""), "requires sign-in"),
        (reply("403 Forbidden", "", ""), "refused the request"),
        (reply("429 Too Many Requests", "", ""), "HTTP 429"),
        (reply("503 Service Unavailable", "", ""), "HTTP 503"),
        (
            reply(
                "400 Bad Request",
                "",
                r#"{"id":1,"error":{"code":-32020,"message":"header"}}"#,
            ),
            "(-32020)",
        ),
        (
            ok(r#"{"id":1,"result":{"supportedVersions":["2031-01-01"]}}"#),
            "2031-01-01",
        ),
    ];
    for (reply, expected) in cases {
        let (url, requests) = serve(vec![reply]).await;
        let Err(error) = McpClient::connect(http(&url), ME).await else {
            panic!("connected despite {expected}");
        };
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!(requests.await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn all_pages_are_read_and_a_broken_tool_costs_only_itself() {
    let (url, requests) = serve(vec![
        ok(DISCOVERED),
        ok(r#"{"id":2,"result":{"tools":[{"name":"a"},{"name":7}],"nextCursor":"","ttlMs":9}}"#),
        ok(r#"{"id":3,"result":{"tools":[{"name":"b"}],"nextCursor":"p3","ttlMs":-1}}"#),
        ok(r#"{"id":4,"result":{"tools":[{"name":"c"}],"nextCursor":"p3","ttlMs":9}}"#),
    ])
    .await;

    let client = McpClient::connect(http(&url), ME).await.unwrap();
    let list = client.list_tools().await.unwrap();

    assert_eq!(
        names(&list),
        ["a", "b", "c"],
        "a repeated cursor ends the list"
    );
    assert_eq!(list.fresh_for, Some(Duration::ZERO));
    let requests = requests.await.unwrap();
    assert!(!requests[1].contains("cursor"));
    assert!(requests[2].contains(r#""cursor":"""#));
    assert!(requests[3].contains(r#""cursor":"p3""#));
}

#[tokio::test]
async fn results_that_are_not_complete_are_errors() {
    for (kind, expected) in [
        ("input_required", "further input"),
        ("other", "unknown type"),
    ] {
        let body = format!(r#"{{"id":2,"result":{{"resultType":"{kind}"}}}}"#);
        let (url, _requests) = serve(vec![ok(DISCOVERED), ok(&body)]).await;
        let client = McpClient::connect(http(&url), ME).await.unwrap();
        let Err(error) = client.list_tools().await else {
            panic!("{kind} was taken for a result");
        };
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[cfg(unix)]
mod stdio {
    use super::*;
    use crate::stdio::{StdioDirs, StdioMcpClient};

    /// A shell script in the role of a server. `$method` and `$id` are those of each message,
    /// `answer` sends the rest of a response.
    async fn connect(cases: &str, patience: Duration) -> Result<McpClient, McpError> {
        let script = format!(
            r#"answer() {{ printf '{{"jsonrpc":"2.0","id":%s,%s}}\n' "$id" "$1"; }}
while read -r line; do
  id=${{line#*'"id":'}}; id=${{id%%,*}}
  method=${{line#*'"method":"'}}; method=${{method%%'"'*}}
  case $method in {cases}
  esac
done"#
        );
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let dirs = StdioDirs {
            start: path.clone(),
            workspace: path,
        };
        let args = ["-c".to_owned(), script];
        let redactor = SecretRedactor::new();
        let server = StdioMcpClient::spawn("sh", &args, &BTreeMap::new(), &dirs, redactor)?;
        McpClient::connect_patiently(Arc::new(server), ME, patience).await
    }

    const LIST: &str = r#"tools/list) answer '"result":{"tools":[{"name":"search"}]}';;"#;
    const HANDSHAKE: &str = r#"initialize) answer '"result":{"protocolVersion":"2024-11-05"}';;"#;

    #[tokio::test]
    async fn every_generation_of_local_server_is_understood() {
        let modern = r#"server/discover) answer '"result":{"supportedVersions":["2026-07-28"]}';;"#;
        let unknown = r#"server/discover) answer '"error":{"code":-32601,"message":"?"}';;"#;
        let leaves = "server/discover) exit 1;;";
        let says_no_and_leaves =
            r#"server/discover) answer '"error":{"code":-32600,"message":"?"}'; exit 1;;"#;
        // (server, its generation is the modern one)
        let cases = [
            (modern.to_owned(), true),
            (format!("{modern}{HANDSHAKE}"), true),
            (format!("{unknown}{HANDSHAKE}"), false),
            (HANDSHAKE.to_owned(), false),
            (format!("{leaves}{HANDSHAKE}"), false),
            (format!("{says_no_and_leaves}{HANDSHAKE}"), false),
        ];
        for (server, modern) in cases {
            let patience = Duration::from_millis(500);
            let client = connect(&format!("{server}{LIST}"), patience).await.unwrap();
            assert_eq!(
                matches!(client.generation, Generation::Modern),
                modern,
                "{server}"
            );
            assert_eq!(names(&client.list_tools().await.unwrap()), ["search"]);
        }
    }

    #[tokio::test]
    async fn a_modern_server_that_starts_slowly_is_not_mistaken_for_an_old_one() {
        let server = r#"
            server/discover) sleep 1; answer '"result":{"supportedVersions":["2026-07-28"]}';;
            initialize) answer '"error":{"code":-32601,"message":"?"}';;"#;
        // Out of patience during the first probe, but not during the second.
        let first_only = server.replace("sleep 1;", "[ $id = 1 ] && sleep 1;");
        let client = connect(&first_only, Duration::from_millis(500))
            .await
            .unwrap();
        assert!(matches!(client.generation, Generation::Modern));
    }
}
