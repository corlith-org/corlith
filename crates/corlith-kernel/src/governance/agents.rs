//! **Agents** (ARCHITECTURE "Agents as principals"): identities beside people, through the
//! authority gate. An agent is a row of [`AGENTS_TABLE`] — a name, an owner, a state, budgets —
//! and no account: it has no password, no session, no roles and no way to sign in. What it can
//! present is an API token of its own ([`create_token`]), which is an ordinary row of
//! `api_tokens` whose account is the agent's owner; so every request of an agent holds the
//! owner's authority of that moment, cut to the token's scope, by the ceiling API tokens have
//! ([`super::Actor::within`]) and by no second mechanism.
//!
//! # Rules
//!
//! * **Never by an agent.** An actor that names an agent makes and changes no credential and no
//!   agent, whatever its origin says of a step-up ([`refuse_agent`]).
//! * **Making and widening** (an agent, its tokens, its budgets, ending its pause) needs
//!   [`AGENTS_ADMINISTER`] and being the agent's owner, or full authority: a token for somebody
//!   else's agent is the power to act as them. It needs the step-up.
//! * **Taking away.** Whoever holds [`AGENTS_ADMINISTER`] may pause any agent, all of them, and
//!   delete one. A pause somebody else than the owner made is ended with full authority alone:
//!   not by the owner, nor by whoever made it without that authority.
//! * **Deleting** ends an agent and its tokens; its row stays and its name stays taken, so what
//!   the audit log and the revisions say of it goes on naming it and nothing else. An account's
//!   deletion ends its agents ([`owner_deleted`]).
//!
//! # Budgets
//!
//! [`USE_TABLE`] holds one counter per agent and [`Budget`], with the window it counts in.
//! [`take`] is one conditional statement, so servers that share the database share the budget and
//! none reads before it writes. Windows are the database's clock's.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use corlith_core::settings::{ModelSource, ModelUser};
use corlith_core::{Error, Identifier, Message, Result, msg};
use corlith_db::schema::{Column, ForeignKey, Index, OnDelete, Table, Type, Unique};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query};
use corlith_db::{Db, Timestamp, frag_with};
use corlith_entity::{KvNamespace, KvStore};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::api_tokens::{self, Created, TOKENS_TABLE};
use super::credentials::Subject;
use super::{
    Actor, Authority, Governance, GovernanceLock, REQUEST_ACTOR, Target, actions, require_step_up,
    said,
};
use crate::context::AppContext;

/// Who may see agents and, within the module's rules, make and end them (restricted; declared by
/// the kernel's `api` module).
pub const AGENTS_ADMINISTER: &str = "agents.administer";

/// The agents (an authority table).
pub const AGENTS_TABLE: &str = "agents";
/// What each agent used of its budgets (counted on the request path, not authority).
pub const USE_TABLE: &str = "agent_use";

/// The key/value entry, in the kernel's namespace, that is there while every agent is paused.
pub(crate) const PAUSE_KEY: &str = "agents_paused";

/// The longest name: with its owner's (at most 64 characters) it fits the audit log's column.
pub const MAX_NAME_CHARS: usize = 48;
/// The most agents one account may own at a time.
pub const MAX_PER_OWNER: u64 = 50;
/// The most agents a listing returns.
pub const MAX_LISTED: u64 = 500;

pub(super) const AGENTS: Table = Table::new(AGENTS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("name", Type::Text { max: Some(48) }),
        // Null once the owner's account is gone: such an agent is deleted.
        Column::new("owner_id", Type::Uuid).nullable(),
        // `active` or `paused`.
        Column::new("state", Type::Text { max: Some(16) }),
        Column::new("calls_per_minute", Type::BigInt),
        Column::new("changes_per_day", Type::BigInt),
        Column::new("tokens_per_day", Type::BigInt),
        Column::new("created_by", Type::Uuid).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("paused_at", Type::Timestamp).nullable(),
        // The account that paused it; null for the operator.
        Column::new("paused_by", Type::Uuid).nullable(),
        Column::new("deleted_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new("agents_name_key", &["name"])])
    .foreign_keys(&[
        ForeignKey::new("agents_owner_fk", &["owner_id"], "users", &["id"])
            .on_delete(OnDelete::SetNull),
    ]);

pub(super) const OWNER_INDEX: Index = Index::new("agents_owner_idx", AGENTS_TABLE, &["owner_id"]);

pub(super) const USE: Table = Table::new(USE_TABLE)
    .columns(&[
        Column::new("agent_id", Type::Uuid),
        // `calls`, `changes` or `tokens`.
        Column::new("budget", Type::Text { max: Some(8) }),
        // When the window counted in began, in seconds since 1970 (UTC).
        Column::new("window_start", Type::BigInt),
        Column::new("used", Type::BigInt),
        // The day (days since 1970) on which running out was last recorded.
        Column::new("told_day", Type::BigInt),
    ])
    .primary_key(&["agent_id", "budget"])
    .foreign_keys(&[
        ForeignKey::new("agent_use_agent_fk", &["agent_id"], AGENTS_TABLE, &["id"])
            .on_delete(OnDelete::Cascade),
    ]);

const DAY: i64 = 24 * 60 * 60;

/// What is counted for an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Budget {
    /// Requests, per minute.
    Calls,
    /// Requests that ask to change something, per day.
    Changes,
    /// Tokens of a model, per day.
    Tokens,
}

impl Budget {
    pub const ALL: [Self; 3] = [Self::Calls, Self::Changes, Self::Tokens];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Changes => "changes",
            Self::Tokens => "tokens",
        }
    }

    /// The length of its window, in seconds.
    fn window(self) -> i64 {
        match self {
            Self::Calls => 60,
            Self::Changes | Self::Tokens => DAY,
        }
    }

    fn used_up(self) -> Message {
        match self {
            Self::Calls => msg!("kernel-agents-calls-used-up"),
            Self::Changes => msg!("kernel-agents-changes-used-up"),
            Self::Tokens => msg!("kernel-agents-tokens-used-up"),
        }
    }
}

/// An agent's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Budgets {
    pub calls_per_minute: i64,
    pub changes_per_day: i64,
    pub tokens_per_day: i64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            calls_per_minute: 60,
            changes_per_day: 200,
            tokens_per_day: 200_000,
        }
    }
}

impl Budgets {
    /// The highest limit of each budget.
    pub const MAX: Self = Self {
        calls_per_minute: 6_000,
        changes_per_day: 100_000,
        tokens_per_day: 100_000_000,
    };

    fn of(self, budget: Budget) -> i64 {
        match budget {
            Budget::Calls => self.calls_per_minute,
            Budget::Changes => self.changes_per_day,
            Budget::Tokens => self.tokens_per_day,
        }
    }

    fn checked(self) -> Result<Self> {
        let mut errors = corlith_core::ValidationErrors::new();
        for (field, value, max) in [
            (
                "calls_per_minute",
                self.calls_per_minute,
                Self::MAX.calls_per_minute,
            ),
            (
                "changes_per_day",
                self.changes_per_day,
                Self::MAX.changes_per_day,
            ),
            (
                "tokens_per_day",
                self.tokens_per_day,
                Self::MAX.tokens_per_day,
            ),
        ] {
            if !(0..=max).contains(&value) {
                errors.add(field, msg!("kernel-agents-budget-range", max = max));
            }
        }
        errors.into_result().map(|()| self)
    }
}

/// A stored agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Agent {
    pub id: Uuid,
    pub name: String,
    /// The account answerable for it (none once that account is gone).
    pub owner_id: Option<Uuid>,
    pub owner: Option<String>,
    pub paused: bool,
    pub budgets: Budgets,
    pub created_at: DateTime<Utc>,
    pub paused_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    paused_by: Option<Uuid>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Agent {
    /// `active`, `paused` or `deleted`.
    pub fn state(&self) -> &'static str {
        if self.deleted_at.is_some() || self.owner_id.is_none() {
            "deleted"
        } else if self.paused {
            "paused"
        } else {
            "active"
        }
    }

    fn summary(&self) -> serde_json::Value {
        json!({
            "agent": self.id,
            "owner": { "id": self.owner_id, "username": self.owner },
            "budgets": self.budgets,
        })
    }
}

type Row = (
    Uuid,
    String,
    Option<Uuid>,
    String,
    i64,
    i64,
    i64,
    Timestamp,
    Option<Timestamp>,
    Option<Uuid>,
    Option<Timestamp>,
);

const ROW: [&str; 11] = [
    "id",
    "name",
    "owner_id",
    "state",
    "calls_per_minute",
    "changes_per_day",
    "tokens_per_day",
    "created_at",
    "paused_at",
    "paused_by",
    "deleted_at",
];

fn agent(row: Row, owner: Option<String>) -> Agent {
    let (id, name, owner_id, state, calls, changes, tokens, created, paused, by, deleted) = row;
    Agent {
        id,
        name,
        owner_id,
        owner,
        // Anything but `active` is a pause: a state this version does not know lets nothing in.
        paused: state != "active",
        budgets: Budgets {
            calls_per_minute: calls,
            changes_per_day: changes,
            tokens_per_day: tokens,
        },
        created_at: created.as_datetime(),
        paused_at: paused.map(|at| at.as_datetime()),
        paused_by: by,
        deleted_at: deleted.map(|at| at.as_datetime()),
    }
}

async fn row(db: &Db, id: Uuid) -> Result<Option<Row>> {
    db.fetch_optional(
        &Query::select()
            .columns(ROW)
            .from(AGENTS_TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
}

/// The name of agent `id`, whatever became of it.
pub(super) async fn name_of(db: &Db, id: Uuid) -> Result<Option<String>> {
    let found: Option<(String,)> = db
        .fetch_optional(
            &Query::select()
                .column("name")
                .from(AGENTS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    Ok(found.map(|(name,)| name))
}

/// The names of the agents `ids`, whatever became of them (a revision's history).
pub async fn names(ctx: &AppContext, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let found: Vec<(Uuid, String)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "name"])
                .from(AGENTS_TABLE)
                .and_where(Expr::col("id").is_in(ids.iter().copied()))
                .to_owned(),
        )
        .await?;
    Ok(found.into_iter().collect())
}

/// The agents not deleted, by name, at most [`MAX_LISTED`].
pub async fn list(ctx: &AppContext) -> Result<Vec<Agent>> {
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(ROW)
                .from(AGENTS_TABLE)
                .and_where(Expr::col("deleted_at").is_null())
                .and_where(Expr::col("owner_id").is_not_null())
                .order_by("name", Order::Asc)
                .limit(MAX_LISTED)
                .to_owned(),
        )
        .await?;
    let owners: Vec<Uuid> = rows.iter().filter_map(|row| row.2).collect();
    let owners = ctx.users.summaries(&owners).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let owner = row
                .2
                .and_then(|id| owners.get(&id))
                .map(|summary| summary.username.clone());
            agent(row, owner)
        })
        .collect())
}

/// The agent named `name`, a deleted one included.
pub async fn named(ctx: &AppContext, name: &str) -> Result<Option<Agent>> {
    let id: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(AGENTS_TABLE)
                .and_where(Expr::col("name").eq(name))
                .to_owned(),
        )
        .await?;
    match id {
        Some((id,)) => find(ctx, id).await,
        None => Ok(None),
    }
}

/// Agent `id`, a deleted one included.
pub async fn find(ctx: &AppContext, id: Uuid) -> Result<Option<Agent>> {
    let Some(row) = row(&ctx.db, id).await? else {
        return Ok(None);
    };
    let owner = match row.2 {
        Some(owner) => ctx.users.get(owner).await.ok().map(|user| user.username),
        None => None,
    };
    Ok(Some(agent(row, owner)))
}

/// Refuse an actor that names an agent: no agent makes or changes a credential or an agent, also
/// where its token's own limits would not say so.
pub(crate) fn refuse_agent(actor: &Actor) -> Result<()> {
    if actor.origin.agent.is_some() {
        Err(Error::access_denied(said(msg!("kernel-agents-not-by-one"))))
    } else {
        Ok(())
    }
}

/// Refuse `actor` what the tools read about agents, when it is an agent itself and what is read is
/// not `of` itself: who else works here, with which owners, budgets, tokens and rules, is for
/// people (seventy-second review BM6). One answer for every other agent and for a name nobody
/// has.
pub(crate) fn may_read(actor: &Actor, of: Option<Uuid>) -> Result<()> {
    match actor.origin.agent {
        Some(own) if of != Some(own) => Err(Error::access_denied(said(msg!(
            "kernel-agents-only-itself"
        )))),
        _ => Ok(()),
    }
}

/// `name` as an agent may be called: lower-case letters, digits, `-` and `_`, so nothing in a name
/// can pass for another one or for the words around it.
fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    let mut chars = name.chars();
    let starts = chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit());
    if starts
        && name.len() <= MAX_NAME_CHARS
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        Ok(name.to_owned())
    } else {
        Err(Error::invalid(
            "name",
            msg!("kernel-agents-name-form", max = MAX_NAME_CHARS),
        ))
    }
}

/// Refuse `actor` unless it may make or widen something of an agent of `owner`'s: it holds
/// [`AGENTS_ADMINISTER`] and is that owner, or has full authority.
async fn manages(lock: &GovernanceLock, actor: &Actor, owner: Uuid) -> Result<Authority> {
    let authority = lock.require(actor, AGENTS_ADMINISTER).await?;
    if authority == Authority::Full || actor.is_unnarrowed_self(owner) {
        Ok(authority)
    } else {
        Err(Error::access_denied(said(msg!(
            "kernel-agents-owner-or-admin"
        ))))
    }
}

/// Agent `id` under the lock, with its owner: not found when it was deleted.
async fn living(lock: &GovernanceLock, id: Uuid) -> Result<(Agent, Uuid)> {
    let found = row(&lock.db(), id).await?;
    let Some((row, owner)) = found.and_then(|row| row.2.map(|owner| (row, owner))) else {
        return Err(Error::not_found("agent"));
    };
    if row.10.is_some() {
        return Err(Error::not_found("agent"));
    }
    let name = lock.users.get(owner).await.ok().map(|user| user.username);
    Ok((agent(row, name), owner))
}

/// What [`create`] makes.
#[derive(Debug, Clone)]
pub struct NewAgent {
    pub name: String,
    pub owner: Uuid,
    pub budgets: Budgets,
}

/// Make an agent (see the module's rules). It has no token yet.
pub async fn create(ctx: &AppContext, actor: &Actor, new: NewAgent) -> Result<Agent> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    let name = check_name(&new.name)?;
    let budgets = new.budgets.checked()?;
    let lock = ctx.governance.lock().await?;
    manages(&lock, actor, new.owner).await?;
    let owner = match lock.users.get(new.owner).await {
        Ok(owner) if owner.is_active() => owner,
        Ok(_) | Err(Error::NotFound(_)) => {
            return Err(Error::invalid("owner", msg!("kernel-agents-active-owner")));
        }
        Err(error) => return Err(error),
    };
    let db = lock.db();
    let (owned,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from(AGENTS_TABLE)
                .and_where(Expr::col("owner_id").eq(owner.id))
                .and_where(Expr::col("deleted_at").is_null())
                .to_owned(),
        )
        .await?;
    if u64::try_from(owned).unwrap_or(u64::MAX) >= MAX_PER_OWNER {
        return Err(Error::invalid(
            "owner",
            msg!("kernel-agents-too-many", max = MAX_PER_OWNER),
        ));
    }
    let taken: Option<(Uuid,)> = db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(AGENTS_TABLE)
                .and_where(Expr::col("name").eq(name.as_str()))
                .to_owned(),
        )
        .await?;
    if taken.is_some() {
        return Err(Error::invalid("name", msg!("kernel-agents-name-taken")));
    }
    let made = Agent {
        id: Uuid::now_v7(),
        name,
        owner_id: Some(owner.id),
        owner: Some(owner.username),
        paused: false,
        budgets,
        created_at: Timestamp::now().as_datetime(),
        paused_at: None,
        paused_by: None,
        deleted_at: None,
    };
    db.execute(
        &Query::insert()
            .into_table(AGENTS_TABLE)
            .columns([
                "id",
                "name",
                "owner_id",
                "state",
                "calls_per_minute",
                "changes_per_day",
                "tokens_per_day",
                "created_by",
                "created_at",
            ])
            .values([
                made.id.into(),
                made.name.clone().into(),
                owner.id.into(),
                "active".into(),
                budgets.calls_per_minute.into(),
                budgets.changes_per_day.into(),
                budgets.tokens_per_day.into(),
                actor.user_id().into(),
                Timestamp::from_datetime(made.created_at)?.into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await?;
    counters(&db, made.id).await?;
    lock.record(
        actor,
        actions::AGENT_CREATE,
        Target::of("agent", made.name.clone()),
        made.summary(),
    )
    .await?;
    lock.release().await?;
    Ok(made)
}

/// The counters agent `id` lacks, made (a restored copy of a site carries none).
async fn counters(db: &Db, id: Uuid) -> Result<()> {
    let there: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("budget")
                .from(USE_TABLE)
                .and_where(Expr::col("agent_id").eq(id))
                .to_owned(),
        )
        .await?;
    for budget in Budget::ALL {
        if there.iter().any(|(name,)| name == budget.as_str()) {
            continue;
        }
        db.execute(
            &Query::insert()
                .into_table(USE_TABLE)
                .columns(["agent_id", "budget", "window_start", "used", "told_day"])
                .values([
                    id.into(),
                    budget.as_str().into(),
                    0_i64.into(),
                    0_i64.into(),
                    0_i64.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    }
    Ok(())
}

/// Give agent `id` other limits; they hold from its next request.
pub async fn set_budgets(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    budgets: Budgets,
) -> Result<Agent> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    let budgets = budgets.checked()?;
    let lock = ctx.governance.lock().await?;
    let (mut found, owner) = living(&lock, id).await?;
    manages(&lock, actor, owner).await?;
    let before = found.budgets;
    lock.db()
        .execute(
            &Query::update()
                .table(AGENTS_TABLE)
                .value("calls_per_minute", budgets.calls_per_minute)
                .value("changes_per_day", budgets.changes_per_day)
                .value("tokens_per_day", budgets.tokens_per_day)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    found.budgets = budgets;
    lock.record(
        actor,
        actions::AGENT_BUDGETS,
        Target::of("agent", found.name.clone()),
        json!({ "agent": id, "before": before, "after": budgets }),
    )
    .await?;
    lock.release().await?;
    Ok(found)
}

/// Pause agent `id`: its next request, on any server, is refused. Only takes away, so it needs no
/// step-up.
pub async fn pause(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<Agent> {
    refuse_agent(actor)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, AGENTS_ADMINISTER).await?;
    let (mut found, owner) = living(&lock, id).await?;
    // A pause its owner made becomes the one of whoever else pauses it, so it is no longer the
    // owner's to end; somebody else's never becomes the owner's.
    if found.paused && (found.paused_by != Some(owner) || actor.user_id() == Some(owner)) {
        return Ok(found);
    }
    let now = Timestamp::now();
    lock.db()
        .execute(
            &Query::update()
                .table(AGENTS_TABLE)
                .value("state", "paused")
                .value("paused_at", now)
                .value("paused_by", actor.user_id())
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    found.paused = true;
    found.paused_at = Some(now.as_datetime());
    found.paused_by = actor.user_id();
    lock.record(
        actor,
        actions::AGENT_PAUSE,
        Target::of("agent", found.name.clone()).about([Subject::Agent(id)]),
        json!({ "agent": id }),
    )
    .await?;
    lock.release().await?;
    Ok(found)
}

/// End agent `id`'s pause: with full authority, or as its owner when the pause is the owner's own.
pub async fn resume(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<Agent> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    let lock = ctx.governance.lock().await?;
    let (mut found, owner) = living(&lock, id).await?;
    let authority = manages(&lock, actor, owner).await?;
    if found.paused && authority != Authority::Full && found.paused_by != Some(owner) {
        return Err(Error::access_denied(said(msg!(
            "kernel-agents-paused-by-another"
        ))));
    }
    if !found.paused {
        return Ok(found);
    }
    lock.db()
        .execute(
            &Query::update()
                .table(AGENTS_TABLE)
                .value("state", "active")
                .value("paused_at", Option::<Timestamp>::None)
                .value("paused_by", Option::<Uuid>::None)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    found.paused = false;
    found.paused_at = None;
    found.paused_by = None;
    lock.record(
        actor,
        actions::AGENT_RESUME,
        Target::of("agent", found.name.clone()),
        json!({ "agent": id }),
    )
    .await?;
    lock.release().await?;
    Ok(found)
}

/// Delete agent `id`: it and every token of its end now, and its name stays its own.
pub async fn delete(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<Agent> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, AGENTS_ADMINISTER).await?;
    let (mut found, _) = living(&lock, id).await?;
    let now = Timestamp::now();
    let db = lock.db();
    db.execute(
        &Query::update()
            .table(AGENTS_TABLE)
            .value("deleted_at", now)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await?;
    let revoked = db
        .execute(
            &Query::update()
                .table(TOKENS_TABLE)
                .value("revoked_at", now)
                .value("revoked_by", actor.user_id())
                .and_where(Expr::col("agent_id").eq(id))
                .and_where(Expr::col("revoked_at").is_null())
                .to_owned(),
        )
        .await?;
    found.deleted_at = Some(now.as_datetime());
    lock.record(
        actor,
        actions::AGENT_DELETE,
        Target::of("agent", found.name.clone()).about([Subject::Agent(id)]),
        json!({
            "agent": id,
            "owner": { "id": found.owner_id, "username": found.owner },
            "tokens_revoked": revoked,
        }),
    )
    .await?;
    lock.release().await?;
    Ok(found)
}

/// Under the lock of its deletion: account `owner`'s agents end with it (its tokens go with its
/// row). Their names, for the record.
pub(super) async fn owner_deleted(lock: &GovernanceLock, owner: Uuid) -> Result<Vec<String>> {
    let db = lock.db();
    let owned: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("name")
                .from(AGENTS_TABLE)
                .and_where(Expr::col("owner_id").eq(owner))
                .and_where(Expr::col("deleted_at").is_null())
                .order_by("name", Order::Asc)
                .to_owned(),
        )
        .await?;
    if !owned.is_empty() {
        db.execute(
            &Query::update()
                .table(AGENTS_TABLE)
                .value("deleted_at", Timestamp::now())
                .and_where(Expr::col("owner_id").eq(owner))
                .and_where(Expr::col("deleted_at").is_null())
                .to_owned(),
        )
        .await?;
    }
    Ok(owned.into_iter().map(|(name,)| name).collect())
}

/// What [`create_token`] makes.
#[derive(Debug, Clone)]
pub struct NewAgentToken {
    pub name: String,
    /// Permissions, each held by the agent's owner: an agent's token always names its scope.
    pub scopes: Vec<String>,
    pub expires_in_days: Option<i64>,
}

/// Make a token for agent `id`: an API token of its owner's account, by the rules of
/// [`api_tokens::create`], that names the agent.
pub async fn create_token(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    new: NewAgentToken,
) -> Result<Created> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    api_tokens::create_for_agent(ctx, actor, id, new).await
}

/// Under the lock of making a token for agent `id`: the agent's name and its owner, when `actor`
/// may, and the counters it needs.
pub(super) async fn token_holder(
    lock: &GovernanceLock,
    actor: &Actor,
    id: Uuid,
) -> Result<(String, Uuid)> {
    let (found, owner) = living(lock, id).await?;
    manages(lock, actor, owner).await?;
    counters(&lock.db(), id).await?;
    Ok((found.name, owner))
}

/// The entry that pauses every agent, over `db`.
fn pause_entry(kv: &KvStore, db: Db) -> Result<KvNamespace> {
    Ok(kv
        .on(db)
        .namespace(Identifier::new(crate::maintenance::NAMESPACE)?))
}

/// Whether every agent is paused, as stored now: an entry that is there is a pause, whatever it
/// says.
pub async fn all_paused(ctx: &AppContext) -> Result<bool> {
    all_paused_in(&ctx.kv, &ctx.db).await
}

/// [`all_paused`] as `db` sees it.
pub(crate) async fn all_paused_in(kv: &KvStore, db: &Db) -> Result<bool> {
    Ok(pause_entry(kv, db.clone())?.get(PAUSE_KEY).await?.is_some())
}

/// Why `agent` may do nothing as things are in `db`, if it may not: it is paused, or every agent
/// is.
pub(crate) async fn stopped(
    kv: &KvStore,
    db: &Db,
    agent: &Standing,
) -> Result<Option<corlith_core::Message>> {
    if agent.paused {
        return Ok(Some(msg!("kernel-agents-paused")));
    }
    Ok(all_paused_in(kv, db)
        .await?
        .then(|| msg!("kernel-agents-all-paused")))
}

/// Pause every agent, those made later included, until [`resume_all`].
pub async fn pause_all(ctx: &AppContext, actor: &Actor) -> Result<()> {
    refuse_agent(actor)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, AGENTS_ADMINISTER).await?;
    let entry = pause_entry(&ctx.kv, lock.db())?;
    entry
        .set(PAUSE_KEY, &json!({ "since": Timestamp::now().to_text() }))
        .await?;
    lock.record(
        actor,
        actions::AGENT_PAUSE_ALL,
        Target::of("site", "agents").about([Subject::EveryAgent]),
        json!({}),
    )
    .await?;
    lock.release().await
}

/// End the pause of every agent (one paused by itself stays so): full authority only.
pub async fn resume_all(ctx: &AppContext, actor: &Actor) -> Result<()> {
    require_step_up(actor)?;
    refuse_agent(actor)?;
    let lock = ctx.governance.lock().await?;
    if lock.require(actor, AGENTS_ADMINISTER).await? != Authority::Full {
        return Err(Error::access_denied(said(msg!(
            "kernel-agents-resume-all-admin"
        ))));
    }
    pause_entry(&ctx.kv, lock.db())?.delete(PAUSE_KEY).await?;
    lock.record(
        actor,
        actions::AGENT_RESUME_ALL,
        Target::of("site", "agents"),
        json!({}),
    )
    .await?;
    lock.release().await
}

/// A change of agents, as the site's tools ask for it: one value for the change itself and for its
/// rehearsal ([`super::accounts::rehearse`]).
#[derive(Debug, Clone)]
pub(crate) enum AgentChange {
    Create(NewAgent),
    Budgets(Uuid, Budgets),
    Pause(Uuid),
    Resume(Uuid),
    Delete(Uuid),
    PauseAll,
    ResumeAll,
    CreateToken(Uuid, NewAgentToken),
    /// A token of an agent's, by the token's id.
    RevokeToken(Uuid),
}

/// What a change of agents left.
#[derive(Debug)]
pub(crate) enum Changed {
    Agent(Agent),
    Token(Box<Created>),
    Nothing,
}

/// Carry out `change` as `actor`: each by the function above that holds its rules.
pub(crate) async fn change(
    ctx: &AppContext,
    actor: &Actor,
    change: &AgentChange,
) -> Result<Changed> {
    Ok(match change {
        AgentChange::Create(new) => Changed::Agent(create(ctx, actor, new.clone()).await?),
        AgentChange::Budgets(id, budgets) => {
            Changed::Agent(set_budgets(ctx, actor, *id, *budgets).await?)
        }
        AgentChange::Pause(id) => Changed::Agent(pause(ctx, actor, *id).await?),
        AgentChange::Resume(id) => Changed::Agent(resume(ctx, actor, *id).await?),
        AgentChange::Delete(id) => Changed::Agent(delete(ctx, actor, *id).await?),
        AgentChange::PauseAll => {
            pause_all(ctx, actor).await?;
            Changed::Nothing
        }
        AgentChange::ResumeAll => {
            resume_all(ctx, actor).await?;
            Changed::Nothing
        }
        AgentChange::CreateToken(id, new) => {
            Changed::Token(Box::new(create_token(ctx, actor, *id, new.clone()).await?))
        }
        AgentChange::RevokeToken(id) => {
            api_tokens::revoke(ctx, actor, *id).await?;
            Changed::Nothing
        }
    })
}

/// What a page or a tool shows of an agent beside its row.
#[derive(Debug, Clone)]
pub struct Facts {
    pub used: Used,
    pub tokens: Vec<corlith_api::shape::TokenRecord>,
    pub all_paused: bool,
}

/// What agent `id` used and its tokens, newest first (at most [`MAX_LISTED`]).
pub async fn facts(ctx: &AppContext, id: Uuid) -> Result<Facts> {
    Ok(Facts {
        used: used(ctx, id).await?,
        tokens: api_tokens::list_of_agent(ctx, id, 0, MAX_LISTED).await?.0,
        all_paused: all_paused(ctx).await?,
    })
}

/// What the data policy lets one model provider receive, for people to see.
#[derive(Debug, Clone)]
pub struct DataPolicy {
    /// Its name; none for the provider of `[ai]` itself.
    pub provider: Option<String>,
    pub destination: corlith_ai::gateway::Destination,
    /// Whether it is configured.
    pub configured: bool,
    /// Who asks it: the assistants the settings send there, whether they are on or not.
    pub used_by: Vec<ModelUser>,
    pub classes: Vec<(corlith_core::settings::DataClass, bool)>,
}

/// The data policies in force (`[ai]` in the settings file): that of the provider of `[ai]`
/// itself, and those of the named ones.
pub fn data_policies(ctx: &AppContext) -> (DataPolicy, Vec<DataPolicy>) {
    let settings = &ctx.settings.ai;
    let policy = |source: ModelSource| {
        let destination = corlith_ai::gateway::Destination::of(&source);
        DataPolicy {
            provider: source.name().map(str::to_owned),
            configured: corlith_ai::is_configured(source.connection()),
            used_by: ModelUser::ALL
                .into_iter()
                .filter(|user| settings.chosen(*user) == source.name())
                .collect(),
            classes: corlith_core::settings::DataClass::ALL
                .into_iter()
                .map(|class| (class, destination.allowed.contains(&class)))
                .collect(),
            destination,
        }
    };
    let named = settings.sources().into_iter().skip(1).map(policy).collect();
    (policy(settings.own_source()), named)
}

// ---------------------------------------------------------------------------------------
// What an agent's request is held to
// ---------------------------------------------------------------------------------------

/// The agent of a request, as stored when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Standing {
    pub id: Uuid,
    pub name: String,
    paused: bool,
    budgets: Budgets,
}

impl Standing {
    /// Whether it is paused by itself (whether every agent is, [`stopped`] asks too).
    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }
}

/// The agent `id` a token of account `owner`'s names: none when there is no such agent, it was
/// deleted, or it is another account's — the token then stands for nobody.
pub(crate) async fn standing(db: &Db, id: Uuid, owner: Uuid) -> Result<Option<Standing>> {
    let found = standing_among(db, &[id]).await?.remove(&id);
    Ok(found
        .filter(|(owned_by, _)| *owned_by == owner)
        .map(|(_, agent)| agent))
}

/// Those of the agents `ids` that were not deleted, each with the account it is of.
pub(crate) async fn standing_among(
    db: &Db,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, (Uuid, Standing)>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<Row> = db
        .fetch_all(
            &Query::select()
                .columns(ROW)
                .from(AGENTS_TABLE)
                .and_where(Expr::col("id").is_in(ids.iter().copied()))
                .and_where(Expr::col("deleted_at").is_null())
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| agent(row, None))
        .filter_map(|agent| {
            let standing = Standing {
                id: agent.id,
                name: agent.name,
                paused: agent.paused,
                budgets: agent.budgets,
            };
            Some((agent.id, (agent.owner_id?, standing)))
        })
        .collect())
}

/// What every request of an agent passes before anything it asked for is looked at: neither it
/// nor every agent is paused (read from the database each time, so a pause holds from the next
/// request on every server), and a call is left of its minute.
pub(crate) async fn admit_call(ctx: &AppContext, actor: &Actor, agent: &Standing) -> Result<()> {
    if let Some(why) = stopped(&ctx.kv, &ctx.db, agent).await? {
        return Err(Error::access_denied(said(why)));
    }
    Purse::of(ctx)
        .charge(actor, agent.id, agent.budgets, Budget::Calls, 1)
        .await
        .map(drop)
}

/// A change an agent was counted for: the agent, and the window it was counted in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CountedChange {
    agent: Uuid,
    window: i64,
}

impl CountedChange {
    /// Give the change back: the request turned out to change nothing (a repeat, answered from
    /// the first). Nothing is given back once another window began.
    pub(crate) async fn give_back(self, ctx: &AppContext) {
        let given = give_back(&ctx.db, self.agent, Budget::Changes, 1, self.window).await;
        if let Err(error) = given {
            tracing::warn!(%error, agent = %self.agent, "could not give back a change");
        }
    }
}

/// A request of `actor`'s is about to change something: count it, when `actor` names an agent.
pub(crate) async fn count_change(ctx: &AppContext, actor: &Actor) -> Result<Option<CountedChange>> {
    let Some(agent) = actor.origin.agent else {
        return Ok(None);
    };
    let window = Purse::of(ctx)
        .spend(actor, agent, Budget::Changes, 1)
        .await?;
    Ok(Some(CountedChange { agent, window }))
}

/// What taking from a budget needs.
#[derive(Debug, Clone)]
pub(crate) struct Purse {
    db: Db,
    governance: Governance,
}

impl Purse {
    pub(crate) fn new(db: Db, governance: Governance) -> Self {
        Self { db, governance }
    }

    fn of(ctx: &AppContext) -> Self {
        Self::new(ctx.db.clone(), ctx.governance.clone())
    }

    /// Take `amount` of `budget` for agent `id`, its limits as stored now: the window it was
    /// taken from.
    async fn spend(&self, actor: &Actor, id: Uuid, budget: Budget, amount: i64) -> Result<i64> {
        let limits = row(&self.db, id)
            .await?
            .map(|row| agent(row, None))
            .filter(|agent| agent.state() == "active")
            .map(|agent| agent.budgets)
            .ok_or_else(|| Error::access_denied(said(msg!("kernel-agents-paused"))))?;
        self.charge(actor, id, limits, budget, amount).await
    }

    async fn charge(
        &self,
        actor: &Actor,
        id: Uuid,
        limits: Budgets,
        budget: Budget,
        amount: i64,
    ) -> Result<i64> {
        let now = crate::editorial::db_now(&self.db).await?.timestamp();
        let window = now - now.rem_euclid(budget.window());
        if take(&self.db, id, budget, limits.of(budget), amount, window).await? {
            return Ok(window);
        }
        // The refusal stands whether or not it can be recorded.
        if let Err(error) = self
            .tell(actor, id, budget, limits.of(budget), now.div_euclid(DAY))
            .await
        {
            tracing::warn!(%error, agent = %id, budget = budget.as_str(), "could not record that an agent's budget ran out");
        }
        let wait = window + budget.window() - now;
        Err(Error::rate_limited(
            said(budget.used_up()),
            Ord::max(u64::try_from(wait).unwrap_or(1), 1),
        ))
    }

    /// Record that agent `id` ran out of `budget`, once a day: whoever moves `told_day` on, in the
    /// record's own transaction, is who records it.
    async fn tell(
        &self,
        actor: &Actor,
        id: Uuid,
        budget: Budget,
        limit: i64,
        day: i64,
    ) -> Result<()> {
        let told: Option<(i64,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("told_day")
                    .from(USE_TABLE)
                    .and_where(Expr::col("agent_id").eq(id))
                    .and_where(Expr::col("budget").eq(budget.as_str()))
                    .to_owned(),
            )
            .await?;
        if told.is_none_or(|(told,)| told >= day) {
            return Ok(());
        }
        let lock = self.governance.lock_for_records().await?;
        let recorded = async {
            let first = lock
                .0
                .db()
                .execute(
                    &Query::update()
                        .table(USE_TABLE)
                        .value("told_day", day)
                        .and_where(Expr::col("agent_id").eq(id))
                        .and_where(Expr::col("budget").eq(budget.as_str()))
                        .and_where(Expr::col("told_day").lt(day))
                        .to_owned(),
                )
                .await?;
            if first == 0 {
                return Ok(false);
            }
            let name = name_of(&lock.0.db(), id).await?.unwrap_or_default();
            lock.record(
                &actor.for_record(),
                actions::AGENT_BUDGET_EXHAUSTED,
                Target::of("agent", name),
                json!({ "agent": id, "budget": budget.as_str(), "limit": limit }),
            )
            .await?;
            Ok(true)
        }
        .await;
        match recorded {
            Ok(true) => lock.release().await,
            Ok(false) => lock.let_go().await,
            Err(error) => Err(lock.abandon(error).await),
        }
    }
}

/// Take `amount` of agent `id`'s `budget` in the window that began at `window`, if `limit` allows:
/// **one conditional statement**, so what several servers take together never passes the limit. A
/// window later than the counter's starts it anew; one earlier (a server that read the clock just
/// before the turn) counts in the counter's.
async fn take(
    db: &Db,
    id: Uuid,
    budget: Budget,
    limit: i64,
    amount: i64,
    window: i64,
) -> Result<bool> {
    if amount > limit {
        return Ok(false);
    }
    let dialect = db.dialect();
    let value = |number: i64| Expr::val(number);
    // `used` is set first: one of the databases reads a column set earlier in the statement as
    // it is after, the others as it was before.
    let used = frag_with(
        dialect,
        "CASE WHEN ? < ? THEN ? ELSE ? + ? END",
        [
            Expr::col("window_start"),
            value(window),
            value(amount),
            Expr::col("used"),
            value(amount),
        ],
    )?;
    let started = frag_with(
        dialect,
        "CASE WHEN ? < ? THEN ? ELSE ? END",
        [
            Expr::col("window_start"),
            value(window),
            value(window),
            Expr::col("window_start"),
        ],
    )?;
    let changed = db
        .execute(
            &Query::update()
                .table(USE_TABLE)
                .value("used", used)
                .value("window_start", started)
                .and_where(Expr::col("agent_id").eq(id))
                .and_where(Expr::col("budget").eq(budget.as_str()))
                .and_where(
                    Expr::col("window_start")
                        .lt(window)
                        .or(Expr::col("used").lte(limit - amount)),
                )
                .to_owned(),
        )
        .await?;
    Ok(changed == 1)
}

/// Give `amount` back to the window it was taken from; nothing when another began since.
async fn give_back(db: &Db, id: Uuid, budget: Budget, amount: i64, window: i64) -> Result<()> {
    let used = frag_with(
        db.dialect(),
        "CASE WHEN ? > ? THEN ? - ? ELSE 0 END",
        [
            Expr::col("used"),
            Expr::val(amount),
            Expr::col("used"),
            Expr::val(amount),
        ],
    )?;
    db.execute(
        &Query::update()
            .table(USE_TABLE)
            .value("used", used)
            .and_where(Expr::col("agent_id").eq(id))
            .and_where(Expr::col("budget").eq(budget.as_str()))
            .and_where(Expr::col("window_start").eq(window))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// What an agent used of each budget in the window running now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Used {
    pub calls: i64,
    pub changes: i64,
    pub tokens: i64,
}

/// What agent `id` used in the windows running now.
pub async fn used(ctx: &AppContext, id: Uuid) -> Result<Used> {
    let rows: Vec<(String, i64, i64)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["budget", "window_start", "used"])
                .from(USE_TABLE)
                .and_where(Expr::col("agent_id").eq(id))
                .to_owned(),
        )
        .await?;
    let now = crate::editorial::db_now(&ctx.db).await?.timestamp();
    let of = |budget: Budget| {
        rows.iter()
            .find(|(name, start, _)| {
                name == budget.as_str() && *start >= now - now.rem_euclid(budget.window())
            })
            .map_or(0, |(_, _, used)| *used)
    };
    Ok(Used {
        calls: of(Budget::Calls),
        changes: of(Budget::Changes),
        tokens: of(Budget::Tokens),
    })
}

// ---------------------------------------------------------------------------------------
// Model tokens
// ---------------------------------------------------------------------------------------

/// Counts what model requests cost against the budget of the agent they are made for
/// (`corlith_ai::gateway`).
#[derive(Debug)]
pub(crate) struct AgentMeter(pub(crate) Purse);

/// Whose work this is, as far as the task knows: `Err` when it carries no request's actor.
fn acting_agent() -> Result<Option<(Actor, Uuid)>> {
    REQUEST_ACTOR
        .try_with(|(actor, _)| actor.origin.agent.map(|id| (actor.clone(), id)))
        .map_err(|_| Error::access_denied(said(msg!("kernel-agents-model-unattributed"))))
}

#[async_trait::async_trait]
impl corlith_ai::gateway::TokenMeter for AgentMeter {
    async fn reserve(&self, tokens: u64) -> Result<corlith_ai::gateway::Reservation> {
        use corlith_ai::gateway::Reservation;
        let Some((actor, id)) = acting_agent()? else {
            return Ok(Reservation::free());
        };
        let amount = i64::try_from(tokens).unwrap_or(i64::MAX);
        let window = self.0.spend(&actor, id, Budget::Tokens, amount).await?;
        Ok(Reservation::of(id, tokens, window))
    }

    async fn give_back(&self, reservation: corlith_ai::gateway::Reservation, unused: u64) {
        let Some((id, window)) = reservation.holder() else {
            return;
        };
        let amount = i64::try_from(unused).unwrap_or(0);
        if let Err(error) = give_back(&self.0.db, id, Budget::Tokens, amount, window).await {
            tracing::warn!(%error, agent = %id, "could not give back unused model tokens");
        }
    }
}

/// `future`, for a task spawned from this one, with the actor of the request this one serves: a
/// model request it makes is counted for the same agent, and is refused without. What is carried
/// records and counts; it cannot pass a step-up gate.
pub fn carried<F: std::future::Future>(future: F) -> impl std::future::Future<Output = F::Output> {
    let scope = REQUEST_ACTOR
        .try_with(|(actor, principal)| (actor.for_record(), principal.clone()))
        .ok();
    async move {
        match scope {
            Some(scope) => REQUEST_ACTOR.scope(scope, future).await,
            None => future.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use corlith_ai::gateway::TokenMeter;

    use super::*;
    use crate::governance::{Bearer, Origin};

    /// A site with an administrator and its agent.
    async fn site(db: Db, budgets: Budgets) -> (crate::App, Actor, Uuid) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let authorized = corlith_auth::testing::authorized();
        let root = ctx
            .users
            .create(
                &authorized,
                corlith_auth::NewUser::new("root", "root@example.com", "a long pass phrase"),
            )
            .await
            .expect("user");
        ctx.users
            .assign_roles(&authorized, root.id, ["administrator"])
            .await
            .expect("roles");
        let new = NewAgent {
            name: "helper".to_owned(),
            owner: root.id,
            budgets,
        };
        let made = create(ctx, &Actor::unattended(root.id), new)
            .await
            .expect("agent");
        let actor = Actor::user(root.id)
            .from_origin(Origin::testing(Bearer::Token, false).testing_agent(made.id));
        (app, actor, made.id)
    }

    /// The counter as stored: its window and what was used of it.
    async fn stored(db: &Db, id: Uuid, budget: Budget) -> (i64, i64) {
        db.fetch_one(
            &Query::select()
                .columns(["window_start", "used"])
                .from(USE_TABLE)
                .and_where(Expr::col("agent_id").eq(id))
                .and_where(Expr::col("budget").eq(budget.as_str()))
                .to_owned(),
        )
        .await
        .expect("counter")
    }

    /// The one statement, on every database: it counts up to the limit and no further, a new
    /// window starts anew, a server still in the window before counts in the new one, and what is
    /// given back goes to its own window only.
    #[corlith_db::test]
    async fn a_budget_is_taken_and_given_back_by_its_window(db: Db) {
        let (_app, _, id) = site(db.clone(), Budgets::default()).await;
        let budget = Budget::Tokens;
        let take = |amount, window| super::take(&db, id, budget, 10, amount, window);
        assert!(!take(11, 100).await.expect("more than there ever is"));
        assert!(take(6, 100).await.expect("taken"));
        assert!(!take(5, 100).await.expect("too much"));
        assert_eq!(stored(&db, id, budget).await, (100, 6), "nothing was taken");
        assert!(take(4, 100).await.expect("the last"));
        assert!(!take(1, 100).await.expect("none left"));
        assert!(take(3, 200).await.expect("a new window"));
        assert_eq!(stored(&db, id, budget).await, (200, 3));
        assert!(take(7, 100).await.expect("a slower server"));
        assert_eq!(stored(&db, id, budget).await, (200, 10));
        assert!(!take(1, 100).await.expect("the window before is no way in"));

        super::give_back(&db, id, budget, 10, 100)
            .await
            .expect("too late");
        assert_eq!(stored(&db, id, budget).await, (200, 10));
        super::give_back(&db, id, budget, 4, 200)
            .await
            .expect("given back");
        assert_eq!(stored(&db, id, budget).await, (200, 6));
        super::give_back(&db, id, budget, 40, 200)
            .await
            .expect("never below nothing");
        assert_eq!(stored(&db, id, budget).await, (200, 0));
        assert_eq!(stored(&db, id, Budget::Calls).await, (0, 0), "its own only");
    }

    /// Exploit: many requests at once, each finding some left. No more than the limit get through,
    /// and running out is recorded once.
    #[corlith_db::test]
    async fn requests_at_once_never_pass_a_limit_together(db: Db) {
        let limits = Budgets {
            changes_per_day: 5,
            ..Budgets::default()
        };
        let (app, actor, _) = site(db, limits).await;
        let ctx = app.context();
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let (ctx, actor) = (ctx.clone(), actor.clone());
            tasks.spawn(async move { count_change(&ctx, &actor).await });
        }
        let mut passed = 0;
        while let Some(done) = tasks.join_next().await {
            match done.expect("joined") {
                Ok(_) => passed += 1,
                Err(Error::RateLimited { retry_after, .. }) => assert!(retry_after >= 1),
                Err(error) => panic!("{error}"),
            }
        }
        assert_eq!(passed, 5);
        let told = crate::governance::audit_log(
            ctx,
            &crate::governance::AuditQuery {
                action: Some("agent.budget.exhausted".to_owned()),
                limit: 10,
                ..Default::default()
            },
        )
        .await
        .expect("log");
        assert_eq!(told.total, 1);
    }

    /// Model tokens come from the budget of the agent a request is made for, also in a task it
    /// spawned; work that does not say whose it is gets none; a person's is not counted.
    #[corlith_db::test]
    async fn model_tokens_are_the_agents_whose_request_it_is(db: Db) {
        let limits = Budgets {
            tokens_per_day: 100,
            ..Budgets::default()
        };
        let (app, actor, id) = site(db.clone(), limits).await;
        let ctx = app.context();
        let meter = std::sync::Arc::new(AgentMeter(Purse::of(ctx)));
        assert!(matches!(
            meter.reserve(1).await,
            Err(Error::AccessDenied(_))
        ));
        let principal = corlith_auth::Principal::default();
        let person = Actor::user(actor.user_id().expect("an account"));
        let free = REQUEST_ACTOR
            .scope((person, principal.clone()), meter.reserve(1_000))
            .await
            .expect("a person");
        assert_eq!(free.holder(), None);

        let inside = std::sync::Arc::clone(&meter);
        let spawned = REQUEST_ACTOR
            .scope((actor, principal), async move {
                tokio::spawn(carried(async move {
                    let reserved = inside.reserve(80).await?;
                    let refused = inside.reserve(21).await;
                    assert!(matches!(refused, Err(Error::RateLimited { .. })));
                    inside.give_back(reserved, 50).await;
                    inside.reserve(70).await.map(drop)
                }))
                .await
            })
            .await;
        spawned.expect("joined").expect("within its budget");
        assert_eq!(stored(&db, id, Budget::Tokens).await.1, 100);
        assert_eq!(used(ctx, id).await.expect("used").tokens, 100);
    }
}
