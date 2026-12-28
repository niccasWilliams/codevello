//! Sends an answer's thinking back as it came. The API signs each thinking block and
//! rejects one that was altered, reordered or moved behind a different conversation.

use super::tool_use;
use crate::turn::text;
use crate::types::ChatResponse;
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// A running fingerprint of a request: a thinking block is only valid behind the system
/// prompt, tools and messages it was produced after. The permission mode, compaction or
/// an MCP server connecting can change those in the middle of a conversation.
pub(super) struct Prefix(DefaultHasher);

impl Prefix {
    pub(super) fn new(system: &str, tools: &[Value]) -> Self {
        let mut hasher = DefaultHasher::new();
        system.hash(&mut hasher);
        for tool in tools {
            tool.to_string().hash(&mut hasher);
        }
        Self(hasher)
    }

    pub(super) fn add(&mut self, role: &str, block: &Value) {
        role.hash(&mut self.0);
        block.to_string().hash(&mut self.0);
    }

    pub(super) fn value(&self) -> u64 {
        self.0.finish()
    }
}

/// Collects the content blocks of an answer in the order the stream opens them.
#[derive(Default)]
pub(super) struct Recorder {
    /// Each block with its stream index.
    blocks: Vec<(u64, Block)>,
}

enum Block {
    Text(String),
    Thinking {
        thought: String,
        signature: String,
    },
    Redacted(String),
    /// Filled in from the assembled tool calls, whose ids are the ones that get answered.
    ToolUse,
}

impl Recorder {
    pub(super) fn start(&mut self, index: u64, block: &Value) {
        let block = match text(&block["type"]) {
            "text" => Block::Text(String::new()),
            "thinking" => Block::Thinking {
                thought: text(&block["thinking"]).to_owned(),
                signature: text(&block["signature"]).to_owned(),
            },
            "redacted_thinking" => Block::Redacted(text(&block["data"]).to_owned()),
            "tool_use" => Block::ToolUse,
            _ => return,
        };
        self.blocks.push((index, block));
    }

    pub(super) fn delta(&mut self, index: u64, delta: &Value) {
        let mut newest_first = self.blocks.iter_mut().rev();
        match newest_first.find(|(at, _)| *at == index) {
            Some((_, Block::Text(part))) => part.push_str(text(&delta["text"])),
            Some((_, Block::Thinking { thought, signature })) => {
                thought.push_str(text(&delta["thinking"]));
                signature.push_str(text(&delta["signature"]));
            }
            _ => {}
        }
    }

    /// The blocks to send back for `response`. `None` if the model did not think, or if
    /// they cannot be reproduced completely, as with a gateway that drops signatures.
    pub(super) fn finish(self, response: &ChatResponse) -> Option<Vec<Value>> {
        let is_thinking = |(_, block): &(u64, Block)| {
            matches!(block, Block::Thinking { .. } | Block::Redacted(_))
        };
        if !self.blocks.iter().any(is_thinking) {
            return None;
        }
        let mut calls = response.tool_calls.iter();
        let mut content = String::new();
        let mut blocks = Vec::with_capacity(self.blocks.len());
        let mut answered = false;
        for (_, block) in self.blocks {
            blocks.push(match block {
                // The API rejects empty text blocks.
                Block::Text(part) if part.is_empty() => continue,
                Block::Text(part) => {
                    content.push_str(&part);
                    answered = true;
                    json!({ "type": "text", "text": part })
                }
                Block::Thinking { signature, .. } if signature.is_empty() => return None,
                Block::Thinking { thought, signature } => {
                    json!({ "type": "thinking", "thinking": thought, "signature": signature })
                }
                Block::Redacted(data) => json!({ "type": "redacted_thinking", "data": data }),
                Block::ToolUse => {
                    answered = true;
                    tool_use(calls.next()?)
                }
            });
        }
        let complete = calls.next().is_none() && content == response.content;
        (answered && complete).then_some(blocks)
    }
}
