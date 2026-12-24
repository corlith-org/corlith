//! The plugin-authoring assistant: brief in, checked draft out.
//!
//! Each round the model delivers a draft through the `submit_plugin_draft` tool (structured
//! output, never parsed from prose). The draft goes through every [`DraftCheck`]; blocking
//! diagnostics are returned to the model as an error tool result and it gets another round,
//! up to [`AssistantConfig::max_rounds`]. The assistant only produces an in-memory draft: it
//! never writes, installs or enables anything.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use corlith_core::settings::DataClass;
use corlith_core::{Error, Result, ValidationErrors};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::draft::{
    BuildCheck, CapabilityChanges, CapabilityCheck, CapabilityRequest, Diagnostic, DraftCheck,
    MANIFEST_FILE, ManifestCheck, PathCheck, PluginBrief, PluginDraft, SizeCheck,
    declared_capabilities,
};
use crate::gateway::ModelGateway;
use crate::paths::{classify, validate_path_set};
use crate::policy::DependencyRequest;
use crate::prompt::{
    SUBMIT_TOOL, initial_message, pick_fence_id, random_fence_ids, submit_schema, submit_tool,
    system_prompt,
};
use crate::provider::{Completion, CompletionRequest, ContentBlock, Message, StreamEvent, Usage};
use crate::schema;

/// Assistant settings. The references are supplied by the caller (the plugin SDK and
/// manifest format live elsewhere and change independently of this crate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantConfig {
    /// Documentation of the guest-side plugin SDK, embedded in the system prompt.
    pub sdk_reference: String,
    /// Documentation of `plugin.toml`, embedded in the system prompt.
    pub manifest_reference: String,
    /// Model turns before giving up (at least 1).
    pub max_rounds: u32,
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
    /// Output token budget per model turn.
    pub max_tokens: u32,
    /// Wall-clock limit for a whole draft, every round included (security review N8).
    pub max_duration: Duration,
}

impl AssistantConfig {
    pub fn new(sdk_reference: impl Into<String>, manifest_reference: impl Into<String>) -> Self {
        Self {
            sdk_reference: sdk_reference.into(),
            manifest_reference: manifest_reference.into(),
            max_rounds: 4,
            max_files: 50,
            max_file_bytes: 64 * 1024,
            max_total_bytes: 256 * 1024,
            max_tokens: 16_000,
            max_duration: Duration::from_secs(30 * 60),
        }
    }
}

/// Progress of [`PluginAssistant::draft_with_progress`], for a UI showing a long generation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DraftProgress {
    /// A model turn started (1-based).
    RoundStarted { round: u32 },
    /// Visible text the model is writing.
    Text(String),
    /// The model started a tool call (normally the draft submission).
    ToolCallStarted { name: String },
    /// The round's submission had blocking problems and goes back to the model.
    Rejected { round: u32, problems: usize },
}

/// Where progress goes, if anywhere.
enum Progress<'a> {
    None,
    /// A callback, called as events happen.
    Callback(&'a mut (dyn FnMut(DraftProgress) + Send)),
    /// A bounded channel: the model's reply is only read as fast as the receiver takes
    /// events (back-pressure), so nothing queues up without bound.
    Channel(&'a mpsc::Sender<DraftProgress>),
}

/// Most progress events held between the model's stream and a [`Progress::Channel`]
/// before the stream is paused.
const RELAY_CAPACITY: usize = 64;

/// Drafts new plugins or customizations of existing ones from a natural-language brief.
pub struct PluginAssistant {
    gateway: ModelGateway,
    config: AssistantConfig,
    checks: Vec<Arc<dyn DraftCheck>>,
    /// How many of `checks` are built in (they come first).
    builtin: usize,
}

impl fmt::Debug for PluginAssistant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginAssistant")
            .field("config", &self.config)
            .field("checks", &self.checks.len())
            .finish_non_exhaustive()
    }
}

/// The tool input, as the schema in [`crate::prompt`] describes it.
#[derive(Debug, Deserialize)]
struct Submission {
    summary: String,
    files: Vec<SubmittedFile>,
    #[serde(default)]
    delete: Vec<String>,
    #[serde(default)]
    capabilities: Vec<SubmittedCapability>,
    #[serde(default)]
    dependencies: Vec<SubmittedDependency>,
}

#[derive(Debug, Deserialize)]
struct SubmittedFile {
    path: String,
    contents: String,
}

#[derive(Debug, Deserialize)]
struct SubmittedCapability {
    capability: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct SubmittedDependency {
    name: String,
    #[serde(default)]
    features: Vec<String>,
}

/// How `draft`'s capabilities (requested for consent or declared in its manifest) compare
/// with `original`.
fn capability_changes(original: &BTreeSet<String>, draft: &PluginDraft) -> CapabilityChanges {
    let mut now: BTreeSet<String> = declared_capabilities(draft.files.get(MANIFEST_FILE));
    now.extend(draft.capability_names().into_iter().map(str::to_owned));
    CapabilityChanges {
        kept: original.intersection(&now).cloned().collect(),
        removed: original.difference(&now).cloned().collect(),
        added: now.difference(original).cloned().collect(),
    }
}

impl PluginAssistant {
    /// An assistant with the built-in checks: [`PathCheck`], [`BuildCheck`], [`SizeCheck`]
    /// (from `config`), [`ManifestCheck`] and [`CapabilityCheck`]. Checks added later (a
    /// compile, for example) run only on drafts the built-ins accept, so a draft they refuse
    /// never reaches a compiler.
    pub fn new(gateway: ModelGateway, config: AssistantConfig) -> Self {
        let sizes = SizeCheck {
            max_files: config.max_files,
            max_file_bytes: config.max_file_bytes,
            max_total_bytes: config.max_total_bytes,
        };
        Self {
            gateway,
            config,
            builtin: BUILTIN_CHECKS,
            checks: vec![
                Arc::new(PathCheck),
                Arc::new(BuildCheck),
                Arc::new(sizes),
                Arc::new(ManifestCheck),
                Arc::new(CapabilityCheck),
            ],
        }
    }

    /// Append a check (for example real manifest validation or a sandboxed compile). Checks
    /// run in the order they were added, after the built-ins.
    pub fn with_check(mut self, check: impl DraftCheck + 'static) -> Self {
        self.checks.push(Arc::new(check));
        self
    }

    /// [`PluginAssistant::with_check`] for a check that is shared (for example one
    /// sandboxed compiler used by several assistants).
    pub fn with_shared_check(mut self, check: Arc<dyn DraftCheck>) -> Self {
        self.checks.push(check);
        self
    }

    pub fn config(&self) -> &AssistantConfig {
        &self.config
    }

    /// Produce a draft that passes every check, or fail with the last round's diagnostics as
    /// [`Error::Validation`].
    pub async fn draft(&self, brief: PluginBrief) -> Result<PluginDraft> {
        self.timed(brief, Progress::None).await
    }

    /// [`PluginAssistant::draft`] with model turns streamed and progress reported to
    /// `progress` as it happens. The result is the same.
    pub async fn draft_with_progress(
        &self,
        brief: PluginBrief,
        progress: &mut (dyn FnMut(DraftProgress) + Send),
    ) -> Result<PluginDraft> {
        self.timed(brief, Progress::Callback(progress)).await
    }

    /// [`PluginAssistant::draft`] with progress sent to a bounded channel. The model's
    /// reply is read only as fast as the receiver takes events (at most a small, fixed
    /// number of events wait in between), so a slow or stalled reader pauses the model
    /// stream instead of letting events pile up. A closed receiver stops the draft.
    pub async fn draft_to_channel(
        &self,
        brief: PluginBrief,
        progress: &mpsc::Sender<DraftProgress>,
    ) -> Result<PluginDraft> {
        self.timed(brief, Progress::Channel(progress)).await
    }

    /// The whole run, held to [`AssistantConfig::max_duration`].
    async fn timed(&self, brief: PluginBrief, progress: Progress<'_>) -> Result<PluginDraft> {
        let limit = self.config.max_duration;
        tokio::time::timeout(limit, self.run(brief, progress))
            .await
            .unwrap_or_else(|_| {
                Err(Error::internal(format!(
                    "drafting took longer than {} s",
                    limit.as_secs()
                )))
            })
    }

    /// Report `event` (outside a model turn).
    async fn report(progress: &mut Progress<'_>, event: DraftProgress) -> Result<()> {
        match progress {
            Progress::None => Ok(()),
            Progress::Callback(callback) => {
                callback(event);
                Ok(())
            }
            Progress::Channel(sender) => sender.send(event).await.map_err(|_| receiver_gone()),
        }
    }

    /// One model turn, streamed when progress is wanted.
    async fn turn(
        &self,
        request: CompletionRequest,
        round: u32,
        progress: &mut Progress<'_>,
    ) -> Result<Completion> {
        if matches!(progress, Progress::None) {
            return self.gateway.complete(request).await;
        }
        Self::report(progress, DraftProgress::RoundStarted { round }).await?;
        let convert = |event: StreamEvent| match event {
            StreamEvent::Text(text) => DraftProgress::Text(text),
            StreamEvent::ToolCallStarted { name } => DraftProgress::ToolCallStarted { name },
        };
        match progress {
            Progress::Callback(callback) => {
                self.gateway
                    .complete_streaming(request, &mut |event| callback(convert(event)))
                    .await
            }
            Progress::Channel(sender) => self.relayed_turn(request, sender, convert).await,
            Progress::None => self.gateway.complete(request).await,
        }
    }

    /// A streamed turn whose events go to `sender` with back-pressure: the provider's
    /// future is polled only while fewer than [`RELAY_CAPACITY`] events wait, and waiting
    /// events are sent (awaiting the receiver) before it is polled again.
    async fn relayed_turn(
        &self,
        request: CompletionRequest,
        sender: &mpsc::Sender<DraftProgress>,
        convert: impl Fn(StreamEvent) -> DraftProgress + Send + Sync,
    ) -> Result<Completion> {
        let relay: Mutex<VecDeque<DraftProgress>> = Mutex::new(VecDeque::new());
        let relay = &relay;
        let take = || {
            relay
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
        };
        let mut sink = |event: StreamEvent| {
            relay
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push_back(convert(event));
        };
        let mut reply = pin!(self.gateway.complete_streaming(request, &mut sink));
        loop {
            while let Some(event) = take() {
                sender.send(event).await.map_err(|_| receiver_gone())?;
            }
            let polled = std::future::poll_fn(|cx| {
                let waiting = relay.lock().unwrap_or_else(PoisonError::into_inner).len();
                if waiting >= RELAY_CAPACITY {
                    return Poll::Ready(None);
                }
                match reply.as_mut().poll(cx) {
                    Poll::Ready(result) => Poll::Ready(Some(result)),
                    // Events arrived: deliver them before reading further.
                    Poll::Pending if take_len(relay) > 0 => Poll::Ready(None),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await;
            if let Some(result) = polled {
                while let Some(event) = take() {
                    sender.send(event).await.map_err(|_| receiver_gone())?;
                }
                return result;
            }
        }
    }

    async fn run(&self, brief: PluginBrief, mut progress: Progress<'_>) -> Result<PluginDraft> {
        self.validate_brief(&brief)?;
        let fence_id = pick_fence_id(&brief, random_fence_ids())
            .ok_or_else(|| Error::internal("could not choose a fence id for untrusted input"))?;
        let system = system_prompt(&self.config);
        // The one kind of site data a brief carries: the source of the package it starts from.
        // What a person wrote as instructions is theirs to send.
        let data = match &brief.existing {
            Some(_) => vec![DataClass::PackageSource],
            None => Vec::new(),
        };
        let tools = vec![submit_tool()];
        let messages_start = initial_message(&brief, &fence_id);
        let mut messages = vec![Message::user(vec![ContentBlock::text(messages_start)])];
        // A customisation starts from the original's files, but only those a draft may
        // contain: its own Cargo files, build scripts or configuration never enter the draft.
        let original = brief.existing.map(|source| {
            let capabilities = declared_capabilities(source.files.get(MANIFEST_FILE));
            let files: BTreeMap<String, String> = source
                .files
                .into_iter()
                .filter(|(path, _)| classify(path).is_ok())
                .collect();
            (files, capabilities)
        });
        let mut base: BTreeMap<String, String> = original
            .as_ref()
            .map(|(files, _)| files.clone())
            .unwrap_or_default();
        let mut usage = Usage::default();
        let mut last_errors = Vec::new();

        for round in 1..=self.config.max_rounds {
            let request = CompletionRequest {
                system: system.clone(),
                messages: messages.clone(),
                tools: tools.clone(),
                max_tokens: self.config.max_tokens,
                data: data.clone(),
            };
            let completion = self.turn(request, round, &mut progress).await?;
            usage.add(completion.usage);
            let calls: Vec<(String, String, Value)> = completion
                .tool_uses()
                .map(|(id, name, input)| (id.to_owned(), name.to_owned(), input.clone()))
                .collect();
            messages.push(Message::assistant(completion.content));

            if calls.is_empty() {
                last_errors = vec![Diagnostic::error(None, "no draft was submitted")];
                messages.push(Message::user(vec![ContentBlock::text(format!(
                    "No draft was submitted. Deliver the draft by calling the `{SUBMIT_TOOL}` tool."
                ))]));
                continue;
            }

            let mut results = Vec::new();
            let mut handled = false;
            for (id, name, input) in calls {
                if name != SUBMIT_TOOL || handled {
                    results.push(ContentBlock::tool_result(
                        id,
                        format!("Ignored: make exactly one `{SUBMIT_TOOL}` call per turn."),
                        true,
                    ));
                    continue;
                }
                handled = true;
                let diagnostics = match parse_submission(input) {
                    Err(problem) => vec![Diagnostic::error(None, problem)],
                    Ok(submission) => {
                        let mut candidate = apply(&base, submission);
                        let mut diagnostics = self.run_checks(&candidate).await?;
                        if let Some((_, capabilities)) = &original {
                            let changes = capability_changes(capabilities, &candidate);
                            for added in &changes.added {
                                diagnostics.push(Diagnostic::error(
                                    Some(MANIFEST_FILE),
                                    format!(
                                        "a customisation may not request capabilities the \
                                         original plugin does not have; remove {added:?} (to \
                                         need more, write a new plugin, which goes through \
                                         its own consent)"
                                    ),
                                ));
                            }
                            candidate.capability_changes = Some(changes);
                        }
                        let (errors, warnings): (Vec<_>, Vec<_>) =
                            diagnostics.into_iter().partition(Diagnostic::is_error);
                        tracing::debug!(round, errors = errors.len(), "plugin draft checked");
                        if errors.is_empty() {
                            candidate.rounds = round;
                            candidate.usage = usage;
                            candidate.warnings = warnings;
                            return Ok(candidate);
                        }
                        base = candidate.files;
                        errors
                    }
                };
                Self::report(
                    &mut progress,
                    DraftProgress::Rejected {
                        round,
                        problems: diagnostics.len(),
                    },
                )
                .await?;
                results.push(ContentBlock::tool_result(
                    id,
                    repair_request(&diagnostics),
                    true,
                ));
                last_errors = diagnostics;
            }
            if !handled {
                last_errors = vec![Diagnostic::error(None, "no draft was submitted")];
            }
            messages.push(Message::user(results));
        }
        Err(give_up(self.config.max_rounds, last_errors))
    }

    fn validate_brief(&self, brief: &PluginBrief) -> Result<()> {
        if self.config.max_rounds == 0 {
            return Err(Error::config("assistant max_rounds must be at least 1"));
        }
        let mut errors = ValidationErrors::new();
        if brief.instructions.trim().is_empty() {
            errors.add("instructions", "describe the plugin you want");
        }
        if let Some(existing) = &brief.existing {
            let total: usize = existing.files.values().map(String::len).sum();
            if existing.files.len() > self.config.max_files || total > self.config.max_total_bytes {
                errors.add(
                    "existing",
                    format!(
                        "the plugin is too large to customize (limits: {} files, {} bytes)",
                        self.config.max_files, self.config.max_total_bytes
                    ),
                );
            }
            for (path, reason) in validate_path_set(existing.files.keys().map(String::as_str)) {
                errors.add(format!("existing.{path}"), reason);
            }
        }
        errors.into_result()
    }

    async fn run_checks(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        for (index, check) in self.checks.iter().enumerate() {
            // The built-ins all report; an added check (a compile, say) runs only when every
            // check before it accepted the draft.
            if index >= self.builtin && diagnostics.iter().any(Diagnostic::is_error) {
                break;
            }
            diagnostics.extend(check.check(draft).await?);
        }
        Ok(diagnostics)
    }
}

fn receiver_gone() -> Error {
    Error::internal("the progress receiver went away; the draft was stopped")
}

fn take_len(relay: &Mutex<VecDeque<DraftProgress>>) -> usize {
    relay.lock().unwrap_or_else(PoisonError::into_inner).len()
}

/// Number of built-in checks [`PluginAssistant::new`] installs.
const BUILTIN_CHECKS: usize = 5;

/// Most schema problems reported back to the model in one round.
const MAX_SCHEMA_PROBLEMS: usize = 20;

/// Validate a tool input strictly against the submission schema, then decode it. Input that
/// arrived as raw text (a provider could not parse it) is parsed here so the model learns
/// exactly what was wrong.
fn parse_submission(input: Value) -> std::result::Result<Submission, String> {
    let input = match input {
        Value::String(raw) => serde_json::from_str(&raw)
            .map_err(|error| format!("the tool input is not valid JSON: {error}"))?,
        other => other,
    };
    let problems = schema::validate(&submit_schema(), &input);
    if !problems.is_empty() {
        let shown = problems
            .iter()
            .take(MAX_SCHEMA_PROBLEMS)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("the tool input does not match the schema: {shown}"));
    }
    serde_json::from_value(input)
        .map_err(|error| format!("the tool input does not match the schema: {error}"))
}

/// The next draft: the previous one with the submission's deletions and files applied.
fn apply(base: &BTreeMap<String, String>, submission: Submission) -> PluginDraft {
    let mut files = base.clone();
    for path in &submission.delete {
        files.remove(path);
    }
    for file in submission.files {
        files.insert(file.path, file.contents);
    }
    PluginDraft {
        files,
        summary: submission.summary,
        requested_capabilities: submission
            .capabilities
            .into_iter()
            .map(|c| CapabilityRequest {
                capability: c.capability,
                reason: c.reason,
            })
            .collect(),
        dependencies: submission
            .dependencies
            .into_iter()
            .map(|d| DependencyRequest {
                name: d.name,
                features: d.features,
            })
            .collect(),
        ..PluginDraft::default()
    }
}

fn repair_request(diagnostics: &[Diagnostic]) -> String {
    let mut text = format!(
        "The draft was not accepted. Fix every problem below, then call `{SUBMIT_TOOL}` again.\n"
    );
    for diagnostic in diagnostics {
        text.push_str("- ");
        text.push_str(&diagnostic.to_string());
        text.push('\n');
    }
    text
}

fn give_up(rounds: u32, diagnostics: Vec<Diagnostic>) -> Error {
    let mut errors = ValidationErrors::new();
    errors.add(
        "draft",
        format!("no acceptable draft after {rounds} round(s)"),
    );
    for diagnostic in diagnostics {
        let field = diagnostic
            .file
            .map(|file| format!("files.{file}"))
            .unwrap_or_else(|| "draft".to_owned());
        errors.add(field, diagnostic.message);
    }
    Error::Validation(errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn apply_deletes_then_writes() {
        let base: BTreeMap<String, String> = [("a.rs", "1"), ("b.rs", "2")]
            .map(|(p, c)| (p.to_owned(), c.to_owned()))
            .into();
        let submission = parse_submission(json!({
            "summary": "s",
            "files": [{"path": "b.rs", "contents": "3"}],
            "delete": ["a.rs", "b.rs", "missing.rs"],
            "capabilities": [{"capability": "log", "reason": "r"}],
            "dependencies": [{"name": "hex", "features": ["std"]}]
        }))
        .unwrap_or_else(|problem| panic!("{problem}"));
        let draft = apply(&base, submission);
        assert_eq!(draft.files.len(), 1);
        assert_eq!(draft.files["b.rs"], "3");
        assert_eq!(draft.capability_names(), ["log"]);
        assert_eq!(
            draft.dependencies,
            [DependencyRequest {
                name: "hex".into(),
                features: vec!["std".into()]
            }]
        );
        assert_eq!(base.len(), 2, "the base is not modified");
    }

    #[test]
    fn malformed_submissions_are_described() {
        let problem = parse_submission(json!({"files": "nope"})).expect_err("rejected");
        assert!(problem.contains("does not match the schema"), "{problem}");
        assert!(
            problem.contains("$.files: expected array, got string"),
            "{problem}"
        );
        assert!(
            problem.contains("missing required field \"summary\""),
            "{problem}"
        );

        let problem =
            parse_submission(Value::String("{\"summary\": ".into())).expect_err("rejected");
        assert!(
            problem.starts_with("the tool input is not valid JSON"),
            "{problem}"
        );

        let raw = json!({"summary": "s", "files": [], "delete": [], "capabilities": [], "dependencies": []});
        assert!(
            parse_submission(Value::String(raw.to_string())).is_ok(),
            "raw JSON text is accepted"
        );

        let extra = json!({"summary": "s", "files": [], "delete": [], "capabilities": [], "dependencies": [], "x": 1});
        let problem = parse_submission(extra).expect_err("closed schema");
        assert!(problem.contains("unexpected field \"x\""), "{problem}");

        let many: Vec<Value> = (0..50).map(|_| json!({})).collect();
        let problem = parse_submission(
            json!({"summary": "s", "files": many, "delete": [], "capabilities": [], "dependencies": []}),
        )
        .expect_err("rejected");
        assert_eq!(problem.matches("; ").count(), MAX_SCHEMA_PROBLEMS - 1);
    }

    #[test]
    fn give_up_lists_diagnostics() {
        let error = give_up(
            2,
            vec![
                Diagnostic::error(Some("src/x.rs"), "bad"),
                Diagnostic::error(None, "worse"),
            ],
        );
        let Error::Validation(errors) = error else {
            panic!("validation expected");
        };
        assert_eq!(errors.get("files.src/x.rs"), ["bad"]);
        assert_eq!(
            errors.get("draft"),
            ["no acceptable draft after 2 round(s)", "worse"]
        );
    }
}
