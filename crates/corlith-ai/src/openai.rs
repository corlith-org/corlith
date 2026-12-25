//! [`ModelProvider`] for the OpenAI-compatible chat-completions API: OpenAI itself and the
//! servers most self-hosted models run behind (vLLM, llama.cpp `llama-server`, Ollama's
//! `/v1`, text-generation-inference, LiteLLM).
//!
//! `POST {base_url}/chat/completions`, where `base_url` includes the version path (for
//! example `http://127.0.0.1:11434/v1`). The API key is optional and sent as a bearer token
//! when set; it never appears in errors, logs or `Debug` output, and request bodies are
//! never logged.
//!
//! Known server differences are absorbed here, in one place:
//!
//! * tool-call `arguments` arrive as a JSON string (OpenAI, vLLM, Ollama, current TGI) or as
//!   an object (older TGI); unparseable arguments are passed on as raw text for validation;
//! * tool calls may lack an `id` (llama.cpp) — one is generated;
//! * `finish_reason` may say `stop` (or the legacy `tool`, `eos_token`) when tool calls were
//!   made — any tool call makes the turn a tool turn;
//! * `usage` may be missing — zero is reported;
//! * error bodies are `{"error": {"message", "type", "code"}}` with a string, integer or
//!   null `code`, or a flat `{"error": "...", "error_type": "..."}` (TGI);
//! * `stream_options` is sent only on streamed requests (vLLM rejects it otherwise);
//! * models served without tool calling are supported through [`AiToolCalling::Prompted`]
//!   (see [`crate::prompted`]); a server that rejects native tools gets a configuration
//!   error naming that setting.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::settings::{AiSettings, AiToolCalling};
use corlith_core::{Error, Result};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::gateway::CheckedRequest;
use crate::limits::{
    DEFAULT_REPLY_DEADLINE, MAX_REPLY_BYTES, MAX_TOOL_CALLS, MAX_WIRE_BYTES, ReplyBudget,
    check_reply, exceeded, within,
};
use crate::prompted::{self, VisibleText};
use crate::provider::{
    Completion, CompletionRequest, ContentBlock, Message, ModelProvider, Role, StopReason,
    StreamEvent, StreamSink, ToolDefinition, Usage, report_completion,
};
use crate::retry::{
    Failure, Retrier, RetryPolicy, finish, finished, http_client, read_capped, sanitize,
    status_failure, transport_failure,
};
use crate::sse::SseDecoder;

const MAX_ERROR_BODY: usize = 64 * 1024;

/// The OpenAI-compatible chat-completions provider.
pub struct OpenAiCompatibleProvider {
    client: reqwest::Client,
    api_key: Option<String>,
    authorization: Option<HeaderValue>,
    base_url: String,
    model: String,
    timeout: Duration,
    reply_deadline: Duration,
    retry: RetryPolicy,
    tool_calling: AiToolCalling,
    max_completion_tokens: bool,
    strict_tools: bool,
    /// Where its settings are, for what is said of them (`ai`, `ai.providers.NAME`).
    section: String,
}

impl fmt::Debug for OpenAiCompatibleProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("reply_deadline", &self.reply_deadline)
            .field("retry", &self.retry)
            .field("tool_calling", &self.tool_calling)
            .field("max_completion_tokens", &self.max_completion_tokens)
            .field("strict_tools", &self.strict_tools)
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatibleProvider {
    /// Build from settings: `ai.base_url` and `ai.model` are required; `ai.api_key`,
    /// `ai.tool_calling`, `ai.timeout_secs` and `ai.max_retries` are optional.
    pub fn new(settings: &AiSettings) -> Result<Self> {
        Self::at("ai", settings)
    }

    /// Build from the settings found in `section`.
    pub(crate) fn at(section: &str, settings: &AiSettings) -> Result<Self> {
        let base_url = settings.base_url().ok_or_else(|| {
            Error::config(format!("the AI assistant is not configured: set {section}.base_url for the openai_compatible provider"))
        })?;
        let model = settings
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .ok_or_else(|| {
                Error::config(format!("{section}.model is required for the openai_compatible provider (the name the server knows the model by)"))
            })?;
        let authorization = match settings.api_key() {
            Some(key) => {
                let mut value = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| {
                    Error::config(format!(
                        "{section}.api_key contains characters that are not allowed in an HTTP header"
                    ))
                })?;
                value.set_sensitive(true);
                Some(value)
            }
            None => None,
        };
        let mut retry = RetryPolicy::default();
        if let Some(max_retries) = settings.max_retries {
            retry.max_retries = max_retries;
        }
        let client = http_client()?;
        Ok(Self {
            client,
            api_key: settings.api_key().map(str::to_owned),
            authorization,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            timeout: Duration::from_secs(settings.timeout_secs.unwrap_or(600)),
            reply_deadline: DEFAULT_REPLY_DEADLINE,
            retry,
            tool_calling: settings.tool_calling,
            max_completion_tokens: false,
            strict_tools: false,
            section: section.to_owned(),
        })
    }

    /// Point at another origin (with its version path). No trailing slash needed.
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Wall-clock limit for one HTTP attempt (default ten minutes, or `ai.timeout_secs`).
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

    pub fn with_tool_calling(mut self, tool_calling: AiToolCalling) -> Self {
        self.tool_calling = tool_calling;
        self
    }

    /// Send the output budget as `max_completion_tokens` (required by OpenAI's reasoning
    /// models) instead of `max_tokens` (the only form Ollama reads). Default off.
    pub fn with_max_completion_tokens(mut self, enabled: bool) -> Self {
        self.max_completion_tokens = enabled;
        self
    }

    /// Mark tools `strict` (OpenAI structured outputs). Default off: not every server
    /// accepts it, and every input is validated by the assistant regardless.
    pub fn with_strict_tools(mut self, enabled: bool) -> Self {
        self.strict_tools = enabled;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn prompted(&self) -> bool {
        self.tool_calling == AiToolCalling::Prompted
    }

    /// The JSON body for `POST /chat/completions`.
    fn request_body(&self, request: &CompletionRequest, stream: bool) -> Value {
        let prompted = self.prompted() && !request.tools.is_empty();
        let mut system = request.system.clone();
        if prompted {
            system.push_str(&prompted::instructions(&request.tools));
        }
        let mut messages = Vec::new();
        if !system.trim().is_empty() {
            messages.push(json!({ "role": "system", "content": system }));
        }
        for message in &request.messages {
            messages.extend(message_json(message, prompted));
        }
        let mut body = json!({ "model": self.model, "messages": messages });
        let budget = if self.max_completion_tokens {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[budget] = json!(request.max_tokens);
        if !request.tools.is_empty() && !prompted {
            body["tools"] = request
                .tools
                .iter()
                .map(|tool| tool_json(tool, self.strict_tools))
                .collect();
        }
        if stream {
            body["stream"] = json!(true);
            body["stream_options"] = json!({ "include_usage": true });
        }
        body
    }

    async fn post(&self, body: &Value) -> std::result::Result<reqwest::Response, Failure> {
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .timeout(self.timeout)
            .json(body);
        if let Some(authorization) = &self.authorization {
            request = request.header(reqwest::header::AUTHORIZATION, authorization.clone());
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
        Err(self.api_failure(status, &headers, &String::from_utf8_lossy(&body)))
    }

    fn api_failure(&self, status: u16, headers: &HeaderMap, body: &str) -> Failure {
        let key = self.api_key.as_deref().unwrap_or_default();
        let (kind, message) = error_details(body);
        let (kind, message) = (sanitize(&kind, key), sanitize(&message, key));
        let rejects_tools = matches!(status, 400 | 422)
            && !self.prompted()
            && message.to_ascii_lowercase().contains("tool");
        if rejects_tools {
            return Failure::fatal(Error::config(format!(
                "the model server rejected tool calling (HTTP {status} {kind}): {message}; enable tool calling on the server, or set {}.tool_calling = \"prompted\"",
                self.section
            )));
        }
        status_failure(&self.section, status, headers, &kind, &message)
    }

    async fn send(
        &self,
        request: &CompletionRequest,
        body: &Value,
    ) -> std::result::Result<Completion, Failure> {
        let response = self.post(body).await?;
        let bytes = read_capped(response, MAX_WIRE_BYTES, self.timeout).await?;
        let completion = parse_success(
            &String::from_utf8_lossy(&bytes),
            self.prompted(),
            &request.tools,
        )?;
        check_reply(&completion)?;
        Ok(completion)
    }

    async fn send_streaming(
        &self,
        request: &CompletionRequest,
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
            // A server that ignores `stream` answers with the whole completion.
            let bytes = read_capped(response, MAX_WIRE_BYTES, self.timeout).await?;
            let completion = parse_success(
                &String::from_utf8_lossy(&bytes),
                self.prompted(),
                &request.tools,
            )?;
            check_reply(&completion)?;
            *reported = true;
            report_completion(&completion, sink);
            return Ok(completion);
        }
        let mut decoder = SseDecoder::new(MAX_REPLY_BYTES);
        let mut state = StreamState::new(self.prompted());
        let mut budget = ReplyBudget::default();
        let key = self.api_key.as_deref().unwrap_or_default();
        loop {
            let chunk = match response.chunk().await {
                Ok(chunk) => chunk,
                Err(error) => {
                    let mut failure = transport_failure(&error, self.timeout);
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
            .map_err(|problem| Failure {
                error: Error::internal(format!("the model API stream is malformed: {problem}")),
                retryable: !*reported && !problem.contains("limit"),
                retry_after: None,
            })?;
            for event in events {
                budget.event()?;
                state.apply(&event.data, sink, reported, key, &mut budget)?;
            }
            if state.done || chunk.is_none() {
                break;
            }
        }
        if !state.done && state.finish_reason.is_none() {
            return Err(Failure {
                error: Error::internal("the model API stream ended before the reply was complete"),
                retryable: !*reported,
                retry_after: None,
            });
        }
        let completion = state.into_completion(&request.tools, sink, reported);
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
impl ModelProvider for OpenAiCompatibleProvider {
    async fn complete(&self, request: CheckedRequest) -> Result<Completion> {
        let body = self.request_body(&request, false);
        let mut retrier = Retrier::new(self.retry);
        within(self.reply_deadline, async {
            loop {
                match self.send(&request, &body).await {
                    Ok(completion) => {
                        log_finished(&completion);
                        return finished(completion, self.api_key.as_deref().unwrap_or_default());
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
                match self
                    .send_streaming(&request, &body, &mut *sink, &mut reported)
                    .await
                {
                    Ok(completion) => {
                        log_finished(&completion);
                        return finished(completion, self.api_key.as_deref().unwrap_or_default());
                    }
                    Err(failure) if retrier.should_retry(&failure).await => {}
                    Err(failure) => return finish(Err(failure)),
                }
            }
        })
        .await
    }
}

fn tool_json(tool: &ToolDefinition, strict: bool) -> Value {
    let mut function = json!({
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.input_schema,
    });
    if strict {
        function["strict"] = json!(true);
    }
    json!({ "type": "function", "function": function })
}

/// Arguments as the wire carries them: a JSON-encoded string.
fn arguments(input: &Value) -> String {
    match input {
        Value::String(raw) => raw.clone(),
        other => other.to_string(),
    }
}

/// One provider-neutral message as chat-completions messages (tool results become `tool`
/// messages, which must directly follow the assistant turn that made the calls).
fn message_json(message: &Message, prompted: bool) -> Vec<Value> {
    let mut texts = Vec::new();
    let mut calls = Vec::new();
    let mut results = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text } => texts.push(text.clone()),
            ContentBlock::ToolUse { name, input, .. } if prompted => {
                texts.push(prompted::render_call(name, input));
            }
            ContentBlock::ToolUse { id, name, input } => calls.push(json!({
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": arguments(input) },
            })),
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } if prompted => texts.push(prompted::render_result(tool_use_id, content, *is_error)),
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => results.push(json!({
                "role": "tool",
                "tool_call_id": tool_use_id,
                "content": if *is_error { format!("Error: {content}") } else { content.clone() },
            })),
            // Provider-specific blocks of another API have no equivalent here.
            ContentBlock::Opaque(_) => {}
        }
    }
    let text = texts.join("\n\n");
    match message.role {
        Role::User => {
            if !text.is_empty() {
                results.push(json!({ "role": "user", "content": text }));
            }
            results
        }
        Role::Assistant => {
            let mut turn = json!({
                "role": "assistant",
                "content": if text.is_empty() { Value::Null } else { Value::String(text) },
            });
            if !calls.is_empty() {
                turn["tool_calls"] = Value::Array(calls);
            }
            vec![turn]
        }
    }
}

/// `(kind, message)` from any of the error body shapes servers use.
fn error_details(body: &str) -> (String, String) {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return ("unknown_error".to_owned(), String::new());
    };
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match &value["error"] {
        Value::Object(error) => {
            let kind = error
                .get("type")
                .and_then(text)
                .or_else(|| error.get("code").and_then(text))
                .unwrap_or_else(|| "unknown_error".to_owned());
            let message = error.get("message").and_then(text).unwrap_or_default();
            (kind, message)
        }
        Value::String(message) => (
            value
                .get("error_type")
                .and_then(text)
                .unwrap_or_else(|| "error".to_owned()),
            message.clone(),
        ),
        _ => (
            "unknown_error".to_owned(),
            value
                .get("detail")
                .or_else(|| value.get("message"))
                .and_then(text)
                .unwrap_or_default(),
        ),
    }
}

/// Message `content` as text: a string, or an array of `{type: "text", text}` parts.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// A tool call's arguments: parsed JSON, the object itself, or the raw unparseable text.
fn parse_arguments(raw: &Value) -> Value {
    match raw {
        Value::String(text) if text.trim().is_empty() => json!({}),
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| raw.clone()),
        Value::Null => json!({}),
        other => other.clone(),
    }
}

fn new_call_id() -> String {
    format!("call_{}", uuid::Uuid::new_v4().simple())
}

/// The neutral stop reason. Any tool call makes it a tool turn, whatever the server said.
fn stop_reason(finish: Option<&str>, has_calls: bool, refusal: Option<String>) -> StopReason {
    if let Some(reason) = refusal.filter(|reason| !reason.trim().is_empty()) {
        return StopReason::Refusal {
            category: Some(format!("refusal: {}", sanitize(&reason, ""))),
        };
    }
    match finish {
        Some("length") => StopReason::MaxTokens,
        Some("content_filter") => StopReason::Refusal {
            category: Some("content_filter".to_owned()),
        },
        _ if has_calls => StopReason::ToolUse,
        Some("stop" | "eos_token" | "end_turn") => StopReason::EndTurn,
        Some("stop_sequence") => StopReason::StopSequence,
        Some("tool_calls" | "function_call" | "tool") => {
            StopReason::Other("the server reported tool calls but sent none".to_owned())
        }
        Some(other) => StopReason::Other(other.to_owned()),
        None => StopReason::Other("missing".to_owned()),
    }
}

fn usage(value: &Value) -> Usage {
    Usage {
        input_tokens: value["prompt_tokens"].as_u64().unwrap_or(0),
        output_tokens: value["completion_tokens"].as_u64().unwrap_or(0),
    }
}

fn parse_success(
    text: &str,
    prompted: bool,
    tools: &[ToolDefinition],
) -> std::result::Result<Completion, Failure> {
    let unparseable = || {
        Failure::fatal(Error::internal(
            "the model API returned a response that could not be parsed",
        ))
    };
    let value: Value = serde_json::from_str(text).map_err(|_| unparseable())?;
    let choice = value["choices"].get(0).ok_or_else(unparseable)?;
    let message = &choice["message"];
    let text = content_text(&message["content"]);
    let mut content = Vec::new();
    if prompted {
        content = prompted::extract(&text, tools);
    } else if !text.is_empty() {
        content.push(ContentBlock::text(text));
    }
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        content.push(ContentBlock::ToolUse {
            id: call["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map_or_else(new_call_id, str::to_owned),
            name: call["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            input: parse_arguments(&call["function"]["arguments"]),
        });
    }
    let has_calls = content
        .iter()
        .any(|block| matches!(block, ContentBlock::ToolUse { .. }));
    Ok(Completion {
        stop_reason: stop_reason(
            choice["finish_reason"].as_str(),
            has_calls,
            message["refusal"].as_str().map(str::to_owned),
        ),
        content,
        usage: usage(&value["usage"]),
        model: value["model"].as_str().unwrap_or_default().to_owned(),
    })
}

/// A tool call being assembled from stream deltas.
#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
    object: Option<Value>,
}

/// Accumulates a streamed completion.
struct StreamState {
    prompted: bool,
    text: String,
    visible: VisibleText,
    calls: BTreeMap<u64, PartialCall>,
    finish_reason: Option<String>,
    refusal: String,
    usage: Usage,
    model: String,
    done: bool,
}

impl StreamState {
    fn new(prompted: bool) -> Self {
        Self {
            prompted,
            text: String::new(),
            visible: VisibleText::default(),
            calls: BTreeMap::new(),
            finish_reason: None,
            refusal: String::new(),
            usage: Usage::default(),
            model: String::new(),
            done: false,
        }
    }

    fn show(&mut self, text: String, sink: StreamSink<'_>, reported: &mut bool) {
        if !text.is_empty() {
            *reported = true;
            sink(StreamEvent::Text(text));
        }
    }

    fn apply(
        &mut self,
        data: &str,
        sink: StreamSink<'_>,
        reported: &mut bool,
        api_key: &str,
        budget: &mut ReplyBudget,
    ) -> std::result::Result<(), Failure> {
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let value: Value = serde_json::from_str(data).map_err(|_| {
            Failure::fatal(Error::internal(
                "the model API stream contained an event that could not be parsed",
            ))
        })?;
        if !value["error"].is_null() {
            let (kind, message) = error_details(data);
            return Err(Failure {
                error: Error::internal(format!(
                    "the model API reported an error during the stream ({}): {}",
                    sanitize(&kind, api_key),
                    sanitize(&message, api_key)
                )),
                retryable: !*reported,
                retry_after: None,
            });
        }
        if let Some(model) = value["model"].as_str() {
            model.clone_into(&mut self.model);
        }
        if value["usage"].is_object() {
            self.usage = usage(&value["usage"]);
        }
        let Some(choice) = value["choices"].get(0) else {
            return Ok(());
        };
        let delta = &choice["delta"];
        let piece = content_text(&delta["content"]);
        if !piece.is_empty() {
            budget.content(piece.len())?;
            self.text.push_str(&piece);
            let shown = if self.prompted {
                self.visible.push(&piece)
            } else {
                piece
            };
            self.show(shown, sink, reported);
        }
        if let Some(refusal) = delta["refusal"].as_str() {
            budget.content(refusal.len())?;
            self.refusal.push_str(refusal);
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            // Servers that omit `index` send each call whole: a fragment naming a call starts
            // a new one, anything else continues the last.
            let starts_call = call["id"].as_str().is_some_and(|id| !id.is_empty())
                || call["function"]["name"]
                    .as_str()
                    .is_some_and(|name| !name.is_empty());
            let last = self.calls.keys().next_back().copied();
            let index = match (call["index"].as_u64(), last) {
                (Some(index), _) => index,
                (None, Some(last)) if !starts_call => last,
                (None, Some(last)) => last + 1,
                (None, None) => 0,
            };
            if !self.calls.contains_key(&index) && self.calls.len() >= MAX_TOOL_CALLS {
                return Err(exceeded("tool calls", MAX_TOOL_CALLS));
            }
            let partial = self.calls.entry(index).or_default();
            if let Some(id) = call["id"].as_str().filter(|id| !id.is_empty()) {
                budget.content(id.len())?;
                id.clone_into(&mut partial.id);
            }
            let function = &call["function"];
            if let Some(name) = function["name"].as_str().filter(|name| !name.is_empty())
                && partial.name.is_empty()
            {
                name.clone_into(&mut partial.name);
                *reported = true;
                sink(StreamEvent::ToolCallStarted {
                    name: name.to_owned(),
                });
            }
            match &function["arguments"] {
                Value::String(fragment) => {
                    budget.content(fragment.len())?;
                    partial.arguments.push_str(fragment);
                }
                Value::Null => {}
                object => {
                    budget.content(object.to_string().len())?;
                    partial.object = Some(object.clone());
                }
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish_reason = Some(reason.to_owned());
        }
        Ok(())
    }

    fn into_completion(
        mut self,
        tools: &[ToolDefinition],
        sink: StreamSink<'_>,
        reported: &mut bool,
    ) -> Completion {
        let mut content = Vec::new();
        if self.prompted {
            let rest = self.visible.finish();
            self.show(rest, sink, reported);
            content = prompted::extract(&self.text, tools);
            for block in &content {
                if let ContentBlock::ToolUse { name, .. } = block {
                    sink(StreamEvent::ToolCallStarted { name: name.clone() });
                }
            }
        } else if !self.text.is_empty() {
            content.push(ContentBlock::text(std::mem::take(&mut self.text)));
        }
        for call in self.calls.into_values() {
            content.push(ContentBlock::ToolUse {
                id: if call.id.is_empty() {
                    new_call_id()
                } else {
                    call.id
                },
                name: call.name,
                input: call
                    .object
                    .unwrap_or_else(|| parse_arguments(&Value::String(call.arguments))),
            });
        }
        let has_calls = content
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolUse { .. }));
        Completion {
            stop_reason: stop_reason(self.finish_reason.as_deref(), has_calls, Some(self.refusal)),
            content,
            usage: self.usage,
            model: self.model,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> AiSettings {
        AiSettings {
            provider: corlith_core::settings::AiProvider::OpenaiCompatible,
            base_url: Some("http://127.0.0.1:11434/v1/".into()),
            model: Some("qwen3".into()),
            ..AiSettings::default()
        }
    }

    fn tool() -> ToolDefinition {
        ToolDefinition {
            name: "submit".into(),
            description: "Submit".into(),
            input_schema: json!({"type": "object"}),
        }
    }

    fn request() -> CompletionRequest {
        CompletionRequest {
            system: "sys".into(),
            messages: vec![
                Message::user(vec![ContentBlock::text("hi")]),
                Message::assistant(vec![
                    ContentBlock::Opaque(json!({"type": "thinking"})),
                    ContentBlock::text("calling"),
                    ContentBlock::ToolUse {
                        id: "c1".into(),
                        name: "submit".into(),
                        input: json!({"n": 1}),
                    },
                    ContentBlock::ToolUse {
                        id: "c2".into(),
                        name: "submit".into(),
                        input: Value::String("{bad".into()),
                    },
                ]),
                Message::user(vec![
                    ContentBlock::tool_result("c1", "bad", true),
                    ContentBlock::tool_result("c2", "ok", false),
                    ContentBlock::text("please fix"),
                ]),
            ],
            tools: vec![tool()],
            max_tokens: 99,
            data: crate::SiteData::nothing(),
        }
    }

    #[test]
    fn configuration_errors_are_clear() {
        let mut missing_url = settings();
        missing_url.base_url = None;
        let error = OpenAiCompatibleProvider::new(&missing_url).expect_err("no url");
        assert!(error.to_string().contains("ai.base_url"), "{error}");
        let mut missing_model = settings();
        missing_model.model = Some(" ".into());
        let error = OpenAiCompatibleProvider::new(&missing_model).expect_err("no model");
        assert!(error.to_string().contains("ai.model"), "{error}");
        let mut bad_key = settings();
        bad_key.api_key = Some("a\nsecret-part".into());
        let error = OpenAiCompatibleProvider::new(&bad_key).expect_err("bad key");
        assert!(!error.to_string().contains("secret-part"));
    }

    #[test]
    fn builders_and_debug() {
        let mut keyed = settings();
        keyed.api_key = Some("sk-local-secret".into());
        keyed.timeout_secs = Some(5);
        keyed.max_retries = Some(4);
        let provider = OpenAiCompatibleProvider::new(&keyed)
            .expect("configured")
            .with_base_url("http://x/v1/")
            .with_timeout(Duration::from_secs(1))
            .with_retry_policy(RetryPolicy::default())
            .with_tool_calling(AiToolCalling::Prompted);
        assert_eq!(provider.base_url(), "http://x/v1");
        assert_eq!(provider.model(), "qwen3");
        let debug = format!("{provider:?}");
        assert!(
            !debug.contains("sk-local-secret") && debug.contains("[redacted]"),
            "{debug}"
        );
        let plain = OpenAiCompatibleProvider::new(&settings()).expect("configured");
        assert_eq!(plain.base_url(), "http://127.0.0.1:11434/v1");
        assert_eq!(plain.timeout, Duration::from_secs(600));
        assert!(format!("{plain:?}").contains("api_key: None"));
    }

    #[test]
    fn native_request_body() {
        let provider = OpenAiCompatibleProvider::new(&settings()).expect("configured");
        let body = provider.request_body(&request(), false);
        assert_eq!(body["model"], "qwen3");
        assert_eq!(body["max_tokens"], 99);
        assert!(body.get("stream").is_none() && body.get("stream_options").is_none());
        assert!(body.get("tool_choice").is_none());
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(
            body["tools"][0]["function"]["parameters"],
            json!({"type": "object"})
        );
        assert!(body["tools"][0]["function"].get("strict").is_none());
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(messages[0], json!({"role": "system", "content": "sys"}));
        assert_eq!(messages[1], json!({"role": "user", "content": "hi"}));
        assert_eq!(messages[2]["role"], "assistant");
        assert_eq!(messages[2]["content"], "calling");
        assert_eq!(
            messages[2]["tool_calls"][0]["function"]["arguments"],
            "{\"n\":1}"
        );
        assert_eq!(
            messages[2]["tool_calls"][1]["function"]["arguments"],
            "{bad"
        );
        assert_eq!(
            messages[3],
            json!({"role": "tool", "tool_call_id": "c1", "content": "Error: bad"})
        );
        assert_eq!(messages[4]["content"], "ok");
        assert_eq!(
            messages[5],
            json!({"role": "user", "content": "please fix"})
        );

        let streamed = provider
            .with_max_completion_tokens(true)
            .with_strict_tools(true)
            .request_body(&request(), true);
        assert_eq!(streamed["stream"], true);
        assert_eq!(streamed["stream_options"]["include_usage"], true);
        assert_eq!(streamed["max_completion_tokens"], 99);
        assert!(streamed.get("max_tokens").is_none());
        assert_eq!(streamed["tools"][0]["function"]["strict"], true);

        let empty = OpenAiCompatibleProvider::new(&settings())
            .expect("configured")
            .request_body(
                &CompletionRequest {
                    system: " ".into(),
                    messages: vec![Message::assistant(vec![])],
                    tools: vec![],
                    max_tokens: 1,
                    data: crate::SiteData::nothing(),
                },
                false,
            );
        assert_eq!(
            empty["messages"],
            json!([{"role": "assistant", "content": null}])
        );
        assert!(empty.get("tools").is_none());
    }

    #[test]
    fn prompted_request_body() {
        let provider = OpenAiCompatibleProvider::new(&settings())
            .expect("configured")
            .with_tool_calling(AiToolCalling::Prompted);
        let body = provider.request_body(&request(), false);
        assert!(body.get("tools").is_none());
        let messages = body["messages"].as_array().expect("messages");
        assert!(
            messages[0]["content"]
                .as_str()
                .expect("system")
                .contains("## Calling tools")
        );
        let assistant = messages[2]["content"].as_str().expect("text");
        assert!(
            assistant.contains("calling\n\n<tool_call name=\"submit\">\n{\"n\":1}\n</tool_call>")
        );
        assert!(messages[2].get("tool_calls").is_none());
        let user = messages[3]["content"].as_str().expect("text");
        assert!(user.contains("<tool_result id=\"c1\" status=\"error\">\nbad\n</tool_result>"));
        assert!(user.ends_with("please fix"));
        assert_eq!(messages.len(), 4);
    }

    #[test]
    fn parses_native_replies_and_server_quirks() {
        let reply = json!({
            "model": "qwen3",
            "choices": [{"index": 0, "finish_reason": "stop", "message": {
                "role": "assistant",
                "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}],
                "tool_calls": [
                    {"id": "x1", "type": "function", "function": {"name": "submit", "arguments": "{\"n\":2}"}},
                    {"function": {"name": "submit", "arguments": {"n": 3}}},
                    {"id": "", "function": {"name": "submit", "arguments": "{oops"}},
                    {"function": {"name": "submit", "arguments": ""}},
                    {"function": {"name": "submit"}}
                ]
            }}]
        });
        let completion = parse_success(&reply.to_string(), false, &[]).expect("parses");
        assert_eq!(
            completion.stop_reason,
            StopReason::ToolUse,
            "stop + tool calls"
        );
        assert_eq!(completion.text(), "ab");
        assert_eq!(completion.usage, Usage::default(), "missing usage");
        let calls: Vec<_> = completion.tool_uses().collect();
        assert_eq!(calls[0], ("x1", "submit", &json!({"n": 2})));
        assert_eq!(calls[1].2, &json!({"n": 3}));
        assert!(calls[1].0.starts_with("call_"), "generated id");
        assert!(calls[2].0.starts_with("call_"));
        assert_eq!(calls[2].2, &json!("{oops"));
        assert_eq!(calls[3].2, &json!({}));
        assert_eq!(calls[4].2, &json!({}));

        let prompted = json!({"choices": [{"finish_reason": "stop", "message": {
            "content": "ok <tool_call name=\"submit\">{\"n\": 1}</tool_call>"}}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 4}});
        let completion = parse_success(&prompted.to_string(), true, &[tool()]).expect("parses");
        assert_eq!(completion.stop_reason, StopReason::ToolUse);
        assert_eq!(
            completion.usage,
            Usage {
                input_tokens: 3,
                output_tokens: 4
            }
        );
        assert_eq!(
            completion.tool_uses().next().expect("call").2,
            &json!({"n": 1})
        );

        for bad in ["not json", "{}", "{\"choices\": []}"] {
            assert!(parse_success(bad, false, &[]).is_err(), "{bad}");
        }
    }

    #[test]
    fn finish_reasons_and_refusals() {
        assert_eq!(stop_reason(Some("stop"), false, None), StopReason::EndTurn);
        assert_eq!(
            stop_reason(Some("eos_token"), false, None),
            StopReason::EndTurn
        );
        assert_eq!(
            stop_reason(Some("stop_sequence"), false, None),
            StopReason::StopSequence
        );
        assert_eq!(
            stop_reason(Some("length"), true, None),
            StopReason::MaxTokens
        );
        assert_eq!(stop_reason(Some("tool"), true, None), StopReason::ToolUse);
        assert_eq!(stop_reason(None, true, None), StopReason::ToolUse);
        assert!(matches!(
            stop_reason(Some("tool_calls"), false, None),
            StopReason::Other(_)
        ));
        assert_eq!(
            stop_reason(Some("weird"), false, None),
            StopReason::Other("weird".into())
        );
        assert_eq!(
            stop_reason(None, false, None),
            StopReason::Other("missing".into())
        );
        assert_eq!(
            stop_reason(Some("content_filter"), false, None),
            StopReason::Refusal {
                category: Some("content_filter".into())
            }
        );
        assert!(matches!(
            stop_reason(Some("stop"), false, Some("I can't help".into())),
            StopReason::Refusal { category: Some(c) } if c.contains("I can't help")
        ));
        assert_eq!(
            stop_reason(Some("stop"), false, Some(" ".into())),
            StopReason::EndTurn
        );
    }

    #[test]
    fn error_bodies_of_every_server() {
        let cases = [
            (
                r#"{"error":{"message":"m","type":"invalid_request_error","param":null,"code":null}}"#,
                "invalid_request_error",
                "m",
            ),
            (r#"{"error":{"message":"m","code":429}}"#, "429", "m"),
            (
                r#"{"error":{"message":"m","type":null,"code":"429"}}"#,
                "429",
                "m",
            ),
            (r#"{"error":{}}"#, "unknown_error", ""),
            (
                r#"{"error":"Input validation error","error_type":"validation"}"#,
                "validation",
                "Input validation error",
            ),
            (r#"{"error":"model not found"}"#, "error", "model not found"),
            (r#"{"detail":"Not Found"}"#, "unknown_error", "Not Found"),
            (r#"{"message":"nope"}"#, "unknown_error", "nope"),
            ("<html>", "unknown_error", ""),
        ];
        for (body, kind, message) in cases {
            assert_eq!(
                error_details(body),
                (kind.to_owned(), message.to_owned()),
                "{body}"
            );
        }
    }

    #[test]
    fn rejected_tools_point_at_the_prompted_mode() {
        let provider = OpenAiCompatibleProvider::new(&settings()).expect("configured");
        let headers = HeaderMap::new();
        let failure = provider.api_failure(
            400,
            &headers,
            r#"{"error":{"message":"registry.ollama.ai/library/gemma does not support tools","type":"invalid_request_error"}}"#,
        );
        assert!(matches!(failure.error, Error::Config(_)));
        assert!(
            failure
                .error
                .to_string()
                .contains("ai.tool_calling = \"prompted\"")
        );
        assert!(!failure.retryable);
        let other = provider.api_failure(400, &headers, r#"{"error":"bad request"}"#);
        assert!(matches!(other.error, Error::Internal(_)));
        let prompted = provider.with_tool_calling(AiToolCalling::Prompted);
        let failure = prompted.api_failure(400, &headers, r#"{"error":"tools unsupported"}"#);
        assert!(matches!(failure.error, Error::Internal(_)));
    }

    fn stream(
        prompted: bool,
        events: &[&str],
    ) -> (std::result::Result<Completion, Failure>, Vec<StreamEvent>) {
        let mut state = StreamState::new(prompted);
        let mut seen = Vec::new();
        let mut reported = false;
        for data in events {
            if let Err(failure) = state.apply(
                data,
                &mut |event| seen.push(event),
                &mut reported,
                "sk-x",
                &mut ReplyBudget::default(),
            ) {
                return (Err(failure), seen);
            }
        }
        let completion =
            state.into_completion(&[tool()], &mut |event| seen.push(event), &mut reported);
        (Ok(completion), seen)
    }

    #[test]
    fn streamed_tool_calls_are_assembled_by_index() {
        let (completion, seen) = stream(
            false,
            &[
                r#"{"model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"Hel"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"content":"lo"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"submit","arguments":""}}]}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"n\":"}}]}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"5}"}}]}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"function":{"name":"submit","arguments":{"n":6}}}]}}]}"#,
                r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
                r#"{"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":8}}"#,
                "[DONE]",
            ],
        );
        let completion = completion.expect("assembled");
        assert_eq!(completion.model, "m");
        assert_eq!(completion.text(), "Hello");
        assert_eq!(completion.stop_reason, StopReason::ToolUse);
        assert_eq!(
            completion.usage,
            Usage {
                input_tokens: 7,
                output_tokens: 8
            }
        );
        let calls: Vec<_> = completion.tool_uses().collect();
        assert_eq!(calls[0], ("c1", "submit", &json!({"n": 5})));
        assert_eq!(calls[1].2, &json!({"n": 6}));
        assert_eq!(
            seen,
            [
                StreamEvent::Text("Hel".into()),
                StreamEvent::Text("lo".into()),
                StreamEvent::ToolCallStarted {
                    name: "submit".into()
                },
                StreamEvent::ToolCallStarted {
                    name: "submit".into()
                },
            ]
        );
    }

    #[test]
    fn prompted_streams_hide_the_markup() {
        let (completion, seen) = stream(
            true,
            &[
                r#"{"choices":[{"delta":{"content":"Here. <tool_"}}]}"#,
                r#"{"choices":[{"delta":{"content":"call name=\"submit\">{\"n\":1}</tool_call>"},"finish_reason":"stop"}]}"#,
            ],
        );
        let completion = completion.expect("assembled");
        assert_eq!(completion.stop_reason, StopReason::ToolUse);
        assert_eq!(
            completion.tool_uses().next().expect("call").2,
            &json!({"n": 1})
        );
        assert_eq!(
            seen,
            [
                StreamEvent::Text("Here. ".into()),
                StreamEvent::ToolCallStarted {
                    name: "submit".into()
                },
            ]
        );
        let (completion, seen) = stream(
            true,
            &[r#"{"choices":[{"delta":{"content":"a <"},"finish_reason":"stop"}]}"#],
        );
        assert_eq!(completion.expect("ok").text(), "a <");
        assert_eq!(
            seen,
            [
                StreamEvent::Text("a ".into()),
                StreamEvent::Text("<".into())
            ]
        );
    }

    #[test]
    fn stream_errors_and_refusals() {
        let (result, _) = stream(
            false,
            &[r#"{"error":{"message":"overloaded sk-x","type":"server_error"}}"#],
        );
        let failure = result.expect_err("error");
        assert!(failure.retryable);
        let text = failure.error.to_string();
        assert!(
            text.contains("server_error") && !text.contains("sk-x"),
            "{text}"
        );
        let (result, _) = stream(
            false,
            &[
                r#"{"choices":[{"delta":{"content":"x"}}]}"#,
                r#"{"error":"boom"}"#,
            ],
        );
        assert!(!result.expect_err("error").retryable, "text already shown");
        let (result, _) = stream(false, &["not json"]);
        assert!(result.is_err());
        let (result, _) = stream(
            false,
            &[r#"{"choices":[{"delta":{"refusal":"No."},"finish_reason":"stop"}]}"#],
        );
        assert!(matches!(
            result.expect("ok").stop_reason,
            StopReason::Refusal { .. }
        ));
    }
}
