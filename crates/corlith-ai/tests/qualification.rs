//! The model qualification suite driven by scripted models. No model is called.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use corlith_ai::qualification::{Difficulty, QualificationSuite, builtin_tasks};
use corlith_ai::testing::{
    MockProvider, passing_submission, placeholder_config, submission, text_reply,
};
use corlith_ai::{Diagnostic, DraftCheck, ModelGateway, PluginDraft, qualify};
use corlith_core::{Error, Result};

fn suite() -> QualificationSuite {
    QualificationSuite::builtin(placeholder_config())
}

#[tokio::test]
async fn a_capable_model_qualifies() {
    let mock = Arc::new(MockProvider::new());
    for task in builtin_tasks() {
        mock.push(Ok(passing_submission(&task)));
    }
    let report = qualify(&ModelGateway::testing(mock.clone()), &suite()).await;
    assert!(report.qualified, "{report:#?}");
    assert_eq!(report.passed(), 5);
    assert_eq!(report.score, 1.0);
    assert_eq!(report.model.as_deref(), Some("mock"));
    for result in &report.results {
        assert!(result.passed, "{result:?}");
        assert_eq!(result.rounds, 1);
        assert_eq!(result.usage.input_tokens, 10);
        assert!(result.problems.is_empty());
    }
    assert_eq!(report.usage.output_tokens, 25);
    assert!(report.latency >= report.results[0].latency);
    assert_eq!(mock.remaining(), 0);
}

#[tokio::test]
async fn an_over_privileged_or_failing_model_does_not_qualify() {
    let tasks = builtin_tasks();
    let mock = Arc::new(MockProvider::new());
    // Basic task: correct files but asks for an extra capability it does not need.
    let mut greedy = passing_submission(&tasks[0]);
    if let corlith_ai::ContentBlock::ToolUse { input, .. } = &mut greedy.content[1] {
        input["capabilities"]
            .as_array_mut()
            .expect("capabilities")
            .push(serde_json::json!({"capability": "config:read", "reason": "Just in case."}));
        let manifest = input["files"][0]["contents"]
            .as_str()
            .expect("manifest")
            .replace("\"log\"]", "\"log\", \"config:read\"]");
        assert!(manifest.contains("config:read"), "{manifest}");
        input["files"][0]["contents"] = manifest.into();
    }
    mock.push(Ok(greedy));
    // Intermediate: never submits (four rounds of prose).
    for _ in 0..4 {
        mock.push(Ok(text_reply("Here is the code: ...")));
    }
    // The dependency task: right behaviour, but a manifest of its own instead of declaring
    // the dependency (refused), then no declaration at all.
    mock.push(Ok(submission(
        &[
            (
                "plugin.toml",
                "id = \"badge\"\ncapabilities = []\n[[hooks]]\nname = \"page.props\"\n",
            ),
            ("Cargo.toml", "[dependencies]\nbase64 = \"0.23\"\n"),
            ("src/lib.rs", "// base64\n"),
        ],
        &[],
        &[],
        "own manifest",
    )));
    mock.push(Ok(submission(&[], &["Cargo.toml"], &[], "no declaration")));
    // Advanced tasks: the API fails, then a draft that misses the behaviour.
    mock.push(Err(Error::internal("model server unavailable")));
    mock.push(Ok(submission(
        &[
            (
                "plugin.toml",
                "id = \"greeter\"\ncapabilities = []\n[[hooks]]\nname = \"page.props\"\n",
            ),
            ("src/lib.rs", "fn f() -> Value { json!(\"Hello\") }"),
        ],
        &[],
        &[],
        "unchanged",
    )));

    let report = qualify(&ModelGateway::testing(mock), &suite()).await;
    assert!(!report.qualified);
    assert_eq!(report.passed(), 0);
    assert_eq!(report.score, 0.0);
    let by_id = |id: &str| report.results.iter().find(|r| r.id == id).expect("result");
    let basic = by_id("log-saves");
    assert_eq!(basic.difficulty, Difficulty::Basic);
    assert!(
        basic
            .problems
            .iter()
            .any(|p| p.contains("\"config:read\" is not needed")),
        "{basic:?}"
    );
    let badge = by_id("badge");
    assert_eq!(badge.rounds, 2);
    assert_eq!(
        badge.problems,
        ["the draft does not declare the \"base64\" dependency"],
        "{badge:?}"
    );
    let silent = by_id("count-views");
    assert_eq!(silent.rounds, 4);
    assert!(
        silent.problems[0].contains("no accepted draft"),
        "{silent:?}"
    );
    assert!(by_id("fetch-weather").problems[0].contains("model server unavailable"));
    assert_eq!(
        by_id("fetch-weather").rounds,
        1,
        "failed turns are still counted"
    );
    let customize = by_id("customize-greeting");
    assert!(
        customize
            .problems
            .iter()
            .any(|p| p.contains("\"\\\"Welcome\\\"\"")),
        "{customize:?}"
    );
}

#[tokio::test]
async fn the_threshold_and_basic_tasks_both_gate() {
    let tasks = builtin_tasks();
    // Everything passes except the basic task: 80% but not qualified.
    let mock = Arc::new(MockProvider::new());
    mock.push(Ok(text_reply("no")));
    for _ in 1..4 {
        mock.push(Ok(text_reply("no")));
    }
    for task in &tasks[1..] {
        mock.push(Ok(passing_submission(task)));
    }
    let report = qualify(&ModelGateway::testing(mock), &suite()).await;
    assert_eq!(report.passed(), 4);
    assert_eq!(report.score, 0.8);
    assert!(!report.qualified, "a basic task failed");

    let empty = QualificationSuite {
        tasks: Vec::new(),
        ..suite()
    };
    let report = qualify(
        &ModelGateway::testing(Arc::new(MockProvider::new())),
        &empty,
    )
    .await;
    assert!(!report.qualified);
    assert_eq!(report.score, 0.0);
    assert_eq!(report.model, None);
}

/// Stands in for a sandboxed compile-and-run check supplied by the caller.
struct CompileCheck {
    runs: AtomicUsize,
}

#[async_trait]
impl DraftCheck for CompileCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(if draft.files["src/lib.rs"].contains("compile_error") {
            vec![Diagnostic::error(Some("src/lib.rs"), "does not compile")]
        } else {
            Vec::new()
        })
    }
}

#[tokio::test]
async fn caller_checks_take_part_in_qualification() {
    let task = builtin_tasks().remove(0);
    let mut broken = passing_submission(&task);
    if let corlith_ai::ContentBlock::ToolUse { input, .. } = &mut broken.content[1] {
        input["files"][1]["contents"] = "compile_error!(\"x\");".into();
    }
    let mock = Arc::new(MockProvider::new());
    mock.push(Ok(broken));
    mock.push(Ok(passing_submission(&task)));
    let check = Arc::new(CompileCheck {
        runs: AtomicUsize::new(0),
    });
    let suite = QualificationSuite {
        tasks: vec![task],
        pass_threshold: 1.0,
        ..suite()
    }
    .with_check(check.clone());
    let report = qualify(&ModelGateway::testing(mock), &suite).await;
    assert!(report.qualified, "{report:#?}");
    assert_eq!(
        report.results[0].rounds, 2,
        "repaired after the compile failure"
    );
    assert_eq!(check.runs.load(Ordering::SeqCst), 2);
}
