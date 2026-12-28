//! Finds out whether a model at an endpoint can do what an agent needs from it.

use crate::types::{ChatMessage, ChatRequest, LlmError, LlmProvider, ModelFacts, ToolDefinition};
use crate::{probe, unwatched};
use codevello_core::Effort;
use serde_json::json;

/// Offered in the test and never run: only whether the model asks for it counts.
const TOOL: &str = "report_ready";
/// Leaves a reasoning model room to think before it calls the tool.
const MAX_TOKENS: u32 = 2_048;

#[derive(Debug)]
pub struct CheckReport {
    /// The answer to a question without tools, or to one with them if that worked.
    pub answer: Result<(), LlmError>,
    pub tools: ToolCheck,
    /// What is known about the model afterwards.
    pub facts: ModelFacts,
}

#[derive(Debug)]
pub enum ToolCheck {
    /// The model called the tool it was offered.
    Works,
    /// The model answered without calling it.
    Unused,
    /// The endpoint refused a request that offers tools, but not one without.
    Refused(LlmError),
    /// The endpoint gave no answer at all.
    Untested,
}

impl ToolCheck {
    pub fn works(&self) -> bool {
        matches!(self, Self::Works)
    }
}

/// Sends one short request that offers a harmless tool, as every request of the agent offers
/// tools, and one without if that fails. `effort` is tested along with it, because models
/// refuse some combinations.
pub async fn check(provider: &dyn LlmProvider, model: &str, effort: Option<Effort>) -> CheckReport {
    provider.look_up(model).await;
    let request = ChatRequest {
        model: model.to_owned(),
        messages: vec![ChatMessage::user(
            "This is a connection test. Call the tool `report_ready` once with status \"ok\".",
        )],
        tools: vec![ToolDefinition {
            name: TOOL.to_owned(),
            description: "Reports that tool calls work. Has no other effect.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": { "status": { "type": "string" } },
                "required": ["status"],
            }),
        }],
        max_tokens: MAX_TOKENS,
        temperature: None,
        effort,
    };
    let (answer, tools) = match unwatched(provider, request).await {
        Ok(response) if response.tool_calls.iter().any(|call| call.name == TOOL) => {
            (Ok(()), ToolCheck::Works)
        }
        Ok(_) => (Ok(()), ToolCheck::Unused),
        // Refused for what was asked; anything else would only fail a second time.
        Err(
            error @ LlmError::Api {
                status: 400..=499, ..
            },
        ) => match probe(provider, model).await {
            Ok(()) => (Ok(()), ToolCheck::Refused(error)),
            Err(_) => (Err(error), ToolCheck::Untested),
        },
        Err(error) => (Err(error), ToolCheck::Untested),
    };
    CheckReport {
        answer,
        tools,
        facts: provider.facts(model),
    }
}
