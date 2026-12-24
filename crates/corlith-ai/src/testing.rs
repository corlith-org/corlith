//! Test support: a scripted [`MockProvider`] and placeholder references.
//!
//! Available to this crate's tests and, with the `testing` feature, to other crates'
//! end-to-end tests. Nothing here calls a real model.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use corlith_core::{Error, Result};
use serde_json::{Value, json};

use crate::assistant::AssistantConfig;
use crate::draft::MANIFEST_FILE;
use crate::gateway::CheckedRequest;
use crate::prompt::SUBMIT_TOOL;
use crate::provider::{
    Completion, CompletionRequest, ContentBlock, ModelProvider, StopReason, Usage,
};
use crate::qualification::{Expectation, QualificationTask};

/// PLACEHOLDER, FOR TESTS ONLY. The real plugin SDK reference is supplied by the caller from
/// the SDK's own documentation; this text does not describe the real API.
pub const PLACEHOLDER_SDK_REFERENCE: &str = "PLACEHOLDER SDK REFERENCE (tests only). \
A plugin is a Rust crate of type cdylib exporting `handle(hook: String, payload: String) -> String`.";

/// PLACEHOLDER, FOR TESTS ONLY. The real manifest reference is supplied by the caller.
pub const PLACEHOLDER_MANIFEST_REFERENCE: &str = "PLACEHOLDER MANIFEST REFERENCE (tests only). \
plugin.toml has `id = \"...\"`, `version = \"...\"` and `capabilities = [\"...\"]`.";

/// An [`AssistantConfig`] built from the placeholder references.
pub fn placeholder_config() -> AssistantConfig {
    AssistantConfig::new(PLACEHOLDER_SDK_REFERENCE, PLACEHOLDER_MANIFEST_REFERENCE)
}

/// A [`ModelProvider`] that replays scripted replies in order and records every request.
///
/// Replies go through [`Completion::into_finished`] exactly like a real provider's, so a
/// scripted refusal or `max_tokens` stop surfaces as an error.
#[derive(Default)]
pub struct MockProvider {
    script: Mutex<VecDeque<Result<Completion>>>,
    requests: Mutex<Vec<CompletionRequest>>,
}

impl fmt::Debug for MockProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MockProvider")
            .field("remaining", &self.remaining())
            .field("requests", &self.requests().len())
            .finish()
    }
}

impl MockProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`MockProvider::push`].
    pub fn then(self, reply: Result<Completion>) -> Self {
        self.push(reply);
        self
    }

    /// Queue a reply.
    pub fn push(&self, reply: Result<Completion>) {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(reply);
    }

    /// Every request received so far, oldest first.
    pub fn requests(&self) -> Vec<CompletionRequest> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replies not yet consumed.
    pub fn remaining(&self) -> usize {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

#[async_trait]
impl ModelProvider for MockProvider {
    async fn complete(&self, request: CheckedRequest) -> Result<Completion> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.into_inner());
        let reply = self
            .script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        match reply {
            Some(reply) => reply?.into_finished(),
            None => Err(Error::internal("MockProvider: no scripted reply left")),
        }
    }
}

/// A completion with the given content and stop reason.
pub fn completion(content: Vec<ContentBlock>, stop_reason: StopReason) -> Completion {
    Completion {
        content,
        stop_reason,
        usage: Usage {
            input_tokens: 10,
            output_tokens: 5,
        },
        model: "mock".to_owned(),
    }
}

/// A plain text reply that ends the turn.
pub fn text_reply(text: &str) -> Completion {
    completion(vec![ContentBlock::text(text)], StopReason::EndTurn)
}

/// A reply that calls `name` with `input`.
pub fn tool_call(name: &str, input: Value) -> Completion {
    completion(
        vec![
            ContentBlock::Opaque(json!({"type": "thinking", "thinking": "", "signature": "mock"})),
            ContentBlock::ToolUse {
                id: format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                name: name.to_owned(),
                input,
            },
        ],
        StopReason::ToolUse,
    )
}

/// A `submit_plugin_draft` call declaring no dependencies.
pub fn submission(
    files: &[(&str, &str)],
    delete: &[&str],
    capabilities: &[(&str, &str)],
    summary: &str,
) -> Completion {
    submission_with_dependencies(files, delete, capabilities, &[], summary)
}

/// A `submit_plugin_draft` call declaring `dependencies` (`(name, features)`).
pub fn submission_with_dependencies(
    files: &[(&str, &str)],
    delete: &[&str],
    capabilities: &[(&str, &str)],
    dependencies: &[(&str, &[&str])],
    summary: &str,
) -> Completion {
    tool_call(
        SUBMIT_TOOL,
        json!({
            "summary": summary,
            "files": files
                .iter()
                .map(|(path, contents)| json!({"path": path, "contents": contents}))
                .collect::<Vec<_>>(),
            "delete": delete,
            "capabilities": capabilities
                .iter()
                .map(|(capability, reason)| json!({"capability": capability, "reason": reason}))
                .collect::<Vec<_>>(),
            "dependencies": dependencies
                .iter()
                .map(|(name, features)| json!({"name": name, "features": features}))
                .collect::<Vec<_>>(),
        }),
    )
}

/// The files of a minimal plugin that passes every built-in check (a draft never contains
/// `Cargo.toml`: it is generated).
pub fn minimal_plugin_files(id: &str) -> Vec<(String, String)> {
    vec![
        (
            "plugin.toml".to_owned(),
            format!("id = \"{id}\"\nversion = \"0.1.0\"\ncapabilities = [\"log\"]\n"),
        ),
        ("src/lib.rs".to_owned(), "// minimal plugin\n".to_owned()),
    ]
}

/// A submission that passes `task`: the expected id, exactly the required capabilities,
/// the expected hooks, and every expected snippet. What a capable model would deliver.
pub fn passing_submission(task: &QualificationTask) -> Completion {
    let capabilities: Vec<String> = task
        .required_capabilities
        .iter()
        .map(|capability| format!("{capability:?}"))
        .collect();
    let mut manifest = format!(
        "id = \"{}\"\nversion = \"0.1.0\"\ncapabilities = [{}]\n",
        task.plugin_id,
        capabilities.join(", ")
    );
    let mut lib = String::from("// generated for a qualification test\n");
    for expectation in &task.expectations {
        match expectation {
            Expectation::Hook { name } => {
                manifest.push_str(&format!("\n[[hooks]]\nname = \"{name}\"\n"));
            }
            Expectation::FileContains { path, needle } if path == MANIFEST_FILE => {
                manifest.push_str(&format!("\n{needle}\n"));
            }
            Expectation::FileContains { needle, .. } => lib.push_str(&format!("// {needle}\n")),
            Expectation::FileLacks { .. } | Expectation::Dependency { .. } => {}
        }
    }
    let reasons: Vec<(&str, &str)> = task
        .required_capabilities
        .iter()
        .map(|capability| (capability.as_str(), "Needed for the task."))
        .collect();
    let dependencies: Vec<(&str, &[&str])> = task
        .expectations
        .iter()
        .filter_map(|expectation| match expectation {
            Expectation::Dependency { name } => Some((name.as_str(), &[][..])),
            _ => None,
        })
        .collect();
    submission_with_dependencies(
        &[("plugin.toml", &manifest), ("src/lib.rs", &lib)],
        &[],
        &reasons,
        &dependencies,
        "qualification answer",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> CheckedRequest {
        CheckedRequest::testing(CompletionRequest {
            system: "s".into(),
            messages: vec![],
            tools: vec![],
            max_tokens: 1,
            data: crate::SiteData::nothing(),
        })
    }

    #[tokio::test]
    async fn replays_in_order_and_records_requests() {
        let mock = MockProvider::new()
            .then(Ok(text_reply("one")))
            .then(Err(Error::internal("scripted")))
            .then(Ok(completion(vec![], StopReason::MaxTokens)));
        assert_eq!(mock.remaining(), 3);
        assert_eq!(mock.complete(request()).await.expect("first").text(), "one");
        assert!(mock.complete(request()).await.is_err());
        assert!(
            mock.complete(request()).await.is_err(),
            "max_tokens is not success"
        );
        let exhausted = mock.complete(request()).await.expect_err("empty");
        assert!(exhausted.to_string().contains("no scripted reply"));
        assert_eq!(mock.requests().len(), 4);
        assert!(format!("{mock:?}").contains("remaining: 0"));
    }

    #[test]
    fn builders() {
        let reply = submission(&[("a.rs", "x")], &["b.rs"], &[("log", "r")], "sum");
        let (_, name, input) = reply.tool_uses().next().expect("call");
        assert_eq!(name, SUBMIT_TOOL);
        assert_eq!(input["files"][0]["path"], "a.rs");
        assert_eq!(input["delete"][0], "b.rs");
        assert_eq!(input["capabilities"][0]["reason"], "r");
        assert_eq!(minimal_plugin_files("x").len(), 2);
        let reply = submission_with_dependencies(&[], &[], &[], &[("hex", &["std"])], "s");
        let (_, _, input) = reply.tool_uses().next().expect("call");
        assert_eq!(
            input["dependencies"][0],
            json!({"name": "hex", "features": ["std"]})
        );
        assert!(
            placeholder_config()
                .sdk_reference
                .starts_with("PLACEHOLDER")
        );
    }
}
