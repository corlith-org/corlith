//! `Admin/SiteAssistant`: say what the site should have, read the plan, change it, carry it out
//! (ARCHITECTURE "The site-owner assistant"). Every rule is
//! `corlith_kernel::site_assistant`'s; what the page is given of a step is the site's own account
//! of it, and the model's words go apart. Every response of these routes is `no-store`.
//!
//! [`ask`] answers with newline-delimited JSON, one line for each thing the model does, and is
//! stopped with the request, as the package assistant's stream is. A plan that is carried out is
//! not: [`run`] answers at once, and the page asks how far it is.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header;
use axum::response::Response;
use corlith_ai::site_assistant::TurnEvent;
use corlith_core::boxed::Boxed;
use corlith_core::{Error, msg};
use corlith_http::session::{self, Session};
use corlith_http::{Flash, HttpError, Inertia, Props};
use corlith_kernel::site_assistant::{
    self as assistant, MAX_MESSAGE_CHARS, SITE_ASSISTANT_USE, Shown,
};
use corlith_kernel::tools::Invoker;
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::assistant::STREAM_CONTENT_TYPE;
use crate::support::admin;

pub const INDEX: &str = "/admin/site-assistant";
pub const ASK: &str = "/admin/site-assistant/ask";
pub const REMOVE: &str = "/admin/site-assistant/remove";
pub const MOVE: &str = "/admin/site-assistant/move";
pub const EDIT: &str = "/admin/site-assistant/edit";
pub const RUN: &str = "/admin/site-assistant/run";
pub const CLEAR: &str = "/admin/site-assistant/clear";

/// Progress lines that wait for a slow reader; more are left out, the outcome never is.
const STREAM_BUFFER: usize = 128;

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let conversation = match ctx.site_assistant {
        Some(_) => Some(assistant::show(&ctx, &Invoker::signed_in(&principal)).await?),
        None => None,
    };
    inertia
        .encrypt_history(true)
        .render(
            "Admin/SiteAssistant",
            Props::new()
                .value("conversation", conversation)
                .value("max_message", MAX_MESSAGE_CHARS),
        )
        .await
}

/// `{ message }`.
#[derive(Debug, Deserialize)]
struct AskInput {
    #[serde(default)]
    message: String,
}

fn event_line(event: &Value) -> Bytes {
    let mut line = event.to_string();
    line.push('\n');
    Bytes::from(line)
}

fn progress(event: TurnEvent) -> Value {
    match event {
        TurnEvent::Asking { round } => json!({ "type": "asking", "round": round }),
        TurnEvent::Reading { tool } => json!({ "type": "reading", "tool": tool }),
        TurnEvent::Drafted { tool, accepted } => {
            json!({ "type": "drafted", "tool": tool, "accepted": accepted })
        }
    }
}

fn outcome(result: Result<Shown, Error>) -> Value {
    match result {
        // The page asks for the conversation itself.
        Ok(_) => json!({ "type": "done" }),
        Err(error) => {
            let fields: serde_json::Map<String, Value> = match &error {
                Error::Validation(errors) => errors
                    .iter()
                    .map(|(field, messages)| (field.to_owned(), json!(messages)))
                    .collect(),
                _ => serde_json::Map::new(),
            };
            if !error.is_public() {
                tracing::error!(%error, "a turn of the site assistant failed");
            }
            json!({ "type": "error", "message": error.public_message(), "fields": fields })
        }
    }
}

/// Ends the turn when the response is dropped: the client went away.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub async fn ask(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let input: AskInput = input.parse()?;
    let invoker = Invoker::signed_in(&principal);
    let (sender, receiver) = mpsc::channel::<Bytes>(STREAM_BUFFER);
    let lines = sender.clone();
    let work: Boxed<'static, ()> = Box::pin(async move {
        let mut sink = |event: TurnEvent| {
            let _ = lines.try_send(event_line(&progress(event)));
        };
        let result = assistant::ask(&ctx, &invoker, &input.message, &mut sink).await;
        let _ = sender.send(event_line(&outcome(result))).await;
    });
    // With the request's actor, whom its tokens are counted for, and in its language.
    let task = tokio::spawn(corlith_kernel::governance::agents::carried(
        corlith_i18n::within(corlith_i18n::current(), work),
    ));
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

/// `{ plan, step?, to?, values?, confirmed? }`: the digest of the plan the page showed, the step's
/// number from 1, where it goes, its new values by their places, and the numbers of the steps that
/// destroy something and that the person confirmed one by one.
#[derive(Debug, Deserialize)]
struct PlanInput {
    #[serde(default)]
    plan: String,
    #[serde(default)]
    step: usize,
    #[serde(default)]
    to: usize,
    #[serde(default)]
    values: BTreeMap<String, Value>,
    #[serde(default)]
    confirmed: BTreeSet<usize>,
}

/// Back to the page; a plan that is another now is said there, beside the plan as it is.
async fn back<T>(
    inertia: &Inertia,
    session: &Session,
    result: Result<T, Error>,
) -> Result<Response, HttpError> {
    match result {
        Ok(_) => {}
        Err(Error::Conflict(message)) => {
            session::flash(session, Flash::error(message)).await?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(inertia.redirect(INDEX))
}

pub async fn remove(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let input: PlanInput = input.parse()?;
    let invoker = Invoker::signed_in(&principal);
    let removed = assistant::remove_step(&ctx, &invoker, &input.plan, input.step).await;
    back(&inertia, &session, removed).await
}

/// Put a step in another place.
pub async fn shift(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let PlanInput { plan, step, to, .. } = input.parse()?;
    let invoker = Invoker::signed_in(&principal);
    let moved = assistant::move_step(&ctx, &invoker, &plan, step, to).await;
    back(&inertia, &session, moved).await
}

/// Give a step other values.
pub async fn edit(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let input: PlanInput = input.parse()?;
    let invoker = Invoker::signed_in(&principal);
    let edited = assistant::edit_step(&ctx, &invoker, &input.plan, input.step, &input.values).await;
    back(&inertia, &session, edited).await
}

pub async fn run(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    let input: PlanInput = input.parse()?;
    let invoker = Invoker::signed_in(&principal);
    let begun = assistant::carry_out(&ctx, &invoker, &input.plan, &input.confirmed).await;
    back(&inertia, &session, begun).await
}

pub async fn clear(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, SITE_ASSISTANT_USE)?;
    if assistant::clear(&ctx, &Invoker::signed_in(&principal)).await? {
        session::flash(
            &session,
            Flash::info(msg!("admin-site-assistant-will-stop")),
        )
        .await?;
    }
    Ok(inertia.redirect(INDEX))
}
