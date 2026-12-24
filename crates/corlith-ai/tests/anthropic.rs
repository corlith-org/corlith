//! `AnthropicProvider` against a local mock of the Messages API. No real API is called.

mod support;

use std::time::{Duration, Instant, SystemTime};

use corlith_ai::anthropic::{API_VERSION, DEFAULT_MODEL, REFUSAL_FALLBACK_BETA};
use corlith_ai::{
    AnthropicProvider, CheckedRequest, CompletionRequest, ContentBlock, Message, ModelProvider,
    StopReason, StreamEvent, ToolDefinition,
};
use corlith_core::Error;
use corlith_core::settings::AiSettings;
use serde_json::{Value, json};
use support::{MockApi, Reply, fast_retries, reply, sse};

const KEY: &str = "sk-ant-test-0123456789-secret";

fn api_error(status: u16, kind: &str, message: &str) -> Reply {
    reply(
        status,
        json!({"type": "error", "error": {"type": kind, "message": message}, "request_id": "req_test"}).to_string(),
    )
}

fn success(content: Value, stop_reason: &str) -> Reply {
    reply(
        200,
        json!({
            "id": "msg_test",
            "type": "message",
            "role": "assistant",
            "model": DEFAULT_MODEL,
            "content": content,
            "stop_reason": stop_reason,
            "stop_details": null,
            "usage": {"input_tokens": 12, "output_tokens": 34}
        })
        .to_string(),
    )
}

trait AnthropicMock {
    fn provider(&self, model: Option<&str>) -> AnthropicProvider;
}

impl AnthropicMock for MockApi {
    fn provider(&self, model: Option<&str>) -> AnthropicProvider {
        AnthropicProvider::new(&AiSettings {
            api_key: Some(KEY.to_owned()),
            model: model.map(str::to_owned),
            ..AiSettings::default()
        })
        .expect("configured")
        .with_base_url(&self.base_url)
        .with_retry_policy(fast_retries(2))
    }
}

fn request() -> CheckedRequest {
    CheckedRequest::testing(CompletionRequest {
        system: "You write plugins.".into(),
        messages: vec![Message::user(vec![ContentBlock::text(
            "Make a counter plugin.",
        )])],
        tools: vec![ToolDefinition {
            name: "submit".into(),
            description: "Submit files".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["n"],
                "properties": {"n": {"type": "integer"}}
            }),
        }],
        max_tokens: 1024,
        data: corlith_ai::SiteData::nothing(),
    })
}

fn assert_no_secret(text: &str) {
    assert!(!text.contains(KEY), "the API key leaked: {text}");
}

#[tokio::test]
async fn sends_the_documented_request_and_parses_text() {
    let api = MockApi::start(vec![success(
        json!([{"type": "text", "text": "Hello"}]),
        "end_turn",
    )])
    .await;
    let completion = api.provider(None).complete(request()).await.expect("ok");
    assert_eq!(completion.text(), "Hello");
    assert_eq!(completion.stop_reason, StopReason::EndTurn);
    assert_eq!(completion.usage.input_tokens, 12);
    assert_eq!(completion.usage.output_tokens, 34);
    assert_eq!(completion.model, DEFAULT_MODEL);

    api.first(|seen| {
        assert_eq!(seen.path, "/v1/messages");
        let header = |name: &str| seen.headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        assert_eq!(header("x-api-key").as_deref(), Some(KEY));
        assert_eq!(header("anthropic-version").as_deref(), Some(API_VERSION));
        assert_eq!(header("content-type").as_deref(), Some("application/json"));
        assert_eq!(header("anthropic-beta").as_deref(), Some(REFUSAL_FALLBACK_BETA));
        assert_eq!(
            seen.body,
            json!({
                "model": "claude-opus-5-5",
                "max_tokens": 1024,
                "system": "You write plugins.",
                "messages": [{"role": "user", "content": [{"type": "text", "text": "Make a counter plugin."}]}],
                "tools": [{
                    "name": "submit",
                    "description": "Submit files",
                    "input_schema": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["n"],
                        "properties": {"n": {"type": "integer"}}
                    },
                    "strict": true
                }],
                "output_config": {"effort": "high"},
                "fallbacks": "default"
            })
        );
    });
    assert_eq!(API_VERSION, "2026-10-21");
}

#[tokio::test]
async fn other_models_get_no_fallback_beta() {
    let api = MockApi::start(vec![success(json!([]), "end_turn")]).await;
    let provider = api.provider(Some("claude-haiku-5-5")).with_effort(None);
    provider.complete(request()).await.expect("ok");
    api.first(|seen| {
        assert!(seen.headers.get("anthropic-beta").is_none());
        assert_eq!(seen.body["model"], "claude-haiku-5-5");
        assert!(seen.body.get("fallbacks").is_none());
        assert!(seen.body.get("output_config").is_none());
    });
}

#[tokio::test]
async fn parses_tool_use_and_keeps_thinking_blocks_verbatim() {
    let thinking = json!({"type": "thinking", "thinking": "", "signature": "sig-abc"});
    let api = MockApi::start(vec![success(
        json!([
            thinking,
            {"type": "text", "text": "Submitting."},
            {"type": "tool_use", "id": "toolu_1", "name": "submit", "input": {"n": 3}}
        ]),
        "tool_use",
    )])
    .await;
    let completion = api.provider(None).complete(request()).await.expect("ok");
    assert_eq!(completion.stop_reason, StopReason::ToolUse);
    assert_eq!(completion.content[0], ContentBlock::Opaque(thinking));
    let calls: Vec<_> = completion.tool_uses().collect();
    assert_eq!(calls, [("toolu_1", "submit", &json!({"n": 3}))]);
}

#[tokio::test]
async fn max_tokens_and_refusal_are_errors_not_success() {
    let refusal = reply(
        200,
        json!({
            "content": [],
            "stop_reason": "refusal",
            "stop_details": {"type": "refusal", "category": "cyber", "explanation": null},
            "usage": {"input_tokens": 1, "output_tokens": 0}
        })
        .to_string(),
    );
    let api = MockApi::start(vec![
        success(
            json!([{"type": "tool_use", "id": "t", "name": "submit", "input": {}}]),
            "max_tokens",
        ),
        refusal,
    ])
    .await;
    let provider = api.provider(None);
    let truncated = provider.complete(request()).await.expect_err("truncated");
    assert!(matches!(truncated, Error::Internal(_)));
    assert!(truncated.to_string().contains("max_tokens"));
    let refused = provider.complete(request()).await.expect_err("refused");
    assert!(matches!(refused, Error::AccessDenied(_)));
    assert!(refused.to_string().contains("cyber"));
    assert_eq!(api.requests(), 2, "neither is retried");
}

#[tokio::test]
async fn each_error_class_maps_to_a_framework_error() {
    let cases = [
        (400, "invalid_request_error", "internal"),
        (401, "authentication_error", "config"),
        (402, "billing_error", "config"),
        (403, "permission_error", "config"),
        (404, "not_found_error", "config"),
        (413, "request_too_large", "validation"),
        (429, "rate_limit_error", "internal"),
        (500, "api_error", "internal"),
        (504, "timeout_error", "internal"),
        (529, "overloaded_error", "internal"),
    ];
    for (status, kind, code) in cases {
        let message = format!("problem with key {KEY}");
        let api = MockApi::start(vec![api_error(status, kind, &message)]).await;
        let error = api
            .provider(None)
            .with_retry_policy(fast_retries(0))
            .complete(request())
            .await
            .expect_err("fails");
        assert_eq!(error.code(), code, "{status}: {error}");
        assert_no_secret(&error.to_string());
        assert_no_secret(&format!("{error:?}"));
        if code != "validation" {
            let text = error.to_string();
            assert!(text.contains(kind), "{text}");
            assert!(text.contains("req_test"), "{text}");
            assert!(text.contains("[redacted]"), "{text}");
        }
    }
}

#[tokio::test]
async fn non_retryable_errors_are_not_retried() {
    let api = MockApi::start(vec![
        api_error(400, "invalid_request_error", "bad"),
        success(json!([]), "end_turn"),
    ])
    .await;
    assert!(api.provider(None).complete(request()).await.is_err());
    assert_eq!(api.requests(), 1);
}

#[tokio::test]
async fn retries_rate_limits_and_overload_then_succeeds() {
    let limited = api_error(429, "rate_limit_error", "slow down").header("retry-after", "0");
    let api = MockApi::start(vec![
        limited,
        api_error(529, "overloaded_error", "busy"),
        success(json!([{"type": "text", "text": "done"}]), "end_turn"),
    ])
    .await;
    let completion = api
        .provider(None)
        .complete(request())
        .await
        .expect("recovers");
    assert_eq!(completion.text(), "done");
    assert_eq!(api.requests(), 3);
}

#[tokio::test]
async fn honours_retry_after() {
    let limited = api_error(429, "rate_limit_error", "slow down").header("retry-after", "1");
    let api = MockApi::start(vec![limited, success(json!([]), "end_turn")]).await;
    let started = Instant::now();
    api.provider(None)
        .complete(request())
        .await
        .expect("recovers");
    assert!(
        started.elapsed() >= Duration::from_millis(950),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn gives_up_after_the_retry_budget() {
    let api = MockApi::start(
        (0..5)
            .map(|_| api_error(503, "api_error", "down"))
            .collect(),
    )
    .await;
    let error = api
        .provider(None)
        .complete(request())
        .await
        .expect_err("exhausted");
    assert!(matches!(error, Error::Internal(_)));
    assert!(error.to_string().contains("503"));
    assert_eq!(api.requests(), 3, "one attempt plus two retries");
}

#[tokio::test]
async fn should_retry_header_overrides_the_default() {
    let overloaded = api_error(529, "overloaded_error", "busy").header("x-should-retry", "false");
    let api = MockApi::start(vec![overloaded, success(json!([]), "end_turn")]).await;
    assert!(api.provider(None).complete(request()).await.is_err());
    assert_eq!(api.requests(), 1);
}

#[tokio::test]
async fn times_out_and_retries_within_budget() {
    let slow = || success(json!([]), "end_turn").delayed(Duration::from_secs(3));
    let api = MockApi::start(vec![slow(), slow()]).await;
    let error = api
        .provider(None)
        .with_timeout(Duration::from_millis(200))
        .with_retry_policy(fast_retries(1))
        .complete(request())
        .await
        .expect_err("times out");
    assert!(
        error.to_string().contains("did not answer within 0.2 s"),
        "{error}"
    );
    assert_eq!(api.requests(), 2);
}

#[tokio::test]
async fn connection_failures_are_reported_without_detail() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let provider = AnthropicProvider::new(&AiSettings {
        api_key: Some(KEY.into()),
        model: None,
        ..AiSettings::default()
    })
    .expect("configured")
    .with_base_url(format!("http://{addr}"))
    .with_retry_policy(fast_retries(0));
    let error = provider.complete(request()).await.expect_err("refused");
    assert_eq!(
        error.to_string(),
        "internal error: could not connect to the model API"
    );
}

#[tokio::test]
async fn unparseable_success_bodies_are_errors() {
    let garbage = reply(200, "<html>proxy page</html>");
    let api = MockApi::start(vec![garbage]).await;
    let error = api
        .provider(None)
        .complete(request())
        .await
        .expect_err("bad body");
    assert!(error.to_string().contains("could not be parsed"));
    assert_eq!(api.requests(), 1);
}

#[tokio::test]
async fn the_key_never_appears_in_debug_or_errors() {
    let api = MockApi::start(vec![reply(
        401,
        json!({"error": {"type": "authentication_error", "message": KEY}}).to_string(),
    )])
    .await;
    let provider = api.provider(None);
    assert_no_secret(&format!("{provider:?}"));
    let error = provider.complete(request()).await.expect_err("401");
    assert!(matches!(error, Error::Config(_)));
    assert_no_secret(&error.to_string());
    assert_no_secret(&error.public_message());
}

#[tokio::test]
async fn honours_retry_after_as_an_http_date() {
    // Whole seconds only: an HTTP date one to two seconds ahead.
    let at = SystemTime::now() + Duration::from_secs(2);
    let secs = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after epoch")
        .as_secs();
    let limited =
        api_error(429, "rate_limit_error", "later").header("retry-after", http_date(secs));
    let api = MockApi::start(vec![limited, success(json!([]), "end_turn")]).await;
    let started = Instant::now();
    api.provider(None)
        .complete(request())
        .await
        .expect("recovers");
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(900), "{waited:?}");
    assert!(waited < Duration::from_secs(4), "{waited:?}");

    // A date far in the future is capped at the policy's maximum backoff.
    let far =
        api_error(503, "api_error", "down").header("retry-after", "Fri, 31 Dec 9999 23:59:59 GMT");
    let api = MockApi::start(vec![far, success(json!([]), "end_turn")]).await;
    let started = Instant::now();
    api.provider(None)
        .with_retry_policy(corlith_ai::RetryPolicy {
            max_retries: 1,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(50),
        })
        .complete(request())
        .await
        .expect("recovers");
    assert!(started.elapsed() < Duration::from_secs(3));
}

/// IMF-fixdate for `secs` since the epoch.
fn http_date(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs / 86_400;
    let (h, m, s) = (secs % 86_400 / 3_600, secs % 3_600 / 60, secs % 60);
    // Civil date from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year} {h:02}:{m:02}:{s:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize]
    )
}

fn event(name: &'static str, data: Value) -> (&'static str, String) {
    (name, data.to_string())
}

fn streamed_reply() -> Reply {
    sse(&[
        event(
            "message_start",
            json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "model": DEFAULT_MODEL, "content": [], "usage": {"input_tokens": 20, "output_tokens": 1}}}),
        ),
        event("ping", json!({"type": "ping"})),
        event(
            "content_block_start",
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
        ),
        event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
        ),
        event(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 0}),
        ),
        event(
            "content_block_start",
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
        ),
        event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Drafting "}}),
        ),
        event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "now."}}),
        ),
        event(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 1}),
        ),
        event(
            "content_block_start",
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "toolu_9", "name": "submit", "input": {}}}),
        ),
        event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"n\""}}),
        ),
        event(
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": ": 7}"}}),
        ),
        event(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 2}),
        ),
        event(
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": null}, "usage": {"output_tokens": 55}}),
        ),
        event("message_stop", json!({"type": "message_stop"})),
    ])
}

#[tokio::test]
async fn streams_text_and_assembles_tool_input() {
    let api = MockApi::start(vec![streamed_reply()]).await;
    let mut seen = Vec::new();
    let completion = api
        .provider(None)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect("streamed");
    assert_eq!(
        seen,
        [
            StreamEvent::Text("Drafting ".into()),
            StreamEvent::Text("now.".into()),
            StreamEvent::ToolCallStarted {
                name: "submit".into()
            },
        ]
    );
    assert_eq!(completion.text(), "Drafting now.");
    assert_eq!(completion.stop_reason, StopReason::ToolUse);
    assert_eq!(completion.usage.input_tokens, 20);
    assert_eq!(completion.usage.output_tokens, 55);
    assert_eq!(
        completion.tool_uses().next().expect("call").2,
        &json!({"n": 7})
    );
    assert_eq!(
        completion.content[0],
        ContentBlock::Opaque(json!({"type": "thinking", "thinking": "", "signature": "sig"}))
    );
    api.first(|seen| {
        assert_eq!(seen.body["stream"], true);
        assert_eq!(seen.body["tools"][0]["eager_input_streaming"], true);
        assert!(seen.body["tools"][0].get("strict").is_none());
    });
}

#[tokio::test]
async fn a_stream_failing_before_output_is_retried_but_not_after() {
    let overloaded = sse(&[event(
        "error",
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}}),
    )]);
    let api = MockApi::start(vec![overloaded, streamed_reply()]).await;
    let mut seen = Vec::new();
    let completion = api
        .provider(None)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect("retried");
    assert_eq!(completion.text(), "Drafting now.");
    assert_eq!(api.requests(), 2);
    assert_eq!(seen.len(), 3, "nothing reported twice");

    let mut cut = sse(&[
        event(
            "message_start",
            json!({"type": "message_start", "message": {"model": DEFAULT_MODEL, "usage": {}}}),
        ),
        event(
            "content_block_start",
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "Hal"}}),
        ),
    ]);
    cut.abort = true;
    let api = MockApi::start(vec![cut, streamed_reply()]).await;
    let mut seen = Vec::new();
    let error = api
        .provider(None)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect_err("cut mid-stream");
    assert!(matches!(error, Error::Internal(_)), "{error}");
    assert_eq!(api.requests(), 1, "text was already shown, so no retry");
    assert_eq!(seen, [StreamEvent::Text("Hal".into())]);

    let truncated = sse(&[event(
        "message_start",
        json!({"type": "message_start", "message": {}}),
    )]);
    let api = MockApi::start(vec![truncated]).await;
    let error = api
        .provider(None)
        .with_retry_policy(fast_retries(0))
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("incomplete");
    assert!(
        error
            .to_string()
            .contains("ended before the reply was complete"),
        "{error}"
    );
}

#[tokio::test]
async fn streaming_handles_errors_json_fallback_and_refusals() {
    let api = MockApi::start(vec![api_error(401, "authentication_error", KEY)]).await;
    let error = api
        .provider(None)
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("401");
    assert!(matches!(error, Error::Config(_)));
    assert_no_secret(&error.to_string());

    // A gateway that ignores `stream` and answers with JSON still works.
    let api = MockApi::start(vec![
        success(json!([{"type": "text", "text": "whole"}]), "end_turn")
            .header("content-type", "application/json"),
    ])
    .await;
    let mut seen = Vec::new();
    let completion = api
        .provider(None)
        .complete_streaming(request(), &mut |event| seen.push(event))
        .await
        .expect("json");
    assert_eq!(completion.text(), "whole");
    assert_eq!(seen, [StreamEvent::Text("whole".into())]);

    let refused = sse(&[
        event(
            "message_start",
            json!({"type": "message_start", "message": {"model": DEFAULT_MODEL}}),
        ),
        event(
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"category": "cyber"}}}),
        ),
        event("message_stop", json!({"type": "message_stop"})),
    ]);
    let api = MockApi::start(vec![refused]).await;
    let error = api
        .provider(None)
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("refused");
    assert!(matches!(error, Error::AccessDenied(_)));

    let mut garbage = reply(200, "");
    garbage.chunks = Some(vec!["data: {not json}\n\n".into()]);
    let api = MockApi::start(vec![garbage.header("content-type", "text/event-stream")]).await;
    let error = api
        .provider(None)
        .complete_streaming(request(), &mut |_| {})
        .await
        .expect_err("garbage");
    assert!(error.to_string().contains("could not be parsed"), "{error}");
}
