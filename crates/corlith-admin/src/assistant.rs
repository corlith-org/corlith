//! `Admin/Assistant`: draft a plugin from instructions with the configured model.
//!
//! The page drafts through [`stream`]: a `POST` answered with newline-delimited JSON events
//! (`application/x-ndjson`) as the model works, read incrementally by the page with
//! `fetch`. It is an ordinary same-origin request, so the session, the CSRF header and the
//! content security policy (`connect-src 'self'`) apply unchanged. Generation stops when the
//! client goes away (cancel): the response body owns the generation task and aborts it when
//! dropped. [`draft`] is the same without progress, answered with the Inertia page.

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use corlith_ai::{DraftProgress, PluginAssistant, PluginBrief, PluginDraft};
use corlith_core::{Error, Identifier, msg};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::{AppContext, Input, Principal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::permissions::ASSISTANT_USE;
use crate::support::admin;

/// `{ instructions, plugin_id }`.
#[derive(Debug, Deserialize)]
pub struct DraftInput {
    #[serde(default)]
    instructions: String,
    #[serde(default)]
    plugin_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct CapabilityView {
    capability: String,
    reason: String,
}

#[derive(Debug, Serialize)]
struct FileView {
    path: String,
    content: String,
}

/// `PluginDraft`.
#[derive(Debug, Serialize)]
pub struct DraftView {
    summary: String,
    requested_capabilities: Vec<CapabilityView>,
    /// The crates the draft declares besides the SDK (from the allow-list), with features.
    dependencies: Vec<DependencyView>,
    /// For a customisation: how its capabilities differ from the original's.
    capability_changes: Option<CapabilityChangesView>,
    warnings: Vec<String>,
    files: Vec<FileView>,
}

/// One declared dependency.
#[derive(Debug, Serialize)]
pub struct DependencyView {
    name: String,
    features: Vec<String>,
}

/// `PluginDraft::capability_changes`.
#[derive(Debug, Serialize)]
pub struct CapabilityChangesView {
    kept: Vec<String>,
    removed: Vec<String>,
    added: Vec<String>,
}

impl From<PluginDraft> for DraftView {
    fn from(draft: PluginDraft) -> Self {
        Self {
            summary: draft.summary,
            requested_capabilities: draft
                .requested_capabilities
                .into_iter()
                .map(|request| CapabilityView {
                    capability: request.capability,
                    reason: request.reason,
                })
                .collect(),
            dependencies: draft
                .dependencies
                .into_iter()
                .map(|dependency| DependencyView {
                    name: dependency.name,
                    features: dependency.features,
                })
                .collect(),
            capability_changes: draft
                .capability_changes
                .map(|changes| CapabilityChangesView {
                    kept: changes.kept,
                    removed: changes.removed,
                    added: changes.added,
                }),
            warnings: draft.warnings.iter().map(ToString::to_string).collect(),
            files: draft
                .files
                .into_iter()
                .map(|(path, content)| FileView { path, content })
                .collect(),
        }
    }
}

async fn render(
    ctx: &AppContext,
    inertia: Inertia,
    draft: Option<DraftView>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/Assistant",
            Props::new()
                .value("configured", ctx.assistant.is_some())
                .value("draft", draft),
        )
        .await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, ASSISTANT_USE)?;
    render(&ctx, inertia, None).await
}

/// The brief from the form (validated), and the configured assistant.
fn brief(ctx: &AppContext, input: &Input) -> Result<(Arc<PluginAssistant>, PluginBrief), Error> {
    let input: DraftInput = input.parse()?;
    let assistant = ctx
        .assistant
        .clone()
        .ok_or_else(|| Error::invalid("instructions", msg!("admin-assistant-not-configured")))?;
    if input.instructions.trim().is_empty() {
        return Err(Error::invalid(
            "instructions",
            msg!("admin-must-not-be-empty"),
        ));
    }
    let plugin_id = match input.plugin_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(id) => Some(
            Identifier::new(id)
                .map_err(|_| Error::invalid("plugin_id", msg!("admin-must-be-key")))?
                .to_string(),
        ),
    };
    Ok((
        assistant,
        PluginBrief {
            instructions: input.instructions,
            existing: None,
            plugin_id,
        },
    ))
}

/// Produce a draft and show it on the same page (nothing is stored or installed).
pub async fn draft(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, ASSISTANT_USE)?;
    let (assistant, brief) = brief(&ctx, &input)?;
    let draft = assistant.draft(brief).await?;
    render(&ctx, inertia, Some(draft.into())).await
}

/// Media type of [`stream`] responses.
pub const STREAM_CONTENT_TYPE: &str = "application/x-ndjson; charset=utf-8";
/// Lines buffered between the generation and the response body (and progress events
/// between the assistant and the forwarder): beyond that, the producer waits.
pub const STREAM_BUFFER: usize = 32;

/// One event line of [`stream`].
fn event_line(event: &Value) -> Bytes {
    let mut line = event.to_string();
    line.push('\n');
    Bytes::from(line)
}

/// The event for a progress report (`None` for kinds the page does not show).
fn progress_event(progress: DraftProgress) -> Option<Value> {
    Some(match progress {
        DraftProgress::RoundStarted { round } => json!({ "type": "round", "round": round }),
        DraftProgress::Text(text) => json!({ "type": "text", "text": text }),
        DraftProgress::ToolCallStarted { name } => json!({ "type": "tool", "name": name }),
        DraftProgress::Rejected { round, problems } => {
            json!({ "type": "rejected", "round": round, "problems": problems })
        }
        _ => return None,
    })
}

/// The final event: the draft, or the failure (details of server errors are not shown).
fn outcome_event(outcome: Result<PluginDraft, Error>) -> Value {
    match outcome {
        Ok(draft) => json!({ "type": "draft", "draft": DraftView::from(draft) }),
        Err(error) => {
            let fields: serde_json::Map<String, Value> = match &error {
                Error::Validation(errors) => errors
                    .iter()
                    .map(|(field, messages)| (field.to_owned(), json!(messages)))
                    .collect(),
                _ => serde_json::Map::new(),
            };
            if !error.is_public() {
                tracing::error!(%error, "assistant draft failed");
            }
            json!({
                "type": "error",
                "code": error.code(),
                "message": error.public_message(),
                "fields": fields,
            })
        }
    }
}

/// Aborts the generation when the response body is dropped (finished or disconnected).
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// `POST /admin/assistant/stream`: draft with live progress, as newline-delimited JSON:
/// `round`, `text`, `tool` and `rejected` events while the model works, then exactly one
/// `draft` or `error` event. Problems with the request itself (permission, CSRF, invalid
/// input, no provider) are answered before streaming as ordinary JSON errors.
pub async fn stream(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, ASSISTANT_USE)?;
    let (assistant, brief) = match brief(&ctx, &input) {
        Ok(parsed) => parsed,
        // Answered as JSON (not the redirect back an Inertia form gets): the page reads it.
        Err(error @ Error::Validation(_)) => {
            let mut report = outcome_event(Err(error));
            report.as_object_mut().map(|object| object.remove("type"));
            return Ok((
                axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                axum::Json(json!({ "error": report })),
            )
                .into_response());
        }
        Err(error) => return Err(error.into()),
    };
    // Bounded on both legs (second review N8): a client that reads slowly holds the
    // generation back instead of letting progress pile up in memory.
    let (sender, receiver) = mpsc::channel::<Bytes>(STREAM_BUFFER);
    let (progress, mut events) = mpsc::channel::<DraftProgress>(STREAM_BUFFER);
    let forward = sender.clone();
    let forwarder = tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let Some(event) = progress_event(event)
                && forward.send(event_line(&event)).await.is_err()
            {
                // The client left; the generation is being aborted.
                return;
            }
        }
    });
    // With the request's actor, whose budget (if it is an agent's) its tokens come from.
    let task = tokio::spawn(corlith_kernel::governance::agents::carried(async move {
        let outcome = assistant.draft_to_channel(brief, &progress).await;
        drop(progress);
        // Every progress line goes out before the outcome.
        let _ = forwarder.await;
        let _ = sender.send(event_line(&outcome_event(outcome))).await;
    }));
    let body = futures::stream::unfold(
        (receiver, AbortOnDrop(task)),
        |(mut receiver, guard)| async move {
            let line = receiver.recv().await?;
            Some((Ok::<_, Infallible>(line), (receiver, guard)))
        },
    );
    Response::builder()
        .header(header::CONTENT_TYPE, STREAM_CONTENT_TYPE)
        .header(header::CACHE_CONTROL, "no-store")
        // Proxies must pass events on as they come.
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(body))
        .map_err(|error| Error::internal(format!("stream response: {error}")).into())
}
