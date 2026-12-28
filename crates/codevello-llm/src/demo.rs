//! Offline provider that walks through the agent loop without a network or an API key.

use crate::turn::Turn;
use crate::types::{
    ChatRequest, ChatResponse, LlmError, LlmProvider, MessageRole, ModelFacts, ModelInfo,
    StreamEvent, ToolDefinition,
};
use async_trait::async_trait;
use codevello_core::ModelProfile;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;

/// Pause between streamed words, so the reply visibly streams like a real one.
const WORD_DELAY: Duration = Duration::from_millis(8);

/// Answers in two scripted steps: first it calls the tools it is offered, then it
/// reports what they returned and how to connect a real model.
#[derive(Default)]
pub struct DemoProvider;

impl DemoProvider {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl LlmProvider for DemoProvider {
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        let mut turn = Turn::new(&tx);
        let calls = opening_calls(&req);
        if !calls.is_empty() {
            turn.thinking("Looking at the workspace before answering.\n")
                .await;
            for (index, (name, arguments)) in (0..).zip(&calls) {
                turn.tool_call(index, "", name, &arguments.to_string());
            }
            return Ok(turn.finish());
        }

        let reply = format!(
            "**Demo mode.** No model is connected and nothing leaves this machine.\n\n\
             Tool results:\n{}\n\n\
             To use a real model, add a profile with `base_url` and `model` to the config \
             file, store its key with `/login` and switch to it with `/model`.",
            tool_results(&req)
        );
        for word in reply.split_inclusive(' ') {
            turn.text(word).await;
            tokio::time::sleep(WORD_DELAY).await;
        }
        let prompt_chars: usize = req.messages.iter().map(|m| m.content.len()).sum();
        turn.report_usage(prompt_chars / 4, reply.len() / 4).await;
        Ok(turn.finish())
    }

    fn facts(&self, _model: &str) -> ModelFacts {
        ModelFacts {
            images: Some(false),
            ..ModelFacts::default()
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let (id, owned_by) = (ModelProfile::demo().model, Some("local-demo".to_owned()));
        Ok(vec![ModelInfo {
            id,
            owned_by,
            ..ModelInfo::default()
        }])
    }
}

/// The tool calls that open a turn; empty once their results are in the conversation.
fn opening_calls(req: &ChatRequest) -> Vec<(&str, Value)> {
    let Some(question) = req.messages.last().filter(|m| m.role == MessageRole::User) else {
        return Vec::new();
    };
    let wants_docs = question.content.to_lowercase().contains("doc");
    let call = |tool: &ToolDefinition| match tool.name.as_str() {
        "list_files" => Some(json!({ "max_results": 20 })),
        name if wants_docs && name.contains("docs") => Some(json!({ "query": question.content })),
        _ => None,
    };
    let tools = req.tools.iter();
    tools
        .filter_map(|tool| Some((tool.name.as_str(), call(tool)?)))
        .collect()
}

/// A bullet per result of the latest tool round, shortened to one line each.
fn tool_results(req: &ChatRequest) -> String {
    let newest_first = req.messages.iter().rev();
    let latest = newest_first.take_while(|m| m.role == MessageRole::Tool);
    let mut bullets: Vec<String> = latest
        .map(|result| {
            let name = result.tool_name.as_deref().unwrap_or("tool");
            let output: String = result.content.chars().take(240).collect();
            format!("- `{name}`: {}", output.replace('\n', " "))
        })
        .collect();
    bullets.reverse();
    if bullets.is_empty() {
        "- none".to_owned()
    } else {
        bullets.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ChatMessage;

    fn request(messages: Vec<ChatMessage>, tools: &[&str]) -> ChatRequest {
        let tools = tools.iter().map(|name| ToolDefinition {
            name: (*name).to_owned(),
            description: String::new(),
            parameters: json!({}),
        });
        ChatRequest {
            model: "codevello-demo-v1".into(),
            messages,
            tools: tools.collect(),
            max_tokens: 256,
            temperature: None,
            effort: None,
        }
    }

    async fn chat(req: ChatRequest) -> ChatResponse {
        let (tx, _rx) = mpsc::channel(1024);
        DemoProvider::new().stream_chat(req, tx).await.unwrap()
    }

    #[tokio::test]
    async fn calls_the_offered_tools_first() {
        let question = vec![ChatMessage::user("Where are the docs for this?")];
        let response = chat(request(
            question,
            &["list_files", "edit_file", "mcp_search_docs"],
        ))
        .await;
        let called: Vec<_> = response
            .tool_calls
            .iter()
            .map(|call| call.name.as_str())
            .collect();
        assert_eq!(called, ["list_files", "mcp_search_docs"]);
        assert_eq!(response.content, "");
    }

    #[tokio::test]
    async fn reports_tool_results_and_how_to_connect_a_model() {
        let messages = vec![
            ChatMessage::user("hi"),
            ChatMessage::tool_result("demo_call_0", "list_files", "src/main.rs\nREADME.md"),
        ];
        let response = chat(request(messages, &["list_files"])).await;
        assert!(response.tool_calls.is_empty());
        assert!(response
            .content
            .contains("- `list_files`: src/main.rs README.md"));
        assert!(response.content.contains("`base_url`"));
        assert!(response.usage.total_tokens > 0);
    }

    #[tokio::test]
    async fn answers_directly_when_no_tool_is_offered() {
        let response = chat(request(vec![ChatMessage::user("hi")], &[])).await;
        assert!(response.tool_calls.is_empty() && response.content.contains("- none"));
    }
}
