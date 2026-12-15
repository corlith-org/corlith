//! Tool calling for models served without it: the tools are described in the system prompt
//! and the model writes each call as a delimited block,
//!
//! ```text
//! <tool_call name="submit_plugin_draft">
//! {"summary": "...", "files": [...], "delete": [], "capabilities": []}
//! </tool_call>
//! ```
//!
//! which is turned back into a provider-neutral [`ContentBlock::ToolUse`]. The JSON is not
//! trusted: input that does not parse is passed on as the raw text (a `Value::String`), and
//! the plugin assistant validates every input strictly against the tool's schema, sending
//! any problem back to the model through its normal repair loop.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::limits::MAX_TOOL_CALLS;
use crate::provider::{ContentBlock, ToolDefinition};

const OPEN: &str = "<tool_call";
const CLOSE: &str = "</tool_call>";

/// The system-prompt section describing the tools and the block format.
pub(crate) fn instructions(tools: &[ToolDefinition]) -> String {
    let mut text = String::from(
        "\n\n## Calling tools\nThis model has no native tool calling. To call a tool, write \
exactly one block in this form and nothing after it:\n\n<tool_call name=\"TOOL_NAME\">\n\
{ ...the tool input as one JSON object... }\n</tool_call>\n\nThe input must be valid JSON that \
matches the tool's input schema exactly: every required field, no other fields. Do not wrap \
it in Markdown fences. Results come back in <tool_result> blocks.\n\nAvailable tools:\n",
    );
    for tool in tools {
        let _ = write!(
            text,
            "\n### {name}\n{description}\nInput schema:\n{schema}\n",
            name = tool.name,
            description = tool.description,
            schema = tool.input_schema,
        );
    }
    text
}

/// A tool call as the model is asked to write it, for replaying history.
pub(crate) fn render_call(name: &str, input: &Value) -> String {
    let body = match input {
        Value::String(raw) => raw.clone(),
        other => other.to_string(),
    };
    format!("{OPEN} name={}>\n{body}\n{CLOSE}", json!(name))
}

/// A tool result, for the user turn that answers a call.
pub(crate) fn render_result(tool_use_id: &str, content: &str, is_error: bool) -> String {
    format!(
        "<tool_result id={} status=\"{}\">\n{content}\n</tool_result>",
        json!(tool_use_id),
        if is_error { "error" } else { "ok" }
    )
}

/// The text before the first tool-call block, for showing a streamed reply without the
/// markup. `tail` holds back a possible partial `<tool_call` at the end.
#[derive(Debug, Default)]
pub(crate) struct VisibleText {
    pending: String,
    hidden: bool,
}

impl VisibleText {
    /// Add streamed text; returns what may be shown now.
    pub(crate) fn push(&mut self, piece: &str) -> String {
        if self.hidden {
            return String::new();
        }
        self.pending.push_str(piece);
        if let Some(start) = self.pending.find(OPEN) {
            self.hidden = true;
            let visible = self.pending[..start].to_owned();
            self.pending.clear();
            return visible;
        }
        // Keep the longest suffix that could still grow into `<tool_call`.
        let keep = (1..OPEN.len())
            .rev()
            .find(|&len| {
                self.pending.len() >= len
                    && self.pending.is_char_boundary(self.pending.len() - len)
                    && OPEN.starts_with(&self.pending[self.pending.len() - len..])
            })
            .unwrap_or(0);
        let split = self.pending.len() - keep;
        let visible = self.pending[..split].to_owned();
        self.pending.drain(..split);
        visible
    }

    /// Whatever was held back, once the stream has ended.
    pub(crate) fn finish(&mut self) -> String {
        if self.hidden {
            String::new()
        } else {
            std::mem::take(&mut self.pending)
        }
    }
}

/// Split a reply into text and tool calls. `tools` supplies the name when a block omits it
/// and exactly one tool exists.
pub(crate) fn extract(text: &str, tools: &[ToolDefinition]) -> Vec<ContentBlock> {
    let mut blocks = Vec::new();
    let mut rest = text;
    let mut calls = 0usize;
    while let Some(start) = rest.find(OPEN) {
        // One call past the limit is enough for the reply check to refuse the reply; the rest
        // of the text is not turned into blocks (security review N8).
        if calls > MAX_TOOL_CALLS {
            return blocks;
        }
        calls += 1;
        let before = rest[..start].trim();
        if !before.is_empty() {
            blocks.push(ContentBlock::text(before));
        }
        let after_open = &rest[start + OPEN.len()..];
        let (attributes, body_and_rest) = after_open.split_once('>').unwrap_or((after_open, ""));
        let (body, remainder) = match body_and_rest.find(CLOSE) {
            Some(end) => (&body_and_rest[..end], &body_and_rest[end + CLOSE.len()..]),
            None => (body_and_rest, ""),
        };
        let name = attribute_name(attributes).unwrap_or_else(|| match tools {
            [only] => only.name.clone(),
            _ => String::new(),
        });
        let body = strip_fences(body.trim());
        let input = serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_owned()));
        blocks.push(ContentBlock::ToolUse {
            id: format!("call_{}", uuid::Uuid::new_v4().simple()),
            name,
            input,
        });
        rest = remainder;
    }
    let tail = rest.trim();
    if !tail.is_empty() {
        blocks.push(ContentBlock::text(tail));
    }
    blocks
}

/// `name="..."` (a JSON string) from the opening tag's attributes.
fn attribute_name(attributes: &str) -> Option<String> {
    let value = attributes.trim().strip_prefix("name=\"")?;
    let mut escaped = false;
    let end = value.char_indices().find_map(|(index, c)| {
        let closes = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        closes.then_some(index)
    })?;
    serde_json::from_str(&format!("\"{}\"", &value[..end])).ok()
}

/// Remove a surrounding Markdown code fence, which models add despite instructions.
fn strip_fences(body: &str) -> &str {
    let Some(inner) = body.strip_prefix("```") else {
        return body;
    };
    let inner = inner.split_once('\n').map_or("", |(_, rest)| rest);
    inner.strip_suffix("```").unwrap_or(inner).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> ToolDefinition {
        ToolDefinition {
            name: name.into(),
            description: format!("{name} description"),
            input_schema: json!({"type": "object"}),
        }
    }

    fn calls(blocks: &[ContentBlock]) -> Vec<(String, Value)> {
        blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolUse { name, input, .. } => Some((name.clone(), input.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn instructions_list_every_tool() {
        let text = instructions(&[tool("a"), tool("b")]);
        assert!(text.contains("### a\na description"));
        assert!(text.contains("### b"));
        assert!(text.contains("<tool_call name=\"TOOL_NAME\">"));
        assert!(text.contains("{\"type\":\"object\"}"));
    }

    #[test]
    fn round_trips_rendered_calls() {
        let input = json!({"summary": "s", "files": []});
        let rendered = render_call("submit", &input);
        let blocks = extract(&format!("Here you go.\n{rendered}\nDone."), &[]);
        assert_eq!(blocks[0], ContentBlock::text("Here you go."));
        assert_eq!(calls(&blocks), [("submit".to_owned(), input)]);
        assert_eq!(blocks[2], ContentBlock::text("Done."));
        let ContentBlock::ToolUse { id, .. } = &blocks[1] else {
            panic!("tool use");
        };
        assert!(id.starts_with("call_"));
        assert_eq!(
            render_call("x", &Value::String("{bad".into())),
            "<tool_call name=\"x\">\n{bad\n</tool_call>"
        );
        assert_eq!(
            render_result("call_1", "fix it", true),
            "<tool_result id=\"call_1\" status=\"error\">\nfix it\n</tool_result>"
        );
        assert!(render_result("c", "ok", false).contains("status=\"ok\""));
    }

    #[test]
    fn tolerates_fences_missing_names_and_truncation() {
        let only = [tool("submit")];
        let fenced = "<tool_call>\n```json\n{\"a\": 1}\n```\n</tool_call>";
        assert_eq!(
            calls(&extract(fenced, &only)),
            [("submit".to_owned(), json!({"a": 1}))]
        );
        let bare_fence = "<tool_call name=\"t\">```\n{\"a\": 2}```</tool_call>";
        assert_eq!(
            calls(&extract(bare_fence, &only)),
            [("t".to_owned(), json!({"a": 2}))]
        );
        let truncated = "<tool_call name=\"t\">\n{\"a\": ";
        assert_eq!(
            calls(&extract(truncated, &only)),
            [("t".to_owned(), Value::String("{\"a\":".into()))]
        );
        let unnamed_many = "<tool_call>{}</tool_call>";
        assert_eq!(
            calls(&extract(unnamed_many, &[tool("a"), tool("b")])),
            [(String::new(), json!({}))]
        );
        let escaped = "<tool_call name=\"a\\\"b\">{}</tool_call>";
        assert_eq!(
            calls(&extract(escaped, &[])),
            [("a\"b".to_owned(), json!({}))]
        );
        let unquoted = "<tool_call name=abc>{}</tool_call>";
        assert_eq!(calls(&extract(unquoted, &[])), [(String::new(), json!({}))]);
        let unterminated_attr = "<tool_call name=\"abc>{}</tool_call>";
        assert_eq!(calls(&extract(unterminated_attr, &[])).len(), 1);
        let no_close = "<tool_call";
        assert_eq!(
            calls(&extract(no_close, &only)),
            [("submit".to_owned(), Value::String(String::new()))]
        );
        assert_eq!(
            extract("just text", &only),
            [ContentBlock::text("just text")]
        );
        assert!(extract("  ", &only).is_empty());
        let two = "<tool_call name=\"a\">{}</tool_call><tool_call name=\"b\">{}</tool_call>";
        assert_eq!(calls(&extract(two, &[])).len(), 2);
    }

    #[test]
    fn visible_text_hides_markup_across_chunks() {
        let reply = "Drafting now. <tool_call name=\"s\">{}</tool_call>";
        for size in [1, 2, 5, reply.len()] {
            let mut filter = VisibleText::default();
            let mut shown = String::new();
            for chunk in reply.as_bytes().chunks(size) {
                shown.push_str(&filter.push(std::str::from_utf8(chunk).expect("ascii")));
            }
            shown.push_str(&filter.finish());
            assert_eq!(shown, "Drafting now. ", "chunk size {size}");
        }
        let mut filter = VisibleText::default();
        assert_eq!(filter.push("a <tool"), "a ");
        assert_eq!(filter.push("box é"), "<toolbox é");
        assert_eq!(filter.push("<"), "");
        assert_eq!(filter.finish(), "<");
    }
}
