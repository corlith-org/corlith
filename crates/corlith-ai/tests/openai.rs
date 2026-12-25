//! `OpenAiCompatibleProvider` against a local mock chat-completions server, including the
//! prompted tool-calling fallback driven through the plugin assistant. No real API is
//! called.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use corlith_ai::testing::{minimal_plugin_files, placeholder_config};
use corlith_ai::{
    CheckedRequest, CompletionRequest, ContentBlock, DraftProgress, Message, ModelGateway,
    ModelProvider, OpenAiCompatibleProvider, PluginAssistant, PluginBrief, StopReason, StreamEvent,
    ToolDefinition, provider_from_settings,
};
use corlith_core::Error;
use corlith_core::settings::{AiProvider, AiSettings, AiToolCalling, DataClass, ModelUser};
use serde_json::{Value, json};
use support::{MockApi, Reply, fast_retries, reply, sse};

const KEY: &str = "sk-local-0123456789-secret";

fn settings(api: &MockApi, key: Option<&str>) -> AiSettings {
    AiSettings {
        provider: AiProvider::OpenaiCompatible,
        base_url: Some(format!("{}/v1", api.base_url)),
        model: Some("qwen3-coder".into()),
        api_key: key.map(Into::into),
        ..AiSettings::default()
    }
}

fn provider(api: &MockApi) -> OpenAiCompatibleProvider {
    OpenAiCompatibleProvider::new(&settings(api, Some(KEY)))
        .expect("configured")
        .with_retry_policy(fast_retries(2))
}

fn request() -> CheckedRequest {
    CheckedRequest::testing(CompletionRequest {
        system: "You write plugins.".into(),
        messages: vec![Message::user(vec![ContentBlock::text("Make a counter.")])],
        tools: vec![ToolDefinition {
            name: "submit".into(),
            description: "Submit files".into(),
            input_schema: json!({"type": "object", "properties": {"n": {"type": "integer"}}}),
        }],
        max_tokens: 512,
        data: corlith_ai::SiteData::nothing(),
    })
}

fn completion(message: Value, finish: &str) -> Reply {
    reply(
        200,
        json!({
            "id": "chatcmpl-1",
            "object": "chat.completion",
            "model": "qwen3-coder",
            "choices": [{"index": 0, "message": message, "finish_reason": finish}],
            "usage": {"prompt_tokens": 11, "completion_tokens": 22, "total_tokens": 33}
        })
        .to_string(),
    )
}

fn assert_no_secret(text: &str) {
    assert!(!text.contains(KEY), "the API key leaked: {text}");
}

#[tokio::test]
async fn sends_the_chat_completions_request_and_parses_tool_calls() {
    let api = MockApi::start(vec![completion(
        json!({"role": "assistant", "content": null, "tool_calls": [
            {"id": "call_1", "type": "function", "function": {"name": "submit", "arguments": "{\"n\": 4}"}}
        ]}),
        "tool_calls",
    )])
    .await;
    let reply = provider(&api).complete(request()).await.expect("ok");
    assert_eq!(reply.stop_reason, StopReason::ToolUse);
    assert_eq!(reply.model, "qwen3-coder");
    assert_eq!(reply.usage.input_tokens, 11);
    assert_eq!(reply.usage.output_tokens, 22);
    assert_eq!(
        reply.tool_uses().next().expect("call"),
        ("call_1", "submit", &json!({"n": 4}))
    );
    api.first(|seen| {
        assert_eq!(seen.path, "/v1/chat/completions");
        let auth = seen
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok());
        assert_eq!(auth, Some(format!("Bearer {KEY}").as_str()));
        assert_eq!(
            seen.body,
            json!({
                "model": "qwen3-coder",
                "max_tokens": 512,
                "messages": [
                    {"role": "system", "content": "You write plugins."},
                    {"role": "user", "content": "Make a counter."}
                ],
                "tools": [{"type": "function", "function": {
                    "name": "submit",
                    "description": "Submit files",
                    "parameters": {"type": "object", "properties": {"n": {"type": "integer"}}}
                }}]
            })
        );
    });
}

#[tokio::test]
async fn local_servers_need_no_key_and_the_factory_builds_the_provider() {
    let api = MockApi::start(vec![completion(json!({"content": "hi"}), "stop")]).await;
    let provider = provider_from_settings(&settings(&api, None)).expect("configured");
    let reply = provider.complete(request()).await.expect("ok");
    assert_eq!(reply.text(), "hi");
    assert_eq!(reply.stop_reason, StopReason::EndTurn);
    api.first(|seen| assert!(seen.headers.get("authorization").is_none()));
}

#[tokio::test]
async fn errors_map_without_leaking_the_key() {
    let cases = [
        (
            401,
            json!({"error": {"message": format!("bad key {KEY}"), "type": "invalid_request_error", "code": "invalid_api_key"}}),
            "config",
        ),
        (404, json!({"error": "model 'x' not found"}), "config"),
        (
            422,
            json!({"error": "Input validation error", "error_type": "validation"}),
            "internal",
        ),
        (
            429,
            json!({"error": {"message": "slow", "type": null, "code": "429"}}),
            "internal",
        ),
        (
            503,
            json!({"error": {"code": 503, "message": "Loading model", "type": "unavailable_error"}}),
            "internal",
        ),
    ];
    for (status, body, code) in cases {
        let api = MockApi::start(vec![reply(status, body.to_string())]).await;
        let error = provider(&api)
            .with_retry_policy(fast_retries(0))
            .complete(request())
            .await
            .expect_err("fails");
        assert_eq!(error.code(), code, "{status}: {error}");
        assert_no_secret(&error.to_string());
        assert_no_secret(&format!("{error:?}"));
    }
    let api = MockApi::start(vec![reply(200, "<html>")]).await;
    assert!(provider(&api).complete(request()).await.is_err());
}

#[tokio::test]
async fn a_server_without_tool_support_points_at_prompted_mode() {
    let api = MockApi::start(vec![reply(
        400,
        json!({"error": {"message": "registry.ollama.ai/library/gemma3:1b does not support tools", "type": "invalid_request_error", "param": null, "code": null}}).to_string(),
    )])
    .await;
    let error = provider(&api).complete(request()).await.expect_err("400");
    assert!(matches!(error, Error::Config(_)));
    assert!(
        error.to_string().contains("ai.tool_calling = \"prompted\""),
        "{error}"
    );
    assert_eq!(api.requests(), 1, "not retried");
}

#[tokio::test]
async fn retries_with_retry_after_ms_then_succeeds() {
    let busy = reply(503, json!({"error": {"message": "busy"}}).to_string())
        .header("retry-after-ms", "300");
    let api = MockApi::start(vec![busy, completion(json!({"content": "ok"}), "stop")]).await;
    let started = Instant::now();
    let reply = provider(&api).complete(request()).await.expect("recovers");
    assert_eq!(reply.text(), "ok");
    assert!(
        started.elapsed() >= Duration::from_millis(280),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(api.requests(), 2);
}

#[tokio::test]
async fn streams_text_and_tool_calls() {
    let chunk = |delta: Value, finish: Value| {
        ("", json!({"id": "c", "object": "chat.completion.chunk", "model": "qwen3-coder", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}).to_string())
    };
    let api = MockApi::start(vec![sse(&[
        chunk(json!({"role": "assistant", "content": "Wri"}), Value::Null),
        chunk(json!({"content": "ting."}), Value::Null),
        chunk(json!({"tool_calls": [{"index": 0, "id": "call_7", "type": "function", "function": {"name": "submit", "arguments": "{\"n\""}}]}), Value::Null),
        chunk(json!({"tool_calls": [{"index": 0, "function": {"arguments": ":8}"}}]}), Value::Null),
        chunk(json!({}), json!("tool_calls")),
        ("", json!({"choices": [], "usage": {"prompt_tokens": 5, "completion_tokens": 6}}).to_string()),
        ("", "[DONE]".to_owned()),
    ])])
    .await;
    let mut seen = Vec::new();
    let streamed = provider(&api)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect("streamed");
    assert_eq!(streamed.text(), "Writing.");
    assert_eq!(streamed.usage.output_tokens, 6);
    assert_eq!(
        streamed.tool_uses().next().expect("call"),
        ("call_7", "submit", &json!({"n": 8}))
    );
    assert_eq!(
        seen,
        [
            StreamEvent::Text("Wri".into()),
            StreamEvent::Text("ting.".into()),
            StreamEvent::ToolCallStarted {
                name: "submit".into()
            },
        ]
    );
    api.first(|seen| {
        assert_eq!(seen.body["stream"], true);
        assert_eq!(seen.body["stream_options"], json!({"include_usage": true}));
    });

    // Errors before the stream starts, a JSON answer to a streamed request, and a stream
    // that ends early.
    let api = MockApi::start(vec![
        reply(500, "{}"),
        completion(json!({"content": "whole"}), "stop").header("content-type", "application/json"),
    ])
    .await;
    let mut seen = Vec::new();
    let whole = provider(&api)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect("json fallback");
    assert_eq!(whole.text(), "whole");
    assert_eq!(seen, [StreamEvent::Text("whole".into())]);

    let api = MockApi::start(vec![sse(&[chunk(json!({"content": "par"}), Value::Null)])]).await;
    let error = provider(&api)
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("incomplete");
    assert!(error.to_string().contains("ended before"), "{error}");
    assert_eq!(api.requests(), 1, "text was shown; not retried");
}

fn draft_input() -> Value {
    json!({
        "summary": "Counts saves.",
        "files": minimal_plugin_files("counter")
            .into_iter()
            .map(|(path, contents)| json!({"path": path, "contents": contents}))
            .collect::<Vec<_>>(),
        "delete": [],
        "capabilities": [{"capability": "log", "reason": "Logs each save."}],
        "dependencies": []
    })
}

#[tokio::test]
async fn prompted_mode_repairs_bad_json_through_the_assistant() {
    let broken = "I'll submit now.\n<tool_call name=\"submit_plugin_draft\">\n{\"summary\": \"x\", \"files\": [\n</tool_call>";
    let good = format!(
        "Fixed.\n<tool_call name=\"submit_plugin_draft\">\n{}\n</tool_call>",
        draft_input()
    );
    let api = MockApi::start(vec![
        completion(json!({"content": broken}), "stop"),
        completion(json!({"content": good}), "stop"),
    ])
    .await;
    let mut local = settings(&api, None);
    local.tool_calling = AiToolCalling::Prompted;
    let provider = provider_from_settings(&local).expect("configured");
    let assistant = PluginAssistant::new(ModelGateway::testing(provider), placeholder_config());
    let mut progress = Vec::new();
    let draft = assistant
        .draft_with_progress(
            PluginBrief {
                instructions: "Count saved articles.".into(),
                existing: None,
                plugin_id: Some("counter".into()),
            },
            &mut |event| progress.push(event),
        )
        .await
        .expect("repaired");
    assert_eq!(draft.rounds, 2);
    assert_eq!(draft.capability_names(), ["log"]);
    assert!(progress.contains(&DraftProgress::RoundStarted { round: 2 }));
    assert!(progress.contains(&DraftProgress::Rejected {
        round: 1,
        problems: 1
    }));
    assert!(
        progress.contains(&DraftProgress::Text("I'll submit now.".into())),
        "{progress:?}"
    );

    api.first(|seen| {
        assert!(
            seen.body.get("tools").is_none(),
            "no native tools in prompted mode"
        );
        let system = seen.body["messages"][0]["content"]
            .as_str()
            .expect("system");
        assert!(system.contains("### submit_plugin_draft"));
    });
    api.nth(1, |seen| {
        let messages = seen.body["messages"].as_array().expect("messages");
        let replayed = messages[2]["content"].as_str().expect("assistant text");
        assert!(
            replayed.contains("<tool_call name=\"submit_plugin_draft\">"),
            "{replayed}"
        );
        let feedback = messages[3]["content"].as_str().expect("tool result");
        assert!(feedback.contains("status=\"error\""), "{feedback}");
        assert!(feedback.contains("not valid JSON"), "{feedback}");
    });
}

#[tokio::test]
async fn native_mode_validates_inputs_the_server_did_not() {
    // A server that does not enforce schemas returns an input missing required fields.
    let loose = json!({"tool_calls": [{"id": "c1", "type": "function", "function": {"name": "submit_plugin_draft", "arguments": "{\"summary\": \"s\"}"}}]});
    let fixed = json!({"tool_calls": [{"id": "c2", "type": "function", "function": {"name": "submit_plugin_draft", "arguments": draft_input().to_string()}}]});
    let api = MockApi::start(vec![
        completion(loose, "tool_calls"),
        completion(fixed, "tool_calls"),
    ])
    .await;
    let assistant = PluginAssistant::new(
        ModelGateway::testing(Arc::new(provider(&api))),
        placeholder_config(),
    );
    let draft = assistant
        .draft(PluginBrief {
            instructions: "Count saves.".into(),
            existing: None,
            plugin_id: None,
        })
        .await
        .expect("repaired");
    assert_eq!(draft.rounds, 2);
    api.nth(1, |seen| {
        let messages = seen.body["messages"].as_array().expect("messages");
        let tool = messages
            .iter()
            .find(|m| m["role"] == "tool")
            .expect("tool message");
        let content = tool["content"].as_str().expect("content");
        assert!(
            content.contains("missing required field \\\"files\\\"")
                || content.contains("missing required field \"files\""),
            "{content}"
        );
        assert_eq!(tool["tool_call_id"], "c1");
    });
}

/// `ai` with the providers `first` and `second`, both without a list of their own; the site
/// assistant asks `first`, the plugin assistant `second`.
fn two(first: &MockApi, second: &MockApi) -> AiSettings {
    let named = |api: &MockApi| {
        serde_json::from_value(json!({
            "provider": "openai_compatible",
            "base_url": format!("{}/v1", api.base_url),
            "model": "m",
            "api_key": KEY,
            "max_retries": 0,
        }))
        .expect("a provider")
    };
    AiSettings {
        providers: [
            ("first".to_owned(), named(first)),
            ("second".to_owned(), named(second)),
        ]
        .into(),
        site_assistant_provider: Some("first".into()),
        plugin_assistant_provider: Some("second".into()),
        ..AiSettings::default()
    }
}

fn way(settings: &AiSettings, user: ModelUser) -> ModelGateway {
    ModelGateway::open(settings, user, None, Arc::new(corlith_ai::Unmetered))
        .expect("described")
        .expect("configured")
}

/// Each assistant reaches its own provider. When that one fails, or repeats the key it was sent, the
/// other is not asked, and the error names the section of the one that failed and no key.
#[tokio::test]
async fn a_failing_provider_is_not_replaced_by_another() {
    let echo =
        json!({ "error": { "type": KEY, "message": format!("not the key {KEY}") } }).to_string();
    let first = MockApi::start(vec![
        completion(json!({"role": "assistant", "content": "Hello."}), "stop"),
        reply(500, echo.clone()),
        reply(401, echo),
    ])
    .await;
    let second = MockApi::start(vec![]).await;
    let mut settings = two(&first, &second);
    // One of `[ai]` itself that could answer, and may be sent everything.
    settings.api_key = Some("k".into());
    settings.base_url = Some(second.base_url.clone());
    settings.data.outside = DataClass::ALL.to_vec();
    let gateway = way(&settings, ModelUser::SiteAssistant);
    let ask = || gateway.complete(request().into_inner());
    assert_eq!(ask().await.expect("answered").text(), "Hello.");
    ask().await.expect_err("failed");
    let error = ask().await.expect_err("refused").to_string();
    assert!(error.contains("ai.providers.first.api_key"), "{error}");
    assert!(!error.contains(KEY), "{error}");
    assert!(!format!("{gateway:?}").contains(KEY));
    assert_eq!((first.requests(), second.requests()), (3, 0));

    way(&settings, ModelUser::PluginAssistant)
        .complete(request().into_inner())
        .await
        .expect_err("nothing scripted");
    assert_eq!((first.requests(), second.requests()), (3, 1));
}
