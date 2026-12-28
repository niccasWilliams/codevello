//! The MCP operations this client uses, in the two generations of the protocol.
//!
//! Since 2026-07-28 every request carries its version and there is no handshake. Earlier
//! versions open with `initialize`. The rules for telling a server's generation are those of
//! "Backward Compatibility" on the versioning and transport pages of that specification.

use crate::headers;
use crate::protocol::{McpCallResult, McpToolInfo};
use crate::transport::{McpError, McpTransport};
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const MODERN_VERSION: &str = "2026-07-28";
/// Versions with a handshake. They agree on everything used here.
const LEGACY_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Not the newest: from 2025-11-25 on, a server may end a response stream early and expect the
/// client to resume it.
const OFFERED_LEGACY_VERSION: &str = "2025-06-18";

const UNSUPPORTED_VERSION: i64 = -32022;
const HEADER_MISMATCH: i64 = -32020;
const MISSING_CAPABILITY: i64 = -32021;

/// Old servers may leave an unknown first request unanswered.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Ends a listing whose pages never do.
const MAX_LIST_PAGES: usize = 100;

const VERSION_HEADER: &str = "mcp-protocol-version";

enum Generation {
    Modern,
    /// With the version agreed on, if the server named one.
    Legacy(Option<String>),
}

enum Probe {
    Modern,
    Legacy,
    /// No answer yet: an old server, or one that is still starting.
    Silent,
}

pub(crate) struct McpClient {
    transport: Arc<dyn McpTransport>,
    client_info: Value,
    generation: Generation,
}

pub(crate) struct ToolList {
    pub tools: Vec<McpToolInfo>,
    /// How long the server expects the list to stay as it is, if it said so.
    pub fresh_for: Option<Duration>,
}

impl McpClient {
    /// Finds out which generation the server belongs to, for as long as the connection lasts.
    pub async fn connect(
        transport: Arc<dyn McpTransport>,
        client: (&str, &str),
    ) -> Result<Self, McpError> {
        Self::connect_patiently(transport, client, PROBE_TIMEOUT).await
    }

    async fn connect_patiently(
        transport: Arc<dyn McpTransport>,
        (name, version): (&str, &str),
        patience: Duration,
    ) -> Result<Self, McpError> {
        let mut client = Self {
            transport,
            client_info: json!({ "name": name, "version": version }),
            generation: Generation::Modern,
        };
        match client.probe(patience).await? {
            Probe::Modern => {}
            Probe::Legacy => client.initialize().await?,
            Probe::Silent => {
                if let Err(error) = client.initialize().await {
                    // A modern server that needed longer to start refuses the handshake.
                    let refused =
                        matches!(error, McpError::RpcError { .. } | McpError::HttpStatus(_));
                    if !refused || !matches!(client.probe(patience).await, Ok(Probe::Modern)) {
                        return Err(error);
                    }
                }
            }
        }
        Ok(client)
    }

    async fn probe(&self, patience: Duration) -> Result<Probe, McpError> {
        let discover = self.request("server/discover", json!({}), Vec::new());
        let Ok(answer) = tokio::time::timeout(patience, discover).await else {
            return Ok(Probe::Silent);
        };
        match answer {
            Ok(result) => generation_among(&result["supportedVersions"]),
            Err(McpError::RpcError { code, data, .. }) if code == UNSUPPORTED_VERSION => {
                generation_among(&data["supported"])
            }
            // A modern server that found something else wrong with the request.
            Err(McpError::RpcError {
                code,
                message,
                data,
            }) if [HEADER_MISMATCH, MISSING_CAPABILITY].contains(&code) => {
                Err(McpError::RpcError {
                    code,
                    message,
                    data,
                })
            }
            Err(McpError::RpcError { .. } | McpError::Closed) => Ok(Probe::Legacy),
            Err(McpError::HttpStatus(status)) if means_unknown_request(status) => Ok(Probe::Legacy),
            Err(McpError::Timeout) => Ok(Probe::Silent),
            Err(error) => Err(error),
        }
    }

    async fn initialize(&mut self) -> Result<(), McpError> {
        let params = json!({
            "protocolVersion": OFFERED_LEGACY_VERSION,
            "capabilities": {},
            "clientInfo": self.client_info,
        });
        self.transport.reset().await?;
        let mut answer = self
            .transport
            .request("initialize", params.clone(), &[])
            .await;
        if matches!(answer, Err(McpError::Closed)) {
            // It answered the probe and left; the handshake is the first thing it hears now.
            self.transport.reset().await?;
            answer = self.transport.request("initialize", params, &[]).await;
        }
        let result = answer?;
        let version = result["protocolVersion"].as_str();
        if let Some(other) = version.filter(|version| !LEGACY_VERSIONS.contains(version)) {
            return Err(incompatible(other));
        }
        self.generation = Generation::Legacy(version.map(str::to_owned));
        // Stateless servers may reject the notification although requests work fine.
        let headers = self.version_header();
        let notified = self.transport.notify("notifications/initialized", &headers);
        let _ = notified.await;
        Ok(())
    }

    fn version_header(&self) -> Vec<(String, String)> {
        let version = match &self.generation {
            Generation::Modern => Some(MODERN_VERSION),
            Generation::Legacy(version) => version.as_deref(),
        };
        let header = version.map(|version| (VERSION_HEADER.to_owned(), version.to_owned()));
        header.into_iter().collect()
    }

    /// `mirrored` are headers of the modern generation besides those every request has.
    async fn request(
        &self,
        method: &str,
        mut params: Value,
        mirrored: Vec<(String, String)>,
    ) -> Result<Value, McpError> {
        let mut headers = self.version_header();
        if matches!(self.generation, Generation::Modern) {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN_VERSION,
                "io.modelcontextprotocol/clientInfo": self.client_info,
                "io.modelcontextprotocol/clientCapabilities": {},
            });
            headers.push(("mcp-method".to_owned(), method.to_owned()));
            headers.extend(mirrored);
        }
        let result = self.transport.request(method, params, &headers).await?;
        // Earlier versions do not know the field, and its absence means the same.
        match result.get("resultType").map(Value::as_str) {
            None | Some(Some("complete")) => Ok(result),
            Some(Some("input_required")) => Err(McpError::Protocol(
                "the server asks for further input, which this client cannot provide".into(),
            )),
            Some(_) => Err(McpError::Protocol(
                "the server answered with an unknown type of result".into(),
            )),
        }
    }

    /// All pages of the server's tool list, without the tools that cannot be called.
    pub async fn list_tools(&self) -> Result<ToolList, McpError> {
        let mut tools = Vec::new();
        let mut fresh_for = Some(Duration::MAX);
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let mut page = self.request("tools/list", params, Vec::new()).await?;
            fresh_for = fresh_for.min(lifetime(&page["ttlMs"]));
            if let Some(Value::Array(offered)) = page.get_mut("tools").map(Value::take) {
                tools.extend(offered.into_iter().filter_map(|tool| self.usable(tool)));
            }
            // Any string counts, the empty one included; only its absence ends the list.
            let next = page["nextCursor"].as_str().map(str::to_owned);
            if next.is_none() || next == cursor {
                return Ok(ToolList { tools, fresh_for });
            }
            cursor = next;
        }
        tracing::warn!("only the first {MAX_LIST_PAGES} pages of the MCP tool list are used");
        Ok(ToolList { tools, fresh_for })
    }

    fn usable(&self, tool: Value) -> Option<McpToolInfo> {
        let name = tool["name"].clone();
        let skipped = |why: &str| tracing::warn!(tool = ?name, "MCP tool skipped: {why}");
        let tool: McpToolInfo = match serde_json::from_value(tool) {
            Ok(tool) => tool,
            Err(error) => {
                skipped(&error.to_string());
                return None;
            }
        };
        let mirrors = matches!(self.generation, Generation::Modern) && self.transport.has_headers();
        if let Some(why) = headers::defect(&tool.input_schema).filter(|_| mirrors) {
            skipped(why);
            return None;
        }
        Some(tool)
    }

    pub async fn call_tool(
        &self,
        tool: &McpToolInfo,
        arguments: Value,
    ) -> Result<McpCallResult, McpError> {
        let mut mirrored = headers::for_arguments(&tool.input_schema, &arguments);
        mirrored.push(("mcp-name".to_owned(), headers::encoded(&tool.name)));
        let params = json!({ "name": tool.name, "arguments": arguments });
        let result = self.request("tools/call", params, mirrored).await?;
        serde_json::from_value(result).map_err(|err| McpError::invalid("tools/call response", &err))
    }
}

/// `None` unless the server said something: there is nothing to go by then.
fn lifetime(ttl_ms: &Value) -> Option<Duration> {
    let millis = ttl_ms.as_u64().or(ttl_ms.as_i64().map(|_| 0))?;
    Some(Duration::from_millis(millis))
}

fn generation_among(versions: &Value) -> Result<Probe, McpError> {
    let Some(versions) = versions.as_array() else {
        // Whatever answered did not understand the question.
        return Ok(Probe::Legacy);
    };
    let versions: Vec<&str> = versions.iter().filter_map(Value::as_str).collect();
    if versions.contains(&MODERN_VERSION) {
        Ok(Probe::Modern)
    } else if versions.iter().any(|v| LEGACY_VERSIONS.contains(v)) {
        Ok(Probe::Legacy)
    } else {
        Err(incompatible(&versions.join(", ")))
    }
}

fn incompatible(theirs: &str) -> McpError {
    McpError::Protocol(format!(
        "the server speaks protocol version {theirs}, this client {MODERN_VERSION} and older ones"
    ))
}

/// Statuses with which an old server turns down a request it does not know. The others say
/// something about access or load, and the handshake would fare no better. The specification
/// names only 4xx, but some old servers fail with 500 without a session.
fn means_unknown_request(status: StatusCode) -> bool {
    let refused = status.is_client_error() || status == StatusCode::INTERNAL_SERVER_ERROR;
    refused && ![401, 403, 407, 408, 429].contains(&status.as_u16())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::{Arc, Generation, McpClient, McpTransport};

    /// A client for a server whose generation needs no finding out.
    pub fn legacy(transport: Arc<dyn McpTransport>) -> McpClient {
        McpClient {
            transport,
            client_info: serde_json::json!({}),
            generation: Generation::Legacy(None),
        }
    }
}

#[cfg(test)]
mod tests;
