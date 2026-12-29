//! What the next request to the model carries and how much room it takes, for the editor.

use crate::protocol::{params, SessionRef};
use crate::rpc::RpcError;
use crate::server::{locked, Server};
use crate::session::Session;
use codevello_agent::{
    conversation_parts, AgentEngine, ContextPart, ContextPartKind, SavedHistory, Sight,
};
use codevello_core::ContextSourceKind;
use codevello_llm::TokenUsage;
use serde_json::{json, Value};

/// The parts of a request as they were counted last. While a turn runs, the engine is taken,
/// so the turn keeps this current.
#[derive(Default)]
pub(crate) struct Usage {
    parts: Vec<ContextPart>,
    /// The model the images in it were counted for.
    sight: Sight,
    /// The last answer with the request before it, as counted by the provider or, where it does
    /// not say, estimated.
    pub last: TokenUsage,
}

impl Usage {
    async fn count(engine: &AgentEngine, context_window: usize, sight: Sight) -> Self {
        let (parts, last) = engine.next_request(context_window, &sight).await;
        Self { parts, sight, last }
    }

    /// Replaces the conversation in it and leaves the rest.
    pub(crate) fn history_changed(&mut self, history: &SavedHistory) {
        self.parts.retain(|part| !part.is_conversation());
        let conversation = conversation_parts(&history.messages, &self.sight);
        self.parts.extend(conversation);
    }

    pub(crate) fn estimate(&self) -> usize {
        self.parts.iter().map(ContextPart::tokens).sum()
    }
}

impl Server {
    pub(crate) async fn context(&self, request: Value) -> Result<Value, RpcError> {
        let at: SessionRef = params(request)?;
        let session = self.session(&at.session_id)?;
        let config = session.config();
        let (connection, profile) = config.active_model_profile();
        let window = session.window();
        if let Ok(mut engine) = session.engine.try_lock() {
            session.refresh_context(&self.host, &mut engine).await;
            count(&session, &engine).await;
        }
        let usage = locked(&session.usage);
        let reported = usage.last.total_tokens > 0 && !usage.last.estimated;
        let parts: Vec<Value> = usage.parts.iter().map(part).collect();
        Ok(json!({
            "connection": connection,
            "model": profile.model,
            "contextWindow": window.tokens,
            "contextWindowSource": window.source,
            "maxOutputTokens": profile.max_tokens,
            // Nothing is known before the first answer and once the conversation got shorter.
            "reportedTokens": reported.then_some(usage.last.total_tokens),
            "estimatedTokens": usage.estimate(),
            "parts": parts,
        }))
    }
}

/// Counts the request anew at the start of a turn.
pub(crate) async fn count(session: &Session, engine: &AgentEngine) {
    // 0 stands for a window nobody knows, which the engine then assumes.
    let window = session.window().tokens.unwrap_or(0);
    let counted = Usage::count(engine, window, session.sight()).await;
    *locked(&session.usage) = counted;
}

fn part(part: &ContextPart) -> Value {
    json!({
        "kind": kind_id(part.kind),
        "group": if part.is_conversation() { "conversation" } else { "fixed" },
        "label": part.label,
        "path": part.path.as_ref().map(|path| path.to_string_lossy()),
        "count": part.count,
        "tokens": part.tokens(),
    })
}

fn kind_id(kind: ContextPartKind) -> &'static str {
    use ContextPartKind as Kind;
    use ContextSourceKind as Source;
    match kind {
        Kind::SystemPrompt => "systemPrompt",
        Kind::Source(Source::DefaultInstructions) => "defaultInstructions",
        Kind::Source(Source::OrgInstructions) => "organizationInstructions",
        Kind::Source(Source::UserInstructions) => "userInstructions",
        Kind::Source(Source::UserPreferences) => "preferences",
        Kind::Source(Source::TeamInstructions) => "teamInstructions",
        Kind::Source(Source::Environment) => "environment",
        Kind::Source(Source::KnowledgeIndex) => "knowledgeIndex",
        Kind::Source(Source::ProjectRules) => "projectRules",
        Kind::Source(Source::PersonalNotes) => "personalNotes",
        Kind::Source(Source::Repository) => "repository",
        Kind::McpServers => "mcpServers",
        Kind::BuiltinTools => "builtinTools",
        Kind::McpTools => "mcpTools",
        Kind::UserMessages => "userMessages",
        Kind::Answers => "answers",
        Kind::ToolResults => "toolResults",
        Kind::AttachedFiles => "attachedFiles",
        Kind::Images => "images",
    }
}
