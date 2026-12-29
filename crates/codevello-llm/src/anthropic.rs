//! Anthropic Messages API.

mod replay;

use crate::http::{self, Http, Retries};
use crate::images::encoded;
use crate::memory::{ModelMemory, Recall};
use crate::models::Family;
use crate::prefix::Prefix;
use crate::sse::EventStream;
use crate::turn::{count, text, Turn};
use crate::types::{
    ChatMessage, ChatRequest, ChatResponse, ContextWindow, LlmError, LlmProvider, MessageRole,
    ModelFacts, ModelInfo, Replay, StreamEvent, TokenUsage, ToolCall, ToolDefinition, WindowSource,
};
use async_trait::async_trait;
use codevello_core::{AuthType, Effort, Image, ModelProfile, SecretRedactor, Thinking};
use replay::Recorder;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Response, Url};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;

const DEFAULT_BASE_URL: &str = "https://api.anthropic.com/v1";
const API_VERSION: &str = "2023-06-01";
const MESSAGES: &str = "/messages";
/// The smallest thinking budget the API accepts.
const MIN_THINKING_TOKENS: u32 = 1_024;

pub struct AnthropicProvider {
    http: Http,
    /// Cleared once the API has rejected `temperature`, as current Claude models do.
    temperature: AtomicBool,
    /// Cleared once an endpoint has rejected the cache marks, as some gateways may.
    caching: AtomicBool,
    recall: Recall,
}

impl AnthropicProvider {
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
        Ok(Self {
            http,
            temperature: AtomicBool::new(true),
            caching: AtomicBool::new(true),
            recall,
        })
    }

    /// The efforts of `model`: as the API lists them, else as documented.
    fn efforts(&self, model: &str) -> Vec<Effort> {
        let listed = self.recall.of(model).efforts;
        listed.unwrap_or_else(|| Family::of(model).efforts)
    }

    fn headers(&self) -> Result<HeaderMap, LlmError> {
        let profile = &self.http.profile;
        let name = http::setting(profile.auth_header_name.as_deref()).unwrap_or("x-api-key");
        let credential = match profile.auth_type {
            AuthType::None => None,
            _ => Some((name, self.http.key()?.to_owned())),
        };
        let mut headers = self.http.headers(credential)?;
        let version = headers.entry("anthropic-version");
        version.or_insert(HeaderValue::from_static(API_VERSION));
        Ok(headers)
    }

    /// `endpoint` under the API root, which is `base_url` minus a pasted `/messages`.
    fn url(&self, endpoint: &str) -> Result<Url, LlmError> {
        let base_url = http::setting(Some(&self.http.profile.base_url));
        let route = |path: &str| format!("{}{endpoint}", path.trim_end_matches(MESSAGES));
        http::url(base_url.unwrap_or(DEFAULT_BASE_URL), route)
    }

    async fn apply(
        &self,
        event: &Value,
        turn: &mut Turn<'_>,
        recorder: &mut Recorder,
    ) -> Result<(), LlmError> {
        let index = event["index"].as_u64().unwrap_or(0);
        let (block, delta) = (&event["content_block"], &event["delta"]);
        match text(&event["type"]) {
            "message_start" => {
                let usage = &event["message"]["usage"];
                // The API counts what it reads from or writes to its cache separately.
                let cached = count(&usage["cache_read_input_tokens"]);
                let written = count(&usage["cache_creation_input_tokens"]);
                let input = count(&usage["input_tokens"]);
                turn.usage(TokenUsage {
                    prompt_tokens: input.saturating_add(cached).saturating_add(written),
                    cached_tokens: cached,
                    ..TokenUsage::default()
                })
                .await;
            }
            "content_block_start" => {
                recorder.start(index, block);
                if block["type"] == "tool_use" {
                    turn.tool_call(index, text(&block["id"]), text(&block["name"]), "");
                }
            }
            "content_block_delta" => {
                recorder.delta(index, delta);
                turn.text(text(&delta["text"])).await;
                turn.thinking(text(&delta["thinking"])).await;
                if let Some(arguments) = delta["partial_json"].as_str() {
                    turn.tool_call(index, "", "", arguments);
                }
            }
            "message_delta" => {
                // The input size was reported by `message_start` and is not repeated here.
                let output_tokens = count(&event["usage"]["output_tokens"]);
                turn.usage(TokenUsage {
                    completion_tokens: output_tokens,
                    ..turn.response.usage.clone()
                })
                .await;
                let stop_reason = text(&delta["stop_reason"]);
                turn.finished |= !stop_reason.is_empty();
                match stop_reason {
                    "max_tokens" => turn.truncated = true,
                    "refusal" => {
                        return Err(LlmError::Aborted("the model declined to answer".into()))
                    }
                    _ => {}
                }
            }
            "error" => return Err(self.http.aborted(&event["error"])),
            _ => {}
        }
        Ok(())
    }
}

#[async_trait]
impl LlmProvider for AnthropicProvider {
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        let mut retries = Retries::default();
        loop {
            let mut turn = Turn::new(&tx);
            let failed = match self.attempt(&req, &mut turn, &mut retries).await {
                Ok((recorder, prefix)) => {
                    let mut response = turn.finish();
                    response.replay = recorder.finish(&response).map(|blocks| Replay {
                        model: req.model,
                        prefix,
                        blocks,
                    });
                    return Ok(response);
                }
                Err(error) => error,
            };
            // Once something was shown, saying it again would be a second answer.
            let again = failed.is_transient() && !turn.has_started();
            if !again || !self.http.pause(&mut retries, None).await {
                return Err(failed);
            }
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let served = self.served_models().await?;
        Ok(served.unwrap_or_else(|| self.with_facts(self.http.configured_models())))
    }

    async fn served_models(&self) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        let mut url = self.url("/models")?;
        url.query_pairs_mut().append_pair("limit", "1000");
        let listed = self.http.list_models(&url, &self.headers()?).await?;
        let Some(models) = listed else {
            return Ok(None);
        };
        self.recall.learn_listing(&models);
        Ok(Some(self.with_facts(models)))
    }

    fn facts(&self, model: &str) -> ModelFacts {
        let mut facts = Family::of(model).facts();
        facts.efforts = Some(self.efforts(model));
        let known = self.recall.of(model);
        facts.images = known.sees_images(self.http.profile.images, model);
        if let Some(window) = known.window {
            facts.window = ContextWindow {
                tokens: Some(window),
                source: WindowSource::Server,
            };
        }
        facts
    }

    async fn look_up(&self, model: &str) {
        let known = self.recall.of(model);
        if known.asked || known.window.is_some() {
            return;
        }
        // Noted first: a caller that runs out of patience must not wait again next time.
        self.recall.learn(model, |known| known.asked = true);
        let _ = self.list_models().await;
    }
}

impl AnthropicProvider {
    fn with_facts(&self, mut models: Vec<ModelInfo>) -> Vec<ModelInfo> {
        for model in &mut models {
            let facts = self.facts(&model.id);
            model.context_window = facts.window.tokens;
            model.efforts = facts.efforts.unwrap_or_default();
            model.images = facts.images;
        }
        models
    }

    /// Sends the request, again without an optional field if that is what the API objects to.
    async fn post(
        &self,
        req: &ChatRequest,
        retries: &mut Retries,
    ) -> Result<(Response, u64), LlmError> {
        let (url, headers) = (self.url(MESSAGES)?, self.headers()?);
        loop {
            let effort = req
                .effort
                .and_then(|e| e.nearest(&self.efforts(&req.model)));
            let thinking = thinking(&self.http.profile, req, effort);
            let allowed = self.temperature.load(Ordering::Relaxed);
            // The API refuses any temperature but its default next to thinking.
            let temperature = req.temperature.filter(|_| allowed && thinking.is_none());
            let (mut body, prefix) = body(req, temperature);
            if let Some(thinking) = &thinking {
                body["thinking"] = thinking.clone();
            }
            if let Some(effort) = effort {
                body["output_config"] = json!({ "effort": effort });
            }
            let cached = self.caching.load(Ordering::Relaxed) && mark_for_cache(&mut body);
            let result = self.http.send(&url, &headers, Some(&body), retries).await;
            let blames = |field| http::rejection(&result).is_some_and(|why| why.contains(field));
            if temperature.is_some() && blames("temperature") {
                self.temperature.store(false, Ordering::Relaxed);
            } else if cached && (blames("cache_control") || blames("system")) {
                self.caching.store(false, Ordering::Relaxed);
            } else if effort.is_some() && blames("effort") {
                self.recall
                    .learn(&req.model, |known| known.efforts = Some(Vec::new()));
            } else {
                let refused = |error| self.recall.learn_refusal(req, error);
                return Ok((result.map_err(refused)?, prefix));
            }
        }
    }

    /// One attempt at an answer, up to where `turn` can be finished.
    async fn attempt(
        &self,
        req: &ChatRequest,
        turn: &mut Turn<'_>,
        retries: &mut Retries,
    ) -> Result<(Recorder, u64), LlmError> {
        let (response, prefix) = self.post(req, retries).await?;
        let mut recorder = Recorder::default();
        let mut events = EventStream::new(&self.http, response);
        while let Some(data) = events.next().await? {
            let event: Value = match serde_json::from_str(&data) {
                Ok(event) => event,
                Err(error) => {
                    tracing::debug!(%error, "skipping an undecodable stream event");
                    continue;
                }
            };
            self.apply(&event, turn, &mut recorder).await?;
            // Some gateways keep the connection open afterwards, so this has to end the loop.
            if event["type"] == "message_stop" {
                turn.finished = true;
                break;
            }
        }
        turn.ended()?;
        Ok((recorder, prefix))
    }
}

/// The `thinking` field the profile asks for. `None` also where an extended budget has no room,
/// as in the short request that tests a connection.
fn thinking(profile: &ModelProfile, req: &ChatRequest, effort: Option<Effort>) -> Option<Value> {
    let display = profile.thinking_display;
    // An effort steers how much the model thinks, which some models do only when asked to.
    let implied = effort.filter(|_| Family::of(&req.model).adaptive);
    let implied = implied.map(|_| Thinking::Adaptive);
    match profile.thinking.or(implied)? {
        Thinking::Adaptive => Some(json!({ "type": "adaptive", "display": display })),
        Thinking::Extended => {
            let budget = req.max_tokens / 2;
            (budget >= MIN_THINKING_TOKENS)
                .then(|| json!({ "type": "enabled", "budget_tokens": budget, "display": display }))
        }
    }
}

/// The request body, and the fingerprint of the conversation it sends.
fn body(req: &ChatRequest, temperature: Option<f32>) -> (Value, u64) {
    let system = req
        .messages
        .iter()
        .filter(|m| m.role == MessageRole::System);
    let system: Vec<&str> = system.map(|m| m.content.as_str()).collect();
    let system = system.join("\n\n");
    let tools: Vec<Value> = req.tools.iter().map(tool).collect();
    let mut prefix = Prefix::new(&system, &tools);
    let mut body = json!({ "model": req.model, "max_tokens": req.max_tokens, "stream": true });
    body["messages"] = turns(req, &mut prefix).into();
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if let Some(temperature) = temperature {
        body["temperature"] = json!(temperature);
    }
    if !tools.is_empty() {
        body["tools"] = tools.into();
    }
    (body, prefix.value())
}

/// Marks what the next request will repeat, so that the API reads it from its cache, at a
/// fraction of the price: tools and system prompt, and the conversation so far. Returns whether
/// there was something to mark. A request without tools is a single question, which would pay
/// for the cache and never use it.
fn mark_for_cache(body: &mut Value) -> bool {
    let mark = json!({ "type": "ephemeral" });
    if body.get("tools").is_none() {
        return false;
    }
    if let Some(system) = body.get("system").and_then(Value::as_str) {
        body["system"] = json!([{ "type": "text", "text": system, "cache_control": mark }]);
    }
    let last = body["messages"]
        .as_array_mut()
        .and_then(|all| all.last_mut());
    let block = last.and_then(|message| message["content"].as_array_mut()?.last_mut());
    // Thinking blocks take no mark, but only an answer could end with one.
    if let Some(block) = block.filter(|block| block["type"] != "thinking") {
        block["cache_control"] = mark;
    }
    true
}

/// Everything but the system prompt, as the user and assistant turns the API expects.
fn turns(req: &ChatRequest, prefix: &mut Prefix) -> Vec<Value> {
    let mut turns: Vec<(&str, Vec<Value>)> = Vec::new();
    for message in &req.messages {
        let (role, blocks): (_, Vec<Value>) = match message.role {
            MessageRole::System => continue,
            MessageRole::User => ("user", shown(message)),
            MessageRole::Assistant => ("assistant", answer(message, &req.model, prefix.value())),
            MessageRole::Tool => {
                let (id, result) = (&message.tool_call_id, &message.content);
                let result = json!({ "type": "tool_result", "tool_use_id": id, "content": result });
                ("user", vec![result])
            }
        };
        for block in &blocks {
            prefix.add(role, block);
        }
        // Roles must alternate, and the results of one round of parallel tool calls
        // belong in a single user turn, so neighbours of the same role are merged.
        match turns.last_mut() {
            Some((last, content)) if *last == role => content.extend(blocks),
            _ if blocks.is_empty() => {}
            _ => turns.push((role, blocks)),
        }
    }
    let turn = |(role, content): (&str, Vec<Value>)| json!({ "role": role, "content": content });
    turns.into_iter().map(turn).collect()
}

/// An earlier answer: with its recorded thinking if `model` wrote it after this very
/// conversation, otherwise rebuilt from its text and tool calls.
fn answer(message: &ChatMessage, model: &str, prefix: u64) -> Vec<Value> {
    let replay = message.replay.as_ref();
    if let Some(replay) = replay.filter(|r| r.model == model && r.prefix == prefix) {
        return replay.blocks.clone();
    }
    let calls = message.tool_calls.iter().map(tool_use);
    text_block(&message.content)
        .into_iter()
        .chain(calls)
        .collect()
}

/// The API documentation advises to put images in front of the text about them.
fn shown(message: &ChatMessage) -> Vec<Value> {
    let image = |image: &Image| {
        let (media_type, data) = (image.format.media_type(), encoded(image)?);
        let source = json!({ "type": "base64", "media_type": media_type, "data": data });
        Some(json!({ "type": "image", "source": source }))
    };
    let images = message.images.iter().filter_map(image);
    images.chain(text_block(&message.content)).collect()
}

/// `None` for no text: the API rejects empty text blocks.
fn text_block(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| json!({ "type": "text", "text": text }))
}

fn tool_use(call: &ToolCall) -> Value {
    let (id, name, input) = (&call.id, &call.name, &call.arguments);
    json!({ "type": "tool_use", "id": id, "name": name, "input": input })
}

fn tool(tool: &ToolDefinition) -> Value {
    let (name, description) = (&tool.name, &tool.description);
    json!({ "name": name, "description": description, "input_schema": tool.parameters })
}

#[cfg(test)]
mod tests;
