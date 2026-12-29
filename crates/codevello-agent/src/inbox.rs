//! What the user writes while a turn runs, for the model to read before its next request.

use crate::engine::AgentEngine;
use crate::images::Prompt;
use async_trait::async_trait;

/// The messages waiting in a front end.
#[async_trait]
pub trait Inbox: Send + Sync {
    /// Completes as soon as something is there to read, so that nobody waits for a command
    /// while the user has something to say.
    async fn arrived(&self);

    /// Takes what is there to read. A turn may be stopped while this waits for something:
    /// a message counts as taken when this returns and not a moment earlier, so whatever takes
    /// time comes first. The front end is told that they are part of the conversation with
    /// [`crate::AgentEvent::MessagesTaken`]; when the turn was stopped just then, it sees that
    /// by what it handed over.
    async fn take(&self, engine: &AgentEngine) -> Vec<Prompt>;
}
