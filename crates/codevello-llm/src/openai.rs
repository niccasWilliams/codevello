//! OpenAI-compatible endpoints, which also covers Azure, Ollama and company gateways.
//!
//! Two request formats are in use, `/chat/completions` and `/responses`. A gateway may have
//! only the first, a newer model may take tools only through the second, and nothing tells in
//! advance. So a request that is refused for its format is put differently and sent again. That
//! happens before any part of an answer has arrived; no tool call can come of it twice.

mod chat;
mod limits;
mod responses;
mod shape;

use crate::http::{self, Http, Retries};
use crate::memory::{ModelMemory, Recall};
use crate::models::Family;
use crate::sse::EventStream;
use crate::turn::Turn;
use crate::types::{
    ChatRequest, ChatResponse, ContextWindow, LlmError, LlmProvider, ModelFacts, ModelInfo, Replay,
    StreamEvent, WindowSource,
};
use async_trait::async_trait;
use codevello_core::{AuthType, Effort, ModelProfile, ProviderKind, SecretRedactor, WireApi};
use reqwest::header::{HeaderMap, CONTENT_TYPE};
use reqwest::{Response, Url};
use responses::Reader;
use serde_json::Value;
pub(crate) use shape::Shape;
use shape::{wants_responses, Detours, Offer, Route};
use tokio::sync::mpsc;

const CHAT: &str = "/chat/completions";
const RESPONSES: &str = "/responses";
const AZURE_API_VERSION: &str = "2024-10-21";
/// One per optional request feature an endpoint may reject, and the change of route.
const MAX_ADAPTATIONS: usize = 6;

pub struct OpenAiCompatibleProvider {
    http: Http,
    recall: Recall,
}

/// A request that was accepted.
struct Accepted {
    response: Response,
    route: Route,
    /// The fingerprint of the conversation it sent.
    prefix: u64,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        profile: ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        Self::with_memory(profile, api_key, redactor, ModelMemory::default())
    }

    pub(crate) fn with_memory(
        profile: ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
        memory: ModelMemory,
    ) -> Result<Self, LlmError> {
        let pauses = memory.pauses.clone();
        let recall = Recall::new(memory, &profile);
        let mut http = Http::new(profile, api_key, redactor)?;
        http.pauses = pauses;
        Ok(Self { http, recall })
    }

    fn is(&self, provider: ProviderKind) -> bool {
        self.http.profile.provider == provider
    }

    fn host(&self) -> Option<String> {
        let url = Url::parse(self.http.profile.base_url.trim()).ok()?;
        url.host_str().map(str::to_owned)
    }

    fn is_openai(&self) -> bool {
        self.host().is_some_and(|host| host == "api.openai.com")
    }

    /// Whether the provider itself answers, which is known to have the Responses API.
    fn is_official(&self) -> bool {
        let azure = [
            ".openai.azure.com",
            ".cognitiveservices.azure.com",
            ".services.ai.azure.com",
        ];
        let host = self.host().unwrap_or_default();
        self.is_openai() || azure.iter().any(|domain| host.ends_with(domain))
    }

    fn headers(&self) -> Result<HeaderMap, LlmError> {
        let key = self.http.key();
        let credential = match self.http.profile.auth_type {
            AuthType::None => None,
            // A local Ollama server needs no key, whatever the profile's auth type says.
            _ if key.is_err() && self.is(ProviderKind::Ollama) => None,
            AuthType::Bearer => Some(("authorization", format!("Bearer {}", key?))),
            AuthType::ApiKeyHeader | AuthType::CustomHeader => {
                let name = http::setting(self.http.profile.auth_header_name.as_deref());
                Some((name.unwrap_or("api-key"), key?.to_owned()))
            }
        };
        self.http.headers(credential)
    }

    /// Builds an endpoint URL from the API root, which is `base_url` minus a pasted route,
    /// and adds the `api-version` query where one applies.
    fn url(&self, route: impl FnOnce(&str) -> String) -> Result<Url, LlmError> {
        let profile = &self.http.profile;
        let route = |path: &str| {
            let root = path.strip_suffix(CHAT).or(path.strip_suffix(RESPONSES));
            route(root.unwrap_or(path))
        };
        let mut url = http::url(&profile.base_url, route)?;
        let deployment = self.is(ProviderKind::AzureOpenAi) && url.path().contains("/deployments/");
        let version = http::setting(profile.api_version.as_deref());
        let version = version.or(deployment.then_some(AZURE_API_VERSION));
        let already_set = url.query_pairs().any(|(key, _)| key == "api-version");
        if let Some(version) = version.filter(|_| !already_set) {
            url.query_pairs_mut().append_pair("api-version", version);
        }
        Ok(url)
    }

    fn chat_url(&self, model: &str) -> Result<Url, LlmError> {
        let azure = self.is(ProviderKind::AzureOpenAi);
        self.url(|root| {
            // An Azure resource URL still needs the deployment; a pasted deployment URL
            // or the `/openai/v1` surface already routes by itself.
            if azure && !root.contains("/deployments/") && !root.ends_with("/v1") {
                let resource = root.trim_end_matches("/openai");
                format!("{resource}/openai/deployments/{model}{CHAT}")
            } else {
                format!("{root}{CHAT}")
            }
        })
    }

    fn responses_url(&self) -> Result<Url, LlmError> {
        let azure = self.is(ProviderKind::AzureOpenAi);
        let mut url = self.url(|root| {
            if !azure || root.ends_with("/v1") {
                return format!("{root}{RESPONSES}");
            }
            // Azure serves this route beside the deployments, not below one.
            let resource = root.split("/openai").next().unwrap_or_default();
            format!("{resource}/openai/v1{RESPONSES}")
        })?;
        if azure {
            // That surface has no dated versions and refuses them.
            let is_dated = |(key, value): &(String, String)| {
                key == "api-version" && value.starts_with(|c: char| c.is_ascii_digit())
            };
            let query: Vec<_> = url.query_pairs().into_owned().collect();
            let kept: Vec<_> = query.into_iter().filter(|pair| !is_dated(pair)).collect();
            url.set_query(None);
            if !kept.is_empty() {
                url.query_pairs_mut().extend_pairs(kept);
            }
        }
        Ok(url)
    }

    /// The name `/responses` knows the model by: with an Azure deployment in the address, the
    /// name of the deployment, which `/chat/completions` takes from there.
    fn served_model<'a>(&'a self, model: &'a str) -> &'a str {
        let base_url = &self.http.profile.base_url;
        let deployment = base_url.split_once("/deployments/");
        let deployment = deployment.filter(|_| self.is(ProviderKind::AzureOpenAi));
        let name = deployment.and_then(|(_, rest)| rest.split(['/', '?']).next());
        name.filter(|name| !name.is_empty()).unwrap_or(model)
    }

    fn shape(&self, model: &str) -> Shape {
        let known = self.recall.of(model).shape;
        known.unwrap_or_else(|| Shape::guess(&self.http.profile, model, self.is_official()))
    }

    /// Posts the request, reshaping it when the endpoint refuses how it is put.
    async fn post(&self, req: &ChatRequest, retries: &mut Retries) -> Result<Accepted, LlmError> {
        let headers = self.headers()?;
        let listed = self.recall.of(&req.model).efforts;
        let mut shape = self.shape(&req.model);
        let mut detours = Detours::from(shape.route, self.http.profile.wire_api);
        // Whether `/chat/completions` sent the request to the other route, and whether that one
        // turned out to be missing.
        let (mut referred, mut missing) = (false, false);
        let mut attempts = 0;
        loop {
            let effort = shape.effort(req, listed.as_deref());
            let (url, body, prefix) = match shape.route {
                Route::Chat => (
                    self.chat_url(&req.model)?,
                    chat::body(req, &shape, effort),
                    0,
                ),
                Route::Responses => {
                    let model = self.served_model(&req.model);
                    let (body, prefix) = responses::body(req, model, &shape, effort);
                    (self.responses_url()?, body, prefix)
                }
            };
            let result = self.http.send(&url, &headers, Some(&body), retries).await;
            let result = result.map_err(|error| self.recall.learn_refusal(req, error));
            let next = if attempts >= MAX_ADAPTATIONS {
                None
            } else if detours.chat && shape.route == Route::Responses && is_missing(&result) {
                (detours.chat, missing) = (false, true);
                let mut chat = shape.on(Route::Chat);
                chat.no_effort_with_tools = referred;
                Some(chat)
            } else {
                let why = refused(&result);
                why.and_then(|why| shape.adapted(why, req, effort, &mut detours))
            };
            if let Some(next) = next {
                tracing::debug!(
                    ?next,
                    "the endpoint refused the shape of the request; adapting"
                );
                if shape.route == Route::Chat && next.route == Route::Responses {
                    (detours.chat, referred) = (true, true);
                }
                shape = next;
                attempts += 1;
                continue;
            }
            let route = shape.route;
            let response = result.map_err(|error| explained(error, route, missing))?;
            self.recall
                .learn(&req.model, |known| known.shape = Some(shape));
            return Ok(Accepted {
                response,
                route,
                prefix,
            });
        }
    }

    /// One attempt at an answer, up to where `turn` can be finished.
    async fn attempt(
        &self,
        req: &ChatRequest,
        turn: &mut Turn<'_>,
        reader: &mut Reader,
        retries: &mut Retries,
    ) -> Result<(Route, u64), LlmError> {
        let Accepted {
            response,
            route,
            prefix,
        } = self.post(req, retries).await?;
        let media_type = response.headers().get(CONTENT_TYPE);
        // A gateway that cannot stream answers with a single JSON document.
        if media_type.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json")) {
            let document: Value = self.http.json(response).await?;
            match route {
                Route::Chat => self.apply_chat(&document, turn).await?,
                Route::Responses => {
                    let failed = reader.finish(&document, turn).await;
                    failed.map_err(|error| self.http.aborted(&error))?;
                }
            }
            turn.finished = true;
            return Ok((route, prefix));
        }
        let mut events = EventStream::new(&self.http, response);
        // Some gateways keep the connection open afterwards, so the last event ends the loop.
        while let Some(data) = events.next().await? {
            if data == "[DONE]" {
                turn.finished |= route == Route::Chat;
                break;
            }
            let event: Value = match serde_json::from_str(&data) {
                Ok(event) => event,
                Err(error) => {
                    tracing::debug!(%error, "skipping an undecodable stream event");
                    continue;
                }
            };
            match route {
                Route::Chat => self.apply_chat(&event, turn).await?,
                Route::Responses => {
                    let failed = reader.apply(&event, turn).await;
                    failed.map_err(|error| self.http.aborted(&error))?;
                    if turn.finished {
                        break;
                    }
                }
            }
        }
        turn.ended()?;
        Ok((route, prefix))
    }

    async fn apply_chat(&self, chunk: &Value, turn: &mut Turn<'_>) -> Result<(), LlmError> {
        if !chunk["error"].is_null() {
            return Err(self.http.aborted(&chunk["error"]));
        }
        chat::apply(chunk, turn).await
    }

    /// The models as the endpoint lists them.
    async fn list(&self) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        // Azure lists base models, not the deployment names a request has to use.
        if self.is(ProviderKind::AzureOpenAi) {
            return Ok(None);
        }
        let url = self.url(|root| format!("{root}/models"))?;
        let models = self.http.list_models(&url, &self.headers()?).await?;
        self.recall
            .learn_listing(models.as_deref().unwrap_or_default());
        Ok(models)
    }

    fn with_facts(&self, mut models: Vec<ModelInfo>) -> Vec<ModelInfo> {
        for model in &mut models {
            let facts = self.facts(&model.id);
            model.context_window = facts.window.tokens;
            model.efforts = facts.efforts.unwrap_or_default();
            model.images = facts.images;
        }
        models
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatibleProvider {
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        let mut retries = Retries::default();
        loop {
            let mut turn = Turn::new(&tx).with_inline_thinking();
            let mut reader = Reader::default();
            let done = self
                .attempt(&req, &mut turn, &mut reader, &mut retries)
                .await;
            turn.flush().await;
            let (route, prefix) = match done {
                Ok(done) => done,
                // Once something was shown, saying it again would be a second answer.
                Err(error) if error.is_transient() && !turn.has_started() => {
                    if self.http.pause(&mut retries, None).await {
                        continue;
                    }
                    return Err(error);
                }
                Err(error) => {
                    self.learn_limit(&req.model, &error);
                    return Err(error);
                }
            };
            let mut response = turn.finish();
            if route == Route::Responses {
                let blocks = reader.into_replay(&response);
                response.replay = blocks.map(|blocks| Replay {
                    model: req.model.clone(),
                    prefix,
                    blocks,
                });
            }
            return Ok(response);
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let served = self.list().await?;
        let models = served.unwrap_or_else(|| self.http.configured_models());
        Ok(self.with_facts(models))
    }

    async fn served_models(&self) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        Ok(self.list().await?.map(|models| self.with_facts(models)))
    }

    fn facts(&self, model: &str) -> ModelFacts {
        let known = self.recall.of(model);
        let mut facts = Family::of(model).facts();
        if known.window.is_some() {
            facts.window = ContextWindow {
                tokens: known.window,
                source: WindowSource::Server,
            };
        }
        let shape = self.shape(model);
        facts.efforts = match shape.offered(model, known.efforts.as_deref()) {
            // An agent always sends tools.
            _ if shape.no_effort_with_tools => Some(vec![Effort::None]),
            Offer::Only(efforts) => Some(efforts),
            Offer::Unknown => None,
        };
        facts.images = known.sees_images(self.http.profile.images, model);
        facts.api = known.shape.map(|shape| WireApi::from(shape.route));
        facts
    }

    async fn look_up(&self, model: &str) {
        let known = self.recall.of(model);
        // Ollama settles on a window only when it loads the model.
        let settled = known.window.is_some() || (known.asked && !self.is(ProviderKind::Ollama));
        if settled {
            return;
        }
        // Noted first: a caller that runs out of patience must not wait again next time.
        self.recall.learn(model, |known| known.asked = true);
        let window = self.stated_window(model).await;
        self.recall
            .learn(model, |known| known.window = window.or(known.window));
    }
}

impl OpenAiCompatibleProvider {
    /// Remembers the limit an endpoint named when it refused a conversation as too long.
    fn learn_limit(&self, model: &str, error: &LlmError) {
        if let LlmError::ContextTooLong {
            limit: Some(limit), ..
        } = error
        {
            self.recall
                .learn(model, |known| known.window = Some(*limit));
        }
    }
}

/// Whether the endpoint does not have the route at all. A web server in front of it may answer
/// every unknown path with its start page.
fn is_missing(result: &Result<Response, LlmError>) -> bool {
    match result {
        Err(LlmError::Api { status, .. }) => [404, 405, 501].contains(status),
        Ok(response) => {
            let media_type = response.headers().get(CONTENT_TYPE);
            media_type.is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"))
        }
        Err(_) => false,
    }
}

/// Why the endpoint refused a request as it was put. Models that are only served elsewhere are
/// refused as not found.
fn refused(result: &Result<Response, LlmError>) -> Option<&str> {
    match result {
        Err(LlmError::Api {
            status: 404,
            message,
        }) if wants_responses(message) => Some(message),
        result => http::rejection(result),
    }
}

fn blames_reasoning(message: &str) -> bool {
    wants_responses(message) || message.contains("reasoning_effort")
}

/// Adds what to do about a model and an endpoint that do not get along.
fn explained(error: LlmError, route: Route, missing: bool) -> LlmError {
    let LlmError::Api { status, message } = error else {
        return error;
    };
    let hint = match route {
        Route::Chat if missing && blames_reasoning(&message) => {
            " (this model calls tools only through the Responses API, which this endpoint does \
             not offer; choose another model or ask whoever runs the endpoint for `/responses`)"
        }
        Route::Chat if [400, 404].contains(&status) && wants_responses(&message) => {
            " (set `wire_api` of the connection to \"auto\" or \"responses\")"
        }
        _ => "",
    };
    LlmError::Api {
        status,
        message: format!("{message}{hint}"),
    }
}

#[cfg(test)]
mod tests;
