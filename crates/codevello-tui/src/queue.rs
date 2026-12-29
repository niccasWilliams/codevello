//! What the user has sent while a turn runs. The turn reads it between two requests; what is
//! left at its end starts the next one.

use async_trait::async_trait;
use codevello_agent::{sift_images, AgentEngine, AttachedFileInfo, Inbox, Prompt};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::watch;

#[derive(Clone)]
pub struct Queue(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    arrivals: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    sent: u64,
    waiting: Vec<(u64, String)>,
    taken: Vec<Taken>,
}

/// A message the turn has read and the timeline does not show yet.
pub struct Taken {
    pub text: String,
    pub attachments: Vec<AttachedFileInfo>,
    /// Why an image did not go along, one sentence each.
    pub problems: Vec<String>,
}

impl Default for Queue {
    fn default() -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            arrivals: watch::Sender::new(0),
        }))
    }
}

impl Queue {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, text: impl Into<String>) {
        {
            let mut state = self.state();
            state.sent += 1;
            let id = state.sent;
            state.waiting.push((id, text.into()));
        }
        self.0.arrivals.send_modify(|count| *count += 1);
    }

    /// Takes back the message sent last; whether there was one.
    pub fn withdraw(&self) -> bool {
        self.state().waiting.pop().is_some()
    }

    pub fn next(&self) -> Option<String> {
        let mut state = self.state();
        (!state.waiting.is_empty()).then(|| state.waiting.remove(0).1)
    }

    pub fn drain(&self) -> Vec<String> {
        let mut state = self.state();
        state.waiting.drain(..).map(|(_, text)| text).collect()
    }

    pub fn texts(&self) -> Vec<String> {
        let state = self.state();
        state.waiting.iter().map(|(_, text)| text.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.state().waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn taken(&self) -> Vec<Taken> {
        std::mem::take(&mut self.state().taken)
    }
}

#[async_trait]
impl Inbox for Queue {
    async fn arrived(&self) {
        let mut arrivals = self.0.arrivals.subscribe();
        while self.is_empty() {
            // The sender lives as long as `self`.
            let _ = arrivals.changed().await;
        }
    }

    async fn take(&self, engine: &AgentEngine) -> Vec<Prompt> {
        let waiting = self.state().waiting.clone();
        let mut ready = Vec::new();
        for (id, text) in waiting {
            let (enriched, attachments) = engine.resolve_mentions(&text).await;
            ready.push((id, enriched, attachments));
        }
        // Nothing waits from here on: a message leaves the queue only together with the return.
        let mut state = self.state();
        let mut prompts = Vec::new();
        for (id, enriched, attachments) in ready {
            let Some(at) = state.waiting.iter().position(|(known, _)| *known == id) else {
                // Withdrawn meanwhile.
                continue;
            };
            let (_, text) = state.waiting.remove(at);
            let (attachments, problems) = sift_images(attachments);
            prompts.push(Prompt::new(enriched, &attachments));
            state.taken.push(Taken {
                text,
                attachments,
                problems,
            });
        }
        prompts
    }
}
