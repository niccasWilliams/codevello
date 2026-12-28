//! Model providers behind one streaming chat interface: OpenAI-compatible gateways,
//! Anthropic, and an offline demo.

mod anthropic;
mod demo;
mod http;
mod openai;
mod sse;
#[cfg(test)]
mod testing;
mod turn;
mod types;

pub use anthropic::AnthropicProvider;
pub use demo::DemoProvider;
pub use openai::OpenAiCompatibleProvider;
pub use types::{
    ChatMessage, ChatRequest, ChatResponse, LlmError, LlmProvider, MessageRole, ModelInfo, Replay,
    StreamEvent, TokenUsage, ToolCall, ToolDefinition,
};

use codevello_core::{ModelProfile, ProviderKind, SecretRedactor};
use std::sync::Arc;

/// Creates the provider a profile asks for.
pub fn build_provider(
    profile: &ModelProfile,
    api_key: Option<String>,
    redactor: SecretRedactor,
) -> Result<Arc<dyn LlmProvider>, LlmError> {
    let profile = profile.clone();
    Ok(match profile.provider {
        ProviderKind::Demo => Arc::new(DemoProvider::new()),
        ProviderKind::Anthropic => Arc::new(AnthropicProvider::new(profile, api_key, redactor)?),
        ProviderKind::OpenAiCompatible | ProviderKind::AzureOpenAi | ProviderKind::Ollama => {
            Arc::new(OpenAiCompatibleProvider::new(profile, api_key, redactor)?)
        }
    })
}

/// Enough for a one-word answer, even from a model that reasons first.
const PROBE_MAX_TOKENS: u32 = 64;

/// Sends a minimal chat request to prove that URL, key and model work together.
pub async fn probe(provider: &dyn LlmProvider, model: &str) -> Result<(), LlmError> {
    let request = ChatRequest {
        model: model.to_owned(),
        messages: vec![ChatMessage::user("Reply with the single word: ok")],
        tools: Vec::new(),
        max_tokens: PROBE_MAX_TOKENS,
        temperature: None,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let drain = async { while rx.recv().await.is_some() {} };
    let (response, ()) = tokio::join!(provider.stream_chat(request, tx), drain);
    response.map(drop)
}
