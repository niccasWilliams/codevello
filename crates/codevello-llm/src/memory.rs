//! What providers learned about models while talking to them.

use crate::openai::Shape;
use crate::types::ModelInfo;
use codevello_core::{Effort, ModelProfile};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Shared by the providers of a process. Nothing in it is stored: endpoints change.
#[derive(Clone, Default)]
pub struct ModelMemory(Arc<Mutex<HashMap<(String, String), Learned>>>);

/// What one endpoint taught about one model.
#[derive(Clone, Default)]
pub(crate) struct Learned {
    /// The request shape it accepted, so that a strict gateway is probed only once.
    pub(crate) shape: Option<Shape>,
    pub(crate) window: Option<usize>,
    /// The efforts it names for the model.
    pub(crate) efforts: Option<Vec<Effort>>,
    /// Whether it was asked for the window, with or without success.
    pub(crate) asked: bool,
}

/// The part of [`ModelMemory`] that belongs to the endpoint of one profile.
pub(crate) struct Recall {
    memory: ModelMemory,
    endpoint: String,
}

impl Recall {
    pub(crate) fn new(memory: ModelMemory, profile: &ModelProfile) -> Self {
        // The settings that shape a request are part of the key: what was learned under
        // others must not overrule them.
        let endpoint = format!(
            "{:?} {:?} {:?} {:?} {:?} {}",
            profile.provider,
            profile.wire_api,
            profile.use_max_completion_tokens,
            profile.include_stream_usage,
            profile.api_version,
            profile.base_url.trim(),
        );
        Self { memory, endpoint }
    }

    fn all(&self) -> MutexGuard<'_, HashMap<(String, String), Learned>> {
        self.memory.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn of(&self, model: &str) -> Learned {
        let key = (self.endpoint.clone(), model.to_owned());
        self.all().get(&key).cloned().unwrap_or_default()
    }

    pub(crate) fn learn(&self, model: &str, change: impl FnOnce(&mut Learned)) {
        let key = (self.endpoint.clone(), model.to_owned());
        change(self.all().entry(key).or_default());
    }

    /// Remembers what a model listing says about each model.
    pub(crate) fn learn_listing(&self, models: &[ModelInfo]) {
        for model in models {
            if model.context_window.is_none() && model.efforts.is_empty() {
                continue;
            }
            self.learn(&model.id, |known| {
                known.window = model.context_window.or(known.window);
                if !model.efforts.is_empty() {
                    known.efforts = Some(model.efforts.clone());
                }
            });
        }
    }
}
