//! Asks an endpoint how long a conversation its model accepts, and on the way whether it sees
//! images. The API has no field for it,
//! so every kind of server has its own place.

use super::OpenAiCompatibleProvider;
use crate::http::tokens_at;
use crate::images::stated;
use crate::types::LlmProvider as _;
use codevello_core::{is_loopback, ProviderKind};
use reqwest::header::HeaderMap;
use reqwest::Url;
use serde_json::{json, Value};

impl OpenAiCompatibleProvider {
    /// The context window as the endpoint states it.
    pub(super) async fn stated_window(&self, model: &str) -> Option<usize> {
        let headers = self.headers().ok()?;
        if self.is(ProviderKind::AzureOpenAi) || self.is_openai() {
            return None;
        }
        if self.is(ProviderKind::Ollama) {
            return self.ollama_window(model, &headers).await;
        }
        let listed = self.list().await.ok()?;
        let listed = listed.into_iter().flatten().find(|card| card.id == model);
        if let Some(window) = listed.and_then(|card| card.context_window) {
            return Some(window);
        }
        if let Some(window) = self.litellm_window(model, &headers).await {
            return Some(window);
        }
        let base_url = Url::parse(self.http.profile.base_url.trim()).ok()?;
        if !is_loopback(&base_url) {
            return None;
        }
        match self.lm_studio_window(model, &headers).await {
            None => self.ollama_window(model, &headers).await,
            window => window,
        }
    }

    /// `path` below the server's own root, which `/v1` is a part of.
    fn beside(&self, path: &str) -> Option<Url> {
        let route = |root: &str| format!("{}{path}", root.strip_suffix("/v1").unwrap_or(root));
        self.url(route).ok()
    }

    async fn litellm_window(&self, model: &str, headers: &HeaderMap) -> Option<usize> {
        let url = self.url(|root| format!("{root}/model/info")).ok()?;
        let answer = self.http.aside(url, headers, None).await?;
        let mut models = answer["data"].as_array()?.iter();
        let card = models.find(|card| card["model_name"] == model)?;
        self.learn_images(model, stated(card));
        tokens_at(card, &["/model_info/max_input_tokens"])
    }

    async fn lm_studio_window(&self, model: &str, headers: &HeaderMap) -> Option<usize> {
        let answer = self
            .http
            .aside(self.beside("/api/v0/models")?, headers, None);
        let answer = answer.await?;
        let mut models = answer["data"].as_array()?.iter();
        let card = models.find(|card| card["id"] == model)?;
        self.learn_images(model, card["type"].as_str().map(|kind| kind == "vlm"));
        // A model is usually loaded with less than it could take.
        tokens_at(card, &["/loaded_context_length", "/max_context_length"])
    }

    /// What the loaded model runs with, or what its definition asks for. Not the most it was
    /// trained for: Ollama silently drops whatever exceeds the window it runs with.
    async fn ollama_window(&self, model: &str, headers: &HeaderMap) -> Option<usize> {
        let loaded = self.http.aside(self.beside("/api/ps")?, headers, None);
        if let Some(loaded) = loaded.await {
            let tagged = format!("{model}:latest");
            let is_it = |card: &&Value| {
                let name = &card["name"];
                name == model || *name == tagged
            };
            let mut models = loaded["models"].as_array().into_iter().flatten();
            if let Some(window) = models
                .find(is_it)
                .and_then(|m| tokens_at(m, &["/context_length"]))
            {
                if self.facts(model).images.is_none() {
                    self.ollama_definition(model, headers).await;
                }
                return Some(window);
            }
        }
        let shown = self.ollama_definition(model, headers).await?;
        let mut parameters = shown["parameters"].as_str()?.lines();
        let window = parameters.find_map(|line| line.trim().strip_prefix("num_ctx"))?;
        window.trim().parse().ok()
    }

    async fn ollama_definition(&self, model: &str, headers: &HeaderMap) -> Option<Value> {
        let question = json!({ "model": model });
        let shown = self
            .http
            .aside(self.beside("/api/show")?, headers, Some(&question));
        let shown = shown.await?;
        let abilities = shown["capabilities"].as_array();
        self.learn_images(
            model,
            abilities.map(|all| all.iter().any(|one| one == "vision")),
        );
        Some(shown)
    }

    fn learn_images(&self, model: &str, stated: Option<bool>) {
        self.recall
            .learn(model, |known| known.images = stated.or(known.images));
    }
}
