//! Model providers behind one streaming chat interface: OpenAI-compatible gateways,
//! Anthropic, and an offline demo.

mod anthropic;
mod check;
mod demo;
mod http;
mod images;
mod memory;
mod models;
mod openai;
mod overflow;
mod prefix;
mod sse;
#[cfg(test)]
mod testing;
mod turn;
mod types;

pub use anthropic::AnthropicProvider;
pub use check::{check, CheckReport, ToolCheck};
pub use demo::DemoProvider;
pub use http::idle_timeout;
pub use images::image_tokens;
pub use memory::ModelMemory;
pub use openai::OpenAiCompatibleProvider;
pub use types::{
    ChatMessage, ChatRequest, ChatResponse, ContextWindow, LlmError, LlmProvider, MessageRole,
    ModelFacts, ModelInfo, Replay, StreamEvent, TokenUsage, ToolCall, ToolDefinition, WindowSource,
};

use codevello_core::{ModelProfile, ProviderKind, SecretRedactor};
use std::sync::Arc;

/// Creates the provider a profile asks for.
pub fn build_provider(
    profile: &ModelProfile,
    api_key: Option<String>,
    redactor: SecretRedactor,
) -> Result<Arc<dyn LlmProvider>, LlmError> {
    build_provider_with(profile, api_key, redactor, ModelMemory::default())
}

/// [`build_provider`] with what earlier providers of the same process learned about their
/// endpoints, so that changing a connection does not start by being refused again.
pub fn build_provider_with(
    profile: &ModelProfile,
    api_key: Option<String>,
    redactor: SecretRedactor,
    memory: ModelMemory,
) -> Result<Arc<dyn LlmProvider>, LlmError> {
    let profile = profile.clone();
    Ok(match profile.provider {
        ProviderKind::Demo => Arc::new(DemoProvider::new()),
        ProviderKind::Anthropic => Arc::new(AnthropicProvider::with_memory(
            profile, api_key, redactor, memory,
        )?),
        ProviderKind::OpenAiCompatible | ProviderKind::AzureOpenAi | ProviderKind::Ollama => {
            Arc::new(OpenAiCompatibleProvider::with_memory(
                profile, api_key, redactor, memory,
            )?)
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
        effort: None,
    };
    unwatched(provider, request).await.map(drop)
}

/// The facts about a model that follow from its name alone.
pub fn known_facts(provider: ProviderKind, model: &str) -> ModelFacts {
    let family = models::Family::of(model);
    let facts = family.facts();
    // Claude's efforts are a setting of the Anthropic API; a gateway in front of it may
    // translate them or not.
    let translated = family.claude && provider != ProviderKind::Anthropic;
    ModelFacts {
        images: match provider {
            ProviderKind::Demo => Some(false),
            _ => images::sees_images(model),
        },
        efforts: facts.efforts.filter(|_| !translated),
        ..facts
    }
}

/// A turn whose deltas nobody wants to see.
async fn unwatched(
    provider: &dyn LlmProvider,
    request: ChatRequest,
) -> Result<ChatResponse, LlmError> {
    // Providers carry on when the channel is closed.
    let (deltas, _) = tokio::sync::mpsc::channel(1);
    provider.stream_chat(request, deltas).await
}
