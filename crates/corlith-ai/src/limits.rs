//! The one set of bounds on a model reply (security review N8), shared by every provider and
//! every way a reply arrives: streamed or whole, native tool calls or the prompted fallback.
//!
//! A model server is not trusted to end its reply. Each attempt keeps a [`ReplyBudget`]: the
//! raw bytes and events received, and the content kept (text, tool-call input, thinking).
//! Crossing any limit ends the attempt with an error that is never retried (a hostile server
//! would only repeat it). A finished reply is checked once more by [`check_reply`], which also
//! bounds the number of tool calls and content blocks. The whole reply, retries and backoff
//! included, is time-boxed by the providers with [`DEFAULT_REPLY_DEADLINE`].

use std::time::Duration;

use corlith_core::Error;

use crate::provider::{Completion, ContentBlock};
use crate::retry::Failure;

/// Most content a reply may carry: text, tool-call input and other blocks together. A draft
/// is at most a few hundred KiB; JSON escaping can double that.
pub const MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;
/// Most bytes read from the wire for one attempt (event framing included).
pub const MAX_WIRE_BYTES: usize = 32 * 1024 * 1024;
/// Most server-sent events in one attempt (a reply of `max_tokens` tokens is one event per
/// token or so).
pub const MAX_EVENTS: usize = 200_000;
/// Most tool calls in one reply. The assistant uses exactly one.
pub const MAX_TOOL_CALLS: usize = 8;
/// Most content blocks (text, tool calls, thinking) in one reply.
pub const MAX_BLOCKS: usize = 64;
/// Default limit for a whole reply, every retry and backoff included.
pub const DEFAULT_REPLY_DEADLINE: Duration = Duration::from_secs(15 * 60);

/// A limit error: fatal (never retried).
pub(crate) fn exceeded(what: &str, limit: usize) -> Failure {
    Failure::fatal(Error::internal(format!(
        "the model's reply exceeded the limit of {limit} {what}"
    )))
}

/// The running totals of one attempt.
#[derive(Debug, Default)]
pub(crate) struct ReplyBudget {
    wire: usize,
    events: usize,
    content: usize,
}

impl ReplyBudget {
    /// `bytes` more arrived from the server.
    pub(crate) fn wire(&mut self, bytes: usize) -> Result<(), Failure> {
        self.wire = self.wire.saturating_add(bytes);
        if self.wire > MAX_WIRE_BYTES {
            return Err(exceeded("bytes received", MAX_WIRE_BYTES));
        }
        Ok(())
    }

    /// One more event was decoded.
    pub(crate) fn event(&mut self) -> Result<(), Failure> {
        self.events += 1;
        if self.events > MAX_EVENTS {
            return Err(exceeded("events", MAX_EVENTS));
        }
        Ok(())
    }

    /// `bytes` more content is kept.
    pub(crate) fn content(&mut self, bytes: usize) -> Result<(), Failure> {
        self.content = self.content.saturating_add(bytes);
        if self.content > MAX_REPLY_BYTES {
            return Err(exceeded("content bytes", MAX_REPLY_BYTES));
        }
        Ok(())
    }
}

/// Size of a block's content as it counts against [`MAX_REPLY_BYTES`].
fn block_bytes(block: &ContentBlock) -> usize {
    match block {
        ContentBlock::Text { text } => text.len(),
        ContentBlock::ToolUse { id, name, input } => {
            id.len() + name.len() + serde_json::to_string(input).map_or(0, |text| text.len())
        }
        ContentBlock::ToolResult { content, .. } => content.len(),
        ContentBlock::Opaque(value) => serde_json::to_string(value).map_or(0, |text| text.len()),
    }
}

/// The checks every finished reply passes, however it arrived.
pub(crate) fn check_reply(completion: &Completion) -> Result<(), Failure> {
    if completion.content.len() > MAX_BLOCKS {
        return Err(exceeded("content blocks", MAX_BLOCKS));
    }
    if completion.tool_uses().count() > MAX_TOOL_CALLS {
        return Err(exceeded("tool calls", MAX_TOOL_CALLS));
    }
    let total = completion
        .content
        .iter()
        .map(block_bytes)
        .fold(0usize, usize::saturating_add);
    if total > MAX_REPLY_BYTES {
        return Err(exceeded("content bytes", MAX_REPLY_BYTES));
    }
    Ok(())
}

/// Run `reply` (a whole reply, retries included) with `deadline` as its wall-clock limit.
pub(crate) async fn within<T>(
    deadline: Duration,
    reply: impl std::future::Future<Output = corlith_core::Result<T>>,
) -> corlith_core::Result<T> {
    tokio::time::timeout(deadline, reply)
        .await
        .unwrap_or_else(|_| Err(deadline_error(deadline)))
}

/// The error for a reply that outlived `deadline`.
pub(crate) fn deadline_error(deadline: Duration) -> Error {
    Error::internal(format!(
        "the model did not finish its reply within {} s",
        deadline.as_secs_f64()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{StopReason, Usage};
    use serde_json::json;

    fn reply(content: Vec<ContentBlock>) -> Completion {
        Completion {
            content,
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
            model: "m".into(),
        }
    }

    fn call() -> ContentBlock {
        ContentBlock::ToolUse {
            id: "i".into(),
            name: "n".into(),
            input: json!({}),
        }
    }

    #[test]
    fn budgets_stop_at_each_limit() {
        let mut budget = ReplyBudget::default();
        assert!(budget.wire(MAX_WIRE_BYTES).is_ok());
        assert!(budget.wire(1).is_err());
        let mut budget = ReplyBudget::default();
        for _ in 0..MAX_EVENTS {
            assert!(budget.event().is_ok());
        }
        let error = budget.event().expect_err("too many");
        assert!(!error.retryable);
        assert!(
            error.error.to_string().contains("limit of"),
            "{}",
            error.error
        );
        let mut budget = ReplyBudget::default();
        assert!(budget.content(MAX_REPLY_BYTES).is_ok());
        assert!(
            budget.content(usize::MAX).is_err(),
            "saturates, never wraps"
        );
    }

    #[test]
    fn finished_replies_are_bounded() {
        assert!(check_reply(&reply(vec![call(); MAX_TOOL_CALLS])).is_ok());
        let error = check_reply(&reply(vec![call(); MAX_TOOL_CALLS + 1])).expect_err("calls");
        assert!(error.error.to_string().contains("tool calls"));
        let error =
            check_reply(&reply(vec![ContentBlock::text(""); MAX_BLOCKS + 1])).expect_err("blocks");
        assert!(error.error.to_string().contains("content blocks"));
        let big = "x".repeat(MAX_REPLY_BYTES / 2 + 1);
        for block in [
            ContentBlock::text(big.clone()),
            ContentBlock::tool_result("t", big.clone(), false),
            ContentBlock::Opaque(json!({ "thinking": big })),
        ] {
            assert!(check_reply(&reply(vec![block.clone(), block])).is_err());
        }
        assert!(
            deadline_error(Duration::from_secs(2))
                .to_string()
                .contains("2 s")
        );
    }
}
