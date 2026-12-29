//! The wire format of `/chat/completions`.

use super::shape::{Shape, Stream};
use crate::images::data_url;
use crate::turn::{count, text, Turn};
use crate::types::{ChatMessage, ChatRequest, LlmError, TokenUsage, ToolCall, ToolDefinition};
use codevello_core::Effort;
use serde_json::{json, Value};

pub(super) fn body(req: &ChatRequest, shape: &Shape, effort: Option<Effort>) -> Value {
    let messages: Vec<Value> = req.messages.iter().map(message).collect();
    let stream = shape.stream != Stream::Off;
    let mut body = json!({ "model": req.model, "messages": messages, "stream": stream });
    let limit = if shape.max_completion_tokens {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    body[limit] = json!(req.max_tokens);
    if shape.stream == Stream::WithUsage {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if let Some(temperature) = req.temperature.filter(|_| shape.temperature) {
        body["temperature"] = json!(temperature);
    }
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    if !req.tools.is_empty() {
        body["tools"] = req.tools.iter().map(tool).collect();
    }
    body
}

/// Applies a streamed chunk without an error, or a whole non-streaming response, which carries
/// the same fields under `message` instead of `delta`.
pub(super) async fn apply(chunk: &Value, turn: &mut Turn<'_>) -> Result<(), LlmError> {
    turn.usage(usage(&chunk["usage"])).await;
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

fn usage(usage: &Value) -> TokenUsage {
    let prompt = count(&usage["prompt_tokens"]);
    let rest = count(&usage["total_tokens"]).saturating_sub(prompt);
    TokenUsage {
        prompt_tokens: prompt,
        completion_tokens: count(&usage["completion_tokens"]).max(rest),
        cached_tokens: count(&usage["prompt_tokens_details"]["cached_tokens"]),
        reasoning_tokens: count(&usage["completion_tokens_details"]["reasoning_tokens"]),
        ..TokenUsage::default()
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

/// Plain text unless there are images, because some gateways know no other form.
fn content(message: &ChatMessage) -> Value {
    let images = message.images.iter().filter_map(data_url);
    let mut parts: Vec<Value> = images
        .map(|url| json!({ "type": "image_url", "image_url": { "url": url } }))
        .collect();
    if parts.is_empty() {
        return json!(message.content);
    }
    if !message.content.is_empty() {
        parts.push(json!({ "type": "text", "text": message.content }));
    }
    parts.into()
}

fn message(message: &ChatMessage) -> Value {
    // `MessageRole` serialises to the role names of the wire format.
    let mut wire = json!({ "role": message.role, "content": content(message) });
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
