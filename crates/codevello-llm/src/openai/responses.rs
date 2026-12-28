//! The wire format of `/responses`: stateless requests and the events of their answers.
//!
//! Nothing is stored at the endpoint (`store: false`), so every request carries the whole
//! conversation. The reasoning behind earlier tool calls comes back encrypted and is returned
//! as it was, which keeps the model from starting its thoughts over after every tool result.

use super::shape::{Shape, Stream};
use crate::images::data_url;
use crate::prefix::Prefix;
use crate::turn::{count, text, Turn};
use crate::types::{
    ChatMessage, ChatRequest, ChatResponse, MessageRole, TokenUsage, ToolCall, ToolDefinition,
};
use codevello_core::Effort;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// The request body, and the fingerprint of the conversation it sends.
pub(super) fn body(
    req: &ChatRequest,
    model: &str,
    shape: &Shape,
    effort: Option<Effort>,
) -> (Value, u64) {
    let system = req.messages.iter();
    let system = system.filter(|m| m.role == MessageRole::System);
    let system: Vec<&str> = system.map(|m| m.content.as_str()).collect();
    let system = system.join("\n\n");
    let tools: Vec<Value> = req.tools.iter().map(tool).collect();
    let mut prefix = Prefix::new(&system, &tools);
    let input = input(req, &mut prefix);

    let mut body = json!({
        "model": model,
        "input": input,
        "store": false,
        "stream": shape.stream != Stream::Off,
        "max_output_tokens": req.max_tokens,
    });
    if !system.is_empty() {
        body["instructions"] = json!(system);
    }
    if !tools.is_empty() {
        body["tools"] = tools.into();
    }
    if let Some(temperature) = req.temperature.filter(|_| shape.temperature) {
        body["temperature"] = json!(temperature);
    }
    if shape.encrypted_reasoning {
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    let mut reasoning = Map::new();
    if let Some(effort) = effort {
        reasoning.insert("effort".into(), json!(effort));
    }
    if shape.reasoning_summary {
        reasoning.insert("summary".into(), "auto".into());
    }
    if !reasoning.is_empty() {
        body["reasoning"] = reasoning.into();
    }
    (body, prefix.value())
}

/// Everything but the system prompt, as the items the API expects.
fn input(req: &ChatRequest, prefix: &mut Prefix) -> Vec<Value> {
    let mut input = Vec::new();
    for message in &req.messages {
        let items = match message.role {
            MessageRole::System => continue,
            MessageRole::User => vec![json!({ "role": "user", "content": content(message) })],
            MessageRole::Assistant => answer(message, &req.model, prefix.value()),
            MessageRole::Tool => vec![json!({
                "type": "function_call_output",
                "call_id": message.tool_call_id,
                "output": message.content,
            })],
        };
        for item in &items {
            prefix.add("", item);
        }
        input.extend(items);
    }
    input
}

fn content(message: &ChatMessage) -> Value {
    let images = message.images.iter().filter_map(data_url);
    let mut parts: Vec<Value> = images
        .map(|url| json!({ "type": "input_image", "image_url": url }))
        .collect();
    if parts.is_empty() {
        return json!(message.content);
    }
    if !message.content.is_empty() {
        parts.push(json!({ "type": "input_text", "text": message.content }));
    }
    parts.into()
}

/// An earlier answer: with its recorded reasoning if `model` wrote it after this very
/// conversation, otherwise rebuilt from its text and tool calls.
fn answer(message: &ChatMessage, model: &str, prefix: u64) -> Vec<Value> {
    let replay = message.replay.as_ref();
    if let Some(replay) = replay.filter(|r| r.model == model && r.prefix == prefix) {
        return replay.blocks.clone();
    }
    let said = (!message.content.is_empty())
        .then(|| json!({ "role": "assistant", "content": message.content }));
    let calls = message.tool_calls.iter().map(call);
    said.into_iter().chain(calls).collect()
}

fn call(call: &ToolCall) -> Value {
    json!({
        "type": "function_call",
        "call_id": call.id,
        "name": call.name,
        "arguments": call.arguments.to_string(),
    })
}

fn tool(tool: &ToolDefinition) -> Value {
    json!({
        "type": "function",
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters,
        // Left out, the API tries to enforce the schema and refuses optional parameters.
        "strict": false,
    })
}

/// Follows the events of one answer and keeps its items to send them back later.
#[derive(Default)]
pub(super) struct Reader {
    items: Vec<(u64, Value)>,
    /// Output items whose text or arguments arrived piece by piece, and so are complete
    /// without what the finished item repeats.
    streamed: HashSet<u64>,
    /// The part of the reasoning that is being written.
    thought: Option<(u64, u64)>,
    /// The message that is being written.
    message: Option<u64>,
}

impl Reader {
    /// Applies one event. `Err` holds the error object of a failed response.
    pub(super) async fn apply(&mut self, event: &Value, turn: &mut Turn<'_>) -> Result<(), Value> {
        let index = event["output_index"].as_u64().unwrap_or(0);
        let delta = text(&event["delta"]);
        match text(&event["type"]) {
            "response.output_text.delta" | "response.refusal.delta" => {
                self.write(index, delta, turn).await;
            }
            "response.reasoning_summary_text.delta" => {
                let part = event["summary_index"].as_u64().unwrap_or(0);
                self.think(index, part, delta, turn).await;
            }
            // Open models show their reasoning itself instead of a summary.
            "response.reasoning_text.delta" => {
                let part = event["content_index"].as_u64().unwrap_or(0);
                self.think(index, part, delta, turn).await;
            }
            "response.output_item.added" => {
                let item = &event["item"];
                if item["type"] == "function_call" {
                    turn.tool_call(index, text(&item["call_id"]), text(&item["name"]), "");
                }
            }
            "response.function_call_arguments.delta" => {
                self.streamed.insert(index);
                turn.tool_call(index, "", "", delta);
            }
            "response.output_item.done" => self.item(index, &event["item"], turn).await,
            "response.completed" | "response.incomplete" | "response.failed" => {
                self.finish(&event["response"], turn).await?;
            }
            "error" => {
                // Some gateways nest the error like everywhere else.
                let nested = Some(&event["error"]).filter(|error| !error.is_null());
                return Err(nested.unwrap_or(event).clone());
            }
            _ => {}
        }
        Ok(())
    }

    /// Applies the response object: the last event of a stream, or the whole answer of an
    /// endpoint that does not stream.
    pub(super) async fn finish(
        &mut self,
        response: &Value,
        turn: &mut Turn<'_>,
    ) -> Result<(), Value> {
        if !response["error"].is_null() {
            return Err(response["error"].clone());
        }
        // Everything has arrived as items already, unless the endpoint left those events out.
        if self.items.is_empty() {
            let items = response["output"].as_array().into_iter().flatten();
            for (index, item) in (0..).zip(items) {
                self.item(index, item, turn).await;
            }
        }
        let usage = &response["usage"];
        turn.usage(TokenUsage {
            prompt_tokens: count(&usage["input_tokens"]),
            completion_tokens: count(&usage["output_tokens"]),
            cached_tokens: count(&usage["input_tokens_details"]["cached_tokens"]),
            reasoning_tokens: count(&usage["output_tokens_details"]["reasoning_tokens"]),
            ..TokenUsage::default()
        })
        .await;
        match text(&response["incomplete_details"]["reason"]) {
            "content_filter" => {
                return Err(json!({ "message": "blocked by the content filter" }));
            }
            "" if response["status"] == "failed" => {
                return Err(json!({ "message": "the response failed without a reason" }));
            }
            "" => {}
            _ => turn.truncated = true,
        }
        turn.finished = true;
        Ok(())
    }

    /// Takes over a finished item, with what was not streamed of it.
    async fn item(&mut self, index: u64, item: &Value, turn: &mut Turn<'_>) {
        if self.items.iter().any(|(at, _)| *at == index) {
            return;
        }
        let streamed = self.streamed.contains(&index);
        match text(&item["type"]) {
            "function_call" => {
                let arguments = if streamed {
                    ""
                } else {
                    text(&item["arguments"])
                };
                let (id, name) = (text(&item["call_id"]), text(&item["name"]));
                turn.tool_call(index, id, name, arguments);
            }
            "message" if !streamed => {
                for part in item["content"].as_array().into_iter().flatten() {
                    let said = [&part["text"], &part["refusal"]].map(text);
                    self.write(index, &said.concat(), turn).await;
                }
            }
            "reasoning" if !streamed => {
                for (at, part) in (0..).zip(item["summary"].as_array().into_iter().flatten()) {
                    self.think(index, at, text(&part["text"]), turn).await;
                }
            }
            _ => {}
        }
        self.items.push((index, item.clone()));
    }

    async fn write(&mut self, index: u64, delta: &str, turn: &mut Turn<'_>) {
        self.streamed.insert(index);
        let another = self
            .message
            .replace(index)
            .is_some_and(|last| last != index);
        if another && !delta.is_empty() {
            turn.text("\n\n").await;
        }
        turn.text(delta).await;
    }

    async fn think(&mut self, index: u64, part: u64, delta: &str, turn: &mut Turn<'_>) {
        self.streamed.insert(index);
        let at = (index, part);
        let another = self.thought.replace(at).is_some_and(|last| last != at);
        if another && !delta.is_empty() {
            turn.thinking("\n\n").await;
        }
        turn.thinking(delta).await;
    }

    /// The items to send back for `response`. `None` where the plain text and calls say the
    /// same, or where the items cannot stand in a later request: reasoning the endpoint did
    /// not encrypt would be looked up in its store, and every call needs its result.
    pub(super) fn into_replay(mut self, response: &ChatResponse) -> Option<Vec<Value>> {
        self.items.sort_by_key(|(index, _)| *index);
        let mut items: Vec<Value> = self.items.into_iter().map(|(_, item)| item).collect();
        let is = |item: &Value, kind: &str| item["type"] == kind;
        let usable =
            |item: &Value| !is(item, "reasoning") || !text(&item["encrypted_content"]).is_empty();
        let worthwhile = |item: &Value| is(item, "reasoning") || item["phase"].is_string();
        if !items.iter().any(worthwhile) || !items.iter().all(usable) || response.truncated {
            return None;
        }
        let known = ["reasoning", "message", "function_call"];
        if !items
            .iter()
            .all(|item| known.contains(&text(&item["type"])))
        {
            return None;
        }
        let sent = items.iter().filter(|item| is(item, "function_call"));
        let sent: Vec<&str> = sent.map(|item| text(&item["call_id"])).collect();
        let calls = &response.tool_calls;
        let answered = calls.iter().map(|call| call.id.as_str());
        let intact = calls.iter().all(|call| call.argument_error.is_none());
        if !intact || !answered.eq(sent) {
            return None;
        }
        for item in items.iter_mut().filter_map(Value::as_object_mut) {
            item.retain(|_, value| !value.is_null());
        }
        Some(items)
    }
}
