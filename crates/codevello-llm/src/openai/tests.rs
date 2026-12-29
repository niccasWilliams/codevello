mod facts;
mod routes;

use super::*;
use crate::testing::{MockServer, Reply};
use crate::types::{ChatMessage, TokenUsage, ToolCall, ToolDefinition};
use serde_json::json;
use std::time::Duration;

const KEY: &str = "gw-test-key-0123456789";

fn profile(base_url: &str) -> ModelProfile {
    ModelProfile {
        base_url: format!("{base_url}/v1"),
        ..ModelProfile::default()
    }
}

fn provider_with_key(profile: ModelProfile, key: Option<&str>) -> OpenAiCompatibleProvider {
    let key = key.map(str::to_owned);
    let mut provider = OpenAiCompatibleProvider::new(profile, key, SecretRedactor::new()).unwrap();
    provider.http.retry_delay = Duration::from_millis(1);
    provider
}

fn provider(server: &MockServer) -> OpenAiCompatibleProvider {
    provider_with_key(profile(&server.url), Some(KEY))
}

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.to_owned(),
        messages: vec![ChatMessage::user("hi")],
        tools: Vec::new(),
        max_tokens: 64,
        temperature: Some(0.5),
        effort: None,
    }
}

/// Runs one chat turn and returns its result with the stream events it emitted.
async fn chat(
    provider: &OpenAiCompatibleProvider,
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

fn delta(delta: Value) -> Value {
    json!({ "choices": [Value::from_iter([("delta", delta)])] })
}

/// A well-formed stream: the given chunks followed by the terminator.
fn stream(chunks: &[Value]) -> Reply {
    Reply::sse(
        chunks
            .iter()
            .map(Value::to_string)
            .chain(["[DONE]".to_owned()]),
    )
}

fn greeting() -> Reply {
    stream(&[delta(json!({ "content": "Hello" }))])
}

fn rejection(status: u16, message: &str) -> Reply {
    Reply::json(status, &json!({ "error": { "message": message } }))
}

#[tokio::test]
async fn streams_text_reasoning_and_usage() {
    let server = MockServer::start([stream(&[
        delta(json!({ "role": "assistant", "content": "" })),
        delta(json!({ "reasoning_content": "Let me think." })),
        delta(json!({ "content": "Hel" })),
        delta(json!({ "content": "lo", "tool_calls": null })),
        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "usage": null }),
        json!({ "choices": [], "usage": {
            "prompt_tokens": 7, "completion_tokens": 3, "total_tokens": 10,
            "prompt_tokens_details": { "cached_tokens": 5 },
            "completion_tokens_details": { "reasoning_tokens": 2 },
        } }),
    ])])
    .await;

    let (result, events) = chat(&provider(&server), request("gpt-4.1")).await;
    let response = result.unwrap();

    assert_eq!(response.content, "Hello");
    assert_eq!(response.thinking.as_deref(), Some("Let me think."));
    assert!(response.tool_calls.is_empty());
    let usage = TokenUsage {
        prompt_tokens: 7,
        completion_tokens: 3,
        total_tokens: 10,
        cached_tokens: 5,
        reasoning_tokens: 2,
        estimated: false,
    };
    assert_eq!(response.usage, usage);
    assert_eq!(
        events,
        [
            r#"ThinkingDelta("Let me think.")"#.to_owned(),
            r#"TextDelta("Hel")"#.to_owned(),
            r#"TextDelta("lo")"#.to_owned(),
            format!("Usage({usage:?})"),
        ]
    );

    let [sent] = &server.received()[..] else {
        panic!("expected exactly one request")
    };
    assert_eq!(
        (sent.method.as_str(), sent.target.as_str()),
        ("POST", "/v1/chat/completions")
    );
    assert_eq!(sent.headers["authorization"], format!("Bearer {KEY}"));
    assert_eq!(
        sent.body,
        json!({
            "model": "gpt-4.1",
            "messages": [{ "role": "user", "content": "hi" }],
            "stream": true,
            "stream_options": { "include_usage": true },
            "max_tokens": 64,
            "temperature": 0.5,
        })
    );
}

#[tokio::test]
async fn sends_the_conversation_and_tools_in_wire_format() {
    let server = MockServer::start([greeting()]).await;
    let call = ToolCall {
        id: "call_1".into(),
        name: "read".into(),
        arguments: json!({ "path": "a" }),
        argument_error: None,
    };
    let mut req = request("gpt-4.1");
    req.messages = vec![
        ChatMessage::system("Be brief."),
        ChatMessage::user("Read a"),
        ChatMessage {
            tool_calls: vec![call],
            ..ChatMessage::assistant("")
        },
        ChatMessage::tool_result("call_1", "read", "contents"),
        // Written while the call was running.
        ChatMessage::user("Only the start"),
        ChatMessage::assistant("Done."),
    ];
    req.tools = vec![ToolDefinition {
        name: "read".into(),
        description: "Reads a file".into(),
        parameters: json!({ "type": "object" }),
    }];

    chat(&provider(&server), req).await.0.unwrap();

    let body = &server.received()[0].body;
    let function = json!({ "name": "read", "arguments": r#"{"path":"a"}"# });
    assert_eq!(
        body["messages"],
        json!([
            { "role": "system", "content": "Be brief." },
            { "role": "user", "content": "Read a" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{ "id": "call_1", "type": "function", "function": function }],
            },
            { "role": "tool", "tool_call_id": "call_1", "content": "contents" },
            { "role": "user", "content": "Only the start" },
            { "role": "assistant", "content": "Done." },
        ])
    );
    let function = json!({ "name": "read", "description": "Reads a file", "parameters": { "type": "object" } });
    assert_eq!(
        body["tools"],
        json!([{ "type": "function", "function": function }])
    );
}

#[tokio::test]
async fn assembles_streamed_tool_calls() {
    let call = |call: Value| delta(json!({ "tool_calls": [call] }));
    let server = MockServer::start([stream(&[
        call(json!({ "index": 0, "id": "call_a", "type": "function", "function": { "name": "read", "arguments": "" } })),
        call(json!({ "index": 0, "function": { "arguments": "{\"path\":" } })),
        call(json!({ "index": 1, "function": { "arguments": "{}" } })),
        call(json!({ "index": 0, "function": { "arguments": "\"a.rs\"}" } })),
        call(json!({ "index": 1, "id": "call_b", "function": { "name": "list" } })),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
    ])])
    .await;

    let (result, events) = chat(&provider(&server), request("gpt-4.1")).await;
    let response = result.unwrap();

    let calls: Vec<_> = response
        .tool_calls
        .iter()
        .map(|call| (call.id.as_str(), call.name.as_str(), call.arguments.clone()))
        .collect();
    assert_eq!(
        calls,
        [
            ("call_a", "read", json!({ "path": "a.rs" })),
            ("call_b", "list", json!({}))
        ]
    );
    assert_eq!(
        response.usage,
        TokenUsage::default(),
        "a gateway may omit usage"
    );
    assert!(events.is_empty(), "tool calls are not streamed as text");
}

#[tokio::test]
async fn broken_tool_call_arguments_are_reported_on_the_call() {
    let partial = delta(json!({
        "tool_calls": [{ "index": 0, "id": "c", "function": { "name": "edit", "arguments": "{\"path\":" } }]
    }));
    let finish = |reason: &str| json!({ "choices": [{ "delta": {}, "finish_reason": reason }] });
    let answer = |reason: &'static str| {
        let events = [partial.clone(), finish(reason)];
        async move {
            let server = MockServer::start([stream(&events)]).await;
            chat(&provider(&server), request("gpt-4.1")).await.0
        }
    };

    for (reason, truncated) in [("tool_calls", false), ("length", true)] {
        let response = answer(reason).await.unwrap();
        assert_eq!(response.truncated, truncated);
        let [call] = &response.tool_calls[..] else {
            panic!("expected exactly one call")
        };
        assert_eq!((call.name.as_str(), &call.arguments), ("edit", &json!({})));
        let error = call.argument_error.as_deref().unwrap();
        assert!(error.contains("not valid JSON"), "{error}");
    }
}

#[tokio::test]
async fn accepts_a_non_streaming_json_response() {
    let function = |name: &str, arguments: Value| json!({ "name": name, "arguments": arguments });
    // Arguments are JSON text by the specification, but some gateways send the object.
    let (as_text, as_object) = (json!("{\"n\":1}"), json!({ "n": 2 }));
    let server = MockServer::start([Reply::json(
        200,
        &json!({
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "role": "assistant",
                    "content": "On it.",
                    "reasoning": "Two lookups.",
                    "tool_calls": [
                        { "id": "c1", "type": "function", "function": function("one", as_text) },
                        { "id": "c2", "type": "function", "function": function("two", as_object) },
                    ],
                },
            }],
            "usage": { "prompt_tokens": 5, "total_tokens": 9 },
        }),
    )])
    .await;

    let (result, events) = chat(&provider(&server), request("gpt-4.1")).await;
    let response = result.unwrap();

    assert_eq!(response.content, "On it.");
    assert_eq!(response.thinking.as_deref(), Some("Two lookups."));
    let names: Vec<_> = response
        .tool_calls
        .iter()
        .map(|call| call.name.as_str())
        .collect();
    assert_eq!(names, ["one", "two"]);
    assert_eq!(response.tool_calls[0].arguments, json!({ "n": 1 }));
    assert_eq!(response.tool_calls[1].arguments, json!({ "n": 2 }));
    assert_eq!(
        (
            response.usage.completion_tokens,
            response.usage.total_tokens
        ),
        (4, 9)
    );
    assert_eq!(
        events.len(),
        3,
        "the buffered answer still reaches the UI: {events:?}"
    );
}

#[tokio::test]
async fn adapts_the_request_to_what_the_gateway_accepts() {
    type Check = fn(&Value) -> bool;
    let cases: [(&str, u16, &str, Check); 5] = [
        (
            "gpt-4.1",
            400,
            "Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead.",
            |body| body["max_completion_tokens"] == 64 && body.get("max_tokens").is_none(),
        ),
        (
            "o3-mini",
            400,
            "Unrecognized request argument supplied: max_completion_tokens",
            |body| body["max_tokens"] == 64 && body.get("max_completion_tokens").is_none(),
        ),
        (
            "gpt-4.1",
            422,
            r#"[{"type":"extra_forbidden","loc":["body","stream_options"],"msg":"Extra inputs are not permitted"}]"#,
            |body| body.get("stream_options").is_none() && body["stream"] == true,
        ),
        (
            "gpt-4.1",
            400,
            "Unsupported value: 'temperature' does not support 0.5 with this model.",
            |body| body.get("temperature").is_none(),
        ),
        (
            "gpt-4.1",
            400,
            "Unsupported value: 'stream' does not support true with this model.",
            |body| body["stream"] == false && body.get("stream_options").is_none(),
        ),
    ];
    for (model, status, message, adapted) in cases {
        let server = MockServer::start([rejection(status, message), greeting(), greeting()]).await;
        let provider = provider(&server);

        chat(&provider, request(model)).await.0.unwrap();
        chat(&provider, request(model)).await.0.unwrap();

        let bodies: Vec<Value> = server
            .received()
            .into_iter()
            .map(|sent| sent.body)
            .collect();
        assert_eq!(
            bodies.len(),
            3,
            "the learned shape is reused without probing again: {message}"
        );
        assert!(
            !adapted(&bodies[0]) && adapted(&bodies[1]) && adapted(&bodies[2]),
            "{message}"
        );
    }
}

#[tokio::test]
async fn guesses_the_request_shape_of_reasoning_models() {
    for model in ["o3-mini", "openai/gpt-5-preview"] {
        let server = MockServer::start([greeting()]).await;
        chat(&provider(&server), request(model)).await.0.unwrap();
        let body = &server.received()[0].body;
        assert!(
            body["max_completion_tokens"] == 64 && body.get("temperature").is_none(),
            "{model}"
        );
    }
}

#[tokio::test]
async fn maps_failures_to_actionable_errors() {
    type Check = fn(&LlmError) -> bool;
    let html = || Reply::new(502, "text/html", "<html><body>Bad Gateway</body></html>");
    let cases: Vec<(Vec<Reply>, usize, Check, &[&str])> = vec![
        (
            vec![rejection(401, "Incorrect API key")],
            1,
            |e| matches!(e, LlmError::Unauthorized(401)),
            &["/login"],
        ),
        (
            vec![rejection(403, "Access denied by network rules")],
            1,
            |e| matches!(e, LlmError::Api { status: 403, .. }),
            &["Access denied by network rules", "not permitted"],
        ),
        (
            vec![rejection(404, "The model `gpt-4.1` does not exist")],
            1,
            |e| matches!(e, LlmError::Api { status: 404, .. }),
            &[
                "does not exist",
                "check `base_url`",
                "/v1/chat/completions",
                "model id",
            ],
        ),
        (
            vec![rejection(
                400,
                "This model's maximum context length is 8192 tokens",
            )],
            1,
            |e| {
                matches!(
                    e,
                    LlmError::ContextTooLong {
                        limit: Some(8_192),
                        ..
                    }
                )
            },
            &["maximum context length", "too long"],
        ),
        (
            vec![rejection(429, "Slow down").header("retry-after", "120")],
            1,
            |e| matches!(e, LlmError::Api { status: 429, .. }),
            &["Slow down", "retry in 120 s"],
        ),
        (
            (0..4)
                .map(|_| Reply::new(500, "text/plain", "boom"))
                .collect(),
            4,
            |e| matches!(e, LlmError::Api { status: 500, .. }),
            &["boom", "try again shortly"],
        ),
        (
            vec![html(), html(), html(), html()],
            4,
            |e| matches!(e, LlmError::Api { status: 502, .. }),
            &["an HTML page instead of an API response"],
        ),
        (
            vec![Reply::new(
                200,
                "text/html; charset=utf-8",
                "<html>Sign in</html>",
            )],
            1,
            |e| matches!(e, LlmError::Parse(_)),
            &["contained no events", "`base_url`"],
        ),
        (
            vec![Reply::new(200, "text/plain", "ok")],
            1,
            |e| matches!(e, LlmError::Parse(_)),
            &["contained no events"],
        ),
        (
            vec![Reply::new(200, "application/json", "not json")],
            1,
            |e| matches!(e, LlmError::Parse(_)),
            &["invalid JSON body"],
        ),
    ];
    for (replies, requests, is_expected, fragments) in cases {
        let server = MockServer::start(replies).await;
        let error = chat(&provider(&server), request("gpt-4.1"))
            .await
            .0
            .unwrap_err();
        let message = error.to_string();
        assert!(is_expected(&error), "{error:?}");
        assert!(
            fragments.iter().all(|fragment| message.contains(fragment)),
            "{message}"
        );
        assert_eq!(server.received().len(), requests, "{message}");
    }
}

#[tokio::test]
async fn never_shows_the_api_key_in_an_error() {
    let echo = format!("Invalid request. Headers: Authorization: Bearer {KEY}; key={KEY}");
    let server = MockServer::start([rejection(400, &echo), rejection(403, &echo)]).await;
    let provider = provider(&server);
    for _ in 0..2 {
        let error = chat(&provider, request("gpt-4.1")).await.0.unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(
            !shown.contains(KEY) && shown.contains("[REDACTED]"),
            "{shown}"
        );
    }
}

#[tokio::test]
async fn retries_transient_failures_before_any_output() {
    let server = MockServer::start([
        Reply::new(503, "text/plain", "warming up"),
        rejection(429, "Slow down").header("retry-after", "0"),
        Reply::new(502, "text/html", "<html>Bad Gateway</html>"),
        greeting(),
    ])
    .await;
    let response = chat(&provider(&server), request("gpt-4.1"))
        .await
        .0
        .unwrap();
    assert_eq!(response.content, "Hello");
    assert_eq!(server.received().len(), 4);
}

#[tokio::test]
async fn repeats_a_turn_that_broke_before_its_first_content() {
    let empty = delta(json!({ "role": "assistant", "content": "" }));
    let overloaded = json!({ "error": { "message": "busy", "type": "server_error" } });
    let server = MockServer::start([
        Reply::new(408, "text/plain", ""),
        Reply::sse([&empty]),
        Reply::sse([&empty, &overloaded]),
        greeting(),
    ])
    .await;
    let (result, events) = chat(&provider(&server), request("gpt-4.1")).await;
    assert_eq!(result.unwrap().content, "Hello");
    assert_eq!(events.len(), 1, "nothing is shown twice: {events:?}");
    assert_eq!(server.received().len(), 4);

    let server = MockServer::start((0..8).map(|_| Reply::sse([&empty]))).await;
    chat(&provider(&server), request("gpt-4.1"))
        .await
        .0
        .unwrap_err();
    assert_eq!(server.received().len(), 4, "all retries share one budget");
}

#[tokio::test]
async fn waits_as_long_as_the_server_asks_before_a_retry() {
    let busy = rejection(429, "Slow down").header("retry-after-ms", "300");
    let server = MockServer::start([busy, greeting()]).await;
    let started = std::time::Instant::now();
    chat(&provider(&server), request("gpt-4.1"))
        .await
        .0
        .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[tokio::test]
async fn a_pause_the_server_asks_of_one_chat_holds_for_the_others() {
    let busy = rejection(429, "Slow down").header("retry-after-ms", "500");
    let server = MockServer::start([busy, greeting(), greeting(), greeting()]).await;
    let memory = ModelMemory::default();
    let provider = || {
        let (profile, key) = (profile(&server.url), Some(KEY.to_owned()));
        let (redactor, memory) = (SecretRedactor::new(), memory.clone());
        OpenAiCompatibleProvider::with_memory(profile, key, redactor, memory).unwrap()
    };
    let (first, second) = (provider(), provider());
    let started = std::time::Instant::now();
    let later = async {
        while server.received().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        // Another model has a limit of its own.
        chat(&second, request("gpt-4.1-mini")).await.0.unwrap();
        assert!(started.elapsed() < Duration::from_millis(500));
        chat(&second, request("gpt-4.1")).await.0.unwrap();
        assert!(started.elapsed() >= Duration::from_millis(500));
    };
    let (answered, ()) = tokio::join!(chat(&first, request("gpt-4.1")), later);
    answered.0.unwrap();
    assert_eq!(server.received().len(), 4, "nobody was refused twice");
}

#[tokio::test]
async fn shows_thinking_written_into_the_answer_apart_from_it() {
    let chunks = ["<thi", "nk>Hm", "m</th", "ink>\n\nHel", "lo"];
    let chunks: Vec<Value> = chunks
        .iter()
        .map(|part| delta(json!({ "content": part })))
        .collect();
    let server = MockServer::start([stream(&chunks)]).await;
    let (result, events) = chat(&provider(&server), request("qwq")).await;
    let response = result.unwrap();
    assert_eq!(response.content, "Hello");
    assert_eq!(response.thinking.as_deref(), Some("Hmm"));
    assert!(events[0].starts_with("ThinkingDelta"), "{events:?}");
}

#[tokio::test]
async fn gives_up_after_a_bounded_number_of_retries() {
    let server = MockServer::start((0..8).map(|_| Reply::new(503, "text/plain", "down"))).await;
    let error = chat(&provider(&server), request("gpt-4.1"))
        .await
        .0
        .unwrap_err();
    assert!(
        matches!(error, LlmError::Api { status: 503, .. }),
        "{error}"
    );
    assert_eq!(server.received().len(), 4, "one attempt and three retries");
}

#[tokio::test]
async fn reports_errors_raised_inside_a_stream() {
    let cases = [
        (
            json!({ "error": { "message": "upstream model overloaded", "code": 502 } }),
            "upstream model overloaded; try again",
        ),
        (
            json!({ "choices": [{ "delta": {}, "finish_reason": "content_filter" }] }),
            "content filter",
        ),
    ];
    for (chunk, expected) in cases {
        let server =
            MockServer::start([stream(&[delta(json!({ "content": "par" })), chunk])]).await;
        let (result, events) = chat(&provider(&server), request("gpt-4.1")).await;
        let error = result.unwrap_err();
        assert!(
            matches!(error, LlmError::Aborted(_) | LlmError::Unavailable(_)),
            "{error:?}"
        );
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!(server.received().len(), 1, "text was shown already");
        assert_eq!(
            events.len(),
            1,
            "text before the failure was still streamed"
        );
    }
}

#[tokio::test]
async fn tolerates_sloppy_streams() {
    let body = concat!(
        ": keep-alive\r\n\r\n",
        "data: not json\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Grüße\"}}]}\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\" 👋\"},\"finish_reason\":\"stop\"}]}",
    );
    let server = MockServer::start([Reply::new(200, "text/event-stream", body)]).await;
    let response = chat(&provider(&server), request("gpt-4.1"))
        .await
        .0
        .unwrap();
    assert_eq!(response.content, "Grüße 👋");
}

#[tokio::test]
async fn a_stream_without_a_finish_marker_is_an_error() {
    let call = json!({ "index": 0, "id": "c", "function": { "name": "list", "arguments": "{}" } });
    let cases = [
        delta(json!({ "content": "Half an ans" })),
        delta(json!({ "tool_calls": [call] })),
        json!({ "choices": [{ "delta": { "content": "Half" }, "finish_reason": "" }] }),
    ];
    for chunk in cases {
        let server = MockServer::start([Reply::sse([&chunk])]).await;
        let result = chat(&provider(&server), request("gpt-4.1")).await.0;
        assert!(
            matches!(&result, Err(LlmError::Network(m)) if m.contains("ended before")),
            "{chunk}: {result:?}"
        );
    }
}

/// `x-api-key` and the body are what an HTTP client passes on by default.
#[tokio::test]
async fn never_follows_a_redirect() {
    for status in [302, 307, 308] {
        let elsewhere = MockServer::start([greeting(), greeting()]).await;
        let target = format!("{}/v1/chat/completions?token=one-time", elsewhere.url);
        let redirect = || Reply::new(status, "text/plain", "").header("location", &target);
        let server = MockServer::start([redirect(), redirect()]).await;
        let mut profile = profile(&server.url);
        profile.auth_type = AuthType::CustomHeader;
        profile.auth_header_name = Some("x-api-key".into());
        let provider = provider_with_key(profile, Some(KEY));

        let errors = [
            chat(&provider, request("gpt-4.1")).await.0.unwrap_err(),
            provider.list_models().await.unwrap_err(),
        ];

        assert!(elsewhere.received().is_empty(), "HTTP {status}");
        for error in errors {
            let message = error.to_string();
            assert!(
                message.contains(&elsewhere.url) && message.contains("`base_url`"),
                "{message}"
            );
            assert!(!message.contains("one-time"), "{message}");
        }
    }
}

#[tokio::test]
async fn stops_reading_at_the_terminator() {
    let server = MockServer::start([greeting().open_ended()]).await;
    let provider = provider(&server);
    let turn = chat(&provider, request("gpt-4.1"));
    let (result, _) = tokio::time::timeout(Duration::from_secs(5), turn)
        .await
        .unwrap();
    assert_eq!(result.unwrap().content, "Hello");
}

#[tokio::test]
async fn reports_an_unreachable_gateway() {
    let mut profile = profile(&MockServer::unreachable().await);
    profile.base_url.push_str("?sig=secret-in-the-url");
    let error = chat(&provider_with_key(profile, Some(KEY)), request("gpt-4.1"))
        .await
        .0
        .unwrap_err();
    assert!(
        matches!(&error, LlmError::Network(m) if m.contains("could not connect")),
        "{error}"
    );
    assert!(!error.to_string().contains("secret-in-the-url"), "{error}");
}

#[tokio::test]
async fn reports_a_stalled_gateway_as_a_timeout() {
    let server = MockServer::start([Reply::silent()]).await;
    let mut provider = provider(&server);
    let idle = Duration::from_millis(50);
    provider.http.client = reqwest::Client::builder()
        .read_timeout(idle)
        .build()
        .unwrap();
    let error = chat(&provider, request("gpt-4.1")).await.0.unwrap_err();
    assert!(
        matches!(&error, LlmError::Timeout(m) if m.contains("timed out")
            && m.contains("idle_timeout_secs")),
        "{error}"
    );
    assert_eq!(
        server.received().len(),
        1,
        "a timed-out request is not sent twice"
    );
}

#[tokio::test]
async fn attaches_credentials_as_the_profile_asks() {
    type Tweak = fn(&mut ModelProfile);
    type Headers<'a> = &'a [(&'a str, Option<&'a str>)];
    // Joined here, so that the source holds nothing a secret scanner takes for a token.
    let spaced = ["  spaced-key", "0123456789\n"].join("-");
    let bearer = ["Bearer", spaced.trim()].join(" ");
    let cases: [(Tweak, Option<&str>, Headers); 6] = [
        (
            |_| {},
            Some(spaced.as_str()),
            &[("authorization", Some(bearer.as_str()))],
        ),
        (
            |p| p.auth_type = AuthType::ApiKeyHeader,
            Some(KEY),
            &[("api-key", Some(KEY)), ("authorization", None)],
        ),
        (
            |p| {
                p.auth_type = AuthType::CustomHeader;
                p.auth_header_name = Some("X-Gateway-Token".into());
                p.extra_headers.insert("X-Team".into(), "platform".into());
            },
            Some(KEY),
            &[
                ("x-gateway-token", Some(KEY)),
                ("x-team", Some("platform")),
                ("authorization", None),
            ],
        ),
        (
            |p| p.auth_type = AuthType::None,
            Some(KEY),
            &[("authorization", None)],
        ),
        (
            |p| p.auth_type = AuthType::None,
            None,
            &[("authorization", None)],
        ),
        (
            |p| p.provider = ProviderKind::Ollama,
            None,
            &[("authorization", None)],
        ),
    ];
    for (tweak, key, expected) in cases {
        let server = MockServer::start([greeting()]).await;
        let mut profile = profile(&server.url);
        tweak(&mut profile);
        chat(&provider_with_key(profile, key), request("m"))
            .await
            .0
            .unwrap();
        let headers = &server.received()[0].headers;
        for (name, value) in expected {
            assert_eq!(headers.get(*name).map(String::as_str), *value, "{name}");
        }
    }
}

#[tokio::test]
async fn asks_for_a_key_before_sending_anything() {
    let server = MockServer::start([greeting()]).await;
    let provider = provider_with_key(profile(&server.url), None);
    let error = chat(&provider, request("gpt-4.1")).await.0.unwrap_err();
    assert!(matches!(error, LlmError::MissingApiKey));
    assert!(server.received().is_empty());
}

#[test]
fn builds_the_chat_url_for_every_kind_of_base_url() {
    use ProviderKind::{AzureOpenAi as Azure, OpenAiCompatible as Compatible};
    let azure = "https://res.openai.azure.com";
    let cases: [(ProviderKind, &str, Option<&str>, &str); 12] = [
        (Compatible, "https://gw.example/v1", None, "https://gw.example/v1/chat/completions"),
        (Compatible, "https://gw.example/v1/", None, "https://gw.example/v1/chat/completions"),
        (Compatible, "https://gw.example/v1/chat/completions", None, "https://gw.example/v1/chat/completions"),
        (Compatible, "http://localhost:11434/v1", None, "http://localhost:11434/v1/chat/completions"),
        (Compatible, "https://gw.example/v1", Some("2025-01-01"), "https://gw.example/v1/chat/completions?api-version=2025-01-01"),
        (Compatible, "https://gw.example/v1?tenant=a", None, "https://gw.example/v1/chat/completions?tenant=a"),
        (Azure, azure, None, "https://res.openai.azure.com/openai/deployments/gpt-4.1/chat/completions?api-version=2024-10-21"),
        (Azure, "https://res.openai.azure.com/openai/", Some("2025-01-01"), "https://res.openai.azure.com/openai/deployments/gpt-4.1/chat/completions?api-version=2025-01-01"),
        (Azure, "https://res.openai.azure.com/openai/deployments/prod", None, "https://res.openai.azure.com/openai/deployments/prod/chat/completions?api-version=2024-10-21"),
        (
            Azure,
            "https://res.openai.azure.com/openai/deployments/prod/chat/completions?api-version=2024-06-01",
            Some("2025-01-01"),
            "https://res.openai.azure.com/openai/deployments/prod/chat/completions?api-version=2024-06-01",
        ),
        (Azure, "https://res.openai.azure.com/openai/v1", None, "https://res.openai.azure.com/openai/v1/chat/completions"),
        (Azure, "https://res.openai.azure.com/openai/v1", Some(" "), "https://res.openai.azure.com/openai/v1/chat/completions"),
    ];
    for (kind, base_url, api_version, expected) in cases {
        let profile = ModelProfile {
            provider: kind,
            base_url: base_url.to_owned(),
            api_version: api_version.map(str::to_owned),
            ..ModelProfile::default()
        };
        let provider = provider_with_key(profile, Some(KEY));
        assert_eq!(
            provider.chat_url("gpt-4.1").unwrap().as_str(),
            expected,
            "{base_url}"
        );
    }
}

#[tokio::test]
async fn lists_models() {
    let listed = json!([{ "id": "b-model", "owned_by": "acme" }, { "id": "a-model" }]);
    let cases = [
        (
            Reply::json(200, &json!({ "object": "list", "data": listed })),
            vec!["a-model", "b-model"],
        ),
        (rejection(404, "Not Found"), vec!["configured"]),
        (Reply::new(405, "text/plain", ""), vec!["configured"]),
    ];
    for (reply, expected) in cases {
        let server = MockServer::start([reply.clone(), reply]).await;
        let mut profile = profile(&server.url);
        profile.available_models = vec!["configured".into()];
        let provider = provider_with_key(profile, Some(KEY));
        let models = provider.list_models().await.unwrap();
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, expected);
        let has_list = expected != ["configured"];
        let sent = &server.received()[0];
        assert_eq!(
            (sent.method.as_str(), sent.target.as_str()),
            ("GET", "/v1/models")
        );
        assert_eq!(sent.headers["authorization"], format!("Bearer {KEY}"));
        let own = provider.served_models().await.unwrap();
        assert_eq!(own.is_some(), has_list, "a list of the endpoint's own");
    }
}

#[tokio::test]
async fn surfaces_listing_failures_that_are_not_a_missing_endpoint() {
    let server = MockServer::start([rejection(401, "bad key")]).await;
    let error = provider(&server).list_models().await.unwrap_err();
    assert!(matches!(error, LlmError::Unauthorized(401)));
}

#[tokio::test]
async fn lists_configured_deployments_for_azure_without_a_request() {
    let server = MockServer::start([]).await;
    let profile = ModelProfile {
        provider: ProviderKind::AzureOpenAi,
        available_models: vec!["prod-gpt".into()],
        ..profile(&server.url)
    };
    let provider = provider_with_key(profile, Some(KEY));
    assert_eq!(provider.served_models().await.unwrap(), None);
    let models = provider.list_models().await.unwrap();
    assert_eq!(
        models,
        [ModelInfo {
            id: "prod-gpt".into(),
            ..ModelInfo::default()
        }]
    );
    assert!(server.received().is_empty());
}
