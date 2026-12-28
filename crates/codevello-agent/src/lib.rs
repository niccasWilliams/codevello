//! The agent: system prompt, tool loop and the events it exchanges with a front end.

mod compaction;
mod connection;
mod engine;
mod events;
mod mcp_tools;
mod prompt;
mod saved;

pub use connection::{facts_by_name, Connection};
pub use engine::AgentEngine;
pub use events::{
    AgentEvent, ApprovalDecision, ApprovalKind, ApprovalRequest, AttachedFileInfo, Compaction,
    Question,
};
pub use saved::SavedHistory;
