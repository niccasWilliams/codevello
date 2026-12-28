//! JSON-RPC 2.0 framing and the MCP messages this client exchanges.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An outgoing request, or a notification when it carries no id.
#[derive(Debug, Serialize)]
pub struct JsonRpcRequest<'a> {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    method: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
}

impl<'a> JsonRpcRequest<'a> {
    pub fn request(id: u64, method: &'a str, params: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id: Some(id),
            method,
            params: Some(params),
        }
    }

    pub fn notification(method: &'a str) -> Self {
        Self {
            jsonrpc: "2.0",
            id: None,
            method,
            params: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Deserialize)]
struct Incoming {
    id: Option<Value>,
    method: Option<String>,
    result: Option<Value>,
    error: Option<JsonRpcError>,
}

/// Decodes `raw` if it is the response to request `id`.
///
/// Servers interleave notifications, requests of their own (which may reuse the
/// same id) and occasionally plain log lines; all of those yield `None`.
pub fn response_to(raw: &[u8], id: u64) -> Option<Result<Value, JsonRpcError>> {
    let message: Incoming = serde_json::from_slice(raw).ok()?;
    let answers_us = message.id.as_ref().and_then(Value::as_u64) == Some(id);
    if message.method.is_some() || !answers_us {
        return None;
    }
    Some(match message.error {
        Some(error) => Err(error),
        None => Ok(message.result.unwrap_or(Value::Null)),
    })
}

/// The error in the body of a refused HTTP request, which need not say what it answers.
pub fn refusal(raw: &[u8]) -> Option<JsonRpcError> {
    serde_json::from_slice::<Incoming>(raw).ok()?.error
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "empty_object_schema")]
    pub input_schema: Value,
    #[serde(default)]
    pub annotations: Option<ToolAnnotations>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    pub read_only_hint: Option<bool>,
    pub destructive_hint: Option<bool>,
}

impl McpToolInfo {
    /// Whether the server itself says the tool changes state.
    ///
    /// Annotations come from the server and are not trusted, so this is only
    /// ever used to ask for more approval, never for less.
    pub fn declares_writes(&self) -> bool {
        self.annotations.as_ref().is_some_and(|hints| {
            hints.read_only_hint == Some(false) || hints.destructive_hint == Some(true)
        })
    }
}

fn empty_object_schema() -> Value {
    serde_json::json!({ "type": "object", "properties": {} })
}

/// One part of a result. Which fields are set depends on `kind`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: Option<String>,
    pub mime_type: Option<String>,
    /// The address and name of a `resource_link`.
    pub uri: Option<String>,
    pub name: Option<String>,
    pub resource: Option<McpResource>,
}

/// A document embedded in a result.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpResource {
    pub uri: String,
    pub mime_type: Option<String>,
    /// Missing for binary content.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpCallResult {
    pub content: Vec<McpContentBlock>,
    /// Any JSON value; see "Structured Content" on the tools page of the specification.
    pub structured_content: Option<Value>,
    pub is_error: bool,
}

impl McpCallResult {
    /// The result as text. What has no text is named, so that the model knows of it.
    pub fn text_output(&self) -> String {
        let mut parts: Vec<String> = self.content.iter().map(McpContentBlock::as_text).collect();
        if let Some(structured) = &self.structured_content {
            // Servers are asked to repeat it as text for clients that do not read it.
            let repeats = |part: &String| {
                serde_json::from_str::<Value>(part).is_ok_and(|value| value == *structured)
            };
            if !parts.iter().any(repeats) {
                parts.push(structured.to_string());
            }
        }
        parts.join("\n")
    }
}

impl McpContentBlock {
    fn as_text(&self) -> String {
        if let Some(text) = &self.text {
            return text.clone();
        }
        if let Some(resource) = &self.resource {
            let uri = &resource.uri;
            return match &resource.text {
                Some(text) => format!("[resource {uri}]\n{text}"),
                None => not_shown("resource", resource.mime_type.as_deref(), Some(uri)),
            };
        }
        if self.kind == "resource_link" {
            let uri = self.uri.as_deref().unwrap_or_default();
            let name = self.name.as_deref().unwrap_or_default();
            return format!("[link to resource {name}: {uri}]");
        }
        not_shown(&self.kind, self.mime_type.as_deref(), None)
    }
}

fn not_shown(kind: &str, mime_type: Option<&str>, uri: Option<&str>) -> String {
    let details = [Some(kind), mime_type, uri];
    let details: Vec<&str> = details.into_iter().flatten().collect();
    let details = details.join(", ");
    format!("[{details}: this content cannot be shown here]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_and_notifications_serialize_as_json_rpc() {
        let request = JsonRpcRequest::request(7, "tools/call", json!({ "name": "search" }));
        let params = json!({ "name": "search" });
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": params })
        );

        let notification = JsonRpcRequest::notification("notifications/initialized");
        assert_eq!(
            serde_json::to_value(&notification).unwrap(),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        );
    }

    #[test]
    fn only_the_matching_response_is_accepted() {
        // (line, outcome for request 7: None = skipped, Some(Ok(result)), Some(Err(code)))
        let cases = [
            (
                r#"{"jsonrpc":"2.0","id":7,"result":{"ok":true}}"#,
                Some(Ok(json!({ "ok": true }))),
            ),
            (r#"  {"id":7,"result":[1]}  "#, Some(Ok(json!([1])))),
            (r#"{"jsonrpc":"2.0","id":7}"#, Some(Ok(Value::Null))),
            (
                r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"no such method"}}"#,
                Some(Err(-32601)),
            ),
            (r#"{"jsonrpc":"2.0","id":6,"result":{}}"#, None),
            (r#"{"jsonrpc":"2.0","id":"7","result":{}}"#, None),
            (r#"{"jsonrpc":"2.0","id":7,"method":"roots/list"}"#, None),
            (
                r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{}}"#,
                None,
            ),
            ("server listening on stdio", None),
            ("", None),
        ];
        for (line, expected) in cases {
            let outcome =
                response_to(line.as_bytes(), 7).map(|result| result.map_err(|error| error.code));
            assert_eq!(outcome, expected, "{line}");
        }
    }

    #[test]
    fn tools_parse_with_and_without_optional_fields() {
        let tools: Vec<McpToolInfo> = serde_json::from_value(json!([
            { "name": "bare" },
            { "name": "reader", "annotations": { "readOnlyHint": true } },
            { "name": "writer", "inputSchema": {}, "annotations": { "readOnlyHint": false } },
            { "name": "wiper", "annotations": { "destructiveHint": true, "title": "Wipe" } },
            { "name": "null-hints", "description": null, "annotations": null },
        ]))
        .unwrap();

        let writes: Vec<(&str, bool)> = tools
            .iter()
            .map(|tool| (tool.name.as_str(), tool.declares_writes()))
            .collect();
        assert_eq!(
            writes,
            [
                ("bare", false),
                ("reader", false),
                ("writer", true),
                ("wiper", true),
                ("null-hints", false)
            ]
        );
        assert_eq!(tools[0].input_schema["type"], "object");
    }

    #[test]
    fn every_part_of_a_result_is_shown_or_named() {
        // (result, text)
        let cases = [
            (json!({}), ""),
            (
                json!({ "content": [
                    { "type": "text", "text": "first" },
                    { "type": "image", "data": "aGk=", "mimeType": "image/png" },
                    { "type": "text", "text": "second" },
                ]}),
                "first\n[image, image/png: this content cannot be shown here]\nsecond",
            ),
            (
                json!({ "content": [
                    { "type": "resource", "resource": { "uri": "file:///a.md", "text": "# A" } },
                    { "type": "resource", "resource":
                        { "uri": "file:///b.pdf", "mimeType": "application/pdf", "blob": "aGk=" } },
                    { "type": "resource_link", "uri": "https://a.example/c", "name": "C" },
                    { "type": "hologram" },
                ]}),
                "[resource file:///a.md]\n# A\n\
                 [resource, application/pdf, file:///b.pdf: this content cannot be shown here]\n\
                 [link to resource C: https://a.example/c]\n\
                 [hologram: this content cannot be shown here]",
            ),
            (json!({ "structuredContent": { "n": 1 } }), r#"{"n":1}"#),
            (
                json!({
                    "content": [{ "type": "text", "text": "{ \"n\": 1 }" }],
                    "structuredContent": { "n": 1 },
                }),
                r#"{ "n": 1 }"#,
            ),
            (
                json!({
                    "content": [{ "type": "text", "text": "one hit" }],
                    "structuredContent": [1],
                }),
                "one hit\n[1]",
            ),
        ];
        for (result, expected) in cases {
            let parsed: McpCallResult = serde_json::from_value(result.clone()).unwrap();
            assert_eq!(parsed.text_output(), expected, "{result}");
            assert!(!parsed.is_error);
        }
        let failed: McpCallResult = serde_json::from_value(json!({ "isError": true })).unwrap();
        assert!(failed.is_error);
    }
}
