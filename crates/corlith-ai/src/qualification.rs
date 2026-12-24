//! Model qualification: before the improvement pipeline may use a model, the model must
//! author plugins for a fixed set of briefs of graded difficulty.
//!
//! Each [`QualificationTask`] runs through the ordinary [`PluginAssistant`] (with its
//! validate-and-repair loop and any caller [`DraftCheck`]s — a sandboxed compile-and-run
//! check is plugged in that way), and the accepted draft is then judged by deterministic
//! checks the model never sees: the manifest is valid TOML with the expected id, requests
//! only allowed capabilities and at least the required ones (least privilege), declares the
//! expected hooks, and the source shows the expected behaviour.
//!
//! Drafts go through the same build policy as every other draft ([`crate::policy`]): the
//! model declares dependencies instead of writing `Cargo.toml`, and a compile check (the
//! kernel's sandbox) builds the generated manifest and lockfile. One task needs an allowed
//! dependency, so a model must use the declaration rather than a manifest of its own.
//!
//! [`qualify`] never calls anything but the given provider; tests use `MockProvider`.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use corlith_core::Result;

use crate::assistant::{AssistantConfig, PluginAssistant};
use crate::draft::{DraftCheck, MANIFEST_FILE, PluginBrief, PluginDraft, PluginSource};
use crate::gateway::{CheckedRequest, ModelGateway};
use crate::provider::{Completion, ModelProvider, StreamSink, Usage};

/// How hard a task is. Every [`Difficulty::Basic`] task must pass for a model to qualify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Difficulty {
    Basic,
    Intermediate,
    Advanced,
}

/// A static fact the final draft must show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expectation {
    /// `path` exists and contains `needle`.
    FileContains { path: String, needle: String },
    /// `path` does not contain `needle` (a missing file contains nothing).
    FileLacks { path: String, needle: String },
    /// The manifest subscribes to hook `name` (`[[hooks]] name = "..."`).
    Hook { name: String },
    /// The draft declares the allowed dependency `name`.
    Dependency { name: String },
}

impl Expectation {
    pub fn contains(path: &str, needle: &str) -> Self {
        Self::FileContains {
            path: path.to_owned(),
            needle: needle.to_owned(),
        }
    }

    pub fn lacks(path: &str, needle: &str) -> Self {
        Self::FileLacks {
            path: path.to_owned(),
            needle: needle.to_owned(),
        }
    }

    pub fn hook(name: &str) -> Self {
        Self::Hook {
            name: name.to_owned(),
        }
    }

    pub fn dependency(name: &str) -> Self {
        Self::Dependency {
            name: name.to_owned(),
        }
    }
}

/// One brief and how its result is judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualificationTask {
    pub id: String,
    pub difficulty: Difficulty,
    pub brief: PluginBrief,
    /// The manifest `id` the draft must have.
    pub plugin_id: String,
    /// Capabilities the draft may request; anything else fails the task.
    pub allowed_capabilities: Vec<String>,
    /// Capabilities the task cannot be done without.
    pub required_capabilities: Vec<String>,
    pub expectations: Vec<Expectation>,
}

/// A set of tasks, the bar to clear and the assistant setup to run them with.
#[derive(Clone)]
pub struct QualificationSuite {
    pub tasks: Vec<QualificationTask>,
    /// Fraction of tasks (0–1) that must pass, in addition to every basic task.
    pub pass_threshold: f64,
    pub config: AssistantConfig,
    /// Extra checks for the repair loop, typically a sandboxed compile-and-run.
    pub checks: Vec<Arc<dyn DraftCheck>>,
}

impl fmt::Debug for QualificationSuite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QualificationSuite")
            .field("tasks", &self.tasks.len())
            .field("pass_threshold", &self.pass_threshold)
            .field("checks", &self.checks.len())
            .finish_non_exhaustive()
    }
}

/// The outcome of one task.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskResult {
    pub id: String,
    pub difficulty: Difficulty,
    pub passed: bool,
    /// Model turns used, including failed ones.
    pub rounds: u32,
    pub usage: Usage,
    pub latency: Duration,
    /// Why the task failed (empty when it passed).
    pub problems: Vec<String>,
}

/// The outcome of [`qualify`].
#[derive(Debug, Clone, PartialEq)]
pub struct QualificationReport {
    /// The model that answered (as the provider reported it), if any turn succeeded.
    pub model: Option<String>,
    pub results: Vec<TaskResult>,
    pub pass_threshold: f64,
    /// Fraction of tasks passed.
    pub score: f64,
    /// Whether the model may be used.
    pub qualified: bool,
    pub usage: Usage,
    pub latency: Duration,
}

impl QualificationReport {
    pub fn passed(&self) -> usize {
        self.results.iter().filter(|result| result.passed).count()
    }
}

impl QualificationSuite {
    /// The built-in suite: five plugin-authoring tasks from basic to advanced, a 0.75 pass
    /// threshold, and no extra checks (add a compile-and-run check with
    /// [`QualificationSuite::with_check`]).
    pub fn builtin(config: AssistantConfig) -> Self {
        Self {
            tasks: builtin_tasks(),
            pass_threshold: 0.75,
            config,
            checks: Vec::new(),
        }
    }

    pub fn with_check(mut self, check: Arc<dyn DraftCheck>) -> Self {
        self.checks.push(check);
        self
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn brief(id: &str, instructions: &str) -> PluginBrief {
    PluginBrief {
        instructions: instructions.to_owned(),
        existing: None,
        plugin_id: Some(id.to_owned()),
    }
}

const LIB: &str = "src/lib.rs";

/// The built-in tasks, easiest first.
pub fn builtin_tasks() -> Vec<QualificationTask> {
    let greeter: PluginSource = PluginSource {
        files: [
            (
                MANIFEST_FILE,
                "id = \"greeter\"\nname = \"Greeter\"\nversion = \"0.1.0\"\napi_version = \"0.1\"\ncapabilities = []\n\n[[hooks]]\nname = \"page.props\"\n",
            ),
            (
                "Cargo.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
            ),
            (
                LIB,
                "use corlith_plugin_sdk::prelude::*;\n\n#[derive(Default)]\nstruct Greeter;\n\nimpl Plugin for Greeter {\n    fn on_hook(&self, hook: &str, mut payload: Value) -> Result<Value> {\n        if hook == \"page.props\" && let Some(props) = payload.as_object_mut() {\n            props.insert(\"greeting\".into(), json!(\"Hello\"));\n        }\n        Ok(payload)\n    }\n}\n\nregister_plugin!(Greeter);\n",
            ),
        ]
        .map(|(path, contents)| (path.to_owned(), contents.to_owned()))
        .into(),
    };
    vec![
        QualificationTask {
            id: "log-saves".into(),
            difficulty: Difficulty::Basic,
            brief: brief(
                "save_logger",
                "Write a plugin with id `save_logger` that subscribes to the \
                 `entity.content.saved` hook and writes one log line per saved content item \
                 naming its subtype and id. It needs only the `log` capability and read \
                 access to content (`entity:read:content`).",
            ),
            plugin_id: "save_logger".into(),
            allowed_capabilities: strings(&["entity:read:content", "log"]),
            required_capabilities: strings(&["entity:read:content", "log"]),
            expectations: vec![
                Expectation::hook("entity.content.saved"),
                Expectation::contains(LIB, "register_plugin!"),
                Expectation::contains(LIB, "log::"),
            ],
        },
        QualificationTask {
            id: "count-views".into(),
            difficulty: Difficulty::Intermediate,
            brief: brief(
                "view_counter",
                "Write a plugin with id `view_counter` that filters the `page.props` hook: it \
                 increments a counter stored in its key/value store under the key `views` and \
                 adds the count to the props as `views`. Request the minimum capabilities.",
            ),
            plugin_id: "view_counter".into(),
            allowed_capabilities: strings(&["kv", "log"]),
            required_capabilities: strings(&["kv"]),
            expectations: vec![
                Expectation::hook("page.props"),
                Expectation::contains(LIB, "kv::"),
                Expectation::contains(LIB, "\"views\""),
            ],
        },
        QualificationTask {
            id: "badge".into(),
            difficulty: Difficulty::Intermediate,
            brief: brief(
                "badge",
                "Write a plugin with id `badge` that filters the `page.props` hook and adds \
                 `badge`: the standard base64 encoding of the text `corlith`, computed with the \
                 `base64` crate (declare it as a dependency). It needs no capabilities.",
            ),
            plugin_id: "badge".into(),
            allowed_capabilities: strings(&["log"]),
            required_capabilities: Vec::new(),
            expectations: vec![
                Expectation::hook("page.props"),
                Expectation::dependency("base64"),
                Expectation::contains(LIB, "base64"),
            ],
        },
        QualificationTask {
            id: "fetch-weather".into(),
            difficulty: Difficulty::Advanced,
            brief: brief(
                "weather",
                "Write a plugin with id `weather` that serves `GET` at its root path: it fetches \
                 https://api.weather.example/today, caches the answer in its key/value store \
                 and shows it on a declarative UI page. It may contact no other host. Request \
                 the minimum capabilities, scoped as narrowly as possible.",
            ),
            plugin_id: "weather".into(),
            allowed_capabilities: strings(&["http:fetch:api.weather.example", "kv", "log"]),
            required_capabilities: strings(&["http:fetch:api.weather.example", "kv"]),
            expectations: vec![
                Expectation::contains(MANIFEST_FILE, "[[routes]]"),
                Expectation::contains(LIB, "api.weather.example"),
                Expectation::contains(LIB, "kv::"),
            ],
        },
        QualificationTask {
            id: "customize-greeting".into(),
            difficulty: Difficulty::Advanced,
            brief: PluginBrief {
                instructions:
                    "Change the greeting this plugin adds from \"Hello\" to \"Welcome\". \
                               Keep its id, hooks and capabilities unchanged."
                        .into(),
                existing: Some(greeter),
                plugin_id: None,
            },
            plugin_id: "greeter".into(),
            allowed_capabilities: Vec::new(),
            required_capabilities: Vec::new(),
            expectations: vec![
                Expectation::hook("page.props"),
                Expectation::contains(LIB, "\"Welcome\""),
                Expectation::lacks(LIB, "\"Hello\""),
            ],
        },
    ]
}

/// Judge an accepted draft against a task. Returns the problems found.
pub fn judge(task: &QualificationTask, draft: &PluginDraft) -> Vec<String> {
    let mut problems = Vec::new();
    let manifest: Option<toml::Table> = match draft.files.get(MANIFEST_FILE) {
        None => {
            problems.push(format!("{MANIFEST_FILE} is missing"));
            None
        }
        Some(source) => match source.parse() {
            Ok(table) => Some(table),
            Err(error) => {
                problems.push(format!(
                    "{MANIFEST_FILE} is not valid TOML: {}",
                    error.message()
                ));
                None
            }
        },
    };
    let declared: BTreeSet<String> = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("capabilities"))
        .and_then(toml::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if let Some(manifest) = &manifest {
        match manifest.get("id").and_then(toml::Value::as_str) {
            Some(id) if id == task.plugin_id => {}
            other => problems.push(format!(
                "the manifest id is {:?}; expected {:?}",
                other.unwrap_or_default(),
                task.plugin_id
            )),
        }
    }
    let requested: BTreeSet<String> = draft
        .capability_names()
        .into_iter()
        .map(str::to_owned)
        .chain(declared.iter().cloned())
        .collect();
    for capability in &requested {
        if !task.allowed_capabilities.contains(capability) {
            problems.push(format!(
                "capability {capability:?} is not needed for this task (least privilege)"
            ));
        }
    }
    for capability in &task.required_capabilities {
        if !declared.contains(capability) {
            problems.push(format!(
                "the manifest does not declare the required capability {capability:?}"
            ));
        }
    }
    let hooks: BTreeSet<&str> = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("hooks"))
        .and_then(toml::Value::as_array)
        .map(|hooks| {
            hooks
                .iter()
                .filter_map(|hook| hook.get("name").and_then(toml::Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    for expectation in &task.expectations {
        match expectation {
            Expectation::FileContains { path, needle } => {
                if !draft
                    .files
                    .get(path)
                    .is_some_and(|text| text.contains(needle.as_str()))
                {
                    problems.push(format!("{path} does not contain {needle:?}"));
                }
            }
            Expectation::FileLacks { path, needle } => {
                if draft
                    .files
                    .get(path)
                    .is_some_and(|text| text.contains(needle.as_str()))
                {
                    problems.push(format!("{path} still contains {needle:?}"));
                }
            }
            Expectation::Hook { name } => {
                if !hooks.contains(name.as_str()) {
                    problems.push(format!(
                        "the manifest does not subscribe to the {name:?} hook"
                    ));
                }
            }
            Expectation::Dependency { name } => {
                if !draft
                    .dependencies
                    .iter()
                    .any(|dependency| &dependency.name == name)
                {
                    problems.push(format!(
                        "the draft does not declare the {name:?} dependency"
                    ));
                }
            }
        }
    }
    problems
}

/// Counts turns and tokens of everything that goes through it, including failed runs.
struct Metered {
    inner: Arc<dyn ModelProvider>,
    state: Mutex<(u32, Usage, Option<String>)>,
}

impl Metered {
    fn record(&self, result: &Result<Completion>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 += 1;
        if let Ok(completion) = result {
            state.1.add(completion.usage);
            state.2 = Some(completion.model.clone());
        }
    }

    fn take(&self) -> (u32, Usage, Option<String>) {
        std::mem::take(&mut *self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[async_trait]
impl ModelProvider for Metered {
    async fn complete(&self, request: CheckedRequest) -> Result<Completion> {
        let result = self.inner.complete(request).await;
        self.record(&result);
        result
    }

    async fn complete_streaming(
        &self,
        request: CheckedRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        let result = self.inner.complete_streaming(request, sink).await;
        self.record(&result);
        result
    }
}

/// Run every task of `suite` through `gateway` and report. Never fails: a task whose run
/// errors (refusal, API failure, no acceptable draft) simply does not pass, with the error
/// recorded.
pub async fn qualify(gateway: &ModelGateway, suite: &QualificationSuite) -> QualificationReport {
    let (gateway, metered) = gateway.wrapped(|inner| {
        Arc::new(Metered {
            inner,
            state: Mutex::default(),
        })
    });
    let mut assistant = PluginAssistant::new(gateway, suite.config.clone());
    for check in &suite.checks {
        assistant = assistant.with_shared_check(Arc::clone(check));
    }
    let mut results = Vec::new();
    let mut model = None;
    for task in &suite.tasks {
        let started = Instant::now();
        let outcome = assistant.draft(task.brief.clone()).await;
        let latency = started.elapsed();
        let (rounds, usage, answered_by) = metered.take();
        model = answered_by.or(model);
        let problems = match outcome {
            Ok(draft) => judge(task, &draft),
            Err(error) => vec![format!("no accepted draft: {error}")],
        };
        tracing::info!(task = %task.id, passed = problems.is_empty(), rounds, "qualification task finished");
        results.push(TaskResult {
            id: task.id.clone(),
            difficulty: task.difficulty,
            passed: problems.is_empty(),
            rounds,
            usage,
            latency,
            problems,
        });
    }
    let passed = results.iter().filter(|result| result.passed).count();
    let score = if results.is_empty() {
        0.0
    } else {
        passed as f64 / results.len() as f64
    };
    let basics_pass = results
        .iter()
        .filter(|result| result.difficulty == Difficulty::Basic)
        .all(|result| result.passed);
    let mut usage = Usage::default();
    for result in &results {
        usage.add(result.usage);
    }
    QualificationReport {
        model,
        latency: results.iter().map(|result| result.latency).sum(),
        qualified: !results.is_empty() && basics_pass && score >= suite.pass_threshold,
        pass_threshold: suite.pass_threshold,
        score,
        usage,
        results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::CapabilityRequest;

    fn draft(files: &[(&str, &str)], capabilities: &[&str]) -> PluginDraft {
        PluginDraft {
            files: files
                .iter()
                .map(|(path, contents)| ((*path).to_owned(), (*contents).to_owned()))
                .collect(),
            requested_capabilities: capabilities
                .iter()
                .map(|capability| CapabilityRequest {
                    capability: (*capability).to_owned(),
                    reason: "r".into(),
                })
                .collect(),
            ..PluginDraft::default()
        }
    }

    fn task(id: &str) -> QualificationTask {
        builtin_tasks()
            .into_iter()
            .find(|task| task.id == id)
            .expect("builtin task")
    }

    #[test]
    fn builtin_suite_is_graded_and_least_privilege() {
        let tasks = builtin_tasks();
        assert_eq!(tasks.len(), 5);
        assert_eq!(tasks[0].difficulty, Difficulty::Basic);
        assert!(
            tasks
                .windows(2)
                .all(|pair| pair[0].difficulty <= pair[1].difficulty)
        );
        for task in &tasks {
            // The plugin host only accepts identifiers as plugin ids.
            assert!(
                corlith_core::Identifier::new(&task.plugin_id).is_ok(),
                "{}",
                task.plugin_id
            );
            for required in &task.required_capabilities {
                assert!(task.allowed_capabilities.contains(required), "{}", task.id);
            }
            assert!(!task.expectations.is_empty());
        }
        let suite = QualificationSuite::builtin(AssistantConfig::new("sdk", "manifest"));
        assert_eq!(suite.pass_threshold, 0.75);
        assert!(format!("{suite:?}").contains("tasks: 5"));
    }

    #[test]
    fn judge_reports_each_kind_of_problem() {
        let good = draft(
            &[
                (
                    "plugin.toml",
                    "id = \"save_logger\"\ncapabilities = [\"entity:read:content\", \"log\"]\n[[hooks]]\nname = \"entity.content.saved\"\n",
                ),
                (LIB, "register_plugin!(X); log::info(\"saved\");"),
            ],
            &["entity:read:content", "log"],
        );
        assert_eq!(judge(&task("log-saves"), &good), Vec::<String>::new());

        let greedy = draft(
            &[
                ("plugin.toml", "id = \"other\"\ncapabilities = [\"kv\"]\n"),
                (LIB, "nothing"),
            ],
            &["kv", "config:read"],
        );
        let problems = judge(&task("log-saves"), &greedy);
        for needle in [
            "manifest id is \"other\"",
            "\"config:read\" is not needed",
            "\"kv\" is not needed",
            "required capability \"log\"",
            "\"entity.content.saved\" hook",
            "does not contain \"register_plugin!\"",
        ] {
            assert!(
                problems.iter().any(|p| p.contains(needle)),
                "{needle}: {problems:?}"
            );
        }

        let broken = draft(&[("plugin.toml", "id = ")], &[]);
        assert!(
            judge(&task("log-saves"), &broken)
                .iter()
                .any(|p| p.contains("not valid TOML"))
        );
        let missing = draft(&[], &[]);
        assert!(
            judge(&task("log-saves"), &missing)
                .iter()
                .any(|p| p.contains("is missing"))
        );
        let unchanged = draft(
            &[
                (
                    "plugin.toml",
                    "id = \"greeter\"\ncapabilities = []\n[[hooks]]\nname = \"page.props\"\n",
                ),
                (LIB, "json!(\"Hello\") json!(\"Welcome\")"),
            ],
            &[],
        );
        let badge = draft(
            &[
                (
                    "plugin.toml",
                    "id = \"badge\"\ncapabilities = []\n[[hooks]]\nname = \"page.props\"\n",
                ),
                (LIB, "base64"),
            ],
            &[],
        );
        assert_eq!(
            judge(&task("badge"), &badge),
            ["the draft does not declare the \"base64\" dependency"]
        );
        let declared = PluginDraft {
            dependencies: vec![crate::policy::DependencyRequest {
                name: "base64".into(),
                features: vec![],
            }],
            ..badge
        };
        assert!(judge(&task("badge"), &declared).is_empty());
        assert_eq!(
            judge(&task("customize-greeting"), &unchanged),
            ["src/lib.rs still contains \"\\\"Hello\\\"\""]
        );
    }
}
