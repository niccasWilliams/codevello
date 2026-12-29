//! The agent: system prompt, tool loop and the events it exchanges with a front end.

mod compaction;
mod connection;
mod engine;
mod events;
mod host_tools;
mod images;
mod inbox;
mod loops;
mod mcp_tools;
mod open_files;
mod prompt;
mod saved;
mod seen;
mod thrift;
mod usage;

pub use connection::{facts_by_name, Connection};
pub use engine::{sift_images, too_many_images, AgentEngine, HandedOver, MAX_HANDED_OVER_BYTES};
pub use events::{
    AgentEvent, ApprovalDecision, ApprovalKind, ApprovalRequest, AttachedFileInfo, Compaction,
    Question, UnsavedFile,
};
pub use host_tools::{HostAnswer, HostTool, HostTools};
pub use images::{Prompt, Sight};
pub use inbox::Inbox;
pub use mcp_tools::{tool_tokens, tools_are_searched};
pub use open_files::OpenFiles;
pub use saved::SavedHistory;
pub use usage::{conversation_parts, ContextPart, ContextPartKind};
