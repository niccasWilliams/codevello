//! The model a turn talks to: one provider with the limits of its profile.

use crate::images::Sight;
use codevello_core::{Effort, ImageInput, ModelProfile, SecretRedactor};
use codevello_llm::{
    build_provider_with, known_facts, ChatMessage, ChatRequest, ContextWindow, LlmError,
    LlmProvider, ModelFacts, ModelMemory, ToolDefinition, WindowSource,
};
use std::sync::Arc;
use std::time::Duration;

/// Share of the context window, in percent, at which a turn compacts on its own.
const AUTO_COMPACT_PERCENT: usize = 80;
/// The same where the endpoint limits the input by itself and leaves the output its own room.
const INPUT_LIMIT_PERCENT: usize = 95;
/// Planned with while nobody knows better, and never shown as a fact. A model with less says
/// so when it refuses a request, which compacts the conversation.
const ASSUMED_WINDOW: usize = 128_000;
/// How long a turn waits to learn the context window. It goes on without.
const LOOK_UP_PATIENCE: Duration = Duration::from_secs(5);

/// Open one per profile and keep it: the provider holds the HTTP connections to the endpoint.
#[derive(Clone)]
pub struct Connection {
    pub provider: Arc<dyn LlmProvider>,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub effort: Option<Effort>,
    configured_window: Option<usize>,
}

impl Connection {
    pub fn open(
        profile: &ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        Self::open_with(profile, api_key, redactor, ModelMemory::default())
    }

    /// [`Self::open`] with what earlier connections learned about their endpoints.
    pub fn open_with(
        profile: &ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
        memory: ModelMemory,
    ) -> Result<Self, LlmError> {
        let provider = build_provider_with(profile, api_key, redactor, memory)?;
        Ok(Self::with_provider(provider, profile))
    }

    /// A connection through `provider`, with the model and limits of `profile`.
    pub fn with_provider(provider: Arc<dyn LlmProvider>, profile: &ModelProfile) -> Self {
        Self {
            provider,
            model: profile.model.clone(),
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            effort: profile.reasoning_effort,
            configured_window: profile.context_window.filter(|tokens| *tokens > 0),
        }
    }

    /// What is known about the model by now, the settings of the connection included.
    pub fn facts(&self) -> ModelFacts {
        self.facts_of(&self.model)
    }

    /// [`Self::facts`] for another model of the same connection.
    pub fn facts_of(&self, model: &str) -> ModelFacts {
        let facts = self.provider.facts(model);
        let window = resolved(self.configured_window, facts.window);
        ModelFacts { window, ..facts }
    }

    /// Whether the model sees images; asks the endpoint if nobody knows yet, which costs no
    /// tokens.
    pub async fn sees_images(&self) -> Option<bool> {
        if self.facts().images.is_none() {
            self.look_up().await;
        }
        self.facts().images
    }

    pub(crate) fn sight(&self) -> Sight {
        Sight {
            model: self.model.clone(),
            sees: self.facts().images != Some(false),
        }
    }

    /// Asks the endpoint for the context window if it is still open. Costs no tokens.
    pub(crate) async fn look_up(&self) {
        let asked = self.provider.look_up(&self.model);
        let _ = tokio::time::timeout(LOOK_UP_PATIENCE, asked).await;
    }

    /// The context window to plan with.
    pub(crate) fn planned_window(&self) -> usize {
        self.facts().window.tokens.unwrap_or(ASSUMED_WINDOW)
    }

    /// The longest answer to ask for. The input shares the window with it, so on a small model
    /// a generous `max_tokens` would leave no room for a question.
    pub(crate) fn output_limit(&self) -> u32 {
        let half = u32::try_from(self.planned_window() / 2).unwrap_or(u32::MAX);
        self.max_tokens.min(half.max(1))
    }

    /// The size of a request, in tokens, at which the history should be summarised first.
    pub(crate) fn compact_at(&self) -> usize {
        let facts = self.facts();
        let window = facts.window.tokens.unwrap_or(ASSUMED_WINDOW);
        let nearly_full = window / 100 * AUTO_COMPACT_PERCENT;
        let input = facts.input_limit.unwrap_or(usize::MAX);
        nearly_full.min(input / 100 * INPUT_LIMIT_PERCENT)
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
            max_tokens: self.output_limit(),
            temperature: self.temperature,
            effort: self.effort,
        }
    }
}

/// What can be said about a model of `profile` without a connection to its endpoint.
pub fn facts_by_name(profile: &ModelProfile, model: &str) -> ModelFacts {
    let facts = known_facts(profile.provider, model);
    let configured = profile.context_window.filter(|tokens| *tokens > 0);
    let window = resolved(configured, facts.window);
    let images = match profile.images {
        ImageInput::Auto => facts.images,
        ImageInput::Yes => Some(true),
        ImageInput::No => Some(false),
    };
    ModelFacts {
        window,
        images,
        ..facts
    }
}

/// The window that holds: a configured one, unless the endpoint itself says it takes less.
fn resolved(configured: Option<usize>, known: ContextWindow) -> ContextWindow {
    let Some(configured) = configured else {
        return known;
    };
    let stricter = known.tokens.is_some_and(|tokens| tokens < configured);
    if known.source == WindowSource::Server && stricter {
        return known;
    }
    ContextWindow {
        tokens: Some(configured),
        source: WindowSource::Configured,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_llm::DemoProvider;

    fn connection(model: &str, window: Option<usize>, max_tokens: u32) -> Connection {
        let profile = ModelProfile {
            model: model.into(),
            context_window: window,
            max_tokens,
            ..ModelProfile::default()
        };
        Connection::open(&profile, None, SecretRedactor::new()).unwrap()
    }

    #[test]
    fn a_configured_window_holds_unless_the_endpoint_takes_less() {
        let known = |tokens, source| ContextWindow {
            tokens: Some(tokens),
            source,
        };
        let (server, by_name) = (WindowSource::Server, WindowSource::KnownModel);
        let configured = known(100, WindowSource::Configured);
        let cases = [
            (Some(100), ContextWindow::default(), configured),
            (Some(100), known(50, server), known(50, server)),
            (Some(100), known(200, server), configured),
            (Some(100), known(50, by_name), configured),
            (None, known(50, by_name), known(50, by_name)),
            (None, ContextWindow::default(), ContextWindow::default()),
        ];
        for (set, stated, expected) in cases {
            assert_eq!(resolved(set, stated), expected, "{set:?} {stated:?}");
        }
    }

    #[test]
    fn plans_within_the_limits_of_the_model() {
        // (model, configured window, max tokens, longest answer, size to compact at)
        let cases = [
            ("m", Some(8_192), 8_192, 4_096, 6_480),
            ("m", None, 8_192, 8_192, 102_400),
            ("gpt-5", None, 8_192, 8_192, 258_400),
        ];
        for (model, window, max_tokens, output, compact_at) in cases {
            let connection = connection(model, window, max_tokens);
            assert_eq!(connection.output_limit(), output, "{model}");
            assert_eq!(connection.compact_at(), compact_at, "{model}");
        }
    }

    #[test]
    fn an_unknown_window_is_not_stated() {
        let unknown =
            Connection::with_provider(Arc::new(DemoProvider::new()), &ModelProfile::default());
        assert_eq!(unknown.facts().window, ContextWindow::default());
    }
}
