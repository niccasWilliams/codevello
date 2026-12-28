//! The agent: system prompt, tool loop and the events it exchanges with a front end.

mod compaction;
mod connection;
mod engine;
mod events;
mod host_tools;
mod loops;
mod mcp_tools;
mod open_files;
mod prompt;
mod saved;
mod thrift;
mod usage;

pub use connection::{facts_by_name, Connection};
pub use engine::AgentEngine;
pub use events::{
    AgentEvent, ApprovalDecision, ApprovalKind, ApprovalRequest, AttachedFileInfo, Compaction,
    Question, UnsavedFile,
};
pub use host_tools::{HostAnswer, HostTool, HostTools};
pub use mcp_tools::{tool_tokens, tools_are_searched};
pub use open_files::OpenFiles;
pub use saved::SavedHistory;
pub use usage::{conversation_parts, ContextPart, ContextPartKind};
