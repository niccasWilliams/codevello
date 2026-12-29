//! What providers learned about models while talking to them.

use crate::images::{blamed, sees_images};
use crate::openai::Shape;
use crate::types::{ChatRequest, LlmError, ModelInfo};
use codevello_core::{Effort, ImageInput, ModelProfile};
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
    /// Whether it sees images, as the endpoint states it.
    pub(crate) images: Option<bool>,
    /// It refused a request because of images, whatever is stated.
    pub(crate) refused_images: bool,
}

impl Learned {
    /// Whether to send images. What the user set for the connection comes first.
    pub(crate) fn sees_images(&self, setting: ImageInput, model: &str) -> Option<bool> {
        match setting {
            ImageInput::Yes => Some(true),
            ImageInput::No => Some(false),
            ImageInput::Auto if self.refused_images => Some(false),
            ImageInput::Auto => self.images.or_else(|| sees_images(model)),
        }
    }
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
            let silent = model.context_window.is_none()
                && model.efforts.is_empty()
                && model.images.is_none();
            if silent {
                continue;
            }
            self.learn(&model.id, |known| {
                known.window = model.context_window.or(known.window);
                known.images = model.images.or(known.images);
                if !model.efforts.is_empty() {
                    known.efforts = Some(model.efforts.clone());
                }
            });
        }
    }

    /// Notes a model that turned out to see no images, and says so.
    pub(crate) fn learn_refusal(&self, req: &ChatRequest, error: LlmError) -> LlmError {
        let error = blamed(&req.messages, error);
        if matches!(error, LlmError::ImagesUnsupported { .. }) {
            self.learn(&req.model, |known| known.refused_images = true);
        }
        error
    }
}
