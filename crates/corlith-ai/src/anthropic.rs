//! [`ModelProvider`] for the Anthropic Messages API over raw HTTPS.
//!
//! There is no official Anthropic Rust SDK, so this speaks the documented wire format
//! directly: `POST {base_url}/v1/messages` with `x-api-key`, `anthropic-version` and a JSON
//! body. Request construction ([`AnthropicProvider::request_body`]), response parsing
//! ([`parse_success`]) and error mapping ([`api_failure`], [`transport_failure`]) each live
//! in exactly one function.
//!
//! The API key never appears in errors, logs or `Debug` output, and request bodies (which
//! hold the prompt) are never logged.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::settings::AiSettings;
use corlith_core::{Error, Result};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::gateway::CheckedRequest;
use crate::limits::{
    DEFAULT_REPLY_DEADLINE, MAX_BLOCKS, MAX_REPLY_BYTES, MAX_TOOL_CALLS, MAX_WIRE_BYTES,
    ReplyBudget, check_reply, exceeded, within,
};
use crate::provider::{
    Completion, CompletionRequest, ContentBlock, Message, ModelProvider, Role, StopReason,
    StreamEvent, StreamSink, Usage, report_completion,
};
pub use crate::retry::RetryPolicy;
use crate::retry::{
    Failure, Retrier, finish, finished, http_client, read_capped, sanitize, status_failure,
    transport_failure,
};
use crate::sse::SseDecoder;

/// Model used when `ai.model` is not set.
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
/// Value of the `anthropic-version` header.
pub const API_VERSION: &str = "2026-10-21";
/// Production API origin.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// Beta that lets the API re-run a refused request on a fallback model inside the same call.
pub const REFUSAL_FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Models that accept `fallbacks: "default"`; other models reject the parameter.
const FALLBACK_MODELS: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];
/// Largest error body read into memory.
const MAX_ERROR_BODY: usize = 64 * 1024;

/// Whether the settings carry an Anthropic API key. Prefer [`crate::is_configured`], which
/// also understands the other providers.
pub fn is_configured(settings: &AiSettings) -> bool {
    settings.api_key().is_some()
}

/// The error returned when the assistant is used without an API key.
pub fn not_configured() -> Error {
    not_configured_at("ai")
}

fn not_configured_at(section: &str) -> Error {
    Error::config(format!(
        "the AI assistant is not configured: set {section}.api_key"
    ))
}

/// The Anthropic Messages API provider.
pub struct AnthropicProvider {
    client: reqwest::Client,
    api_key: String,
    api_key_header: HeaderValue,
    base_url: String,
    model: String,
    timeout: Duration,
    reply_deadline: Duration,
    retry: RetryPolicy,
    effort: Option<String>,
    refusal_fallback: bool,
    eager_input_streaming: bool,
    /// Where its settings are, for what is said of them (`ai`, `ai.providers.NAME`).
    section: String,
}

impl fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("api_key", &"[redacted]")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("reply_deadline", &self.reply_deadline)
            .field("retry", &self.retry)
            .field("effort", &self.effort)
            .field("refusal_fallback", &self.refusal_fallback)
            .field("eager_input_streaming", &self.eager_input_streaming)
            .finish_non_exhaustive()
    }
}

impl AnthropicProvider {
    /// Build from settings: `ai.api_key` (required), `ai.model`, `ai.base_url`,
    /// `ai.timeout_secs` and `ai.max_retries`. Fails with [`not_configured`] when there is no
    /// API key.
    pub fn new(settings: &AiSettings) -> Result<Self> {
        Self::at("ai", settings)
    }

    /// Build from the settings found in `section`.
    pub(crate) fn at(section: &str, settings: &AiSettings) -> Result<Self> {
        let key = settings
            .api_key()
            .ok_or_else(|| not_configured_at(section))?;
        let mut api_key_header = HeaderValue::from_str(key).map_err(|_| {
            Error::config(format!(
                "{section}.api_key contains characters that are not allowed in an HTTP header"
            ))
        })?;
        api_key_header.set_sensitive(true);
        let model = settings
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or(DEFAULT_MODEL)
            .to_owned();
        let mut retry = RetryPolicy::default();
        if let Some(max_retries) = settings.max_retries {
            retry.max_retries = max_retries;
        }
        Ok(Self {
            client: http_client()?,
            api_key: key.to_owned(),
            api_key_header,
            base_url: settings
                .base_url()
                .unwrap_or(DEFAULT_BASE_URL)
                .trim_end_matches('/')
                .to_owned(),
            model,
            timeout: Duration::from_secs(settings.timeout_secs.unwrap_or(600)),
            reply_deadline: DEFAULT_REPLY_DEADLINE,
            retry,
            effort: Some("high".to_owned()),
            refusal_fallback: true,
            eager_input_streaming: true,
            section: section.to_owned(),
        })
    }

    /// Point at another origin (a proxy, or a mock server in tests). No trailing slash needed.
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Wall-clock limit for one HTTP attempt (default ten minutes).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Wall-clock limit for a whole reply: every attempt, retry and backoff (default 15
    /// minutes; security review N8).
    pub fn with_reply_deadline(mut self, deadline: Duration) -> Self {
        self.reply_deadline = deadline;
        self
    }

    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// `output_config.effort` (default `high`); `None` leaves it to the model's default.
    pub fn with_effort(mut self, effort: Option<&str>) -> Self {
        self.effort = effort.map(str::to_owned);
        self
    }

    /// Ask the API to retry refused requests on a fallback model (default on, and only ever
    /// sent for models that accept it). Turn off for gateways that reject the beta.
    pub fn with_refusal_fallback(mut self, enabled: bool) -> Self {
        self.refusal_fallback = enabled;
        self
    }

    /// Stream tool input as it is generated on streamed turns (default on). Without it the
    /// API buffers each tool parameter, which for a whole plugin source is a long silent gap.
    /// The streamed input is not validated by the API; the assistant validates every
    /// submission itself. Turn off for gateways that reject the field.
    pub fn with_eager_input_streaming(mut self, enabled: bool) -> Self {
        self.eager_input_streaming = enabled;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn uses_refusal_fallback(&self) -> bool {
        self.refusal_fallback && FALLBACK_MODELS.contains(&self.model.as_str())
    }

    /// The JSON body for `POST /v1/messages`.
    fn request_body(&self, request: &CompletionRequest, stream: bool) -> Value {
        let mut body = json!({
            "model": self.model,
            "max_tokens": request.max_tokens,
            "messages": request.messages.iter().map(message_json).collect::<Vec<_>>(),
        });
        if !request.system.is_empty() {
            body["system"] = json!(request.system);
        }
        let eager = stream && self.eager_input_streaming;
        if !request.tools.is_empty() {
            // `strict` guarantees the tool input validates against the schema. Forced
            // `tool_choice` is rejected by current models, so the default (`auto`) is used and
            // callers must check that a tool was actually called. Streamed turns use eager
            // input streaming instead, under which the API does not validate the input.
            body["tools"] = request
                .tools
                .iter()
                .map(|tool| {
                    let mut definition = json!({
                        "name": tool.name,
                        "description": tool.description,
                        "input_schema": tool.input_schema,
                    });
                    if eager {
                        definition["eager_input_streaming"] = json!(true);
                    } else {
                        definition["strict"] = json!(true);
                    }
                    definition
                })
                .collect();
        }
        if let Some(effort) = &self.effort {
            body["output_config"] = json!({ "effort": effort });
        }
        if self.uses_refusal_fallback() {
            body["fallbacks"] = json!("default");
        }
        if stream {
            body["stream"] = json!(true);
        }
        body
    }

    /// Send one HTTP attempt and return the successful response.
    async fn post(&self, body: &Value) -> std::result::Result<reqwest::Response, Failure> {
        let mut request = self
            .client
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", self.api_key_header.clone())
            .header("anthropic-version", API_VERSION)
            .timeout(self.timeout)
            .json(body);
        if self.uses_refusal_fallback() {
            request = request.header("anthropic-beta", REFUSAL_FALLBACK_BETA);
        }
        let response = request
            .send()
            .await
            .map_err(|error| transport_failure(&error, self.timeout))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(response);
        }
        let headers = response.headers().clone();
        let body = read_capped(response, MAX_ERROR_BODY, self.timeout).await?;
        Err(api_failure(
            &self.section,
            status,
            &headers,
            &String::from_utf8_lossy(&body),
            &self.api_key,
        ))
    }

    /// One non-streamed attempt.
    async fn send(&self, body: &Value) -> std::result::Result<Completion, Failure> {
        let response = self.post(body).await?;
        let text = read_capped(response, MAX_WIRE_BYTES, self.timeout).await?;
        let completion = parse_success(&String::from_utf8_lossy(&text))?;
        check_reply(&completion)?;
        Ok(completion)
    }

    /// One streamed attempt. `reported` records whether anything reached `sink`, which
    /// makes a later failure unretryable.
    async fn send_streaming(
        &self,
        body: &Value,
        sink: StreamSink<'_>,
        reported: &mut bool,
    ) -> std::result::Result<Completion, Failure> {
        let mut response = self.post(body).await?;
        let is_stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        if !is_stream {
            // A gateway that ignores `stream` answers with the whole message as JSON.
            let text = read_capped(response, MAX_WIRE_BYTES, self.timeout).await?;
            let completion = parse_success(&String::from_utf8_lossy(&text))?;
            check_reply(&completion)?;
            *reported = true;
            report_completion(&completion, sink);
            return Ok(completion);
        }
        let mut decoder = SseDecoder::new(MAX_REPLY_BYTES);
        let mut state = StreamState::default();
        let mut budget = ReplyBudget::default();
        let timeout = self.timeout;
        let fail = |message: String, reported: bool| Failure {
            error: Error::internal(message),
            retryable: !reported,
            retry_after: None,
        };
        loop {
            let chunk = match response.chunk().await {
                Ok(chunk) => chunk,
                Err(error) => {
                    let mut failure = transport_failure(&error, timeout);
                    failure.retryable = !*reported;
                    return Err(failure);
                }
            };
            if let Some(chunk) = &chunk {
                budget.wire(chunk.len())?;
            }
            let events = match &chunk {
                Some(chunk) => decoder.push(chunk),
                None => decoder.finish().map(|event| event.into_iter().collect()),
            }
            .map_err(|problem| {
                fail(
                    format!("the model API stream is malformed: {problem}"),
                    *reported || problem.contains("limit"),
                )
            })?;
            for event in events {
                budget.event()?;
                state.apply(
                    &event.event,
                    &event.data,
                    sink,
                    reported,
                    (&self.section, &self.api_key),
                    &mut budget,
                )?;
            }
            if state.done || chunk.is_none() {
                break;
            }
        }
        if !state.done {
            return Err(fail(
                "the model API stream ended before the reply was complete".to_owned(),
                *reported,
            ));
        }
        let completion = state.into_completion();
        check_reply(&completion)?;
        Ok(completion)
    }
}

fn log_finished(completion: &Completion) {
    tracing::debug!(
        model = %completion.model,
        input_tokens = completion.usage.input_tokens,
        output_tokens = completion.usage.output_tokens,
        "model turn finished"
    );
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
    async fn complete(&self, request: CheckedRequest) -> Result<Completion> {
        let body = self.request_body(&request, false);
        let mut retrier = Retrier::new(self.retry);
        within(self.reply_deadline, async {
            loop {
                match self.send(&body).await {
                    Ok(completion) => {
                        log_finished(&completion);
                        return finished(completion, &self.api_key);
                    }
                    Err(failure) if retrier.should_retry(&failure).await => {}
                    Err(failure) => return finish(Err(failure)),
                }
            }
        })
        .await
    }

    async fn complete_streaming(
        &self,
        request: CheckedRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        let body = self.request_body(&request, true);
        let mut retrier = Retrier::new(self.retry);
        let mut reported = false;
        within(self.reply_deadline, async {
            loop {
                match self.send_streaming(&body, &mut *sink, &mut reported).await {
                    Ok(completion) => {
                        log_finished(&completion);
                        return finished(completion, &self.api_key);
                    }
                    Err(failure) if retrier.should_retry(&failure).await => {}
                    Err(failure) => return finish(Err(failure)),
                }
            }
        })
        .await
    }
}

#[derive(Deserialize)]
struct WireResponse {
    content: Vec<Value>,
    stop_reason: Option<String>,
    stop_details: Option<WireStopDetails>,
    #[serde(default)]
    usage: WireUsage,
    #[serde(default)]
    model: String,
}

#[derive(Deserialize)]
struct WireStopDetails {
    category: Option<String>,
}

#[derive(Deserialize, Default)]
struct WireUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Deserialize)]
struct WireErrorEnvelope {
    error: WireError,
    request_id: Option<String>,
}

#[derive(Deserialize)]
struct WireError {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    message: String,
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

fn message_json(message: &Message) -> Value {
    let content: Vec<Value> = message
        .content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
            ContentBlock::ToolUse { id, name, input } => {
                json!({ "type": "tool_use", "id": id, "name": name, "input": input })
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => json!({
                "type": "tool_result",
                "tool_use_id": tool_use_id,
                "content": content,
                "is_error": is_error,
            }),
            ContentBlock::Opaque(raw) => raw.clone(),
        })
        .collect();
    json!({ "role": role_name(message.role), "content": content })
}

fn block_from_wire(raw: Value) -> ContentBlock {
    let kind = raw.get("type").and_then(Value::as_str);
    match kind {
        Some("text") => {
            if let Some(text) = raw.get("text").and_then(Value::as_str) {
                return ContentBlock::text(text);
            }
        }
        Some("tool_use") => {
            let id = raw.get("id").and_then(Value::as_str);
            let name = raw.get("name").and_then(Value::as_str);
            if let (Some(id), Some(name), Some(input)) = (id, name, raw.get("input")) {
                return ContentBlock::ToolUse {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    input: input.clone(),
                };
            }
        }
        _ => {}
    }
    // Thinking, fallback and any future block types are kept verbatim so they can be
    // replayed unchanged.
    ContentBlock::Opaque(raw)
}

/// The Messages API stop reason, mapped to the provider-neutral one.
fn stop_reason(reason: Option<&str>, category: Option<String>) -> StopReason {
    match reason {
        Some("end_turn") => StopReason::EndTurn,
        Some("tool_use") => StopReason::ToolUse,
        Some("stop_sequence") => StopReason::StopSequence,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("pause_turn") => StopReason::PauseTurn,
        Some("refusal") => StopReason::Refusal { category },
        Some(other) => StopReason::Other(other.to_owned()),
        None => StopReason::Other("missing".to_owned()),
    }
}

/// Apply the API's rule for replaying a turn that fell back to another model part-way:
/// before the last `fallback` block only text (and the earlier `fallback` markers) may be
/// echoed back; thinking, tool calls and other model-internal blocks of the declined attempt
/// are dropped. Dropping them here also means a declined attempt's tool calls are never
/// mistaken for real ones. This crate uses no server tools, so none are kept.
fn drop_superseded(content: Vec<ContentBlock>) -> Vec<ContentBlock> {
    let is_fallback = |block: &ContentBlock| matches!(block, ContentBlock::Opaque(raw) if raw.get("type").and_then(Value::as_str) == Some("fallback"));
    let Some(boundary) = content.iter().rposition(is_fallback) else {
        return content;
    };
    content
        .into_iter()
        .enumerate()
        .filter(|(index, block)| {
            *index >= boundary || matches!(block, ContentBlock::Text { .. }) || is_fallback(block)
        })
        .map(|(_, block)| block)
        .collect()
}

fn parse_success(text: &str) -> std::result::Result<Completion, Failure> {
    let wire: WireResponse = serde_json::from_str(text).map_err(|_| {
        Failure::fatal(Error::internal(
            "the model API returned a response that could not be parsed",
        ))
    })?;
    Ok(Completion {
        content: drop_superseded(wire.content.into_iter().map(block_from_wire).collect()),
        stop_reason: stop_reason(
            wire.stop_reason.as_deref(),
            wire.stop_details.and_then(|details| details.category),
        ),
        usage: Usage {
            input_tokens: wire.usage.input_tokens,
            output_tokens: wire.usage.output_tokens,
        },
        model: wire.model,
    })
}

/// Map a non-2xx response (or an in-stream `error` event) to a [`Failure`].
/// `section` is where the provider's settings are.
fn api_failure(
    section: &str,
    status: u16,
    headers: &HeaderMap,
    body: &str,
    api_key: &str,
) -> Failure {
    let envelope: Option<WireErrorEnvelope> = serde_json::from_str(body).ok();
    let (kind, message, request_id) = match envelope {
        Some(envelope) => (
            sanitize(&envelope.error.kind, api_key),
            sanitize(&envelope.error.message, api_key),
            envelope.request_id,
        ),
        None => ("unknown_error".to_owned(), String::new(), None),
    };
    let request_id = request_id
        .map(|id| format!(", request id {}", sanitize(&id, api_key)))
        .unwrap_or_default();
    status_failure(
        section,
        status,
        headers,
        &format!("{kind}{request_id}"),
        &message,
    )
}

/// Append `piece` to the string field `field` of a raw block, in place (copying the field
/// per delta would cost quadratic time).
fn append(raw: &mut Value, field: &str, piece: &str) {
    match raw.get_mut(field) {
        Some(Value::String(current)) => current.push_str(piece),
        _ => raw[field] = Value::String(piece.to_owned()),
    }
}

/// A block being assembled from stream events.
enum Partial {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
    },
    Other(Value),
}

/// Accumulates a streamed message.
#[derive(Default)]
struct StreamState {
    blocks: BTreeMap<u64, Partial>,
    model: String,
    usage: Usage,
    stop_reason: Option<String>,
    category: Option<String>,
    done: bool,
}

/// Status used for an `error` event, so its type maps like the equivalent HTTP error.
fn stream_error_status(kind: &str) -> u16 {
    match kind {
        "overloaded_error" => 529,
        "rate_limit_error" => 429,
        "api_error" => 500,
        "timeout_error" => 504,
        _ => 400,
    }
}

impl StreamState {
    fn apply(
        &mut self,
        event: &str,
        data: &str,
        sink: StreamSink<'_>,
        reported: &mut bool,
        (section, api_key): (&str, &str),
        budget: &mut ReplyBudget,
    ) -> std::result::Result<(), Failure> {
        if event == "ping" {
            return Ok(());
        }
        let malformed = || Failure {
            error: Error::internal(
                "the model API stream contained an event that could not be parsed",
            ),
            retryable: false,
            retry_after: None,
        };
        let value: Value = serde_json::from_str(data).map_err(|_| malformed())?;
        let index = value.get("index").and_then(Value::as_u64);
        match value.get("type").and_then(Value::as_str).unwrap_or(event) {
            "message_start" => {
                let message = &value["message"];
                message["model"]
                    .as_str()
                    .unwrap_or_default()
                    .clone_into(&mut self.model);
                self.usage.input_tokens = message["usage"]["input_tokens"].as_u64().unwrap_or(0);
                self.usage.output_tokens = message["usage"]["output_tokens"].as_u64().unwrap_or(0);
            }
            "content_block_start" => {
                let block = value.get("content_block").cloned().ok_or_else(malformed)?;
                let index = index.ok_or_else(malformed)?;
                if !self.blocks.contains_key(&index) && self.blocks.len() >= MAX_BLOCKS {
                    return Err(exceeded("content blocks", MAX_BLOCKS));
                }
                budget.content(block.to_string().len())?;
                let partial = match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = block["text"].as_str().unwrap_or_default().to_owned();
                        if !text.is_empty() {
                            *reported = true;
                            sink(StreamEvent::Text(text.clone()));
                        }
                        Partial::Text(text)
                    }
                    Some("tool_use") => {
                        let calls = self
                            .blocks
                            .values()
                            .filter(|block| matches!(block, Partial::Tool { .. }))
                            .count();
                        if calls >= MAX_TOOL_CALLS {
                            return Err(exceeded("tool calls", MAX_TOOL_CALLS));
                        }
                        let name = block["name"].as_str().unwrap_or_default().to_owned();
                        *reported = true;
                        sink(StreamEvent::ToolCallStarted { name: name.clone() });
                        Partial::Tool {
                            id: block["id"].as_str().unwrap_or_default().to_owned(),
                            name,
                            json: String::new(),
                        }
                    }
                    _ => Partial::Other(block),
                };
                self.blocks.insert(index, partial);
            }
            "content_block_delta" => {
                let delta = &value["delta"];
                let block = self
                    .blocks
                    .get_mut(&index.ok_or_else(malformed)?)
                    .ok_or_else(malformed)?;
                let piece = |field: &str| delta[field].as_str().unwrap_or_default();
                budget.content(
                    ["text", "partial_json", "thinking", "signature"]
                        .iter()
                        .map(|field| piece(field).len())
                        .sum(),
                )?;
                match (delta["type"].as_str().unwrap_or_default(), block) {
                    ("text_delta", Partial::Text(text)) => {
                        let piece = piece("text");
                        text.push_str(piece);
                        if !piece.is_empty() {
                            *reported = true;
                            sink(StreamEvent::Text(piece.to_owned()));
                        }
                    }
                    ("input_json_delta", Partial::Tool { json, .. }) => {
                        json.push_str(piece("partial_json"));
                    }
                    ("thinking_delta", Partial::Other(raw)) => {
                        append(raw, "thinking", piece("thinking"))
                    }
                    ("signature_delta", Partial::Other(raw)) => {
                        raw["signature"] = json!(piece("signature"));
                    }
                    // Citations and future delta types are not used by this crate.
                    _ => {}
                }
            }
            "message_delta" => {
                let delta = &value["delta"];
                if let Some(reason) = delta["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_owned());
                }
                if let Some(category) = delta["stop_details"]["category"].as_str() {
                    self.category = Some(category.to_owned());
                }
                if let Some(output) = value["usage"]["output_tokens"].as_u64() {
                    self.usage.output_tokens = output;
                }
                if let Some(input) = value["usage"]["input_tokens"].as_u64() {
                    self.usage.input_tokens = input;
                }
            }
            "message_stop" => self.done = true,
            "error" => {
                let kind = value["error"]["type"].as_str().unwrap_or("unknown_error");
                let mut failure = api_failure(
                    section,
                    stream_error_status(kind),
                    &HeaderMap::new(),
                    data,
                    api_key,
                );
                failure.retryable &= !*reported;
                return Err(failure);
            }
            _ => {} // content_block_stop and future event types.
        }
        Ok(())
    }

    fn into_completion(self) -> Completion {
        let content = self
            .blocks
            .into_values()
            .map(|partial| match partial {
                Partial::Text(text) => ContentBlock::Text { text },
                Partial::Tool { id, name, json } => ContentBlock::ToolUse {
                    id,
                    name,
                    input: if json.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&json).unwrap_or(Value::String(json))
                    },
                },
                Partial::Other(raw) => ContentBlock::Opaque(raw),
            })
            .collect();
        Completion {
            content: drop_superseded(content),
            stop_reason: stop_reason(self.stop_reason.as_deref(), self.category),
            usage: self.usage,
            model: self.model,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ToolDefinition;

    fn settings(key: Option<&str>, model: Option<&str>) -> AiSettings {
        AiSettings {
            api_key: key.map(Into::into),
            model: model.map(str::to_owned),
            ..AiSettings::default()
        }
    }

    fn provider(model: Option<&str>) -> AnthropicProvider {
        AnthropicProvider::new(&settings(Some("sk-test-secret"), model)).expect("configured")
    }

    #[test]
    fn missing_or_blank_key_is_not_configured() {
        for key in [None, Some(""), Some("   ")] {
            let settings = settings(key, None);
            assert!(!is_configured(&settings));
            let error = AnthropicProvider::new(&settings).expect_err("unconfigured");
            assert!(matches!(error, Error::Config(_)));
            assert!(error.to_string().contains("not configured"));
        }
        assert!(is_configured(&settings(Some("k"), None)));
    }

    #[test]
    fn rejects_keys_that_cannot_be_headers_without_echoing_them() {
        let error = AnthropicProvider::new(&settings(Some("bad\nkey-secret"), None))
            .expect_err("invalid header");
        assert!(!error.to_string().contains("key-secret"));
    }

    #[test]
    fn model_defaults_and_overrides() {
        assert_eq!(provider(None).model(), DEFAULT_MODEL);
        assert_eq!(provider(Some(" ")).model(), DEFAULT_MODEL);
        assert_eq!(
            provider(Some("claude-haiku-5-5")).model(),
            "claude-haiku-5-5"
        );
        assert_eq!(provider(None).base_url(), DEFAULT_BASE_URL);
        let provider = provider(None).with_base_url("http://localhost:1/");
        assert_eq!(provider.base_url(), "http://localhost:1");
    }

    #[test]
    fn settings_configure_origin_timeout_and_retries() {
        let provider = AnthropicProvider::new(&AiSettings {
            base_url: Some("https://proxy.example/".into()),
            timeout_secs: Some(7),
            max_retries: Some(0),
            ..settings(Some("k"), None)
        })
        .expect("configured");
        assert_eq!(provider.base_url(), "https://proxy.example");
        assert_eq!(provider.timeout, Duration::from_secs(7));
        assert_eq!(provider.retry.max_retries, 0);
    }

    #[test]
    fn debug_redacts_the_key() {
        let debug = format!("{:?}", provider(None));
        assert!(!debug.contains("sk-test-secret"), "{debug}");
        assert!(debug.contains("[redacted]"));
    }

    fn sample_request() -> CompletionRequest {
        CompletionRequest {
            system: "sys".into(),
            messages: vec![
                Message::user(vec![ContentBlock::text("hi")]),
                Message::assistant(vec![
                    ContentBlock::Opaque(
                        json!({"type": "thinking", "thinking": "", "signature": "s"}),
                    ),
                    ContentBlock::ToolUse {
                        id: "t".into(),
                        name: "n".into(),
                        input: json!({}),
                    },
                ]),
                Message::user(vec![ContentBlock::tool_result("t", "bad", true)]),
            ],
            tools: vec![ToolDefinition {
                name: "n".into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: 10,
            data: crate::SiteData::nothing(),
        }
    }

    #[test]
    fn request_body_shape() {
        let request = sample_request();
        let body = provider(None).request_body(&request, false);
        assert_eq!(body["model"], DEFAULT_MODEL);
        assert_eq!(body["system"], "sys");
        assert_eq!(body["tools"][0]["strict"], true);
        assert!(body["tools"][0].get("eager_input_streaming").is_none());
        assert!(body.get("tool_choice").is_none());
        assert!(body.get("stream").is_none());
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["messages"][1]["content"][0]["signature"], "s");
        assert_eq!(body["messages"][2]["content"][0]["is_error"], true);

        let streamed = provider(None).request_body(&request, true);
        assert_eq!(streamed["stream"], true);
        assert_eq!(streamed["tools"][0]["eager_input_streaming"], true);
        assert!(streamed["tools"][0].get("strict").is_none());
        let buffered = provider(None)
            .with_eager_input_streaming(false)
            .request_body(&request, true);
        assert_eq!(buffered["tools"][0]["strict"], true);

        let minimal = provider(Some("claude-haiku-5-5"))
            .with_effort(None)
            .request_body(
                &CompletionRequest {
                    system: String::new(),
                    messages: vec![],
                    tools: vec![],
                    max_tokens: 1,
                    data: crate::SiteData::nothing(),
                },
                false,
            );
        for absent in ["system", "tools", "output_config", "fallbacks"] {
            assert!(minimal.get(absent).is_none(), "{absent}");
        }
        let no_fallback = provider(None).with_refusal_fallback(false);
        assert!(!no_fallback.uses_refusal_fallback());
    }

    #[test]
    fn unknown_blocks_are_kept_verbatim() {
        let malformed_text = json!({"type": "text"});
        assert_eq!(
            block_from_wire(malformed_text.clone()),
            ContentBlock::Opaque(malformed_text)
        );
        let malformed_tool = json!({"type": "tool_use", "id": "x"});
        assert_eq!(
            block_from_wire(malformed_tool.clone()),
            ContentBlock::Opaque(malformed_tool)
        );
    }

    #[test]
    fn stop_reasons_parse() {
        let parse = |reason: &str| {
            parse_success(&format!(r#"{{"content": [], "stop_reason": {reason}}}"#))
                .expect("parses")
                .stop_reason
        };
        assert_eq!(parse(r#""stop_sequence""#), StopReason::StopSequence);
        assert_eq!(parse(r#""pause_turn""#), StopReason::PauseTurn);
        assert_eq!(
            parse(r#""new_reason""#),
            StopReason::Other("new_reason".into())
        );
        assert_eq!(parse("null"), StopReason::Other("missing".into()));
        assert!(parse_success("not json").is_err());
    }

    #[test]
    fn a_declined_attempt_before_a_fallback_is_not_replayed() {
        let fallback = json!({"type": "fallback", "model": "claude-opus-4-8"});
        let content = vec![
            ContentBlock::Opaque(json!({"type": "thinking", "thinking": "", "signature": "a"})),
            ContentBlock::text("partial"),
            ContentBlock::ToolUse {
                id: "declined".into(),
                name: "n".into(),
                input: json!({}),
            },
            ContentBlock::Opaque(json!({"type": "fallback", "model": "x"})),
            ContentBlock::Opaque(json!({"type": "redacted_thinking", "data": "d"})),
            ContentBlock::Opaque(fallback.clone()),
            ContentBlock::Opaque(json!({"type": "thinking", "thinking": "", "signature": "b"})),
            ContentBlock::ToolUse {
                id: "real".into(),
                name: "n".into(),
                input: json!({}),
            },
        ];
        let kept = drop_superseded(content);
        assert_eq!(kept.len(), 5, "{kept:?}");
        assert_eq!(kept[0], ContentBlock::text("partial"));
        assert_eq!(kept[2], ContentBlock::Opaque(fallback));
        let ids: Vec<&str> = kept
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolUse { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, ["real"]);
        let untouched = vec![ContentBlock::text("x")];
        assert_eq!(drop_superseded(untouched.clone()), untouched);
    }

    #[test]
    fn error_status_and_stream_error_mapping() {
        let headers = HeaderMap::new();
        let body = r#"{"type":"error","error":{"type":"x_error","message":"echo sk-test-secret"},"request_id":"req_1"}"#;
        let failure = api_failure("ai", 401, &headers, body, "sk-test-secret");
        let text = failure.error.to_string();
        assert!(!text.contains("sk-test-secret"));
        assert!(text.contains("x_error, request id req_1"), "{text}");
        let failure = api_failure("ai", 500, &headers, "<html>", "k");
        assert!(failure.error.to_string().contains("unknown_error"));
        assert_eq!(stream_error_status("overloaded_error"), 529);
        assert_eq!(stream_error_status("rate_limit_error"), 429);
        assert_eq!(stream_error_status("api_error"), 500);
        assert_eq!(stream_error_status("timeout_error"), 504);
        assert_eq!(stream_error_status("invalid_request_error"), 400);
    }

    fn feed(
        events: &[(&str, Value)],
    ) -> (std::result::Result<Completion, Failure>, Vec<StreamEvent>) {
        let mut state = StreamState::default();
        let mut seen = Vec::new();
        let mut reported = false;
        for (name, data) in events {
            if let Err(failure) = state.apply(
                name,
                &data.to_string(),
                &mut |event| seen.push(event),
                &mut reported,
                ("ai", "k"),
                &mut ReplyBudget::default(),
            ) {
                return (Err(failure), seen);
            }
        }
        (Ok(state.into_completion()), seen)
    }

    #[test]
    fn stream_state_assembles_text_thinking_and_tool_input() {
        let (completion, seen) = feed(&[
            (
                "message_start",
                json!({"type": "message_start", "message": {"model": "m", "usage": {"input_tokens": 9, "output_tokens": 1}}}),
            ),
            ("ping", json!({})),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hm"}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
            ),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": "He"}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "llo"}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "citations_delta", "citation": {}}}),
            ),
            (
                "content_block_stop",
                json!({"type": "content_block_stop", "index": 1}),
            ),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "t1", "name": "submit", "input": {}}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"n\":"}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "3}"}}),
            ),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 3, "content_block": {"type": "tool_use", "id": "t2", "name": "empty", "input": {}}}),
            ),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 4, "content_block": {"type": "tool_use", "id": "t3", "name": "broken", "input": {}}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 4, "delta": {"type": "input_json_delta", "partial_json": "{\"n\": "}}),
            ),
            (
                "message_delta",
                json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"input_tokens": 10, "output_tokens": 42}}),
            ),
            ("message_stop", json!({"type": "message_stop"})),
        ]);
        let completion = completion.expect("assembled");
        assert_eq!(completion.model, "m");
        assert_eq!(
            completion.usage,
            Usage {
                input_tokens: 10,
                output_tokens: 42
            }
        );
        assert_eq!(completion.stop_reason, StopReason::ToolUse);
        assert_eq!(
            completion.content[0],
            ContentBlock::Opaque(json!({"type": "thinking", "thinking": "hm", "signature": "sig"}))
        );
        assert_eq!(completion.text(), "Hello");
        let calls: Vec<_> = completion.tool_uses().collect();
        assert_eq!(calls[0], ("t1", "submit", &json!({"n": 3})));
        assert_eq!(calls[1], ("t2", "empty", &json!({})));
        assert_eq!(
            calls[2],
            ("t3", "broken", &json!("{\"n\": ")),
            "raw text kept for validation"
        );
        assert_eq!(
            seen,
            [
                StreamEvent::Text("He".into()),
                StreamEvent::Text("llo".into()),
                StreamEvent::ToolCallStarted {
                    name: "submit".into()
                },
                StreamEvent::ToolCallStarted {
                    name: "empty".into()
                },
                StreamEvent::ToolCallStarted {
                    name: "broken".into()
                },
            ]
        );
    }

    #[test]
    fn stream_state_errors() {
        let (result, _) = feed(&[(
            "error",
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}}),
        )]);
        let failure = result.expect_err("error event");
        assert!(failure.retryable, "nothing reported yet");
        assert!(failure.error.to_string().contains("overloaded_error"));

        let (result, _) = feed(&[
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "x"}}),
            ),
            (
                "error",
                json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}}),
            ),
        ]);
        assert!(
            !result.expect_err("error").retryable,
            "text was already shown"
        );

        for bad in [
            json!({"type": "content_block_start"}),
            json!({"type": "content_block_start", "content_block": {"type": "text"}}),
            json!({"type": "content_block_delta", "index": 9, "delta": {}}),
            json!({"type": "content_block_delta", "delta": {}}),
        ] {
            assert!(feed(&[("x", bad.clone())]).0.is_err(), "{bad}");
        }
        let mut state = StreamState::default();
        assert!(
            state
                .apply(
                    "x",
                    "not json",
                    &mut |_| {},
                    &mut false,
                    ("ai", "k"),
                    &mut ReplyBudget::default()
                )
                .is_err()
        );
        // Refusal details arrive on message_delta.
        let (result, _) = feed(&[(
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"category": "cyber"}}}),
        )]);
        assert_eq!(
            result.expect("ok").stop_reason,
            StopReason::Refusal {
                category: Some("cyber".into())
            }
        );
    }
}
