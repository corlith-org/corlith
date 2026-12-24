//! Provider-neutral conversation types and the [`ModelProvider`] trait.
//!
//! Everything else in this crate talks to a model only through [`ModelProvider`], so another
//! hosted provider or a local model can be added without touching the assistant.

use async_trait::async_trait;
use corlith_core::settings::DataClass;
use corlith_core::{Error, Result};
use serde_json::Value;

use crate::gateway::CheckedRequest;

/// Who authored a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

/// One block of message content.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBlock {
    Text {
        text: String,
    },
    /// The model asks for a tool to be run with `input` (already parsed JSON).
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    /// The answer to a [`ContentBlock::ToolUse`] with the same id.
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// A provider-specific block (for example a thinking block) that the caller does not
    /// interpret but must send back unchanged when it replays the conversation.
    Opaque(Value),
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn tool_result(
        tool_use_id: impl Into<String>,
        content: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self::ToolResult {
            tool_use_id: tool_use_id.into(),
            content: content.into(),
            is_error,
        }
    }
}

/// One conversation turn.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

impl Message {
    pub fn user(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::User,
            content,
        }
    }

    pub fn assistant(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::Assistant,
            content,
        }
    }
}

/// A tool the model may call. `input_schema` is a JSON Schema object.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Everything a provider needs for one model turn.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletionRequest {
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    pub max_tokens: u32,
    /// Every class of site data in it (empty: none, which its maker states by writing so). What
    /// the data policy judges it by ([`crate::gateway`]).
    pub data: Vec<DataClass>,
}

/// Why the model stopped generating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    StopSequence,
    /// Output hit `max_tokens`; any tool input in the turn may be truncated.
    MaxTokens,
    /// A server-side loop paused; the turn is not finished.
    PauseTurn,
    /// The model (or a safety classifier) declined.
    Refusal {
        category: Option<String>,
    },
    Other(String),
}

/// Token accounting for one or more turns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
    }
}

/// The model's reply to a [`CompletionRequest`].
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub content: Vec<ContentBlock>,
    pub stop_reason: StopReason,
    pub usage: Usage,
    pub model: String,
}

impl Completion {
    /// Concatenated text blocks.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `(id, name, input)` of every tool call in the reply.
    pub fn tool_uses(&self) -> impl Iterator<Item = (&str, &str, &Value)> {
        self.content.iter().filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, input } => Some((id.as_str(), name.as_str(), input)),
            _ => None,
        })
    }

    /// The single place where unfinished or declined turns become errors.
    ///
    /// Providers call this before returning, so `ModelProvider::complete` only ever yields
    /// turns that ended normally (`end_turn`, `tool_use`, `stop_sequence`). A truncated or
    /// refused turn must never be mistaken for a usable answer: a truncated tool input often
    /// still parses as valid JSON.
    pub fn into_finished(self) -> Result<Self> {
        match &self.stop_reason {
            StopReason::EndTurn | StopReason::ToolUse | StopReason::StopSequence => Ok(self),
            StopReason::MaxTokens => Err(Error::internal(
                "the model's reply was cut off at the max_tokens limit; raise max_tokens or ask for a smaller plugin",
            )),
            StopReason::Refusal { category } => Err(Error::access_denied(match category {
                Some(category) => format!("the model declined this request (category: {category})"),
                None => "the model declined this request".to_owned(),
            })),
            StopReason::PauseTurn => Err(Error::internal("the model paused its turn unexpectedly")),
            StopReason::Other(reason) => Err(Error::internal(format!(
                "the model stopped for an unrecognised reason: {reason}"
            ))),
        }
    }
}

/// Something that happened while a streamed turn was generated.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamEvent {
    /// More visible text, in order. Concatenated, the fragments equal [`Completion::text`]
    /// without the separators between blocks.
    Text(String),
    /// The model started a tool call (its input follows and is not streamed to callers).
    ToolCallStarted { name: String },
}

/// Receives [`StreamEvent`]s as they arrive.
pub type StreamSink<'a> = &'a mut (dyn FnMut(StreamEvent) + Send);

/// A source of model completions. It takes only what the gateway let through
/// ([`CheckedRequest`]): ask through a [`crate::ModelGateway`].
///
/// `ToolUse::input` is the parsed tool input. A provider whose API returned input that is
/// not valid JSON passes it on as a [`Value::String`] holding the raw text, so callers must
/// validate every tool input (the plugin assistant does) rather than trust its shape.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Run one model turn. Returns `Ok` only for finished turns (see
    /// [`Completion::into_finished`]).
    async fn complete(&self, request: CheckedRequest) -> Result<Completion>;

    /// Run one model turn, reporting text as it is generated. Returns the same
    /// [`Completion`] as [`ModelProvider::complete`].
    ///
    /// The default implementation runs [`ModelProvider::complete`] and reports the whole
    /// reply at the end, so every provider supports it; providers with a streaming API
    /// override it. A streamed turn is retried only when it fails before anything was
    /// reported, so callers never see text twice.
    async fn complete_streaming(
        &self,
        request: CheckedRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        let completion = self.complete(request).await?;
        report_completion(&completion, sink);
        Ok(completion)
    }
}

/// Report a finished completion's blocks to `sink`, as a non-streaming provider would.
pub(crate) fn report_completion(completion: &Completion, sink: StreamSink<'_>) {
    for block in &completion.content {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                sink(StreamEvent::Text(text.clone()))
            }
            ContentBlock::ToolUse { name, .. } => {
                sink(StreamEvent::ToolCallStarted { name: name.clone() })
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn completion(stop_reason: StopReason) -> Completion {
        Completion {
            content: vec![
                ContentBlock::text("a"),
                ContentBlock::Opaque(json!({"type": "thinking"})),
                ContentBlock::ToolUse {
                    id: "t1".into(),
                    name: "tool".into(),
                    input: json!({"x": 1}),
                },
                ContentBlock::text("b"),
            ],
            stop_reason,
            usage: Usage::default(),
            model: "m".into(),
        }
    }

    #[test]
    fn helpers_extract_text_and_tool_calls() {
        let completion = completion(StopReason::ToolUse);
        assert_eq!(completion.text(), "a\nb");
        let calls: Vec<_> = completion.tool_uses().collect();
        assert_eq!(calls, [("t1", "tool", &json!({"x": 1}))]);
    }

    #[test]
    fn only_finished_turns_are_ok() {
        for reason in [
            StopReason::EndTurn,
            StopReason::ToolUse,
            StopReason::StopSequence,
        ] {
            assert!(completion(reason).into_finished().is_ok());
        }
        let cases = [
            (StopReason::MaxTokens, "max_tokens"),
            (StopReason::PauseTurn, "paused"),
            (StopReason::Other("weird".into()), "weird"),
            (
                StopReason::Refusal {
                    category: Some("cyber".into()),
                },
                "category: cyber",
            ),
            (StopReason::Refusal { category: None }, "declined"),
        ];
        for (reason, needle) in cases {
            let error = completion(reason)
                .into_finished()
                .expect_err("not finished");
            assert!(error.to_string().contains(needle), "{error}");
        }
        assert!(matches!(
            completion(StopReason::Refusal { category: None }).into_finished(),
            Err(Error::AccessDenied(_))
        ));
    }

    struct Fixed(Completion);

    #[async_trait]
    impl ModelProvider for Fixed {
        async fn complete(&self, _request: CheckedRequest) -> Result<Completion> {
            self.0.clone().into_finished()
        }
    }

    #[tokio::test]
    async fn default_streaming_reports_the_whole_reply() {
        let provider = Fixed(completion(StopReason::ToolUse));
        let mut events = Vec::new();
        let request = CheckedRequest::testing(CompletionRequest {
            system: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 1,
            data: vec![],
        });
        let reply = provider
            .complete_streaming(request.clone(), &mut |event| events.push(event))
            .await
            .expect("ok");
        assert_eq!(reply.text(), "a\nb");
        assert_eq!(
            events,
            [
                StreamEvent::Text("a".into()),
                StreamEvent::ToolCallStarted {
                    name: "tool".into()
                },
                StreamEvent::Text("b".into()),
            ]
        );
        let failing = Fixed(completion(StopReason::MaxTokens));
        let mut count = 0;
        assert!(
            failing
                .complete_streaming(request, &mut |_| count += 1)
                .await
                .is_err()
        );
        assert_eq!(count, 0, "nothing is reported for an unfinished turn");
    }

    #[test]
    fn usage_accumulates_and_builders_set_roles() {
        let mut total = Usage::default();
        total.add(Usage {
            input_tokens: 2,
            output_tokens: 3,
        });
        total.add(Usage {
            input_tokens: 1,
            output_tokens: 1,
        });
        assert_eq!(
            total,
            Usage {
                input_tokens: 3,
                output_tokens: 4
            }
        );
        assert_eq!(Message::user(vec![]).role, Role::User);
        assert_eq!(Message::assistant(vec![]).role, Role::Assistant);
        assert_eq!(
            ContentBlock::tool_result("id", "ok", false),
            ContentBlock::ToolResult {
                tool_use_id: "id".into(),
                content: "ok".into(),
                is_error: false
            }
        );
    }
}
