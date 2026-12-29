use super::*;
use crate::testing::{MockServer, Reply};
use std::time::Duration;

const KEY: &str = "anthropic-test-key-0123456789";

fn provider_with(base_url: &str, tweak: impl FnOnce(&mut ModelProfile)) -> AnthropicProvider {
    let mut profile = ModelProfile {
        base_url: base_url.to_owned(),
        ..ModelProfile::default()
    };
    tweak(&mut profile);
    let mut provider =
        AnthropicProvider::new(profile, Some(KEY.to_owned()), SecretRedactor::new()).unwrap();
    provider.http.retry_delay = Duration::from_millis(1);
    provider
}

fn provider(server: &MockServer) -> AnthropicProvider {
    provider_with(&format!("{}/v1", server.url), |_| {})
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "claude-opus-5-6".to_owned(),
        messages: vec![ChatMessage::system("Be brief."), ChatMessage::user("hi")],
        tools: Vec::new(),
        max_tokens: 64,
        temperature: None,
        effort: None,
    }
}

async fn chat(
    provider: &AnthropicProvider,
    req: ChatRequest,
) -> (Result<ChatResponse, LlmError>, Vec<String>) {
    let (tx, mut rx) = mpsc::channel(64);
    let result = provider.stream_chat(req, tx).await;
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(format!("{event:?}"));
    }
    (result, events)
}

/// Frames events the way the API does, with an `event:` line before each `data:` line.
fn stream(events: &[Value]) -> Reply {
    let frame = |event: &Value| {
        format!(
            "event: {}\ndata: {event}\n\n",
            event["type"].as_str().unwrap()
        )
    };
    Reply::new(
        200,
        "text/event-stream",
        events.iter().map(frame).collect::<String>(),
    )
}

fn start(input_tokens: u64) -> Value {
    json!({ "type": "message_start", "message": { "id": "msg_1", "usage": { "input_tokens": input_tokens, "output_tokens": 1 } } })
}

fn block_delta(index: u64, delta: Value) -> Value {
    let mut event = json!({ "type": "content_block_delta", "index": index });
    event["delta"] = delta;
    event
}

fn stop(reason: &str, output_tokens: u64) -> Value {
    json!({ "type": "message_delta", "delta": { "stop_reason": reason }, "usage": { "output_tokens": output_tokens } })
}

fn tool_use_start(index: u64, id: &str, name: &str) -> Value {
    let block = json!({ "type": "tool_use", "id": id, "name": name, "input": {} });
    json!({ "type": "content_block_start", "index": index, "content_block": block })
}

fn greeting() -> Reply {
    stream(&[
        start(3),
        block_delta(0, json!({ "type": "text_delta", "text": "Hello" })),
        stop("end_turn", 2),
    ])
}

#[tokio::test]
async fn streams_text_thinking_tool_use_and_usage() {
    let server = MockServer::start([stream(&[
        start(25),
        json!({ "type": "ping" }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } }),
        block_delta(0, json!({ "type": "thinking_delta", "thinking": "Check the file." })),
        block_delta(0, json!({ "type": "signature_delta", "signature": "c2ln" })),
        json!({ "type": "content_block_stop", "index": 0 }),
        json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
        block_delta(1, json!({ "type": "text_delta", "text": "Reading " })),
        block_delta(1, json!({ "type": "text_delta", "text": "it." })),
        tool_use_start(2, "toolu_1", "read"),
        block_delta(2, json!({ "type": "input_json_delta", "partial_json": "" })),
        block_delta(2, json!({ "type": "input_json_delta", "partial_json": "{\"path\": \"a" })),
        block_delta(2, json!({ "type": "input_json_delta", "partial_json": ".rs\"}" })),
        tool_use_start(3, "toolu_2", "list"),
        stop("tool_use", 15),
        json!({ "type": "message_stop" }),
    ])])
    .await;

    let (result, events) = chat(&provider(&server), request()).await;
    let response = result.unwrap();

    assert_eq!(response.content, "Reading it.");
    assert_eq!(response.thinking.as_deref(), Some("Check the file."));
    let calls: Vec<_> = response
        .tool_calls
        .iter()
        .map(|call| (call.id.as_str(), call.name.as_str(), call.arguments.clone()))
        .collect();
    assert_eq!(
        calls,
        [
            ("toolu_1", "read", json!({ "path": "a.rs" })),
            ("toolu_2", "list", json!({}))
        ]
    );
    assert_eq!(
        (response.usage.prompt_tokens, response.usage.total_tokens),
        (25, 40)
    );
    assert_eq!(
        events.len(),
        5,
        "input usage, one thinking delta, two text deltas and the final usage: {events:?}"
    );

    let [sent] = &server.received()[..] else {
        panic!("expected exactly one request")
    };
    assert_eq!(
        (sent.method.as_str(), sent.target.as_str()),
        ("POST", "/v1/messages")
    );
    assert_eq!(sent.headers["x-api-key"], KEY);
    assert_eq!(sent.headers["anthropic-version"], API_VERSION);
    assert_eq!(
        sent.body,
        json!({
            "model": "claude-opus-5-6",
            "max_tokens": 64,
            "stream": true,
            "system": "Be brief.",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }] }],
        })
    );
}

#[test]
fn shapes_the_conversation_into_alternating_turns() {
    let call = |id: &str| ToolCall {
        id: id.into(),
        name: "read".into(),
        arguments: json!({ "path": id }),
        argument_error: None,
    };
    let mut req = request();
    req.temperature = Some(0.5);
    req.messages = vec![
        ChatMessage::system("One."),
        ChatMessage::system("Two."),
        ChatMessage::user("Read both"),
        ChatMessage {
            tool_calls: vec![call("a"), call("b")],
            ..ChatMessage::assistant("On it.")
        },
        ChatMessage::tool_result("a", "read", "first"),
        ChatMessage::tool_result("b", "read", "second"),
        ChatMessage::user("And now?"),
        ChatMessage::assistant(""),
    ];
    req.tools = vec![ToolDefinition {
        name: "read".into(),
        description: "Reads a file".into(),
        parameters: json!({ "type": "object" }),
    }];

    let (body, _) = body(&req, req.temperature);

    assert_eq!(body["system"], "One.\n\nTwo.");
    assert_eq!(body["temperature"], 0.5);
    assert_eq!(
        body["tools"],
        json!([{ "name": "read", "description": "Reads a file", "input_schema": { "type": "object" } }])
    );
    assert_eq!(
        body["messages"],
        json!([
            { "role": "user", "content": [{ "type": "text", "text": "Read both" }] },
            {
                "role": "assistant",
                "content": [
                    { "type": "text", "text": "On it." },
                    { "type": "tool_use", "id": "a", "name": "read", "input": { "path": "a" } },
                    { "type": "tool_use", "id": "b", "name": "read", "input": { "path": "b" } },
                ],
            },
            {
                "role": "user",
                "content": [
                    { "type": "tool_result", "tool_use_id": "a", "content": "first" },
                    { "type": "tool_result", "tool_use_id": "b", "content": "second" },
                    { "type": "text", "text": "And now?" },
                ],
            },
        ]),
        "tool results share one user turn and an empty assistant turn is left out"
    );
}

#[tokio::test]
async fn reports_what_ended_a_response_early() {
    type Check = fn(&LlmError) -> bool;
    let text = block_delta(0, json!({ "type": "text_delta", "text": "Half an ans" }));
    let overloaded = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } });
    let cases: [(Vec<Value>, Check, &str); 4] = [
        (
            vec![start(1), text.clone(), overloaded],
            |e| matches!(e, LlmError::Unavailable(_)),
            "Overloaded",
        ),
        (
            vec![start(1), stop("refusal", 0)],
            |e| matches!(e, LlmError::Aborted(_)),
            "declined",
        ),
        (
            vec![start(1), text],
            |e| matches!(e, LlmError::Network(_)),
            "ended before the model had finished",
        ),
        (
            vec![start(1), tool_use_start(0, "toolu_1", "list")],
            |e| matches!(e, LlmError::Network(_)),
            "ended before the model had finished",
        ),
    ];
    for (events, is_expected, fragment) in cases {
        let server = MockServer::start([stream(&events)]).await;
        let error = chat(&provider(&server), request()).await.0.unwrap_err();
        assert!(
            is_expected(&error) && error.to_string().contains(fragment),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn broken_tool_call_arguments_are_reported_on_the_call() {
    let partial = json!({ "type": "input_json_delta", "partial_json": "{\"path\":" });
    for (reason, truncated) in [("tool_use", false), ("max_tokens", true)] {
        let events = [
            start(1),
            tool_use_start(0, "toolu_1", "edit"),
            block_delta(0, partial.clone()),
            stop(reason, 64),
        ];
        let server = MockServer::start([stream(&events)]).await;
        let response = chat(&provider(&server), request()).await.0.unwrap();
        assert_eq!(response.truncated, truncated);
        assert_eq!(response.tool_calls[0].arguments, json!({}));
        assert!(response.tool_calls[0].argument_error.is_some());
    }
}

#[tokio::test]
async fn stops_reading_at_the_last_event() {
    let events = [
        start(3),
        block_delta(0, json!({ "type": "text_delta", "text": "Hello" })),
        stop("end_turn", 2),
        json!({ "type": "message_stop" }),
    ];
    let server = MockServer::start([stream(&events).open_ended()]).await;
    let provider = provider(&server);
    let turn = chat(&provider, request());
    let (result, _) = tokio::time::timeout(Duration::from_secs(5), turn)
        .await
        .unwrap();
    assert_eq!(result.unwrap().content, "Hello");
}

#[tokio::test]
async fn stops_sending_temperature_once_the_api_rejects_it() {
    let rejection = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "temperature: not supported on this model" } });
    let server = MockServer::start([Reply::json(400, &rejection), greeting(), greeting()]).await;
    let provider = provider(&server);
    let req = ChatRequest {
        temperature: Some(0.5),
        ..request()
    };

    chat(&provider, req.clone()).await.0.unwrap();
    chat(&provider, req).await.0.unwrap();

    let sent: Vec<bool> = server
        .received()
        .iter()
        .map(|sent| sent.body.get("temperature").is_some())
        .collect();
    assert_eq!(sent, [true, false, false]);
}

#[tokio::test]
async fn asks_for_thinking_as_the_profile_says() {
    use codevello_core::ThinkingDisplay::{Omitted, Summarized};
    let cases = [
        (None, Summarized, 8_192, Value::Null),
        (None, Omitted, 8_192, Value::Null),
        (
            Some(Thinking::Adaptive),
            Summarized,
            64,
            json!({ "type": "adaptive", "display": "summarized" }),
        ),
        (
            Some(Thinking::Adaptive),
            Omitted,
            8_192,
            json!({ "type": "adaptive", "display": "omitted" }),
        ),
        (
            Some(Thinking::Extended),
            Summarized,
            8_192,
            json!({ "type": "enabled", "budget_tokens": 4_096, "display": "summarized" }),
        ),
        (Some(Thinking::Extended), Summarized, 2_047, Value::Null),
    ];
    for (thinking, display, max_tokens, expected) in cases {
        let server = MockServer::start([greeting()]).await;
        let provider = provider_with(&format!("{}/v1", server.url), |profile| {
            profile.thinking = thinking;
            profile.thinking_display = display;
        });
        let req = ChatRequest {
            max_tokens,
            temperature: Some(0.5),
            ..request()
        };
        chat(&provider, req).await.0.unwrap();

        let body = &server.received()[0].body;
        let case = format!("{thinking:?}, {display:?}, {max_tokens} tokens");
        assert_eq!(body["thinking"], expected, "{case}");
        assert_eq!(
            body.get("temperature").is_none(),
            !expected.is_null(),
            "temperature with {case}"
        );
    }
}

#[tokio::test]
async fn an_effort_is_sent_in_the_closest_form_the_model_has() {
    use codevello_core::Effort::{High, Max, Medium, XHigh};
    let adaptive = json!({ "type": "adaptive", "display": "summarized" });
    // (model, chosen, sent, thinking)
    let cases = [
        ("claude-opus-5-6", Max, json!("max"), adaptive.clone()),
        ("claude-opus-4-6", XHigh, json!("high"), adaptive),
        ("claude-opus-4-5", Medium, json!("medium"), Value::Null),
        ("claude-haiku-4-5", High, Value::Null, Value::Null),
    ];
    for (model, effort, sent, thinking) in cases {
        let server = MockServer::start([greeting()]).await;
        let req = ChatRequest {
            model: model.into(),
            effort: Some(effort),
            ..request()
        };
        chat(&provider(&server), req).await.0.unwrap();
        let body = &server.received()[0].body;
        assert_eq!(body["output_config"]["effort"], sent, "{model}");
        assert_eq!(body["thinking"], thinking, "{model}");
    }
}

#[tokio::test]
async fn an_effort_the_api_refuses_is_not_offered_again() {
    let refusal = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "This model does not support the effort parameter." } });
    let server = MockServer::start([Reply::json(400, &refusal), greeting(), greeting()]).await;
    let provider = provider(&server);
    let req = ChatRequest {
        effort: Some(Effort::Low),
        ..request()
    };
    assert_eq!(provider.facts(&req.model).efforts.map(|e| e.len()), Some(5));
    chat(&provider, req.clone()).await.0.unwrap();
    chat(&provider, req.clone()).await.0.unwrap();
    let sent = server.received();
    let sent = sent
        .iter()
        .map(|sent| sent.body.get("output_config").is_some());
    assert_eq!(sent.collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(provider.facts(&req.model).efforts, Some(Vec::new()));
}

#[tokio::test]
async fn reads_limits_and_efforts_from_the_model_list() {
    let yes = json!({ "supported": true });
    let listing = json!({ "data": [{
        "id": "claude-next",
        "max_input_tokens": 1_000_000,
        "capabilities": { "effort": { "supported": true, "low": yes, "high": yes, "max": { "supported": false } } },
    }] });
    let server = MockServer::start([Reply::json(200, &listing)]).await;
    let provider = provider(&server);
    provider.look_up("claude-next").await;
    provider.look_up("claude-next").await;
    let facts = provider.facts("claude-next");
    assert_eq!(facts.window.tokens, Some(1_000_000));
    assert_eq!(facts.window.source, WindowSource::Server);
    assert_eq!(facts.efforts, Some(vec![Effort::Low, Effort::High]));
    assert_eq!(server.received().len(), 1, "asked once");
}

#[tokio::test]
async fn cached_input_counts_towards_the_context() {
    let mut first = start(10);
    first["message"]["usage"]["cache_read_input_tokens"] = json!(900);
    first["message"]["usage"]["cache_creation_input_tokens"] = json!(90);
    let server = MockServer::start([stream(&[first, stop("end_turn", 5)])]).await;
    let usage = chat(&provider(&server), request()).await.0.unwrap().usage;
    assert_eq!((usage.prompt_tokens, usage.cached_tokens), (1_000, 900));
    assert_eq!(usage.total_tokens, 1_005);
}

#[tokio::test]
async fn maps_http_failures_like_the_other_providers() {
    let overloaded = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } });
    let server = MockServer::start([Reply::json(529, &overloaded), greeting()]).await;
    assert_eq!(
        chat(&provider(&server), request()).await.0.unwrap().content,
        "Hello"
    );
    assert_eq!(server.received().len(), 2, "an overloaded API is retried");

    let server = MockServer::start([Reply::new(200, "text/plain", "")]).await;
    let error = chat(&provider(&server), request()).await.0.unwrap_err();
    assert!(
        matches!(&error, LlmError::Parse(m) if m.contains("no events")),
        "{error}"
    );
}

#[tokio::test]
async fn attaches_credentials_as_the_profile_asks() {
    type Tweak = fn(&mut ModelProfile);
    type Headers<'a> = &'a [(&'a str, Option<&'a str>)];
    let cases: [(Tweak, Headers); 3] = [
        (
            |_| {},
            &[
                ("x-api-key", Some(KEY)),
                ("anthropic-version", Some(API_VERSION)),
            ],
        ),
        (
            |p| {
                p.auth_header_name = Some("X-Gateway-Token".into());
                p.extra_headers
                    .insert("anthropic-version".into(), "2099-01-01".into());
            },
            &[
                ("x-gateway-token", Some(KEY)),
                ("x-api-key", None),
                ("anthropic-version", Some("2099-01-01")),
            ],
        ),
        (|p| p.auth_type = AuthType::None, &[("x-api-key", None)]),
    ];
    for (tweak, expected) in cases {
        let server = MockServer::start([greeting()]).await;
        let provider = provider_with(&format!("{}/v1", server.url), tweak);
        chat(&provider, request()).await.0.unwrap();
        let headers = &server.received()[0].headers;
        for (name, value) in expected {
            assert_eq!(headers.get(*name).map(String::as_str), *value, "{name}");
        }
    }
}

#[tokio::test]
async fn asks_for_a_key_before_sending_anything() {
    let server = MockServer::start([greeting()]).await;
    let profile = ModelProfile {
        base_url: server.url.clone(),
        ..ModelProfile::default()
    };
    let provider = AnthropicProvider::new(profile, None, SecretRedactor::new()).unwrap();
    let error = chat(&provider, request()).await.0.unwrap_err();
    assert!(matches!(error, LlmError::MissingApiKey));
    assert!(server.received().is_empty());
}

#[test]
fn resolves_endpoints_from_any_form_of_base_url() {
    let cases = [
        ("", "https://api.anthropic.com/v1/messages"),
        ("  ", "https://api.anthropic.com/v1/messages"),
        (
            "https://gw.example/anthropic/v1/",
            "https://gw.example/anthropic/v1/messages",
        ),
        (
            "https://gw.example/anthropic/v1/messages",
            "https://gw.example/anthropic/v1/messages",
        ),
    ];
    for (base_url, expected) in cases {
        let provider = provider_with(base_url, |_| {});
        assert_eq!(provider.url(MESSAGES).unwrap().as_str(), expected);
    }
    let pasted_endpoint = provider_with("https://gw.example/v1/messages", |_| {});
    assert_eq!(
        pasted_endpoint.url("/models").unwrap().as_str(),
        "https://gw.example/v1/models"
    );
}

#[tokio::test]
async fn lists_models() {
    let listing = json!({
        "data": [
            { "type": "model", "id": "claude-sonnet-5-6", "display_name": "Claude Sonnet 5.6" },
            { "type": "model", "id": "claude-opus-5-6", "display_name": "Claude Opus 5.6" },
        ],
        "has_more": false,
    });
    let server =
        MockServer::start([Reply::json(200, &listing), Reply::json(404, &json!({}))]).await;
    let provider = provider_with(&format!("{}/v1", server.url), |profile| {
        profile.available_models = vec!["configured".into()];
    });

    let ids = |models: Vec<ModelInfo>| models.into_iter().map(|model| model.id).collect::<Vec<_>>();
    assert_eq!(
        ids(provider.list_models().await.unwrap()),
        ["claude-opus-5-6", "claude-sonnet-5-6"]
    );
    assert_eq!(ids(provider.list_models().await.unwrap()), ["configured"]);

    let sent = &server.received()[0];
    assert_eq!(
        (sent.method.as_str(), sent.target.as_str()),
        ("GET", "/v1/models?limit=1000")
    );
    assert_eq!(sent.headers["x-api-key"], KEY);
}

fn block_start(index: u64, block: Value) -> Value {
    let mut event = json!({ "type": "content_block_start", "index": index });
    event["content_block"] = block;
    event
}

fn thinking_block(index: u64, signature: &[&str]) -> Vec<Value> {
    let start = json!({ "type": "thinking", "thinking": "", "signature": "" });
    let parts = signature.iter().map(|part| {
        block_delta(
            index,
            json!({ "type": "signature_delta", "signature": part }),
        )
    });
    [block_start(index, start)]
        .into_iter()
        .chain(parts)
        .collect()
}

/// A tool round in which the model thinks, says something and calls `read`.
fn thinking_round(signature: &[&str]) -> Reply {
    let text = json!({ "type": "text", "text": "" });
    let mut events = vec![start(1)];
    events.extend(thinking_block(0, signature));
    events.extend([
        block_start(1, text),
        block_delta(1, json!({ "type": "text_delta", "text": "Reading." })),
        tool_use_start(2, "toolu_1", "read"),
        block_delta(
            2,
            json!({ "type": "input_json_delta", "partial_json": "{}" }),
        ),
        stop("tool_use", 9),
    ]);
    stream(&events)
}

/// The request that answers the tool call of `response`, the answer to `request()`.
fn follow_up(response: ChatResponse) -> ChatRequest {
    let mut req = request();
    req.messages.push(ChatMessage {
        thinking: response.thinking,
        tool_calls: response.tool_calls,
        replay: response.replay,
        ..ChatMessage::assistant(response.content)
    });
    let result = ChatMessage::tool_result("toolu_1", "read", "contents");
    req.messages.push(result);
    req
}

/// Plays `reply` to `request()` and returns the answer.
async fn answer_to_request(reply: Reply) -> ChatResponse {
    let server = MockServer::start([reply]).await;
    chat(&provider(&server), request()).await.0.unwrap()
}

/// What the assistant turn of the follow-up to `req` looks like on the wire.
fn sent_answer(req: &ChatRequest) -> Value {
    body(req, None).0["messages"][1]["content"].clone()
}

fn plain_answer() -> Value {
    json!([
        { "type": "text", "text": "Reading." },
        { "type": "tool_use", "id": "toolu_1", "name": "read", "input": {} },
    ])
}

#[tokio::test]
async fn sends_signed_thinking_back_in_its_place() {
    let round = thinking_round(&["sig-part-1", "sig-part-2"]);
    let server = MockServer::start([round, greeting()]).await;
    let provider = provider(&server);
    let response = chat(&provider, request()).await.0.unwrap();

    chat(&provider, follow_up(response)).await.0.unwrap();

    assert_eq!(
        server.received()[1].body["messages"][1],
        json!({
            "role": "assistant",
            "content": [
                { "type": "thinking", "thinking": "", "signature": "sig-part-1sig-part-2" },
                { "type": "text", "text": "Reading." },
                { "type": "tool_use", "id": "toolu_1", "name": "read", "input": {} },
            ],
        })
    );
}

#[tokio::test]
async fn sends_redacted_thinking_back_and_leaves_empty_text_out() {
    let redacted = json!({ "type": "redacted_thinking", "data": "fake-data" });
    let response = answer_to_request(stream(&[
        start(1),
        block_start(0, redacted.clone()),
        block_start(1, json!({ "type": "text", "text": "" })),
        tool_use_start(2, "toolu_1", "read"),
        stop("tool_use", 9),
    ]))
    .await;

    assert_eq!(
        sent_answer(&follow_up(response)),
        json!([redacted, { "type": "tool_use", "id": "toolu_1", "name": "read", "input": {} }])
    );
}

#[tokio::test]
async fn keeps_thinking_only_for_the_model_and_conversation_it_belongs_to() {
    let response = answer_to_request(thinking_round(&["sig-part-1"])).await;
    let kept = follow_up(response);
    assert_eq!(sent_answer(&kept)[0]["type"], "thinking");

    let mut other_model = kept.clone();
    other_model.model = "claude-sonnet-5-6".to_owned();
    assert_eq!(sent_answer(&other_model), plain_answer());

    let mut other_system = kept;
    other_system.messages[0] = ChatMessage::system("Be thorough.");
    assert_eq!(sent_answer(&other_system), plain_answer());
}

#[tokio::test]
async fn answers_without_usable_thinking_are_rebuilt_as_before() {
    let unsigned = answer_to_request(thinking_round(&[])).await;
    assert_eq!(unsigned.replay, None);
    assert_eq!(sent_answer(&follow_up(unsigned)), plain_answer());

    let without_thinking = answer_to_request(stream(&[
        start(1),
        block_start(0, json!({ "type": "text", "text": "" })),
        block_delta(0, json!({ "type": "text_delta", "text": "Reading." })),
        tool_use_start(1, "toolu_1", "read"),
        stop("tool_use", 9),
    ]))
    .await;
    assert_eq!(without_thinking.replay, None);
    assert_eq!(sent_answer(&follow_up(without_thinking)), plain_answer());
}

#[test]
fn messages_saved_without_recorded_blocks_still_load() {
    let saved = json!({ "role": "assistant", "content": "Done." });
    let message: ChatMessage = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(message.replay, None);
    assert_eq!(serde_json::to_value(&message).unwrap(), saved);
}

/// A request in the middle of a turn, with a tool and its result.
fn request_with_tools() -> ChatRequest {
    let mut req = request();
    req.messages.extend([
        ChatMessage {
            tool_calls: vec![ToolCall {
                id: "a".into(),
                name: "read".into(),
                arguments: json!({}),
                argument_error: None,
            }],
            ..ChatMessage::assistant("")
        },
        ChatMessage::tool_result("a", "read", "text"),
    ]);
    req.tools = vec![ToolDefinition {
        name: "read".into(),
        description: "Reads".into(),
        parameters: json!({ "type": "object" }),
    }];
    req
}

#[tokio::test]
async fn marks_what_the_next_request_repeats_and_counts_what_came_from_the_cache() {
    let mut first = start(5);
    first["message"]["usage"]["cache_read_input_tokens"] = json!(900);
    first["message"]["usage"]["cache_creation_input_tokens"] = json!(95);
    let text = block_delta(0, json!({ "type": "text_delta", "text": "Hello" }));
    let server = MockServer::start([stream(&[first, text, stop("end_turn", 2)])]).await;

    let response = chat(&provider(&server), request_with_tools()).await.0;

    assert_eq!(response.unwrap().usage.prompt_tokens, 1_000);
    let body = &server.received()[0].body;
    let mark = json!({ "type": "ephemeral" });
    assert_eq!(
        body["system"],
        json!([{ "type": "text", "text": "Be brief.", "cache_control": mark }])
    );
    assert_eq!(body["messages"][2]["content"][0]["cache_control"], mark);
    assert_eq!(body.to_string().matches("cache_control").count(), 2);
}

#[tokio::test]
async fn stops_marking_for_the_cache_once_an_endpoint_rejects_it() {
    let rejection = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "messages.2.content.0.cache_control: Extra inputs are not permitted" } });
    let server = MockServer::start([Reply::json(400, &rejection), greeting(), greeting()]).await;
    let provider = provider(&server);
    for _ in 0..2 {
        let response = chat(&provider, request_with_tools()).await.0;
        assert_eq!(response.unwrap().content, "Hello");
    }
    let sent = server.received();
    let marked: Vec<bool> = sent
        .iter()
        .map(|sent| sent.body.to_string().contains("cache_control"))
        .collect();
    assert_eq!(marked, [true, false, false]);
    assert_eq!(sent[1].body["system"], "Be brief.");
}

#[tokio::test]
async fn an_image_goes_out_in_front_of_the_text() {
    let gif = b"GIF89a\x01\0\x01\0\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x01\0\0\x3b";
    let mut request = request();
    request.messages[1].images = vec![Image::read(gif, None).unwrap()];
    let server = MockServer::start([greeting()]).await;
    chat(&provider(&server), request).await.0.unwrap();
    assert_eq!(
        server.received()[0].body["messages"][0]["content"],
        json!([
            { "type": "image", "source": {
                "type": "base64",
                "media_type": "image/gif",
                "data": "R0lGODlhAQABAAAAACwAAAAAAQABAAACAQAAOw==",
            } },
            { "type": "text", "text": "hi" },
        ])
    );
}

#[tokio::test]
async fn the_model_list_says_who_sees_images() {
    let sees = |id: &str, yes: bool| json!({ "id": id, "capabilities": { "image_input": { "supported": yes } } });
    let listed = json!({ "data": [sees("claude-opus-5-6", false), sees("house-model", true)] });
    let server = MockServer::start([Reply::json(200, &listed)]).await;
    let provider = provider(&server);
    assert_eq!(provider.facts("claude-opus-5-6").images, Some(true));
    provider.look_up("house-model").await;
    assert_eq!(provider.facts("claude-opus-5-6").images, Some(false));
    assert_eq!(provider.facts("house-model").images, Some(true));
}
