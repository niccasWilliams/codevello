//! Tools a front end brings along, for what only it can answer. They go through the policy like
//! every other tool, and what a server says is marked as such.

use async_trait::async_trait;
use codevello_core::{ToolAction, ToolRisk};
use codevello_llm::ToolDefinition;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct HostTool {
    pub definition: ToolDefinition,
    /// The server it reads from with the user's sign-in. `None` for one that stays on this
    /// machine. No tool of a front end changes anything.
    pub server: Option<String>,
    /// It hands something to the user, so it does not run beside other calls.
    pub in_order: bool,
}

impl HostTool {
    pub(crate) fn action(&self, summary: String) -> ToolAction {
        ToolAction {
            tool_name: self.definition.name.clone(),
            risk: match self.server {
                Some(_) => ToolRisk::ServerRead,
                None => ToolRisk::Read,
            },
            target_path: None,
            command: None,
            summary,
        }
    }
}

/// What a call brought.
#[derive(Debug, Clone, Default)]
pub struct HostAnswer {
    /// For the model.
    pub content: String,
    /// One line for the user.
    pub summary: String,
    /// Something only the user can put into effect, handed to the front end as it is.
    pub proposal: Option<Value>,
}

#[async_trait]
pub trait HostTools: Send + Sync {
    /// What makes sense to offer now. Asked at the start of each turn, so it has to be quick and
    /// must neither ask a server nor the user.
    async fn offered(&self) -> Vec<HostTool>;

    /// What the call is about to do, in one line for the user.
    fn summary(&self, name: &str, arguments: &Value) -> String;

    /// Runs a call the policy allowed. An error is for the model to read.
    async fn call(&self, name: &str, arguments: &Value) -> Result<HostAnswer, String>;
}
