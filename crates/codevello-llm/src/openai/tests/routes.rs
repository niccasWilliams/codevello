//! The choice between `/chat/completions` and `/responses`, and what the latter speaks.
//! The refusals are the texts the provider sends, word for word.

use super::*;
use codevello_core::Effort::{self, High, Low, Max, Medium, XHigh};

const MODEL: &str = "gpt-6.2-sol";
const NOT_ON_CHAT: &str = "Function tools with reasoning_effort are not supported for gpt-6.2-sol in \
    /v1/chat/completions. To use function tools, use /v1/responses or set reasoning_effort to 'none'.";
const NOT_NONE: &str = "Unsupported value: 'reasoning_effort' does not support 'none' with this \
    model. Supported values are: 'low', 'medium', 'high', 'xhigh'.";

fn with_tools(model: &str) -> ChatRequest {
    let tool = ToolDefinition {
        name: "read".into(),
        description: "Reads a file".into(),
        parameters: json!({ "type": "object" }),
    };
    ChatRequest {
        tools: vec![tool],
        ..request(model)
    }
}

fn completed(output: &Value) -> Value {
    json!({ "type": "response.completed", "response": {
        "status": "completed",
        "output": output,
        "usage": {
            "input_tokens": 100, "output_tokens": 20, "total_tokens": 120,
            "input_tokens_details": { "cached_tokens": 60 },
            "output_tokens_details": { "reasoning_tokens": 12 },
        },
    } })
}

fn text_item(id: &str, text: &str) -> Value {
    json!({ "type": "message", "id": id, "role": "assistant", "status": "completed",
        "phase": "final_answer", "content": [{ "type": "output_text", "text": text }] })
}

fn hello() -> Reply {
    Reply::sse([
        json!({ "type": "response.created", "response": { "status": "in_progress" } }),
        json!({ "type": "response.output_text.delta", "output_index": 0, "delta": "Hello" }),
        json!({ "type": "response.output_item.done", "output_index": 0, "item": text_item("msg_1", "Hello") }),
        completed(&json!([])),
    ])
}

fn targets(server: &MockServer) -> Vec<String> {
    let received = server.received().into_iter();
    received.map(|sent| sent.target).collect()
}

/// A round of reasoning, a remark and two calls whose arguments arrive interleaved.
fn working_round() -> (Reply, Vec<Value>) {
    let reasoning = json!({ "type": "reasoning", "id": "rs_1", "encrypted_content": "gAAA",
        "summary": [{ "type": "summary_text", "text": "Look first." }] });
    let remark = json!({ "type": "message", "id": "msg_1", "role": "assistant", "phase": "commentary",
        "status": "completed", "content": [{ "type": "output_text", "text": "Reading." }] });
    let call = |id: &str, arguments: &str| {
        json!({ "type": "function_call", "id": format!("fc_{id}"), "call_id": id, "name": "read",
            "arguments": arguments, "status": "completed" })
    };
    let (a, b) = (
        call("call_a", r#"{"path":"a"}"#),
        call("call_b", r#"{"path":"b"}"#),
    );
    let added = |index: u64, id: &str| json!({ "type": "response.output_item.added", "output_index": index, "item": call(id, "") });
    let arguments = |index: u64, delta: &str| json!({ "type": "response.function_call_arguments.delta", "output_index": index, "delta": delta });
    let done = |index: u64, item: &Value| json!({ "type": "response.output_item.done", "output_index": index, "item": item });
    let reply = Reply::sse([
        json!({ "type": "response.reasoning_summary_text.delta", "output_index": 0, "summary_index": 0, "delta": "Look " }),
        json!({ "type": "response.reasoning_summary_text.delta", "output_index": 0, "summary_index": 0, "delta": "first." }),
        json!({ "type": "response.reasoning_summary_text.delta", "output_index": 0, "summary_index": 1, "delta": "Then act." }),
        done(0, &reasoning),
        json!({ "type": "response.output_text.delta", "output_index": 1, "delta": "Reading." }),
        done(1, &remark),
        added(2, "call_a"),
        added(3, "call_b"),
        arguments(2, "{\"path\":"),
        arguments(3, "{\"path\":\"b\"}"),
        arguments(2, "\"a\"}"),
        done(3, &b),
        done(2, &a),
        completed(&json!([])),
    ]);
    (reply, vec![reasoning, remark, a, b])
}

#[tokio::test]
async fn a_model_that_needs_the_other_route_is_moved_there_once_and_stays() {
    let server = MockServer::start([rejection(400, NOT_ON_CHAT), hello(), hello(), hello()]).await;
    let provider = provider(&server);
    let mut req = with_tools(MODEL);
    req.effort = Some(Medium);

    for _ in 0..2 {
        let response = chat(&provider, req.clone()).await.0.unwrap();
        assert_eq!(response.content, "Hello");
    }

    assert_eq!(
        targets(&server),
        ["/v1/chat/completions", "/v1/responses", "/v1/responses"]
    );
    let sent = &server.received()[1].body;
    assert_eq!(
        *sent,
        json!({
            "model": MODEL,
            "input": [{ "role": "user", "content": "hi" }],
            "store": false,
            "stream": true,
            "max_output_tokens": 64,
            "tools": [{ "type": "function", "name": "read", "description": "Reads a file",
                "parameters": { "type": "object" }, "strict": false }],
            "include": ["reasoning.encrypted_content"],
            "reasoning": { "effort": "medium", "summary": "auto" },
        })
    );
    let facts = provider.facts(MODEL);
    assert_eq!(facts.api, Some(WireApi::Responses));
    assert_eq!(facts.efforts, Some(vec![Low, Medium, High, XHigh, Max]));
}

#[tokio::test]
async fn an_endpoint_without_the_other_route_keeps_to_chat_without_reasoning() {
    let missing = || rejection(404, "Not Found");
    let server = MockServer::start([
        rejection(400, NOT_ON_CHAT),
        missing(),
        greeting(),
        greeting(),
    ])
    .await;
    let provider = provider(&server);
    let mut req = with_tools("gpt-6-sol");
    req.effort = Some(High);

    chat(&provider, req.clone()).await.0.unwrap();
    chat(&provider, req).await.0.unwrap();

    let chat_only = "/v1/chat/completions";
    assert_eq!(
        targets(&server),
        [chat_only, "/v1/responses", chat_only, chat_only]
    );
    let sent = server.received();
    assert_eq!(sent[0].body["reasoning_effort"], "high");
    assert_eq!(sent[2].body["reasoning_effort"], "none");
    assert_eq!(sent[3].body["reasoning_effort"], "none");
    assert_eq!(
        provider.facts("gpt-6-sol").efforts,
        Some(vec![Effort::None])
    );
}

/// Both refusals in a row, and an endpoint without the way out: it ends with an explanation.
#[tokio::test]
async fn two_contradicting_refusals_end_in_an_error_and_not_in_a_loop() {
    let html = Reply::new(200, "text/html", "<html>Portal</html>");
    for missing in [rejection(404, "Not Found"), rejection(405, "no"), html] {
        let server = MockServer::start([
            rejection(400, NOT_ON_CHAT),
            missing,
            rejection(400, NOT_NONE),
        ])
        .await;
        let error = chat(&provider(&server), with_tools(MODEL))
            .await
            .0
            .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("does not support 'none'"), "{message}");
        assert!(message.contains("choose another model"), "{message}");
        assert_eq!(server.received().len(), 3);
    }
}

#[tokio::test]
async fn a_configured_route_is_never_left() {
    let configured = |server: &MockServer, wire_api| {
        let profile = ModelProfile {
            wire_api,
            ..profile(&server.url)
        };
        provider_with_key(profile, Some(KEY))
    };
    let server = MockServer::start([rejection(400, NOT_ON_CHAT), rejection(400, NOT_NONE)]).await;
    let error = chat(&configured(&server, WireApi::Chat), with_tools(MODEL)).await;
    assert!(error.0.unwrap_err().to_string().contains("'none'"));
    assert_eq!(targets(&server), ["/v1/chat/completions"; 2]);

    let server = MockServer::start([rejection(404, "Not Found")]).await;
    let error = chat(&configured(&server, WireApi::Responses), with_tools(MODEL)).await;
    assert!(matches!(error.0, Err(LlmError::Api { status: 404, .. })));
    assert_eq!(targets(&server), ["/v1/responses"]);
}

#[tokio::test]
async fn a_pasted_responses_address_starts_there_and_falls_back() {
    let server = MockServer::start([rejection(404, "Not Found"), greeting(), greeting()]).await;
    let mut profile = profile(&server.url);
    profile.base_url.push_str("/responses");
    let provider = provider_with_key(profile, Some(KEY));
    chat(&provider, with_tools("m")).await.0.unwrap();
    chat(&provider, with_tools("m")).await.0.unwrap();
    let chat_only = "/v1/chat/completions";
    assert_eq!(targets(&server), ["/v1/responses", chat_only, chat_only]);
}

#[tokio::test]
async fn learns_the_efforts_a_refusal_names() {
    let refusal = "Unsupported value: 'reasoning_effort' does not support 'minimal' with this \
                   model. Supported values are: 'low', 'medium', 'high', and 'xhigh'.";
    let server = MockServer::start([rejection(400, refusal), greeting(), greeting()]).await;
    let provider = provider(&server);
    let mut req = request("deployment-a");
    req.effort = Some(Effort::Minimal);
    assert_eq!(provider.facts("deployment-a").efforts, None, "not known");

    chat(&provider, req.clone()).await.0.unwrap();
    chat(&provider, req).await.0.unwrap();

    let sent = server.received();
    let sent: Vec<&Value> = sent.iter().map(|s| &s.body["reasoning_effort"]).collect();
    assert_eq!(sent, ["minimal", "low", "low"]);
    let efforts = provider.facts("deployment-a").efforts;
    assert_eq!(efforts, Some(vec![Low, Medium, High, XHigh]));
}

#[tokio::test]
async fn an_endpoint_that_knows_no_effort_gets_none() {
    let refusal = "Unrecognized request argument supplied: reasoning_effort";
    let server = MockServer::start([rejection(400, refusal), greeting()]).await;
    let provider = provider(&server);
    let mut req = request("m");
    req.effort = Some(High);
    chat(&provider, req).await.0.unwrap();
    assert!(server.received()[1].body.get("reasoning_effort").is_none());
    assert_eq!(provider.facts("m").efforts, Some(Vec::new()));
}

/// Neither a known model without reasoning nor the default of any model is sent an effort.
#[tokio::test]
async fn no_effort_is_sent_where_none_applies() {
    for (model, effort) in [("gpt-4.1", Some(High)), ("gpt-5", None)] {
        let server = MockServer::start([greeting()]).await;
        let mut req = request(model);
        req.effort = effort;
        chat(&provider(&server), req).await.0.unwrap();
        assert!(server.received()[0].body.get("reasoning_effort").is_none());
    }
}

fn on_responses(server: &MockServer) -> OpenAiCompatibleProvider {
    let profile = ModelProfile {
        wire_api: WireApi::Responses,
        ..profile(&server.url)
    };
    provider_with_key(profile, Some(KEY))
}

#[tokio::test]
async fn streams_reasoning_text_parallel_calls_and_usage() {
    let (reply, _) = working_round();
    let server = MockServer::start([reply.open_ended()]).await;
    let (result, events) = chat(&on_responses(&server), with_tools(MODEL)).await;
    let response = result.unwrap();

    assert_eq!(
        response.thinking.as_deref(),
        Some("Look first.\n\nThen act.")
    );
    assert_eq!(response.content, "Reading.");
    let calls: Vec<_> = response
        .tool_calls
        .iter()
        .map(|c| (c.id.as_str(), c.arguments.clone()))
        .collect();
    let expected = [
        ("call_a", json!({ "path": "a" })),
        ("call_b", json!({ "path": "b" })),
    ];
    assert_eq!(calls, expected);
    let usage = TokenUsage {
        prompt_tokens: 100,
        completion_tokens: 20,
        total_tokens: 120,
        cached_tokens: 60,
        reasoning_tokens: 12,
        estimated: false,
    };
    assert_eq!(response.usage, usage);
    assert_eq!(events.last(), Some(&format!("Usage({usage:?})")));
}

fn follow_up(response: ChatResponse) -> ChatRequest {
    let mut req = with_tools(MODEL);
    let results: Vec<_> = response
        .tool_calls
        .iter()
        .map(|call| ChatMessage::tool_result(&call.id, &call.name, "contents"))
        .collect();
    req.messages.push(ChatMessage {
        tool_calls: response.tool_calls,
        replay: response.replay,
        ..ChatMessage::assistant(response.content)
    });
    req.messages.extend(results);
    req
}

#[tokio::test]
async fn returns_encrypted_reasoning_in_front_of_the_tool_results() {
    let (reply, items) = working_round();
    let server = MockServer::start([reply, hello(), hello(), hello()]).await;
    let provider = on_responses(&server);
    let first = chat(&provider, with_tools(MODEL)).await.0.unwrap();
    let mut req = follow_up(first);
    // Written while the calls were running.
    req.messages.push(ChatMessage::user("Only the start"));

    chat(&provider, req.clone()).await.0.unwrap();
    // After another system prompt, and after a restart, which keeps no reasoning.
    let mut changed = req.clone();
    changed
        .messages
        .insert(0, ChatMessage::system("New rules."));
    chat(&provider, changed).await.0.unwrap();
    let mut restored = req;
    restored.messages[1].replay = None;
    chat(&provider, restored).await.0.unwrap();

    let sent = server.received();
    let output =
        |id: &str| json!({ "type": "function_call_output", "call_id": id, "output": "contents" });
    let mut expected = vec![json!({ "role": "user", "content": "hi" })];
    expected.extend(items);
    let written = json!({ "role": "user", "content": "Only the start" });
    expected.extend([output("call_a"), output("call_b"), written.clone()]);
    assert_eq!(sent[1].body["input"], json!(expected));

    let call = |id: &str, path: &str| {
        json!({ "type": "function_call", "call_id": id, "name": "read",
            "arguments": format!("{{\"path\":\"{path}\"}}") })
    };
    let plain = json!([
        { "role": "user", "content": "hi" },
        { "role": "assistant", "content": "Reading." },
        call("call_a", "a"),
        call("call_b", "b"),
        output("call_a"),
        output("call_b"),
        written,
    ]);
    assert_eq!(sent[2].body["input"], plain);
    assert_eq!(sent[2].body["instructions"], "New rules.");
    assert_eq!(sent[3].body["input"], plain);
}

/// Without its encrypted form, reasoning would be looked up in a store that has nothing.
#[tokio::test]
async fn reasoning_that_cannot_be_returned_is_left_out() {
    let item = json!({ "type": "reasoning", "id": "rs_1", "summary": [] });
    let call =
        json!({ "type": "function_call", "call_id": "c", "name": "read", "arguments": "{}" });
    let server = MockServer::start([Reply::sse([completed(&json!([item, call]))])]).await;
    let response = chat(&on_responses(&server), with_tools(MODEL))
        .await
        .0
        .unwrap();
    assert_eq!(response.tool_calls.len(), 1, "read from the final event");
    assert!(response.replay.is_none());
}

#[tokio::test]
async fn reports_how_a_response_ended() {
    type Check = fn(Result<ChatResponse, LlmError>) -> bool;
    let text = json!({ "type": "response.output_text.delta", "output_index": 0, "delta": "Hal" });
    let ended = |kind: &str, response: Value| json!({ "type": kind, "response": response });
    let incomplete = |reason: &str| {
        ended(
            "response.incomplete",
            json!({ "status": "incomplete", "incomplete_details": { "reason": reason } }),
        )
    };
    let failed = |code: &str| {
        ended(
            "response.failed",
            json!({ "status": "failed", "error": { "code": code, "message": "Your input exceeds the context window of this model." } }),
        )
    };
    let cases: Vec<(Value, Check)> = vec![
        (incomplete("max_output_tokens"), |r| {
            r.is_ok_and(|r| r.truncated && r.content == "Hal")
        }),
        (
            incomplete("content_filter"),
            |r| matches!(r, Err(LlmError::Aborted(m)) if m.contains("content filter")),
        ),
        (failed("context_length_exceeded"), |r| {
            matches!(r, Err(LlmError::ContextTooLong { .. }))
        }),
        (
            json!({ "type": "error", "code": "server_error", "message": "Oops", "param": null }),
            |r| matches!(r, Err(LlmError::Unavailable(m)) if m == "Oops"),
        ),
        (
            json!({ "type": "response.in_progress" }),
            |r| matches!(r, Err(LlmError::Network(m)) if m.contains("ended before")),
        ),
    ];
    for (last, expected) in cases {
        let server = MockServer::start([Reply::sse([&text, &last])]).await;
        let result = chat(&on_responses(&server), request(MODEL)).await.0;
        let shown = format!("{result:?}");
        assert!(expected(result), "{last}: {shown}");
        assert_eq!(server.received().len(), 1, "text was shown already");
    }
}

#[tokio::test]
async fn reads_an_answer_that_is_not_streamed() {
    let refusal = "Unsupported parameter: 'stream'";
    let document = json!({ "object": "response", "status": "completed",
        "output": [text_item("msg_1", "Hello")], "usage": { "input_tokens": 3, "output_tokens": 1 } });
    let server = MockServer::start([rejection(400, refusal), Reply::json(200, &document)]).await;
    let response = chat(&on_responses(&server), request(MODEL))
        .await
        .0
        .unwrap();
    assert_eq!(
        (response.content.as_str(), response.usage.total_tokens),
        ("Hello", 4)
    );
    assert_eq!(server.received()[1].body["stream"], false);
}

#[tokio::test]
async fn leaves_out_optional_fields_an_endpoint_refuses() {
    // (refusal, field, what is left of it)
    let cases = [
        ("Your organization must be verified to generate reasoning summaries. (param: reasoning.summary)", "reasoning", json!({ "effort": "low" })),
        ("Encrypted content is not supported with this model.", "include", Value::Null),
        ("Unknown parameter: 'reasoning'.", "reasoning", Value::Null),
        ("Unsupported parameter: 'temperature'", "temperature", Value::Null),
    ];
    for (refusal, field, left) in cases {
        let server = MockServer::start([rejection(400, refusal), hello(), hello()]).await;
        let provider = on_responses(&server);
        let mut req = request("m");
        req.effort = Some(Low);
        chat(&provider, req.clone()).await.0.unwrap();
        chat(&provider, req).await.0.unwrap();
        let sent = server.received();
        assert!(!sent[0].body[field].is_null(), "{refusal}");
        assert_eq!(sent[1].body[field], left, "{refusal}");
        assert_eq!(sent[2].body[field], left, "{refusal}");
    }
}

#[test]
fn official_endpoints_start_on_the_route_a_model_needs() {
    let route = |base_url: &str, model: &str| {
        let profile = ModelProfile {
            base_url: base_url.into(),
            ..ModelProfile::default()
        };
        provider_with_key(profile, Some(KEY)).shape(model).route
    };
    let (openai, gateway) = ("https://api.openai.com/v1", "https://gw.example/v1");
    assert_eq!(route(openai, MODEL), Route::Responses);
    assert_eq!(
        route("https://res.openai.azure.com", "gpt-5-codex"),
        Route::Responses
    );
    assert_eq!(route(openai, "gpt-4.1"), Route::Chat);
    assert_eq!(
        route(gateway, MODEL),
        Route::Chat,
        "asked for only when needed"
    );
    assert_eq!(
        route("https://openai.azure.com.example/v1", MODEL),
        Route::Chat
    );
}

#[test]
fn builds_the_responses_url_for_every_kind_of_base_url() {
    use ProviderKind::{AzureOpenAi as Azure, OpenAiCompatible as Compatible};
    let v1 = "https://res.openai.azure.com/openai/v1/responses";
    let deployment = "https://res.openai.azure.com/openai/deployments/prod/chat/completions?api-version=2024-06-01";
    // (provider, base URL, api version, address, name of the model)
    let cases = [
        (
            Compatible,
            "https://gw.example/v1",
            None,
            "https://gw.example/v1/responses",
            "m",
        ),
        (
            Compatible,
            "https://gw.example/v1/chat/completions",
            None,
            "https://gw.example/v1/responses",
            "m",
        ),
        (
            Compatible,
            "https://gw.example/ai/proxy?tenant=a",
            None,
            "https://gw.example/ai/proxy/responses?tenant=a",
            "m",
        ),
        (Azure, "https://res.openai.azure.com", None, v1, "m"),
        (
            Azure,
            "https://res.openai.azure.com/openai",
            Some("2025-01-01"),
            v1,
            "m",
        ),
        (
            Azure,
            "https://res.openai.azure.com/openai/v1/",
            None,
            v1,
            "m",
        ),
        (Azure, deployment, Some("2025-01-01"), v1, "prod"),
        (
            Azure,
            "https://apim.example/team?key-id=7",
            Some("preview"),
            "https://apim.example/team/openai/v1/responses?key-id=7&api-version=preview",
            "m",
        ),
    ];
    for (kind, base_url, api_version, expected, model) in cases {
        let profile = ModelProfile {
            provider: kind,
            base_url: base_url.to_owned(),
            api_version: api_version.map(str::to_owned),
            ..ModelProfile::default()
        };
        let provider = provider_with_key(profile, Some(KEY));
        assert_eq!(provider.responses_url().unwrap().as_str(), expected);
        assert_eq!(provider.served_model("m"), model);
    }
}

fn picture() -> (codevello_core::Image, &'static str) {
    let gif = b"GIF89a\x01\0\x01\0\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x01\0\0\x3b";
    let image = codevello_core::Image::read(gif, Some("dot.gif")).unwrap();
    (
        image,
        "data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAACAQAAOw==",
    )
}

#[tokio::test]
async fn an_image_goes_out_beside_the_text_on_both_routes() {
    let (image, url) = picture();
    let mut request = request("m");
    let mut missing: codevello_core::Image =
        serde_json::from_value(serde_json::to_value(&image).unwrap()).unwrap();
    missing.name = None;
    request.messages[0].images = vec![image, missing];
    request.messages.push(ChatMessage::assistant("A dot."));
    request.messages.push(ChatMessage::user("What colour?"));

    let server = MockServer::start([greeting()]).await;
    chat(&provider(&server), request.clone()).await.0.unwrap();
    let sent = &server.received()[0].body["messages"];
    assert_eq!(
        sent[0]["content"],
        json!([
            { "type": "image_url", "image_url": { "url": url } },
            { "type": "text", "text": "hi" },
        ])
    );
    assert_eq!(sent[2]["content"], "What colour?");

    let server = MockServer::start([hello()]).await;
    chat(&on_responses(&server), request).await.0.unwrap();
    let sent = &server.received()[0].body["input"];
    assert_eq!(
        sent[0]["content"],
        json!([
            { "type": "input_image", "image_url": url },
            { "type": "input_text", "text": "hi" },
        ])
    );
    assert_eq!(sent[2]["content"], "What colour?");
}

#[tokio::test]
async fn a_model_that_refuses_images_is_remembered_and_one_bad_image_is_not() {
    let server = MockServer::start([
        rejection(400, "Could not process image"),
        rejection(
            400,
            "Invalid content type. image_url is only supported by certain models.",
        ),
    ])
    .await;
    let provider = provider(&server);
    let mut request = request("gpt-4.1");
    request.messages[0].images = vec![picture().0];

    let error = chat(&provider, request.clone()).await.0.unwrap_err();
    assert!(matches!(error, LlmError::ImageRefused { .. }), "{error}");
    assert_eq!(provider.facts("gpt-4.1").images, Some(true));
    let error = chat(&provider, request).await.0.unwrap_err();
    assert!(
        matches!(error, LlmError::ImagesUnsupported { .. }),
        "{error}"
    );
    assert_eq!(provider.facts("gpt-4.1").images, Some(false));
    assert_eq!(server.received().len(), 2, "nothing is sent twice");
}
