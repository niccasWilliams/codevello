//! The model a turn talks to: one provider with the limits of its profile.

use codevello_core::{ModelProfile, SecretRedactor};
use codevello_llm::{
    build_provider, ChatMessage, ChatRequest, LlmError, LlmProvider, ToolDefinition,
};
use std::sync::Arc;

/// Open one per profile and keep it: the provider holds the HTTP connections to the endpoint.
#[derive(Clone)]
pub struct Connection {
    pub provider: Arc<dyn LlmProvider>,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub context_window: usize,
}

impl Connection {
    pub fn open(
        profile: &ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        let provider = build_provider(profile, api_key, redactor)?;
        Ok(Self::with_provider(provider, profile))
    }

    /// A connection through `provider`, with the model and limits of `profile`.
    pub fn with_provider(provider: Arc<dyn LlmProvider>, profile: &ModelProfile) -> Self {
        Self {
            provider,
            model: profile.model.clone(),
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            context_window: profile.context_window,
        }
    }

    pub(crate) fn request(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
    ) -> ChatRequest {
        ChatRequest {
            model: self.model.clone(),
            messages,
            tools,
            max_tokens: self.max_tokens,
            temperature: self.temperature,
        }
    }
}
