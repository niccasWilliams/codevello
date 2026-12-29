//! What endpoints say about their models, and the connection test.

use super::*;
use crate::check::{check, ToolCheck};
use codevello_core::{Effort, ImageInput};

/// A provider for a server at `url`, whose paths start at `/v1`.
async fn window(
    kind: ProviderKind,
    model: &str,
    replies: Vec<Reply>,
) -> (ContextWindow, Vec<String>) {
    let server = MockServer::start(replies).await;
    let profile = ModelProfile {
        provider: kind,
        ..profile(&server.url)
    };
    let provider = provider_with_key(profile, Some(KEY));
    provider.look_up(model).await;
    let asked = server.received().into_iter().map(|sent| sent.target);
    (provider.facts(model).window, asked.collect())
}

#[tokio::test]
async fn reads_the_context_window_from_where_each_server_states_it() {
    use ProviderKind::{Ollama, OpenAiCompatible as Compatible};
    let json = |body: Value| Reply::json(200, &body);
    let list = |card: Value| json(json!({ "data": [card] }));
    let bare = || list(json!({ "id": "m" }));
    let no = || Reply::new(404, "text/plain", "");
    // (kind, replies in order, tokens, last path asked)
    let cases = [
        (
            Compatible,
            vec![list(json!({ "id": "m", "max_model_len": 32_768 }))],
            Some(32_768),
            "/v1/models",
        ),
        (
            Compatible,
            vec![list(
                json!({ "id": "m", "context_length": 200_000, "top_provider": { "context_length": 131_072 } }),
            )],
            Some(131_072),
            "/v1/models",
        ),
        (
            Compatible,
            vec![
                bare(),
                list(json!({ "model_name": "m", "model_info": { "max_input_tokens": 65_536 } })),
            ],
            Some(65_536),
            "/v1/model/info",
        ),
        (
            Compatible,
            vec![
                bare(),
                no(),
                list(
                    json!({ "id": "m", "max_context_length": 131_072, "loaded_context_length": 8_192 }),
                ),
            ],
            Some(8_192),
            "/api/v0/models",
        ),
        (
            Ollama,
            vec![
                json(json!({ "models": [{ "name": "m:latest", "context_length": 4_096 }] })),
                json(json!({ "parameters": "num_ctx 16384" })),
            ],
            Some(4_096),
            "/api/show",
        ),
        (
            Ollama,
            vec![
                json(json!({ "models": [] })),
                json(
                    json!({ "parameters": "stop \"x\"\nnum_ctx    16384", "model_info": { "llama.context_length": 131_072 } }),
                ),
            ],
            Some(16_384),
            "/api/show",
        ),
        // The most it was trained for is not what it runs with.
        (
            Ollama,
            vec![
                json(json!({ "models": [] })),
                json(json!({ "model_info": { "llama.context_length": 131_072 } })),
            ],
            None,
            "/api/show",
        ),
        (
            Compatible,
            vec![no(), no(), no(), no(), no()],
            None,
            "/api/show",
        ),
    ];
    for (kind, replies, tokens, path) in cases {
        let (window, asked) = window(kind, "m", replies).await;
        assert_eq!(window.tokens, tokens, "{path}");
        let source = tokens.map_or(WindowSource::Unknown, |_| WindowSource::Server);
        assert_eq!(window.source, source);
        assert_eq!(asked.last().map(String::as_str), Some(path));
    }
}

#[tokio::test]
async fn an_endpoint_is_believed_over_the_name_of_a_model() {
    let listed = json!({ "data": [{ "id": "gpt-4.1", "max_model_len": 10_000 }] });
    let (window, _) = window(
        ProviderKind::OpenAiCompatible,
        "gpt-4.1",
        vec![Reply::json(200, &listed)],
    )
    .await;
    assert_eq!(
        (window.tokens, window.source),
        (Some(10_000), WindowSource::Server)
    );
}

#[tokio::test]
async fn a_limit_named_in_a_refusal_is_remembered_across_providers() {
    let refusal = "This model's maximum context length is 8192 tokens. However, your messages \
                   resulted in 9000 tokens.";
    let server = MockServer::start([rejection(400, refusal)]).await;
    let memory = ModelMemory::default();
    let with = |memory: &ModelMemory| {
        let (key, memory) = (Some(KEY.to_owned()), memory.clone());
        let profile = profile(&server.url);
        OpenAiCompatibleProvider::with_memory(profile, key, SecretRedactor::new(), memory).unwrap()
    };
    chat(&with(&memory), request("m")).await.0.unwrap_err();
    assert_eq!(with(&memory).facts("m").window.tokens, Some(8_192));
    assert_eq!(with(&ModelMemory::default()).facts("m").window.tokens, None);
}

#[tokio::test]
async fn a_listing_carries_what_is_known_about_each_model() {
    let listed = json!({ "data": [
        { "id": "vendor/new", "context_length": 256_000, "supported_parameters": ["tools"],
          "reasoning": { "supported_efforts": ["high", "medium", "turbo"] } },
        { "id": "gpt-5", "owned_by": "openai" },
        { "id": "unheard-of", "supported_parameters": [] },
    ] });
    let server = MockServer::start([Reply::json(200, &listed)]).await;
    let models = provider(&server).list_models().await.unwrap();
    let [gpt, unknown, new] = &models[..] else {
        panic!("{models:?}")
    };
    assert_eq!((gpt.context_window, gpt.efforts.len()), (Some(400_000), 4));
    assert_eq!((unknown.context_window, unknown.tools), (None, Some(false)));
    assert_eq!((new.context_window, new.tools), (Some(256_000), Some(true)));
    assert_eq!(new.efforts, [Effort::Medium, Effort::High]);
}

type Verdict = fn(&crate::check::CheckReport) -> bool;

#[tokio::test]
async fn the_connection_test_tells_answers_and_tool_calls_apart() {
    let call = delta(
        json!({ "tool_calls": [{ "index": 0, "id": "c", "function": { "name": "report_ready", "arguments": "{\"status\":\"ok\"}" } }] }),
    );
    let called = || stream(std::slice::from_ref(&call));
    let no_tools = || {
        rejection(
            400,
            "\"auto\" tool choice requires --enable-auto-tool-choice",
        )
    };
    let listing = || Reply::json(200, &json!({ "data": [{ "id": "m", "max_model_len": 9 }] }));
    let cases: Vec<(Vec<Reply>, Verdict)> = vec![
        (vec![called()], |r| r.answer.is_ok() && r.tools.works()),
        (vec![greeting()], |r| {
            r.answer.is_ok() && matches!(r.tools, ToolCheck::Unused)
        }),
        (vec![no_tools(), greeting()], |r| {
            r.answer.is_ok() && matches!(r.tools, ToolCheck::Refused(_))
        }),
        (vec![rejection(401, "bad key"), greeting()], |r| {
            matches!(r.answer, Err(LlmError::Unauthorized(401)))
        }),
        (
            vec![rejection(404, "no such model"), rejection(404, "no")],
            |r| {
                r.answer
                    .as_ref()
                    .is_err_and(|e| e.to_string().contains("no such model"))
            },
        ),
    ];
    for (replies, expected) in cases {
        let server = MockServer::start(std::iter::once(listing()).chain(replies)).await;
        let report = check(&provider(&server), "m", None).await;
        assert!(expected(&report), "{report:?}");
        assert_eq!(report.facts.window.tokens, Some(9));
        assert_eq!(
            server.received()[1].body["tools"][0]["function"]["name"],
            "report_ready"
        );
    }
}

#[tokio::test]
async fn servers_say_in_their_own_ways_whether_a_model_sees_images() {
    use ProviderKind::{Ollama, OpenAiCompatible as Compatible};
    let json = |body: Value| Reply::json(200, &body);
    let list = |card: Value| json(json!({ "data": [card] }));
    let no = || Reply::new(404, "text/plain", "");
    let loaded = json!({ "models": [{ "name": "m", "context_length": 4_096 }] });
    let cases = [
        (
            Compatible,
            vec![list(
                json!({ "id": "m", "context_length": 9, "architecture": { "input_modalities": ["text", "image"] } }),
            )],
            Some(true),
        ),
        (
            Compatible,
            vec![
                list(json!({ "id": "m" })),
                list(
                    json!({ "model_name": "m", "model_info": { "max_input_tokens": 9, "supports_vision": false } }),
                ),
            ],
            Some(false),
        ),
        (
            Compatible,
            vec![
                no(),
                no(),
                list(json!({ "id": "m", "type": "vlm", "max_context_length": 9 })),
            ],
            Some(true),
        ),
        (
            Ollama,
            vec![
                json(loaded),
                json(json!({ "capabilities": ["completion", "vision"] })),
            ],
            Some(true),
        ),
        (
            Compatible,
            vec![list(json!({ "id": "m", "max_model_len": 9 }))],
            None,
        ),
    ];
    for (provider, replies, images) in cases {
        let server = MockServer::start(replies).await;
        let mut profile = ModelProfile {
            provider,
            ..profile(&server.url)
        };
        let asked = provider_with_key(profile.clone(), Some(KEY));
        asked.look_up("m").await;
        assert_eq!(asked.facts("m").images, images);
        profile.images = ImageInput::No;
        let told = provider_with_key(profile, Some(KEY));
        assert_eq!(told.facts("m").images, Some(false), "the setting decides");
    }
}
