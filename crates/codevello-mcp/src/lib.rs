//! Model Context Protocol client: transports, server management and the audit log.

mod audit;
mod client;
mod exposure;
mod headers;
mod http;
mod lines;
mod manager;
mod program;
mod protocol;
mod secrets;
mod sign_in;
mod stdio;
#[cfg(test)]
mod testing;
mod transport;

pub use audit::{AuditEntry, AuditLogger};
pub use exposure::exposed_prefix;
pub use manager::{
    Attempt, AuditedCall, Connector, McpManager, McpProblem, McpServerHealth, McpServerStatus,
    NamespacedMcpTool,
};
pub use program::{find_program, Program};
pub use protocol::{McpCallResult, McpToolInfo};
pub use secrets::{is_secret_name, secret_account, secret_names, secret_reference, with_secrets};
pub use sign_in::{SignIn, SignInError};
pub use stdio::StdioDirs;
pub use transport::McpError;
