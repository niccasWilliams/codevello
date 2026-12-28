//! Provider-neutral chat types shared by every backend.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::mpsc;

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("invalid profile configuration: {0}")]
    Config(String),
    #[error("failed to set up the HTTP client: {0}")]
    HttpInit(String),
    #[error(
        "no API key is stored for this profile; run `/login` or `codevello auth set <profile>`"
    )]
    MissingApiKey,
    #[error("authentication failed (HTTP {0}): the API key is invalid or expired; run `/login`")]
    Unauthorized(u16),
    #[error("request failed: {0}")]
    Network(String),
    #[error("the API returned HTTP {status}: {message}")]
    Api { status: u16, message: String },
    #[error("unexpected response from the model API: {0}")]
    Parse(String),
    /// The provider accepted the request but then stopped it: an error event in the
    /// stream, a content filter or a refusal.
    #[error("the provider aborted the response: {0}")]
    Aborted(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// Always a JSON object when it comes from a provider, because it is sent back to one.
    pub arguments: Value,
    /// Why the arguments the model sent could not be used. `arguments` is then empty, and the
    /// call must be answered with this instead of being run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_error: Option<String>,
}

/// The content of an answer in the provider's own form, for a provider that wants parts
/// of it back unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    /// The model that wrote the blocks; another one gets the plain message.
    pub model: String,
    /// Identifies the conversation the blocks answered; they are only valid behind it.
    pub prefix: u64,
    pub blocks: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<Replay>,
}

impl ChatMessage {
    fn new(role: MessageRole, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            thinking: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            replay: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self::new(MessageRole::System, content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::new(MessageRole::User, content)
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new(MessageRole::Assistant, content)
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            tool_call_id: Some(tool_call_id.into()),
            tool_name: Some(tool_name.into()),
            ..Self::new(MessageRole::Tool, content)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    /// JSON Schema of the tool's arguments.
    pub parameters: Value,
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDefinition>,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    pub total_tokens: usize,
}

/// Incremental output, sent while a response is still being generated.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    ThinkingDelta(String),
    TextDelta(String),
    Usage(TokenUsage),
}

/// The complete model turn; `usage` stays zeroed when the provider reports none.
#[derive(Debug, Clone, Default)]
pub struct ChatResponse {
    pub content: String,
    pub thinking: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub usage: TokenUsage,
    /// The model stopped at the `max_tokens` limit rather than finishing its answer.
    pub truncated: bool,
    /// Set when the answer has to be sent back in the provider's own form.
    pub replay: Option<Replay>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub owned_by: Option<String>,
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Runs one model turn, forwarding deltas to `tx` and returning the assembled response.
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError>;

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError>;
}
