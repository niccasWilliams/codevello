//! Provider-neutral chat types shared by every backend.

use async_trait::async_trait;
use codevello_core::{Effort, Image, WireApi};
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
    /// Nothing arrived for as long as the connection allows. Not repeated on its own: the
    /// endpoint may still be working on the first request.
    #[error("request failed: {0}")]
    Timeout(String),
    #[error("the API returned HTTP {status}: {message}")]
    Api { status: u16, message: String },
    /// The conversation does not fit into the model's context window.
    #[error(
        "the conversation is too long for the model: {message}. Start a new conversation, attach \
         less, or choose a model with a larger context window"
    )]
    ContextTooLong {
        message: String,
        /// The limit in tokens, where the endpoint named it.
        limit: Option<usize>,
    },
    /// The model does not see images. Remembered, so that later requests go without them.
    #[error("the model does not take images: {message}. Try again to go on without them")]
    ImagesUnsupported { message: String },
    /// The endpoint takes images, but not one of these.
    #[error("the endpoint refused an image: {message}")]
    ImageRefused { message: String },
    #[error("unexpected response from the model API: {0}")]
    Parse(String),
    /// The provider accepted the request but then stopped it: an error event in the
    /// stream, a content filter or a refusal.
    #[error("the provider aborted the response: {0}")]
    Aborted(String),
    /// Like [`Self::Aborted`], for a reason that usually passes: overload or an internal error.
    #[error("the provider could not finish the response: {0}; try again shortly")]
    Unavailable(String),
}

impl LlmError {
    /// Whether the same request may well succeed a moment later.
    pub(crate) fn is_transient(&self) -> bool {
        matches!(self, Self::Network(_) | Self::Unavailable(_))
    }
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
    /// Shown to the model in front of the text. Only the user's messages have any, and one
    /// without its bytes is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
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
            images: Vec::new(),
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
    /// How long the model should reason; `None` leaves it to the model. A level the model does
    /// not have is replaced by the closest one it has.
    pub effort: Option<Effort>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    /// The whole request, including what the provider had cached.
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    pub total_tokens: usize,
    /// Of `prompt_tokens`, those read from the provider's cache.
    #[serde(default)]
    pub cached_tokens: usize,
    /// Of `completion_tokens`, those the model spent on reasoning.
    #[serde(default)]
    pub reasoning_tokens: usize,
    /// Set when the provider reported nothing and the counts are an estimate.
    #[serde(default)]
    pub estimated: bool,
}

/// How many tokens a model accepts, and how that is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextWindow {
    pub tokens: Option<usize>,
    pub source: WindowSource,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowSource {
    /// The endpoint said so.
    Server,
    /// Set in the connection.
    Configured,
    /// Looked up by the model's name.
    KnownModel,
    #[default]
    Unknown,
}

/// What is known about a model at an endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelFacts {
    pub window: ContextWindow,
    /// Set where a request may be no longer than this although the context window is larger.
    pub input_limit: Option<usize>,
    /// The reasoning efforts it accepts, least first: none for a model without them, `None` while
    /// that is not known.
    pub efforts: Option<Vec<Effort>>,
    /// The request format the endpoint answered; `None` before the first answer and for
    /// providers that have only one.
    pub api: Option<WireApi>,
    /// Whether it sees images; `None` while that is not known.
    pub images: Option<bool>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    pub id: String,
    pub owned_by: Option<String>,
    /// Tokens the model accepts, where the endpoint or its name says.
    pub context_window: Option<usize>,
    /// The reasoning efforts it accepts; empty if there are none or none are known.
    pub efforts: Vec<Effort>,
    /// Whether it can call tools, where the endpoint says.
    pub tools: Option<bool>,
    /// Whether it sees images, where the endpoint or its name says.
    pub images: Option<bool>,
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Runs one model turn, forwarding deltas to `tx` and returning the assembled response.
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError>;

    /// The models to choose from: those the endpoint lists, or the configured ones if it has no
    /// list.
    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError>;

    /// Only what the endpoint itself lists; `None` if it has no list of what can be used.
    async fn served_models(&self) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        self.list_models().await.map(Some)
    }

    /// What is known about `model` by now, without asking the endpoint.
    fn facts(&self, _model: &str) -> ModelFacts {
        ModelFacts::default()
    }

    /// Asks the endpoint for the context window of `model` where that is still open. Costs no
    /// tokens. A failure is not reported: the window then stays unknown.
    async fn look_up(&self, _model: &str) {}
}
