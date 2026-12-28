//! Anthropic Messages API.

mod replay;

use crate::http::{self, Http};
use crate::sse::EventStream;
use crate::turn::{count, text, Turn};
use crate::types::{
    ChatMessage, ChatRequest, ChatResponse, LlmError, LlmProvider, MessageRole, ModelInfo, Replay,
    StreamEvent, ToolCall, ToolDefinition,
};
use async_trait::async_trait;
use codevello_core::{AuthType, ModelProfile, SecretRedactor, Thinking};
use replay::{Prefix, Recorder};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::Url;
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
}

impl AnthropicProvider {
    pub fn new(
        profile: ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        let http = Http::new(profile, api_key, redactor)?;
        let temperature = AtomicBool::new(true);
        Ok(Self { http, temperature })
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
                let input_tokens = count(&event["message"]["usage"]["input_tokens"]);
                turn.report_usage(input_tokens, 0).await;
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
                let input_tokens = turn.response.usage.prompt_tokens;
                turn.report_usage(input_tokens, output_tokens).await;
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
        let (url, headers) = (self.url(MESSAGES)?, self.headers()?);
        let thinking = thinking(&self.http.profile, req.max_tokens);
        // Sent again without `temperature` if that is what the API objects to.
        let (response, prefix) = loop {
            let allowed = self.temperature.load(Ordering::Relaxed);
            // The API refuses any temperature but its default next to thinking.
            let temperature = req.temperature.filter(|_| allowed && thinking.is_none());
            let (mut body, prefix) = body(&req, temperature);
            if let Some(thinking) = &thinking {
                body["thinking"] = thinking.clone();
            }
            let result = self.http.send(&url, &headers, Some(&body)).await;
            let rejection = http::rejection(&result).filter(|_| temperature.is_some());
            if !rejection.is_some_and(|why| why.contains("temperature")) {
                break (result?, prefix);
            }
            self.temperature.store(false, Ordering::Relaxed);
        };
        let mut turn = Turn::new(&tx);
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
            self.apply(&event, &mut turn, &mut recorder).await?;
            // Some gateways keep the connection open afterwards, so this has to end the loop.
            if event["type"] == "message_stop" {
                turn.finished = true;
                break;
            }
        }
        let mut response = turn.finish_stream()?;
        response.replay = recorder.finish(&response).map(|blocks| Replay {
            model: req.model,
            prefix,
            blocks,
        });
        Ok(response)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let mut url = self.url("/models")?;
        url.query_pairs_mut().append_pair("limit", "1000");
        self.http.list_models(&url, &self.headers()?).await
    }
}

/// The `thinking` field the profile asks for. `None` also where an extended budget has no room,
/// as in the short request that tests a connection.
fn thinking(profile: &ModelProfile, max_tokens: u32) -> Option<Value> {
    let display = profile.thinking_display;
    match profile.thinking? {
        Thinking::Adaptive => Some(json!({ "type": "adaptive", "display": display })),
        Thinking::Extended => {
            let budget = max_tokens / 2;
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

/// Everything but the system prompt, as the user and assistant turns the API expects.
fn turns(req: &ChatRequest, prefix: &mut Prefix) -> Vec<Value> {
    let mut turns: Vec<(&str, Vec<Value>)> = Vec::new();
    for message in &req.messages {
        let (role, blocks): (_, Vec<Value>) = match message.role {
            MessageRole::System => continue,
            MessageRole::User => ("user", text_block(&message.content).into_iter().collect()),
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
