//! Calls of one answer that may run at the same time.

use super::{AgentEngine, Events};
use crate::loops::Effect;
use crate::mcp_tools::{self, SEARCH_TOOL};
use codevello_core::{PolicyDecision, ToolAction, ToolRisk};
use codevello_llm::ToolCall;
use codevello_tools::BuiltinTool;
use futures_util::{stream, StreamExt};
use std::collections::HashSet;
use std::path::PathBuf;

/// Calls that run at once. Enough to keep a slow server from holding up the rest, and few enough
/// not to overrun it.
const MAX_TOGETHER: usize = 6;

impl AgentEngine {
    /// How many calls at the start of `calls` run together: those that only read and that need
    /// no question, or else the first one alone. Whatever changes something, runs a command or
    /// asks waits for all before it, and all behind it wait for it.
    pub(super) async fn next_together(&self, calls: &[ToolCall], cut_off: bool) -> usize {
        let mut ids = HashSet::new();
        for (count, call) in calls.iter().enumerate() {
            // A front end tells calls that run at once apart by their ids.
            let is_free = !cut_off && ids.insert(&call.id) && self.only_reads(call).await;
            if !is_free {
                return count.max(1);
            }
        }
        calls.len()
    }

    async fn only_reads(&self, call: &ToolCall) -> bool {
        let call = mcp_tools::unwrapped(call);
        if call.argument_error.is_some() {
            return false;
        }
        if call.name == SEARCH_TOOL {
            return true;
        }
        let action = if let Some(tool) = self.host_tool(&call.name) {
            if tool.in_order {
                return false;
            }
            tool.action(String::new())
        } else if let Some(tool) = self.mcp.read().await.get_tool(&call.name) {
            if !tool.read_only {
                return false;
            }
            ToolAction {
                tool_name: call.name.clone(),
                risk: ToolRisk::McpRead,
                target_path: None,
                command: None,
                summary: String::new(),
            }
        } else {
            match BuiltinTool::parse(&call.name, &call.arguments) {
                Ok(tool) if tool.only_reads() => ToolAction {
                    tool_name: call.name.clone(),
                    risk: tool.risk(),
                    target_path: tool.target_path().map(PathBuf::from),
                    command: None,
                    summary: String::new(),
                },
                _ => return false,
            }
        };
        let policy = self.policy.read().await;
        // One that is blocked does nothing, so it is no reason to wait either.
        !matches!(
            policy.evaluate(&action),
            PolicyDecision::RequireApproval { .. }
        )
    }

    /// Runs `calls` at the same time and returns their results in the order of the calls. What
    /// has ended stays known should the turn be stopped before the others have.
    pub(super) async fn run_together(
        &self,
        calls: &[ToolCall],
        cut_off: bool,
        events: &Events,
    ) -> Vec<(String, Effect)> {
        let run = |(at, call)| self.execute_tool_call(at, call, cut_off, events);
        // Collected first: the compiler cannot follow the borrows through a lazy stream.
        let running: Vec<_> = calls.iter().enumerate().map(run).collect();
        stream::iter(running).buffered(MAX_TOGETHER).collect().await
    }
}
