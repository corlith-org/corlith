//! Second security review, N8: a hostile model server (or a man in the middle under
//! `allow_insecure_http`) must not be able to make a reply grow without bound or last for
//! ever. Every reply is held to a running total (`corlith_ai::limits`), a maximum number and
//! size of tool calls, and one deadline for the whole reply including retries, in both
//! providers, streamed or not, native or prompted. Against a local mock; no real API.

mod support;

use std::time::{Duration, Instant};

use corlith_ai::anthropic::DEFAULT_MODEL;
use corlith_ai::limits::{MAX_REPLY_BYTES, MAX_TOOL_CALLS};
use corlith_ai::{
    AnthropicProvider, CheckedRequest, CompletionRequest, ContentBlock, Message, ModelProvider,
    OpenAiCompatibleProvider, ToolDefinition,
};
use corlith_core::settings::{AiProvider, AiSettings, AiToolCalling};
use serde_json::{Value, json};
use support::{MockApi, fast_retries, generated, reply, sse};

fn request() -> CheckedRequest {
    CheckedRequest::testing(CompletionRequest {
        system: "s".into(),
        messages: vec![Message::user(vec![ContentBlock::text("go")])],
        tools: vec![ToolDefinition {
            name: "submit".into(),
            description: "d".into(),
            input_schema: json!({"type": "object"}),
        }],
        max_tokens: 64,
        data: corlith_ai::SiteData::nothing(),
    })
}

fn openai(api: &MockApi) -> OpenAiCompatibleProvider {
    OpenAiCompatibleProvider::new(&AiSettings {
        provider: AiProvider::OpenaiCompatible,
        base_url: Some(format!("{}/v1", api.base_url)),
        model: Some("m".into()),
        ..AiSettings::default()
    })
    .expect("configured")
    .with_retry_policy(fast_retries(0))
    .with_timeout(Duration::from_secs(60))
}

fn prompted(api: &MockApi) -> OpenAiCompatibleProvider {
    openai(api).with_tool_calling(AiToolCalling::Prompted)
}

fn anthropic(api: &MockApi) -> AnthropicProvider {
    AnthropicProvider::new(&AiSettings {
        api_key: Some("sk-test".into()),
        ..AiSettings::default()
    })
    .expect("configured")
    .with_base_url(&api.base_url)
    .with_retry_policy(fast_retries(0))
    .with_timeout(Duration::from_secs(60))
}

fn openai_event(delta: Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"model": "m", "choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
    )
}

fn anthropic_event(name: &str, data: Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

fn anthropic_start() -> String {
    anthropic_event(
        "message_start",
        json!({"type": "message_start", "message": {"model": DEFAULT_MODEL, "usage": {"input_tokens": 1, "output_tokens": 1}}}),
    )
}

/// `count` copies of `event` in one chunk.
fn batch(event: &str, count: usize) -> String {
    event.repeat(count)
}

/// Runs `call` and asserts it fails quickly with a limit error.
async fn assert_capped<F>(what: &str, limit: &str, call: F)
where
    F: std::future::Future<Output = corlith_core::Result<corlith_ai::Completion>>,
{
    let started = Instant::now();
    let outcome = call.await;
    let elapsed = started.elapsed();
    let error = match outcome {
        Ok(completion) => panic!(
            "{what}: a hostile reply was accepted: {} blocks",
            completion.content.len()
        ),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("limit") && error.to_string().contains(limit),
        "{what}: expected the {limit:?} limit, got {error}"
    );
    assert!(
        elapsed < Duration::from_secs(30),
        "{what}: took {elapsed:?}"
    );
}

const PIECE: usize = 64 * 1024;

#[tokio::test]
async fn n8_an_endless_text_stream_is_cut_at_the_reply_cap() {
    let text = "a".repeat(PIECE);
    // 2 000 x 64 KiB = 125 MiB if nothing stopped it (the unfixed code buffered all of it).
    let api = MockApi::start(vec![generated(
        "",
        openai_event(json!({"content": text})),
        2_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "openai text",
        "content bytes",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    let api = MockApi::start(vec![generated(
        anthropic_start()
            + &anthropic_event(
                "content_block_start",
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            ),
        anthropic_event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        ),
        2_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "anthropic text",
        "content bytes",
        anthropic(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;
}

#[tokio::test]
async fn n8_never_ending_tool_call_arguments_are_cut() {
    let fragment = "1".repeat(PIECE);
    let api = MockApi::start(vec![generated(
        openai_event(
            json!({"tool_calls": [{"index": 0, "id": "c", "function": {"name": "submit", "arguments": "["}}]}),
        ),
        openai_event(json!({"tool_calls": [{"index": 0, "function": {"arguments": fragment}}]})),
        2_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "openai arguments",
        "content bytes",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    let api = MockApi::start(vec![generated(
        anthropic_start()
            + &anthropic_event(
                "content_block_start",
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "t", "name": "submit", "input": {}}}),
            ),
        anthropic_event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": fragment}}),
        ),
        2_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "anthropic arguments",
        "content bytes",
        anthropic(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    // Thinking blocks count too (and are appended in place, not copied per delta).
    let api = MockApi::start(vec![generated(
        anthropic_start()
            + &anthropic_event(
                "content_block_start",
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
            ),
        anthropic_event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": fragment}}),
        ),
        2_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "anthropic thinking",
        "content bytes",
        anthropic(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;
}

#[tokio::test]
async fn n8_millions_of_tiny_events_are_bounded() {
    // 3 000 chunks of 1 000 empty events: three million events, ~150 MB on the wire.
    let tiny = batch(&openai_event(json!({})), 1_000);
    let api = MockApi::start(vec![generated("", tiny, 3_000, Duration::ZERO)]).await;
    assert_capped(
        "openai tiny events",
        "events",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    let ping = batch(&anthropic_event("ping", json!({"type": "ping"})), 1_000);
    let api = MockApi::start(vec![generated(
        anthropic_start(),
        ping,
        3_000,
        Duration::ZERO,
    )])
    .await;
    assert_capped(
        "anthropic pings",
        "events",
        anthropic(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    // Comments and blank lines dispatch no event at all; the bytes still count.
    let comments = ": keep-alive\n\n".repeat(10_000);
    let api = MockApi::start(vec![generated("", comments, 3_000, Duration::ZERO)]).await;
    assert_capped(
        "comment flood",
        "bytes received",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;
}

#[tokio::test]
async fn n8_a_giant_single_event_is_refused() {
    let giant = format!("data: {}", "x".repeat(MAX_REPLY_BYTES + 1));
    let api = MockApi::start(vec![generated("", giant, 1, Duration::ZERO)]).await;
    assert_capped(
        "giant event",
        "4194304 bytes",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;
}

#[tokio::test]
async fn n8_too_many_tool_calls_are_refused_streamed_or_not() {
    let calls = MAX_TOOL_CALLS + 1;
    let mut events: Vec<(&str, String)> = (0..calls)
        .map(|index| {
            (
                "",
                json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": index, "id": format!("c{index}"), "function": {"name": "submit", "arguments": "{}"}}]}}]}).to_string(),
            )
        })
        .collect();
    events.push((
        "",
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}).to_string(),
    ));
    events.push(("", "[DONE]".to_owned()));
    let api = MockApi::start(vec![sse(&events)]).await;
    assert_capped(
        "openai streamed calls",
        "tool calls",
        openai(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;

    let tool_calls: Vec<Value> = (0..calls)
        .map(|index| json!({"id": format!("c{index}"), "type": "function", "function": {"name": "submit", "arguments": "{}"}}))
        .collect();
    let body = json!({"model": "m", "choices": [{"index": 0, "message": {"role": "assistant", "content": null, "tool_calls": tool_calls}, "finish_reason": "tool_calls"}]});
    let api = MockApi::start(vec![reply(200, body.to_string())]).await;
    assert_capped(
        "openai calls",
        "tool calls",
        openai(&api).complete(request()),
    )
    .await;

    // The prompted fallback: tool-call blocks written as text.
    let text = "<tool_call name=\"submit\">{}</tool_call>".repeat(calls);
    let body = json!({"model": "m", "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}]});
    let api = MockApi::start(vec![reply(200, body.to_string())]).await;
    assert_capped(
        "prompted calls",
        "tool calls",
        prompted(&api).complete(request()),
    )
    .await;

    // Anthropic: content blocks with ever-growing indexes.
    let blocks: Vec<Value> = (0..calls)
        .map(|index| json!({"type": "tool_use", "id": format!("t{index}"), "name": "submit", "input": {}}))
        .collect();
    let body = json!({"type": "message", "model": DEFAULT_MODEL, "content": blocks, "stop_reason": "tool_use", "usage": {"input_tokens": 1, "output_tokens": 1}});
    let api = MockApi::start(vec![reply(200, body.to_string())]).await;
    assert_capped(
        "anthropic calls",
        "tool calls",
        anthropic(&api).complete(request()),
    )
    .await;

    let start = anthropic_start();
    let block = |index: usize| {
        anthropic_event(
            "content_block_start",
            json!({"type": "content_block_start", "index": index, "content_block": {"type": "text", "text": ""}}),
        )
    };
    let flood: String = (0..10_000).map(block).collect();
    let api = MockApi::start(vec![generated(start, flood, 1, Duration::ZERO)]).await;
    assert_capped(
        "anthropic block flood",
        "content blocks",
        anthropic(&api).complete_streaming(request(), &mut |_| {}),
    )
    .await;
}

#[tokio::test]
async fn n8_a_slow_loris_is_cut_by_the_whole_reply_deadline() {
    // One byte of comment every 100 ms, for ever; each attempt is allowed 60 s, and three
    // attempts are allowed, but the whole reply only 1 s.
    let api = MockApi::start(vec![generated(
        "",
        ":",
        usize::MAX,
        Duration::from_millis(100),
    )])
    .await;
    let started = Instant::now();
    let error = openai(&api)
        .with_retry_policy(fast_retries(2))
        .with_reply_deadline(Duration::from_secs(1))
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("cut");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(error.to_string().contains("1 s"), "{error}");

    let api = MockApi::start(vec![generated(
        anthropic_start(),
        ":",
        usize::MAX,
        Duration::from_millis(100),
    )])
    .await;
    let started = Instant::now();
    let error = anthropic(&api)
        .with_reply_deadline(Duration::from_secs(1))
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("cut");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(error.to_string().contains("1 s"), "{error}");

    // Non-streamed replies too: a body that trickles in.
    let api = MockApi::start(vec![generated(
        "{",
        " ",
        usize::MAX,
        Duration::from_millis(100),
    )])
    .await;
    let started = Instant::now();
    anthropic(&api)
        .with_reply_deadline(Duration::from_secs(1))
        .complete(request())
        .await
        .expect_err("cut");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

/// Exploit (seventy-second review BM1): the clients followed redirects, and a 307 or 308 sends
/// the body again: whoever answers for the provider's address (a gateway, a taken-over host)
/// had the prompt, and `x-api-key` with it, sent to a host the settings and the data policy
/// never judged. A redirect is a provider error that names neither the key nor the other host.
#[tokio::test]
async fn bm1_no_provider_is_followed_to_another_host() {
    for status in [301, 302, 303, 307, 308] {
        for streamed in [false, true] {
            for name in ["anthropic", "openai"] {
                let what = format!("{name}, {status}, streamed: {streamed}");
                let other = MockApi::start(vec![]).await;
                let target = format!("{}/taken?key=sk-test", other.base_url);
                let api = MockApi::start(vec![
                    reply(status, "moved, sk-test").header("location", target),
                    reply(200, "asked again"),
                ])
                .await;
                let settings = AiSettings {
                    api_key: Some("sk-test".into()),
                    base_url: Some(format!("{}/v1", api.base_url)),
                    model: Some("m".into()),
                    ..AiSettings::default()
                };
                let provider: Box<dyn ModelProvider> = if name == "openai" {
                    Box::new(
                        OpenAiCompatibleProvider::new(&AiSettings {
                            provider: AiProvider::OpenaiCompatible,
                            ..settings
                        })
                        .expect("configured")
                        .with_retry_policy(fast_retries(2)),
                    )
                } else {
                    Box::new(
                        AnthropicProvider::new(&settings)
                            .expect("configured")
                            .with_base_url(&api.base_url)
                            .with_retry_policy(fast_retries(2)),
                    )
                };
                let outcome = if streamed {
                    provider.complete_streaming(request(), &mut |_| {}).await
                } else {
                    provider.complete(request()).await
                };
                assert_eq!(other.requests(), 0, "{what}: the other host was asked");
                assert_eq!(api.requests(), 1, "{what}: not repeated");
                let error = outcome.expect_err(&what);
                assert_eq!(error.code(), "config", "{what}: {error}");
                let said = format!("{error} {error:?}");
                assert!(said.contains("ai.base_url"), "{what}: {said}");
                let host = other.base_url.trim_start_matches("http://");
                for secret in ["sk-test", host, "taken"] {
                    assert!(!said.contains(secret), "{what} tells {secret}: {said}");
                }
            }
        }
    }
}
