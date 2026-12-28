//! Model Context Protocol client: transports, server management and the audit log.

mod audit;
mod client;
mod exposure;
mod headers;
mod http;
mod lines;
mod manager;
mod protocol;
mod stdio;
#[cfg(test)]
mod testing;
mod transport;

pub use audit::{AuditEntry, AuditLogger};
pub use exposure::exposed_prefix;
pub use http::{http_client, sign_in_challenge, HttpServer};
pub use manager::{McpManager, McpServerHealth, McpServerStatus, NamespacedMcpTool};
pub use protocol::{McpCallResult, McpToolInfo};
pub use stdio::StdioDirs;
pub use transport::McpError;
