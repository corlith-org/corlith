//! Progress delivery with back-pressure (security review N8): a slow or stalled reader of
//! `PluginAssistant::draft_to_channel` pauses the model's stream instead of letting events
//! pile up in memory, and a reader that goes away stops the draft. No model is called.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use corlith_ai::testing::{minimal_plugin_files, placeholder_config, submission};
use corlith_ai::{
    CheckedRequest, Completion, DraftProgress, ModelGateway, ModelProvider, PluginAssistant,
    PluginBrief, StreamEvent, StreamSink,
};
use corlith_core::Result;
use tokio::sync::mpsc;

/// Streams `events` text fragments (yielding between them, as a network stream would), then
/// answers with a valid draft. Counts what it has emitted.
struct Chatty {
    events: usize,
    emitted: Arc<AtomicUsize>,
}

#[async_trait]
impl ModelProvider for Chatty {
    async fn complete(&self, _request: CheckedRequest) -> Result<Completion> {
        unreachable!("only streamed")
    }

    async fn complete_streaming(
        &self,
        _request: CheckedRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        for _ in 0..self.events {
            sink(StreamEvent::Text("x".into()));
            self.emitted.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
        }
        let files = minimal_plugin_files("hello");
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, c)| (p.as_str(), c.as_str()))
            .collect();
        Ok(submission(&files, &[], &[("log", "Logs.")], "done"))
    }
}

fn brief() -> PluginBrief {
    PluginBrief {
        instructions: "Log saves.".into(),
        existing: None,
        plugin_id: Some("hello".into()),
    }
}

#[tokio::test]
async fn a_stalled_reader_pauses_the_model_stream() {
    let emitted = Arc::new(AtomicUsize::new(0));
    let assistant = Arc::new(PluginAssistant::new(
        ModelGateway::testing(Arc::new(Chatty {
            events: 100_000,
            emitted: emitted.clone(),
        })),
        placeholder_config(),
    ));
    let (sender, mut receiver) = mpsc::channel(4);
    let task = tokio::spawn({
        let assistant = assistant.clone();
        async move { assistant.draft_to_channel(brief(), &sender).await }
    });
    // Nobody reads: the stream must stop after a small, fixed number of events.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stalled = emitted.load(Ordering::SeqCst);
    assert!(
        stalled <= 4 + 64 + 2,
        "{stalled} events produced for a stalled reader"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(emitted.load(Ordering::SeqCst), stalled, "still paused");

    // Reading resumes it; every event arrives, in order, then the draft.
    let mut texts = 0;
    let mut first = None;
    while let Some(event) = receiver.recv().await {
        first.get_or_insert_with(|| event.clone());
        if matches!(event, DraftProgress::Text(_)) {
            texts += 1;
        }
    }
    assert_eq!(first, Some(DraftProgress::RoundStarted { round: 1 }));
    assert_eq!(texts, 100_000);
    let draft = task.await.expect("joined").expect("draft");
    assert_eq!(draft.summary, "done");
}

#[tokio::test]
async fn a_reader_that_goes_away_stops_the_draft() {
    let emitted = Arc::new(AtomicUsize::new(0));
    let assistant = PluginAssistant::new(
        ModelGateway::testing(Arc::new(Chatty {
            events: 100_000,
            emitted: emitted.clone(),
        })),
        placeholder_config(),
    );
    let (sender, receiver) = mpsc::channel(4);
    drop(receiver);
    let error = assistant
        .draft_to_channel(brief(), &sender)
        .await
        .expect_err("stopped");
    assert!(error.to_string().contains("receiver went away"), "{error}");
    assert!(
        emitted.load(Ordering::SeqCst) < 100,
        "the stream was not drained"
    );
}

#[tokio::test]
async fn the_whole_draft_is_time_boxed() {
    struct Silent;
    #[async_trait]
    impl ModelProvider for Silent {
        async fn complete(&self, _request: CheckedRequest) -> Result<Completion> {
            std::future::pending().await
        }
    }
    let mut config = placeholder_config();
    config.max_duration = Duration::from_millis(200);
    let error = PluginAssistant::new(ModelGateway::testing(Arc::new(Silent)), config)
        .draft(brief())
        .await
        .expect_err("timed out");
    assert!(error.to_string().contains("took longer"), "{error}");
}
