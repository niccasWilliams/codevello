//! OpenAI-compatible chat completions, which also covers Azure, Ollama and company gateways.

use crate::http::{self, Http};
use crate::sse::EventStream;
use crate::turn::{count, text, Turn};
use crate::types::{
    ChatMessage, ChatRequest, ChatResponse, LlmError, LlmProvider, ModelInfo, StreamEvent,
    ToolCall, ToolDefinition,
};
use async_trait::async_trait;
use codevello_core::{AuthType, ModelProfile, ProviderKind, SecretRedactor};
use reqwest::header::{HeaderMap, CONTENT_TYPE};
use reqwest::{Response, Url};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;

const CHAT: &str = "/chat/completions";
const AZURE_API_VERSION: &str = "2024-10-21";
/// One per optional request feature a gateway may reject.
const MAX_ADAPTATIONS: usize = 4;

pub struct OpenAiCompatibleProvider {
    http: Http,
    /// The request shape each model accepted, so a strict gateway is probed only once.
    learned: Mutex<HashMap<String, Dialect>>,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        profile: ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        let (http, learned) = (Http::new(profile, api_key, redactor)?, Mutex::default());
        Ok(Self { http, learned })
    }

    fn is(&self, provider: ProviderKind) -> bool {
        self.http.profile.provider == provider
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

    /// Builds an endpoint URL from the API root, which is `base_url` minus a pasted
    /// `/chat/completions`, and adds the `api-version` query where one applies.
    fn url(&self, route: impl FnOnce(&str) -> String) -> Result<Url, LlmError> {
        let profile = &self.http.profile;
        let route = |path: &str| route(path.strip_suffix(CHAT).unwrap_or(path));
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

    fn dialect(&self, model: &str) -> Dialect {
        let known = self.learned.lock().ok();
        let learned = known.and_then(|known| known.get(model).copied());
        learned.unwrap_or_else(|| Dialect::guess(&self.http.profile, model))
    }

    /// Posts the chat request, reshaping it when the gateway rejects an optional field.
    async fn post_chat(&self, req: &ChatRequest) -> Result<Response, LlmError> {
        let (url, headers) = (self.chat_url(&req.model)?, self.headers()?);
        let mut dialect = self.dialect(&req.model);
        let mut adaptations = 0;
        loop {
            let body = dialect.body(req);
            let result = self.http.send(&url, &headers, Some(&body)).await;
            let rejection = http::rejection(&result).filter(|_| adaptations < MAX_ADAPTATIONS);
            let Some(adapted) = rejection.and_then(|why| dialect.adapted(why)) else {
                if let (Ok(_), Ok(mut learned)) = (&result, self.learned.lock()) {
                    learned.insert(req.model.clone(), dialect);
                }
                return result;
            };
            tracing::debug!(?adapted, "the gateway rejected the request shape; adapting");
            dialect = adapted;
            adaptations += 1;
        }
    }

    /// Applies a streamed chunk, or a whole non-streaming response, which carries the
    /// same fields under `message` instead of `delta`.
    async fn apply(&self, chunk: &Value, turn: &mut Turn<'_>) -> Result<(), LlmError> {
        if !chunk["error"].is_null() {
            return Err(self.http.aborted(&chunk["error"]));
        }
        let usage = &chunk["usage"];
        let prompt = count(&usage["prompt_tokens"]);
        let rest = count(&usage["total_tokens"]).saturating_sub(prompt);
        let completion = count(&usage["completion_tokens"]).max(rest);
        turn.report_usage(prompt, completion).await;

        for choice in chunk["choices"].as_array().into_iter().flatten() {
            // Whichever of the two is absent is `null` and contributes nothing.
            for delta in [&choice["delta"], &choice["message"]] {
                absorb(delta, turn).await;
            }
            let finish_reason = text(&choice["finish_reason"]);
            // Some gateways send an empty reason with every delta.
            turn.finished |= !finish_reason.is_empty();
            match finish_reason {
                "length" => turn.truncated = true,
                "content_filter" => {
                    return Err(LlmError::Aborted("blocked by the content filter".into()));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatibleProvider {
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<ChatResponse, LlmError> {
        let response = self.post_chat(&req).await?;
        let mut turn = Turn::new(&tx);
        let media_type = response.headers().get(CONTENT_TYPE);
        // A gateway that cannot stream answers with a single JSON document.
        if media_type.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json")) {
            let document = self.http.json(response).await?;
            self.apply(&document, &mut turn).await?;
            return Ok(turn.finish());
        }
        let mut events = EventStream::new(&self.http, response);
        while let Some(data) = events.next().await? {
            // Some gateways keep the connection open afterwards, so this has to end the loop.
            if data == "[DONE]" {
                turn.finished = true;
                break;
            }
            match serde_json::from_str(&data) {
                Ok(chunk) => self.apply(&chunk, &mut turn).await?,
                Err(error) => tracing::debug!(%error, "skipping an undecodable stream chunk"),
            }
        }
        turn.finish_stream()
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        // Azure lists base models, not the deployment names a request has to use.
        if self.is(ProviderKind::AzureOpenAi) {
            return Ok(self.http.configured_models());
        }
        let url = self.url(|root| format!("{root}/models"))?;
        self.http.list_models(&url, &self.headers()?).await
    }
}

/// The optional parts of a request, which gateways and model families disagree on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dialect {
    max_completion_tokens: bool,
    temperature: bool,
    stream: Stream,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stream {
    Off,
    On,
    /// With `stream_options.include_usage`, without which a stream reports no usage.
    WithUsage,
}

impl Dialect {
    fn guess(profile: &ModelProfile, model: &str) -> Self {
        // OpenAI's reasoning families take `max_completion_tokens` and reject `temperature`.
        let name = model.to_ascii_lowercase();
        let name = name.rsplit('/').next().unwrap_or(&name);
        let families = ["o1", "o3", "o4", "gpt-5"];
        let reasoning = families.iter().any(|family| name.starts_with(family));
        let usage = profile.include_stream_usage.unwrap_or(true);
        Self {
            max_completion_tokens: profile.use_max_completion_tokens.unwrap_or(reasoning),
            temperature: !reasoning,
            stream: if usage { Stream::WithUsage } else { Stream::On },
        }
    }

    /// The dialect to try next after a rejection, or `None` if the message does not
    /// blame anything this client can leave out.
    fn adapted(self, rejection: &str) -> Option<Self> {
        // Whole identifiers, so that `stream` is not found in `stream_options`.
        let rejection = rejection.to_ascii_lowercase();
        let is_separator = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        let words: Vec<&str> = rejection.split(is_separator).collect();
        let blames = |field| words.contains(&field);
        let adapted = Self {
            // Either the model wants the new name or the gateway only knows the old one.
            max_completion_tokens: self.max_completion_tokens ^ blames("max_completion_tokens"),
            temperature: self.temperature && !blames("temperature"),
            stream: match self.stream {
                _ if blames("stream") || blames("streaming") => Stream::Off,
                Stream::WithUsage if blames("stream_options") => Stream::On,
                unchanged => unchanged,
            },
        };
        (adapted != self).then_some(adapted)
    }

    fn body(self, req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req.messages.iter().map(message).collect();
        let stream = self.stream != Stream::Off;
        let mut body = json!({ "model": req.model, "messages": messages, "stream": stream });
        let limit = if self.max_completion_tokens {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[limit] = json!(req.max_tokens);
        if self.stream == Stream::WithUsage {
            body["stream_options"] = json!({ "include_usage": true });
        }
        if let Some(temperature) = req.temperature.filter(|_| self.temperature) {
            body["temperature"] = json!(temperature);
        }
        if !req.tools.is_empty() {
            body["tools"] = req.tools.iter().map(tool).collect();
        }
        body
    }
}

/// Feeds the text, reasoning and tool-call fragments of one delta into the turn.
async fn absorb(delta: &Value, turn: &mut Turn<'_>) {
    // Gateways disagree on the field name, and some send both.
    let reasoning = ["reasoning_content", "reasoning"].map(|key| text(&delta[key]));
    let reasoning = reasoning.into_iter().find(|text| !text.is_empty());
    turn.thinking(reasoning.unwrap_or_default()).await;
    turn.text(text(&delta["content"])).await;
    let calls = delta["tool_calls"].as_array().into_iter().flatten();
    for (position, call) in (0..).zip(calls) {
        let (index, function) = (call["index"].as_u64(), &call["function"]);
        // Arguments are JSON text on the wire, but some gateways send the object itself.
        let arguments = match &function["arguments"] {
            Value::String(arguments) => arguments.clone(),
            Value::Null => String::new(),
            object => object.to_string(),
        };
        let (id, name) = (text(&call["id"]), text(&function["name"]));
        turn.tool_call(index.unwrap_or(position), id, name, &arguments);
    }
}

fn message(message: &ChatMessage) -> Value {
    // `MessageRole` serialises to the role names of the wire format.
    let mut wire = json!({ "role": message.role, "content": message.content });
    if let Some(id) = &message.tool_call_id {
        wire["tool_call_id"] = json!(id);
    }
    if !message.tool_calls.is_empty() {
        let call = |call: &ToolCall| {
            let function = json!({ "name": call.name, "arguments": call.arguments.to_string() });
            json!({ "id": call.id, "type": "function", "function": function })
        };
        wire["tool_calls"] = message.tool_calls.iter().map(call).collect();
        if message.content.is_empty() {
            wire["content"] = Value::Null;
        }
    }
    wire
}

fn tool(tool: &ToolDefinition) -> Value {
    let (name, description) = (&tool.name, &tool.description);
    let function =
        json!({ "name": name, "description": description, "parameters": tool.parameters });
    json!({ "type": "function", "function": function })
}

#[cfg(test)]
mod tests;
