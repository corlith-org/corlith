//! `Admin/Agents/Index` and `Admin/Agents/Show`: the site's agents (ARCHITECTURE "Agents as
//! principals") — make, list, pause one or all, resume, set budgets, make and revoke tokens,
//! delete — and, to read only, what the data policy lets the model provider receive. Every change
//! goes through the authority gate (`corlith_kernel::governance::agents`), which decides who may,
//! asks for a step-up and records it. As on the page of one's own tokens, making a token takes
//! the password again, and its text is in the one response to that request; every response of
//! these routes is `no-store`.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::agents::{
    self, AGENTS_ADMINISTER, Agent, Budgets, NewAgent, NewAgentToken,
};
use corlith_kernel::governance::{api_tokens, two_step};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::permissions::{ADMIN_ACCESS, PermissionName};
use crate::support::{done, parse_id};

/// The list's path.
pub const INDEX: &str = "/admin/agents";
pub const PAUSE_ALL: &str = "/admin/agents/pause-all";
pub const RESUME_ALL: &str = "/admin/agents/resume-all";
pub const AGENT: &str = "/admin/agents/{id}";
pub const PAUSE: &str = "/admin/agents/{id}/pause";
pub const RESUME: &str = "/admin/agents/{id}/resume";
pub const TOKENS: &str = "/admin/agents/{id}/tokens";
pub const TOKEN: &str = "/admin/agents/{id}/tokens/{token}";

fn allowed(principal: &Principal) -> Result<(), HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(AGENTS_ADMINISTER)?;
    Ok(())
}

fn row(agent: &Agent) -> Value {
    json!({
        "id": agent.id,
        "name": agent.name,
        "owner": agent.owner,
        "state": agent.state(),
        "budgets": agent.budgets,
        "created_at": agent.created_at,
    })
}

/// The agent of a path that was not deleted.
async fn agent(ctx: &AppContext, id: &str) -> Result<Agent, HttpError> {
    agents::find(ctx, parse_id(id)?)
        .await?
        .filter(|agent| agent.state() != "deleted")
        .ok_or_else(|| Error::not_found("page").into())
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let (policy, named) = agents::data_policies(&ctx);
    let classes = |policy: &agents::DataPolicy| -> Vec<Value> {
        let classes = policy.classes.iter();
        classes
            .map(|(class, allowed)| json!({ "class": class, "allowed": allowed }))
            .collect()
    };
    inertia
        .render(
            "Admin/Agents/Index",
            Props::new()
                .value(
                    "agents",
                    agents::list(&ctx)
                        .await?
                        .iter()
                        .map(row)
                        .collect::<Vec<_>>(),
                )
                .value("all_paused", agents::all_paused(&ctx).await?)
                .value("api_enabled", ctx.settings.api.enabled)
                .value(
                    "budgets",
                    json!({ "default": Budgets::default(), "max": Budgets::MAX }),
                )
                .value(
                    "policy",
                    json!({
                        "provider": policy.configured.then_some(&policy.destination.name),
                        "self_hosted": policy.destination.self_hosted,
                        "setting": policy.destination.setting,
                        "used_by": policy.used_by,
                        "classes": classes(&policy),
                    }),
                )
                .value(
                    "named_policies",
                    named
                        .iter()
                        .map(|policy| {
                            json!({
                                "provider": policy.destination.name,
                                "configured": policy.configured,
                                "setting": policy.destination.setting,
                                "used_by": policy.used_by,
                                "classes": classes(policy),
                            })
                        })
                        .collect::<Vec<_>>(),
                ),
        )
        .await
}

/// `{ name, owner?, calls_per_minute, changes_per_day, tokens_per_day }`: `owner` is a username,
/// one's own account when it is empty.
#[derive(Debug, Deserialize)]
struct NewAgentInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    owner: String,
    #[serde(flatten)]
    budgets: BudgetsInput,
}

#[derive(Debug, Deserialize)]
struct BudgetsInput {
    calls_per_minute: Option<i64>,
    changes_per_day: Option<i64>,
    tokens_per_day: Option<i64>,
}

impl BudgetsInput {
    /// An empty field keeps what `from` says.
    fn over(&self, from: Budgets) -> Budgets {
        Budgets {
            calls_per_minute: self.calls_per_minute.unwrap_or(from.calls_per_minute),
            changes_per_day: self.changes_per_day.unwrap_or(from.changes_per_day),
            tokens_per_day: self.tokens_per_day.unwrap_or(from.tokens_per_day),
        }
    }
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: NewAgentInput = input.parse()?;
    let owner = match input.owner.trim() {
        "" => principal.user_id().ok_or(Error::Unauthenticated)?,
        username => match ctx.users.find_by_username(username).await? {
            Some(user) => user.id,
            // As the gate answers for an account that is not active.
            None => {
                return Err(Error::invalid("owner", msg!("kernel-agents-active-owner")).into());
            }
        },
    };
    let made = agents::create(
        &ctx,
        &principal.actor(),
        NewAgent {
            name: input.name,
            owner,
            budgets: input.budgets.over(Budgets::default()),
        },
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-agent-made", name = made.name),
        &page(made.id),
    )
    .await
}

/// The page of one agent, with `created` the token just made (once).
async fn render(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    agent: &Agent,
    created: Option<Value>,
) -> Result<Response, HttpError> {
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    let facts = agents::facts(ctx, agent.id).await?;
    let now = chrono::Utc::now();
    // What the viewer holds: for one's own agent just what a scope may name; for another's, the
    // gate refuses what its owner lacks.
    let mut scopes: Vec<PermissionName> = ctx
        .permissions
        .all()
        .iter()
        .filter(|permission| principal.can(&permission.id))
        .map(PermissionName::of)
        .collect();
    scopes.sort_by(|a, b| a.id.cmp(&b.id));
    inertia
        .encrypt_history(true)
        .render(
            "Admin/Agents/Show",
            Props::new()
                .value("agent", row(agent))
                .value("all_paused", facts.all_paused)
                .value("api_enabled", ctx.settings.api.enabled)
                .value("used", facts.used)
                .value("max", Budgets::MAX)
                .value(
                    "tokens",
                    facts
                        .tokens
                        .iter()
                        .map(|token| token.to_json(now))
                        .collect::<Vec<_>>(),
                )
                .value("scopes", scopes)
                .value(
                    "lifetime",
                    json!({
                        "default_days": corlith_api::token::DEFAULT_LIFETIME_DAYS,
                        "max_days": corlith_api::token::MAX_LIFETIME_DAYS,
                    }),
                )
                .value("created", created)
                .value(
                    "second_step",
                    ctx.users.two_step_status(user).await?.enrolled(),
                ),
        )
        .await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let agent = agent(&ctx, &id).await?;
    render(&ctx, &principal, inertia, &agent, None).await
}

/// `{ calls_per_minute, changes_per_day, tokens_per_day }`.
pub async fn budgets(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: BudgetsInput = input.parse()?;
    let agent = agent(&ctx, &id).await?;
    let budgets = input.over(agent.budgets);
    let agent = agents::set_budgets(&ctx, &principal.actor(), agent.id, budgets).await?;
    done(
        &inertia,
        &session,
        msg!("admin-agent-budgets-saved", name = agent.name),
        &page(agent.id),
    )
    .await
}

/// The page of agent `id`.
fn page(id: Uuid) -> String {
    format!("{INDEX}/{id}")
}

pub async fn pause(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let agent = agents::pause(&ctx, &principal.actor(), parse_id(&id)?).await?;
    done(
        &inertia,
        &session,
        msg!("admin-agent-paused", name = agent.name),
        &page(agent.id),
    )
    .await
}

pub async fn resume(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let agent = agents::resume(&ctx, &principal.actor(), parse_id(&id)?).await?;
    done(
        &inertia,
        &session,
        msg!("admin-agent-resumed", name = agent.name),
        &page(agent.id),
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let agent = agents::delete(&ctx, &principal.actor(), parse_id(&id)?).await?;
    done(
        &inertia,
        &session,
        msg!("admin-agent-deleted", name = agent.name),
        INDEX,
    )
    .await
}

pub async fn pause_all(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    agents::pause_all(&ctx, &principal.actor()).await?;
    done(&inertia, &session, msg!("admin-agents-all-paused"), INDEX).await
}

pub async fn resume_all(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    agents::resume_all(&ctx, &principal.actor()).await?;
    done(&inertia, &session, msg!("admin-agents-all-resumed"), INDEX).await
}

/// `{ name, scopes, expires_in_days?, password, otp? }`.
#[derive(Debug, Deserialize)]
struct NewTokenInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    expires_in_days: Option<i64>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    otp: Option<String>,
}

pub async fn create_token(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let input: NewTokenInput = input.parse()?;
    if input.password.is_empty() {
        return Err(Error::invalid("password", msg!("admin-token-password-needed")).into());
    }
    let agent = agent(&ctx, &id).await?;
    // As for one's own tokens: the password again and the second factor, for this one change.
    let stepped_up = two_step::step_up(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        input.otp.as_deref(),
    )
    .await?;
    let created = agents::create_token(
        &ctx,
        &principal.actor().with_step_up(stepped_up),
        agent.id,
        NewAgentToken {
            name: input.name,
            scopes: input.scopes,
            expires_in_days: input.expires_in_days,
        },
    )
    .await?;
    let shown = json!({
        "token": created.token.expose(),
        "record": created.record.to_json(chrono::Utc::now()),
    });
    render(&ctx, &principal, inertia, &agent, Some(shown)).await
}

pub async fn revoke_token(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((id, token)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    allowed(&principal)?;
    let agent = agent(&ctx, &id).await?;
    let token: Uuid = parse_id(&token)?;
    // Only a token of this agent; who may revoke it is the gate's to say.
    match api_tokens::find(&ctx, token).await? {
        Some(found) if found.agent == Some(agent.id) => {}
        _ => return Err(Error::not_found("page").into()),
    }
    let revoked = api_tokens::revoke(&ctx, &principal.actor(), token).await?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-token-revoked",
            name = revoked.name,
            prefix = revoked.prefix
        ),
        &page(agent.id),
    )
    .await
}
