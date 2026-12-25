//! **The site-owner assistant** (ARCHITECTURE "The site-owner assistant"): a person says in plain
//! language what they want of their site and gets a plan — ordinary tool calls — to read, change
//! and carry out.
//!
//! # Rules
//!
//! * **The model never acts.** It reads through the tools of [`offer`], and a tool that changes
//!   the site only writes a step down ([`bench`]). The loop with the model is
//!   `corlith_ai::site_assistant`.
//! * **The person sees the site's own account of each step** ([`plan::StepView`]): from the tool
//!   and its input, never from the model's words, which are shown apart.
//! * **What was shown is what runs** ([`carry_out`]): the digest of the plan shown is sent back,
//!   every step is checked anew first, and a plan that is no longer the one shown is stored and
//!   shown again, not run.
//! * **It runs as the person**, through the ordinary executor, with the rights the account has at
//!   each step; a tool that changes authority or takes a secret is refused there too
//!   ([`corlith_tools::Registry::run_drafted`]). The audit log says who ran it and that the
//!   assistant drew it up.
//! * **What destroys something is confirmed by itself**: a plan with such a step is not begun until
//!   its person confirmed that very step beside the plan ([`carry_out`]), the executor refuses it
//!   without that, and the audit log says which steps were confirmed.
//! * **The person's changes** — a step taken out, moved, or given other values — make a new plan:
//!   every step is checked anew, and shown, before it can be carried out.
//! * **It stops at the first step that fails**, and says how far it came. The run is a task of
//!   its own, so a window that is closed leaves nothing half known; after a server that stopped,
//!   the step it was at is `unknown` and nothing is run again.
//! * **One conversation for each account**, private to it, deleted after a day ([`store`]), in no
//!   backup, part of a person's export and erasure ([`personal`]).
//! * **Off by default**: it is there with `ai.site_assistant` and a model provider, for whoever
//!   holds [`SITE_ASSISTANT_USE`].
//!
//! Whatever the model reads may hold orders to it. The worst that comes of it is a wrong step,
//! which the person reads as what it is.

mod bench;
mod offer;
pub mod personal;
mod plan;
mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_ai::ModelGateway;
use corlith_ai::site_assistant::{
    LimitReached, SiteAssistant, Speaker, Turn, TurnEnd, TurnEvent, TurnLimits,
};
use corlith_core::settings::{DataClass, SITE_ASSISTANT_LEAST_TOKENS};
use corlith_core::{Error, Message, Result, msg};
use corlith_db::Db;
use corlith_tools::render::printable_text;
use corlith_tools::{Approved, Invoker as _};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use self::plan::{Check, Progress, Step, Written, digest, said};
pub use self::plan::{Editable, MAX_STEPS, StepView};
use self::store::{Body, Conversation, State};
pub use self::store::{
    CONVERSATIONS, CONVERSATIONS_TABLE, EXPIRY_INDEX, Ended, LIFETIME, Said, Who,
};
use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::governance::{self, Actor, Governance, Target, actions, agents, require_now};
use crate::tools::Invoker;

/// Who may use the assistant (restricted; declared by the kernel's `system` module). It gives no
/// other right: a plan does what its person may do.
pub const SITE_ASSISTANT_USE: &str = "site_assistant.use";

/// The longest message a person sends.
pub const MAX_MESSAGE_CHARS: usize = 4_000;
/// The most messages of a person in one conversation; then it is begun again.
pub const MAX_MESSAGES: usize = 20;
/// How long a run may be silent before it is taken for one whose server stopped.
const STEP_TIME: TimeDelta = TimeDelta::minutes(15);
/// How often a run says that it is alive while a step goes on, and how many times at most: a step
/// that never ends does not hold the conversation for ever.
const ALIVE: (Duration, u32) = (Duration::from_secs(5 * 60), 24);

/// The assistant, as the application has it.
#[derive(Debug)]
pub struct SiteAssistantService {
    gateway: ModelGateway,
    limits: TurnLimits,
}

impl SiteAssistantService {
    pub(crate) fn new(gateway: ModelGateway) -> Self {
        Self {
            gateway,
            limits: TurnLimits::default(),
        }
    }

    fn model(&self, tokens: u64) -> SiteAssistant {
        SiteAssistant::new(
            self.gateway.clone(),
            TurnLimits {
                tokens: tokens.min(self.limits.tokens),
                ..self.limits
            },
        )
    }
}

fn conflict(message: Message) -> Error {
    Error::conflict(said(message))
}

/// The service for `invoker`, and whose conversation is theirs: refused unless the assistant is
/// on, `invoker` is a person who is there, and holds [`SITE_ASSISTANT_USE`].
async fn admitted<'a>(
    ctx: &'a AppContext,
    invoker: &Invoker,
) -> Result<(&'a Arc<SiteAssistantService>, Uuid)> {
    let service = ctx
        .site_assistant
        .as_ref()
        .ok_or_else(|| Error::not_found(said(msg!("kernel-site-assistant-off"))))?;
    let actor = invoker.actor();
    agents::refuse_agent(actor)?;
    if !invoker.person_present() {
        return Err(Error::access_denied(said(msg!(
            "kernel-site-assistant-only-a-person"
        ))));
    }
    require_now(ctx, actor, SITE_ASSISTANT_USE).await?;
    Ok((service, account_of(actor)))
}

/// The account whose conversation `actor`'s is; the operator, who has none, is the nil id.
fn account_of(actor: &Actor) -> Uuid {
    actor.user_id().unwrap_or(Uuid::nil())
}

// ---------------------------------------------------------------------------------------
// What a person sees
// ---------------------------------------------------------------------------------------

/// A conversation as its person sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shown {
    /// `ready`, `thinking`, `running` or `stopping`.
    pub state: &'static str,
    /// What was said; the model's lines are its own words and nothing the site says.
    pub said: Vec<Said>,
    /// Why the last answer is not whole.
    pub note: Option<String>,
    pub steps: Vec<StepView>,
    /// What to send back to carry the plan out: `None` when there is nothing to carry out.
    pub digest: Option<String>,
    /// The same digest, to change the plan: there also when a step is refused.
    pub plan: Option<String>,
    /// How the plan's run ended.
    pub ended: Option<Ended>,
    pub messages_left: usize,
    pub expires_at: Option<DateTime<Utc>>,
    /// The classes of the site's data that the model may not receive, of those it could use.
    pub withheld: Vec<DataClass>,
}

async fn view(
    ctx: &AppContext,
    service: &SiteAssistantService,
    invoker: &Invoker,
    conversation: Option<&Conversation>,
) -> Result<Shown> {
    let model = service.model(u64::MAX);
    let withheld = [
        DataClass::Configuration,
        DataClass::PublishedContent,
        DataClass::UnpublishedContent,
        DataClass::PersonalData,
    ]
    .into_iter()
    .filter(|class| !model.may_receive(*class))
    .collect();
    let empty = Body::default();
    let body = conversation.map_or(&empty, |conversation| &conversation.body);
    let mut steps = Vec::with_capacity(body.steps.len());
    for step in &body.steps {
        let described: Boxed<'_, _> = Box::pin(plan::described(ctx, invoker, step));
        steps.push(described.await?);
    }
    let refused = body
        .steps
        .iter()
        .any(|step| matches!(step.check, Check::Refused { .. }));
    Ok(Shown {
        state: match conversation {
            Some(Conversation { lost: true, .. }) | None => State::Ready.as_str(),
            Some(Conversation {
                state: State::Running,
                stopping: true,
                ..
            }) => "stopping",
            Some(conversation) => conversation.state.as_str(),
        },
        said: body.said.iter().map(shown_words).collect(),
        note: body.note.clone(),
        steps,
        digest: conversation
            .and_then(|conversation| conversation.digest.clone())
            .filter(|_| !refused),
        plan: conversation.and_then(|conversation| conversation.digest.clone()),
        ended: body.ended,
        messages_left: MAX_MESSAGES.saturating_sub(messages(body)),
        expires_at: conversation.map(|conversation| conversation.expires_at),
        withheld,
    })
}

/// What was said, for the person: in the model's words every character that is not seen is written
/// as its code, at the terminal and on the page alike.
fn shown_words(said: &Said) -> Said {
    Said {
        who: said.who,
        text: match said.who {
            Who::Person => said.text.clone(),
            Who::Model => printable_text(&said.text),
        },
    }
}

fn messages(body: &Body) -> usize {
    body.said
        .iter()
        .filter(|said| said.who == Who::Person)
        .count()
}

/// The conversation of `invoker`, empty when there is none.
pub async fn show(ctx: &AppContext, invoker: &Invoker) -> Result<Shown> {
    let (service, account) = admitted(ctx, invoker).await?;
    end_lost_runs(ctx, Some(account)).await?;
    let conversation = store::of_account(&ctx.db, account).await?;
    view(ctx, service, invoker, conversation.as_ref()).await
}

// ---------------------------------------------------------------------------------------
// A turn of the model
// ---------------------------------------------------------------------------------------

/// Gives the conversation back when whoever asked goes away before the turn has ended.
struct Turning {
    db: Db,
    account: Uuid,
    lease: Uuid,
    ended: bool,
}

impl Drop for Turning {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        let (db, account, lease) = (self.db.clone(), self.account, self.lease);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = store::let_go(&db, account, lease).await {
                    tracing::warn!(%error, "an abandoned turn of the site assistant could not be given back; it ends by itself");
                }
            });
        }
    }
}

/// Send `message` to the model for `invoker` and take down what it drafts, telling `sink` what
/// happens meanwhile. Dropped half way, it leaves the conversation as it was.
///
/// The steps of an answer replace the plan there was; an answer without any leaves it.
pub async fn ask(
    ctx: &AppContext,
    invoker: &Invoker,
    message: &str,
    sink: &mut (dyn FnMut(TurnEvent) + Send),
) -> Result<Shown> {
    let (service, account) = admitted(ctx, invoker).await?;
    let message = message.trim();
    if message.is_empty() {
        return Err(Error::invalid(
            "message",
            msg!("kernel-site-assistant-message-empty"),
        ));
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(Error::invalid(
            "message",
            msg!(
                "kernel-site-assistant-message-long",
                max = MAX_MESSAGE_CHARS
            ),
        ));
    }
    end_lost_runs(ctx, Some(account)).await?;
    let time =
        TimeDelta::from_std(service.limits.time).map_err(Error::internal)? + TimeDelta::minutes(1);
    let Some((lease, conversation)) = store::begin_turn(&ctx.db, account, time).await? else {
        return Err(conflict(msg!("kernel-site-assistant-busy")));
    };
    let mut turning = Turning {
        db: ctx.db.clone(),
        account,
        lease,
        ended: false,
    };
    let held = (account, conversation.id, lease);
    let turn: Boxed<'_, _> = Box::pin(turn(
        ctx,
        service,
        invoker,
        &conversation,
        lease,
        message,
        sink,
    ));
    // As the invoker, whoever calls: a model is asked for somebody, or not at all.
    let (actor, principal) = (invoker.actor().clone(), invoker.principal());
    let body = match governance::acting_for_request(actor, principal, turn).await {
        Ok(body) => body,
        Err(error) => {
            store::let_go(&ctx.db, account, lease).await?;
            turning.ended = true;
            return Err(error);
        }
    };
    let waiting = !body.steps.is_empty() && body.ended.is_none();
    let digest = waiting.then(|| digest(conversation.id, &body.steps));
    let kept = store::give_back(&ctx.db, held, &body, digest.as_deref()).await?;
    turning.ended = kept;
    if !kept {
        return Err(conflict(msg!("kernel-site-assistant-cleared")));
    }
    let conversation = store::of_account(&ctx.db, account).await?;
    view(ctx, service, invoker, conversation.as_ref()).await
}

/// One turn of `conversation`, held by `lease`: what it holds afterwards.
async fn turn(
    ctx: &AppContext,
    service: &SiteAssistantService,
    invoker: &Invoker,
    conversation: &Conversation,
    lease: Uuid,
    message: &str,
    sink: &mut (dyn FnMut(TurnEvent) + Send),
) -> Result<Body> {
    let account = conversation.account;
    let mut body = conversation.body.clone();
    // What was said and drafted goes on where it was said, or not at all (eightieth review BU7).
    let to = crate::tools::digest(service.model(u64::MAX).address());
    let moved = (!body.said.is_empty() || !body.steps.is_empty()) && body.to.as_ref() != Some(&to);
    if moved {
        body = Body::default();
    }
    body.to = Some(to);
    if messages(&body) >= MAX_MESSAGES {
        return Err(Error::invalid(
            "message",
            msg!(
                "kernel-site-assistant-too-many-messages",
                max = MAX_MESSAGES
            ),
        ));
    }
    let used = conversation.tokens_today();
    let left = ctx
        .settings
        .ai
        .site_assistant_daily_tokens()
        .saturating_sub(used);
    if left < SITE_ASSISTANT_LEAST_TOKENS {
        return Err(Error::rate_limited(
            said(msg!("kernel-site-assistant-day-used-up")),
            seconds_left_today(),
        ));
    }
    let model = service.model(left);
    // Counted before anything is sent with the most the turn may use: one that nobody ends — the
    // window was closed, the server stopped — is not counted as nothing.
    let most = model.limits().tokens;
    store::count_tokens(&ctx.db, account, lease, used.saturating_add(most)).await?;

    let tools = offer::offered(crate::tools::registry()?, &model, invoker)?;
    let history: Vec<(Speaker, String)> = body
        .said
        .iter()
        .map(|said| {
            let speaker = match said.who {
                Who::Person => Speaker::Person,
                Who::Model => Speaker::Model,
            };
            (speaker, said.text.clone())
        })
        .collect();
    let told = (!body.steps.is_empty()).then(|| {
        plan::for_the_model(&body.steps, |classes| {
            classes.iter().all(|class| model.may_receive(*class))
        })
    });
    let mut bench = bench::Bench {
        ctx,
        model: &model,
        invoker,
        visitor: ctx.access.principal_for(None).await?,
        steps: Vec::new(),
    };
    let outcome = model
        .turn(
            Turn {
                said: &history,
                message,
                plan: told.as_deref(),
                holds: body.holds.clone(),
                tools: &tools,
            },
            &mut bench,
            sink,
        )
        .await;
    let steps = bench.steps;
    store::count_tokens(
        &ctx.db,
        account,
        lease,
        used.saturating_add(outcome.tokens.min(most)),
    )
    .await?;

    let person = Said {
        who: Who::Person,
        text: message.to_owned(),
    };
    body.said.push(person);
    body.note = None;
    let whole = match outcome.end {
        TurnEnd::Answered(text) => {
            if text.is_empty() {
                body.note = steps
                    .is_empty()
                    .then(|| said(msg!("kernel-site-assistant-no-answer")));
            } else {
                body.holds.extend(outcome.holds.iter().copied());
                body.said.push(Said {
                    who: Who::Model,
                    text,
                });
            }
            true
        }
        TurnEnd::Limit(limit) => {
            body.note = Some(said(match limit {
                LimitReached::Rounds | LimitReached::Calls => {
                    msg!("kernel-site-assistant-limit-calls")
                }
                LimitReached::Tokens => msg!("kernel-site-assistant-limit-tokens"),
                LimitReached::Time => msg!("kernel-site-assistant-limit-time"),
            }));
            true
        }
        TurnEnd::Failed(error) => {
            tracing::warn!(%error, "a turn of the site assistant failed");
            body.note = Some(match error {
                // What the policy, the budget or the model itself refuses is said as it is.
                Error::AccessDenied(why) => why,
                Error::RateLimited { .. } => error.to_string(),
                _ => said(msg!("kernel-site-assistant-model-failed")),
            });
            false
        }
    };
    if moved {
        let begun = said(msg!("kernel-site-assistant-model-changed"));
        body.note = Some(match body.note.take() {
            Some(note) => format!("{begun} {note}"),
            None => begun,
        });
    }
    if whole && !steps.is_empty() {
        // The model's inputs may repeat what it read, and they are told to it again.
        body.holds.extend(outcome.holds);
        body.steps = steps;
        body.run = None;
        body.ended = None;
    }
    Ok(body)
}

fn seconds_left_today() -> u64 {
    const DAY: i64 = 24 * 60 * 60;
    u64::try_from(DAY - Utc::now().timestamp().rem_euclid(DAY)).unwrap_or(1)
}

// ---------------------------------------------------------------------------------------
// The person's changes
// ---------------------------------------------------------------------------------------

/// The waiting conversation of `account` whose plan was `shown`.
async fn waiting(ctx: &AppContext, account: Uuid, shown: &str) -> Result<Conversation> {
    let conversation = store::of_account(&ctx.db, account)
        .await?
        .ok_or_else(|| conflict(msg!("kernel-site-assistant-gone")))?;
    if conversation.state != State::Ready {
        return Err(conflict(msg!("kernel-site-assistant-busy")));
    }
    if conversation.digest.as_deref() != Some(shown) {
        return Err(conflict(msg!("kernel-site-assistant-plan-changed")));
    }
    Ok(conversation)
}

/// The index of step `number` (from 1) of `steps`.
fn index_of(steps: &[Step], number: usize) -> Result<usize> {
    number
        .checked_sub(1)
        .filter(|index| *index < steps.len())
        .ok_or_else(|| Error::not_found("step"))
}

/// Take step `number` (from 1) out of the plan that was `shown`: the steps that are left are
/// checked anew.
pub async fn remove_step(
    ctx: &AppContext,
    invoker: &Invoker,
    shown: &str,
    number: usize,
) -> Result<Shown> {
    change_plan(ctx, invoker, shown, |steps| {
        steps.remove(index_of(steps, number)?);
        Ok(())
    })
    .await
}

/// Put step `from` of the plan that was `shown` where step `to` is (both from 1): every step is
/// checked anew, in the order they are in then.
pub async fn move_step(
    ctx: &AppContext,
    invoker: &Invoker,
    shown: &str,
    from: usize,
    to: usize,
) -> Result<Shown> {
    change_plan(ctx, invoker, shown, |steps| {
        let (from, to) = (index_of(steps, from)?, index_of(steps, to)?);
        let step = steps.remove(from);
        steps.insert(to, step);
        Ok(())
    })
    .await
}

/// Give step `number` (from 1) of the plan that was `shown` the values `changes`, each by its place
/// ([`Editable::place`]): a text, a number or a yes or no in place of one that is there. Every step
/// is checked anew. Refused, keyed `values`, when there is no such value or the tool does not take
/// it.
pub async fn edit_step(
    ctx: &AppContext,
    invoker: &Invoker,
    shown: &str,
    number: usize,
    changes: &BTreeMap<String, serde_json::Value>,
) -> Result<Shown> {
    change_plan(ctx, invoker, shown, |steps| {
        let index = index_of(steps, number)?;
        let step = &mut steps[index];
        step.input = plan::edited(&step.tool, &step.input, changes)?;
        Ok(())
    })
    .await
}

/// Make `change` to the steps of the plan that was `shown`, check them all anew and keep them as
/// the plan there is.
async fn change_plan(
    ctx: &AppContext,
    invoker: &Invoker,
    shown: &str,
    change: impl FnOnce(&mut Vec<Step>) -> Result<()>,
) -> Result<Shown> {
    let (service, account) = admitted(ctx, invoker).await?;
    let conversation = waiting(ctx, account, shown).await?;
    let mut body = conversation.body.clone();
    change(&mut body.steps)?;
    let checking: Boxed<'_, _> = Box::pin(plan::rechecked(ctx, invoker, &body.steps));
    body.steps = checking.await?;
    let digest = (!body.steps.is_empty()).then(|| digest(conversation.id, &body.steps));
    if !store::replace(&ctx.db, &conversation, shown, &body, digest.as_deref()).await? {
        return Err(conflict(msg!("kernel-site-assistant-plan-changed")));
    }
    let conversation = store::of_account(&ctx.db, account).await?;
    view(ctx, service, invoker, conversation.as_ref()).await
}

/// Stop: a plan that runs ends after the step it is at (`true`), and anything else of the
/// conversation is deleted, a turn under way with it (`false`).
pub async fn clear(ctx: &AppContext, invoker: &Invoker) -> Result<bool> {
    let (_, account) = admitted(ctx, invoker).await?;
    if store::stop(&ctx.db, account).await? {
        return Ok(true);
    }
    end_lost_runs(ctx, Some(account)).await?;
    store::clear(&ctx.db, account).await?;
    Ok(false)
}

// ---------------------------------------------------------------------------------------
// Carrying a plan out
// ---------------------------------------------------------------------------------------

/// Begin to carry out the plan that was `shown`, as `invoker`: the returned task ends with it,
/// and goes on when nobody waits for it.
///
/// Every step is checked anew first. When the plan is no longer the one shown, or a step would be
/// refused now, nothing is run: the plan as it is now takes its place, to be looked at.
///
/// `confirmed` are the numbers (from 1) of the steps that the person confirmed one by one. Unless
/// every step that destroys something is among them nothing is run either: refused, keyed `confirm`.
pub async fn carry_out(
    ctx: &AppContext,
    invoker: &Invoker,
    shown: &str,
    confirmed: &BTreeSet<usize>,
) -> Result<tokio::task::JoinHandle<Ended>> {
    let (_, account) = admitted(ctx, invoker).await?;
    let conversation = waiting(ctx, account, shown).await?;
    let mut body = conversation.body.clone();
    let checking: Boxed<'_, _> = Box::pin(plan::rechecked(ctx, invoker, &body.steps));
    body.steps = checking.await?;
    let now = digest(conversation.id, &body.steps);
    if now != shown {
        store::replace(&ctx.db, &conversation, shown, &body, Some(&now)).await?;
        return Err(conflict(msg!("kernel-site-assistant-plan-changed")));
    }
    if body
        .steps
        .iter()
        .any(|step| matches!(step.check, Check::Refused { .. }))
    {
        return Err(conflict(msg!("kernel-site-assistant-step-refused")));
    }
    let mut agreed = Vec::new();
    for (index, step) in body.steps.iter_mut().enumerate() {
        if !plan::destroys(&step.tool) {
            continue;
        }
        let number = index + 1;
        if !confirmed.contains(&number) {
            return Err(Error::invalid(
                corlith_tools::CONFIRM_FIELD,
                msg!("kernel-site-assistant-confirm-step", number = number),
            ));
        }
        step.confirmed = true;
        agreed.push(number);
    }
    let run = Uuid::now_v7();
    body.run = Some(run);
    let Some(lease) = store::begin_run(&ctx.db, &conversation, shown, &body, STEP_TIME).await?
    else {
        return Err(conflict(msg!("kernel-site-assistant-plan-changed")));
    };
    let began = record(
        ctx,
        invoker.actor(),
        actions::ASSISTANT_RUN,
        run,
        json!({
            "plan": run,
            "digest": shown,
            "tools": body.steps.iter().map(|step| step.tool.as_str()).collect::<Vec<_>>(),
            // Which of them destroy something, each confirmed by itself.
            "confirmed": agreed,
        }),
    )
    .await;
    if let Err(error) = began {
        // Nothing runs that the log does not know of: the plan waits as before, with nothing
        // confirmed.
        body.run = None;
        for step in &mut body.steps {
            step.confirmed = false;
        }
        let held = (account, conversation.id, lease);
        store::give_back(&ctx.db, held, &body, Some(shown)).await?;
        return Err(error);
    }
    let work = run_steps(
        ctx.clone(),
        invoker.clone(),
        (account, conversation.id, lease),
        body,
        run,
    );
    let class = corlith_core::hooks::acting_class();
    let work = corlith_core::hooks::acting(async move {
        if let Some(class) = class {
            corlith_core::hooks::set_acting_class(class);
        }
        work.await
    });
    let work = corlith_i18n::within(corlith_i18n::current(), work);
    Ok(tokio::spawn(agents::carried(work)))
}

/// Record `action` of plan run `run`.
async fn record(
    ctx: &AppContext,
    actor: &Actor,
    action: crate::governance::AuditAction,
    run: Uuid,
    summary: serde_json::Value,
) -> Result<()> {
    let lock = ctx.governance.lock_for_records().await?;
    let target = Target::of("site_assistant", format!("plan {run}"));
    match lock.record(actor, action, target, summary).await {
        Ok(()) => lock.release().await,
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// The kind of `error`, which is all of it the audit log is told.
fn kind(error: &Error) -> &'static str {
    match error {
        Error::NotFound(_) => "not found",
        Error::Unauthenticated | Error::AccessDenied(_) => "not allowed",
        Error::Validation(_) => "refused",
        Error::Conflict(_) => "conflict",
        _ => "failed",
    }
}

/// Run one step as `invoker` stands now.
async fn run_step(
    ctx: &AppContext,
    invoker: &Invoker,
    run: Uuid,
    step: &Step,
    written: &mut Written,
) -> Result<Vec<String>> {
    // The account as it is at this step: blocked, signed out everywhere or without the right
    // since the last one, it goes no further.
    let mut acting = invoker.clone();
    if !invoker.actor().is_operator() {
        let principal = invoker.account_now(ctx).await?;
        if principal.user_id().is_none() {
            return Err(Error::access_denied(said(msg!(
                "kernel-site-assistant-account-gone"
            ))));
        }
        acting = invoker.standing_as(principal);
        require_now(ctx, acting.actor(), SITE_ASSISTANT_USE).await?;
    }
    let acting = acting.for_assistant_plan(run);
    let registry = crate::tools::registry()?;
    let (tool, input) = (step.tool.as_str(), step.input.clone());
    let changed = || conflict(msg!("kernel-site-assistant-changed-while-running"));
    // A step that stands on an earlier one is dry-run now, and held to that; never one that
    // destroys something, whose person confirmed what they were shown.
    let shown = match step.shown() {
        Some(shown) => shown,
        None if plan::destroys(tool) => return Err(changed()),
        None => registry.draft(ctx, &acting, tool, input.clone()).await?,
    };
    if !written.stands(tool, &shown) {
        return Err(changed());
    }
    match registry
        .run_drafted(ctx, &acting, tool, input, &shown, step.confirmed)
        .await?
    {
        Approved::Ran(ran) => {
            written.note(tool, &ran.output);
            Ok(ran.text)
        }
        Approved::Changed(_) => Err(changed()),
    }
}

/// `work`, one step of the run that holds `account`'s conversation by `lease`, saying so every
/// `every` while it goes on, `times` at most.
async fn alive<T>(
    db: &Db,
    (account, lease): (Uuid, Uuid),
    (every, times): (Duration, u32),
    work: impl Future<Output = T>,
) -> T {
    let saying = async {
        for _ in 0..times {
            tokio::time::sleep(every).await;
            if let Err(error) = store::hold(db, account, lease, STEP_TIME).await {
                tracing::warn!(%error, "a run of the site assistant could not say that it is at work");
            }
        }
        std::future::pending::<T>().await
    };
    tokio::select! {
        done = work => done,
        never = saying => never,
    }
}

/// Run the steps of `body` one after the other until one fails or the person says stop, writing
/// down how far it is after each.
async fn run_steps(
    ctx: AppContext,
    invoker: Invoker,
    (account, id, lease): (Uuid, Uuid, Uuid),
    mut body: Body,
    run: Uuid,
) -> Ended {
    let ctx = &ctx;
    let mut ended = Ended::Done;
    let mut failure = None;
    let mut written = Written::default();
    for index in 0..body.steps.len() {
        body.steps[index].progress = Progress::Running;
        match store::go_on(&ctx.db, (account, lease), &body, STEP_TIME).await {
            Ok(true) => {}
            Ok(false) => {
                body.steps[index].progress = Progress::Waiting;
                ended = Ended::Stopped;
                break;
            }
            Err(error) => {
                tracing::error!(%error, %run, "a plan of the site assistant stopped: how far it is could not be written");
                body.steps[index].progress = Progress::Waiting;
                failure = Some(kind(&error));
                ended = Ended::Failed;
                break;
            }
        }
        let step = &body.steps[index];
        let working: Boxed<'_, _> = Box::pin(run_step(ctx, &invoker, run, step, &mut written));
        match alive(&ctx.db, (account, lease), ALIVE, working).await {
            Ok(text) => body.steps[index].progress = Progress::Done { text },
            Err(error) => {
                tracing::warn!(%error, %run, step = index + 1, "a step of a site assistant's plan failed; the ones after it are not run");
                failure = Some(kind(&error));
                body.steps[index].progress = Progress::Failed {
                    why: if plan::own_fault(&error) {
                        said(msg!("kernel-site-assistant-fault"))
                    } else {
                        error.to_string()
                    },
                };
                ended = Ended::Failed;
                break;
            }
        }
    }
    let mut done = 0;
    for step in &mut body.steps {
        match step.progress {
            Progress::Done { .. } => done += 1,
            Progress::Waiting => step.progress = Progress::NotRun,
            _ => {}
        }
    }
    body.ended = Some(ended);
    let told = record(
        ctx,
        invoker.actor(),
        actions::ASSISTANT_OUTCOME,
        run,
        json!({
            "plan": run,
            "outcome": ended.as_str(),
            "done": done,
            "of": body.steps.len(),
            "error": failure,
        }),
    )
    .await;
    if let Err(error) = told {
        tracing::error!(%error, %run, "could not record how a plan of the site assistant ended");
    }
    // The row is given back last: nobody is shown an end that is not there yet. Cleared or
    // deleted meanwhile, it takes nothing.
    if let Err(error) = store::give_back(&ctx.db, (account, id, lease), &body, None).await {
        tracing::error!(%error, %run, "could not write how a plan of the site assistant ended");
        let _ = store::note(&ctx.db, (account, lease), &body).await;
    }
    ended
}

// ---------------------------------------------------------------------------------------
// Tidying up
// ---------------------------------------------------------------------------------------

/// Say of every run whose server stopped (of `account`, or of anybody) that how it ended is not
/// known, and record it. Nothing is run again.
async fn end_lost_runs(ctx: &AppContext, account: Option<Uuid>) -> Result<u64> {
    let mut count = 0;
    for lost in store::lost_runs(&ctx.db, account).await? {
        let Some(body) = store::end_lost(&ctx.db, &lost).await? else {
            continue;
        };
        count += 1;
        if let Some(run) = body.run {
            let done = body
                .steps
                .iter()
                .filter(|step| matches!(step.progress, Progress::Done { .. }))
                .count();
            record(
                ctx,
                &Actor::system(),
                actions::ASSISTANT_OUTCOME,
                run,
                json!({
                    "plan": run,
                    "outcome": Ended::Unknown.as_str(),
                    "done": done,
                    "of": body.steps.len(),
                }),
            )
            .await?;
        }
    }
    Ok(count)
}

/// Delete the conversations past their time and end the runs whose server stopped (the hourly
/// job's; one past its time is gone for every reader before that).
pub async fn sweep(ctx: &AppContext) -> Result<u64> {
    end_lost_runs(ctx, None).await?;
    store::delete_expired(&ctx.db).await
}

/// Delete old conversations (hourly).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SweepConversations {}

impl crate::jobs::Job for SweepConversations {
    const TYPE: &'static str = "site_assistant.sweep";
}

/// Delete an account's conversation with the account, in that change's own transaction.
/// (Registered when the gate is made.)
pub(crate) fn follow_accounts(governance: &Governance) {
    governance.on_change(Arc::new(|db: Db, recorded: Vec<String>| {
        Box::pin(async move {
            if recorded
                .iter()
                .any(|action| action == actions::USER_DELETE.name())
            {
                store::delete_of_nobody(&db).await?;
            }
            Ok(())
        })
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step that takes longer than a run may be silent goes on holding the conversation, for as
    /// long as it is given and no longer.
    #[corlith_db::test]
    async fn a_long_step_says_that_it_is_alive(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let db = &app.context().db;
        let account = Uuid::nil();
        let begun = store::begin_turn(db, account, TimeDelta::minutes(1)).await;
        let (lease, conversation) = begun.expect("asked").expect("free");
        let body = Body::default();
        let held = (account, conversation.id, lease);
        assert!(
            store::give_back(db, held, &body, Some("d"))
                .await
                .expect("written")
        );
        // Silent for longer than it may be from the start on.
        let gone = TimeDelta::minutes(-1);
        let lease = store::begin_run(db, &conversation, "d", &body, gone).await;
        let lease = lease.expect("asked").expect("begun");
        let lost = async || store::lost_runs(db, None).await.expect("read").len();
        assert_eq!(lost().await, 1);
        let step = tokio::time::sleep(Duration::from_millis(400));
        let every = (Duration::from_millis(50), 0);
        alive(db, (account, lease), every, step).await;
        assert_eq!(lost().await, 1, "it said nothing");
        let step = async {
            while lost().await > 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let every = (Duration::from_millis(50), 2);
        let held = alive(db, (account, lease), every, step);
        tokio::time::timeout(Duration::from_secs(20), held)
            .await
            .expect("held on to");
        // Another run's lease renews nothing.
        store::hold(db, account, Uuid::new_v4(), gone)
            .await
            .expect("asked");
        assert_eq!(lost().await, 0);
    }
}
