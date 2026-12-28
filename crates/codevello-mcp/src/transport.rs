//! What the two ways of reaching an MCP server have in common.

use crate::protocol::JsonRpcError;
use async_trait::async_trait;
use codevello_core::SecretRedactor;
use reqwest::StatusCode;
use serde_json::Value;
use std::time::Duration;
use thiserror::Error;

/// Limits a whole exchange, from sending the request to the end of the response.
pub(crate) const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP server '{server}' requires sign-in: {detail}")]
    AuthRequired { server: String, detail: String },
    /// The server knows who is asking and refuses; signing in again would not change that.
    #[error("MCP server '{server}' refused the request: {detail}")]
    Forbidden { server: String, detail: String },
    #[error("MCP connection failed: {0}")]
    Transport(String),
    #[error("cannot start '{program}': {error}")]
    Start {
        program: String,
        error: std::io::Error,
    },
    #[error("no value is stored for {0}, which the configuration refers to")]
    MissingSecret(String),
    /// What the configuration asks for would send credentials over an unencrypted connection.
    #[error("{0}")]
    Exposed(String),
    #[error("MCP connection failed: HTTP {0}")]
    HttpStatus(StatusCode),
    #[error("MCP connection failed: timed out waiting for the MCP server")]
    Timeout,
    #[error("MCP connection failed: the MCP server closed the connection")]
    Closed,
    #[error("MCP protocol error: {0}")]
    Protocol(String),
    #[error("MCP tool error ({code}): {message}")]
    RpcError {
        code: i64,
        message: String,
        data: Value,
    },
}

impl McpError {
    /// Server-provided text may echo credentials it was sent.
    pub(crate) fn rpc(error: JsonRpcError, redactor: &SecretRedactor) -> Self {
        Self::RpcError {
            code: error.code,
            message: redactor.redact(&error.message),
            data: error.data,
        }
    }

    pub(crate) fn invalid(what: &str, err: &serde_json::Error) -> Self {
        Self::Protocol(format!("invalid {what}: {err}"))
    }
}

impl From<std::io::Error> for McpError {
    fn from(err: std::io::Error) -> Self {
        Self::Transport(err.to_string())
    }
}

/// Names and values that repeat parts of a message outside of it, for whoever routes it.
pub(crate) type Headers = [(String, String)];

/// Moves JSON-RPC messages to one MCP server and back. What they say is up to the client.
#[async_trait]
pub(crate) trait McpTransport: Send + Sync {
    /// `headers` are lost on a transport that has none.
    async fn request(
        &self,
        method: &str,
        params: Value,
        headers: &Headers,
    ) -> Result<Value, McpError>;

    async fn notify(&self, method: &str, headers: &Headers) -> Result<(), McpError>;

    /// Forgets what earlier messages left behind, so that a handshake can follow.
    async fn reset(&self) -> Result<(), McpError> {
        Ok(())
    }

    /// What the server wrote for people to read, which often says why it ended.
    async fn last_words(&self) -> Option<String> {
        None
    }

    fn has_headers(&self) -> bool {
        false
    }
}
