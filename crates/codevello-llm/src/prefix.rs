//! Recognises the conversation a recorded answer belongs to.

use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// A running fingerprint of a request: recorded reasoning is only valid behind the system
/// prompt, tools and messages it was produced after. The permission mode, compaction or
/// an MCP server connecting can change those in the middle of a conversation.
pub(crate) struct Prefix(DefaultHasher);

impl Prefix {
    pub(crate) fn new(system: &str, tools: &[Value]) -> Self {
        let mut hasher = DefaultHasher::new();
        system.hash(&mut hasher);
        for tool in tools {
            tool.to_string().hash(&mut hasher);
        }
        Self(hasher)
    }

    pub(crate) fn add(&mut self, role: &str, block: &Value) {
        role.hash(&mut self.0);
        block.to_string().hash(&mut self.0);
    }

    pub(crate) fn value(&self) -> u64 {
        self.0.finish()
    }
}
