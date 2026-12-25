//! **The approval inbox** (ARCHITECTURE "The approval inbox and undo"): what an API token may not
//! do, it may ask a person for. A request is a row of [`REQUESTS_TABLE`] — the tool, its input as
//! the executor accepted it, the plan its dry run made, who asks — and nothing it could act with.
//!
//! # Rules
//!
//! * **Nothing is run as the asker.** An approved call is a call of the person who approves it
//!   ([`approve`]), through the executor, narrowed to what the asker may do as it stands then.
//! * **Only a person decides** ([`person`]): the operator or a signed-in session, holding
//!   [`APPROVALS_DECIDE`]. The front and the executor refuse a token first; this module again.
//! * **What was shown is what runs**: the stored input, and only while the plan made from it is the
//!   one whose digest the approver sends. The plan of a deletion stands on every item it removes
//!   or changes, each at its revision, and the deletion is held to exactly those.
//! * **The site says what it is about** (`crate::told`), apart from the asker's words, as the
//!   approver may see it. Who may not see all of what goes does not approve it.
//! * **Once**: one conditional statement under the gate's lock moves a request out of `waiting`.
//!   It and all that follows run in a task of their own, so nobody who goes away stops them half
//!   way. A server that stops in between leaves the request `approved`: nothing runs it again, and
//!   the sweep marks it [`State::Unknown`].
//! * **A request dies with its asker** ([`follow_askers`]), in the transaction that pauses, deletes,
//!   revokes or blocks it.
//! * **Off by default**: a missing or unreadable entry is off ([`enabled`]).

use chrono::{DateTime, Utc};
use corlith_auth::AccessService;
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Condition, Expr, ExprTrait, Order, Query};
use corlith_db::{Db, Timestamp};
use corlith_tools::{Approved, Definition, Description, Proposal, Ran};
use serde_json::{Value, json};
use uuid::Uuid;

use super::api_tokens::{self, TOKENS_TABLE};
use super::{
    Actor, Authority, Bearer, Governance, RecordLock, Target, actions, agents, require_now,
    require_step_up, said,
};
use crate::api::Caller;
use crate::context::AppContext;
use crate::tools::Invoker;

/// Who may see what waits for a person and, within the tool's own permissions, decide it
/// (restricted; declared by the kernel's `system` module).
pub const APPROVALS_DECIDE: &str = "approvals.decide";

/// The requests (an authority table).
pub const REQUESTS_TABLE: &str = "approval_requests";

/// The key/value entry, in the kernel's namespace, that says whether tokens may ask.
pub(crate) const SWITCH_KEY: &str = "approvals";

/// The most requests one asker — an agent, or an account through its own tokens — has waiting.
pub const MAX_PER_ASKER: u64 = 20;
/// The most requests waiting on the site.
pub const MAX_WAITING: u64 = 500;
/// How long a request waits.
pub const LIFETIME: chrono::TimeDelta = chrono::TimeDelta::days(7);
/// How long one that ended is kept.
pub const KEPT: chrono::TimeDelta = chrono::TimeDelta::days(30);
/// The largest input, in bytes of JSON.
pub const MAX_INPUT_BYTES: usize = 16 * 1024;
/// The largest plan, in bytes of JSON.
pub const MAX_PLAN_BYTES: usize = 64 * 1024;
/// The longest reason or note.
pub const MAX_TEXT_CHARS: usize = 500;
/// The most things one call may remove or change to be asked for: more than a person looks through.
pub const MAX_TOUCHED: usize = 100;
/// How long an approved call may be without an end before it is taken for one nobody will tell of.
pub const MAX_RUNNING: chrono::TimeDelta = chrono::TimeDelta::minutes(15);
/// The most requests one answer lists.
pub const MAX_LISTED: u64 = 200;

/// The tools a token may ask a person to run.
pub const ASKABLE: &[&str] = &[
    "content.delete",
    "content.rekey",
    "content.unpublish",
    "menu.remove",
    "term.delete",
    "term.rekey",
];

const RIGHTS: &str = "it changes who may do what: a person makes such a change in their own words, \
                      with their own step-up";
const OPERATORS: &str = "it is the site operator's own, on the command line";
const DECIDES: &str = "it decides what tokens may do or have asked for, which no token may ask";

const STRUCTURE: &str = "it destroys part of how the site is built, and what a request shows a person does not \
                         say yet how much is lost";

/// Every other tool that needs a person, with why it cannot be asked for.
pub const NOT_ASKABLE: &[(&str, &str)] = &[
    ("agent.create", RIGHTS),
    ("agent.create_token", RIGHTS),
    ("agent.delete", RIGHTS),
    ("agent.resume", RIGHTS),
    ("agent.resume_all", RIGHTS),
    ("agent.revoke_token", RIGHTS),
    ("agent.set_budgets", RIGHTS),
    ("approval.approve", DECIDES),
    ("approval.disable", DECIDES),
    ("approval.enable", DECIDES),
    ("approval.refuse", DECIDES),
    ("config.delete", RIGHTS),
    ("config.import", RIGHTS),
    ("config.set", RIGHTS),
    ("content.prune", OPERATORS),
    ("content.release_key", OPERATORS),
    ("deploy.mark", RIGHTS),
    ("deploy.run", OPERATORS),
    ("import.rollback", OPERATORS),
    ("listing.delete", STRUCTURE),
    (
        "log.undo",
        "undoing a recorded change may change who may do what, as that change did",
    ),
    ("maintenance.off", RIGHTS),
    ("maintenance.on", RIGHTS),
    ("role.create", RIGHTS),
    ("role.delete", RIGHTS),
    ("role.grant", RIGHTS),
    ("role.revoke", RIGHTS),
    ("state.delete", OPERATORS),
    ("translations.import", RIGHTS),
    ("type.remove_field", STRUCTURE),
    ("user.assign_role", RIGHTS),
    ("user.block", RIGHTS),
    (
        "user.create",
        "it changes who may do what, and its input holds a password",
    ),
    ("user.delete", RIGHTS),
    ("user.end_sessions", RIGHTS),
    ("user.remove_role", RIGHTS),
    ("user.sign_in_link", OPERATORS),
    ("user.unblock", RIGHTS),
];

pub const REQUESTS: Table = Table::new(REQUESTS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        // Who asks: the account, its token, and the agent the token was made for, if one was.
        Column::new("account_id", Type::Uuid),
        Column::new("token_id", Type::Uuid),
        Column::new("agent_id", Type::Uuid).nullable(),
        // The front it was asked through: `api` or `agent`.
        Column::new("front", Type::Text { max: Some(16) }),
        Column::new("tool", Type::Text { max: Some(64) }),
        // The input as JSON, the very text that is run.
        Column::new("input", Type::Text { max: None }),
        // A digest of the tool and the input: the same call asked again.
        Column::new("call_digest", Type::Text { max: Some(64) }),
        // What the dry run said, and what the plan stands on, as JSON.
        Column::new("plan", Type::Text { max: None }),
        // The digest of the tool, the input and the plan: what an approver sends back.
        Column::new("plan_digest", Type::Text { max: Some(64) }),
        Column::new("reason", Type::Text { max: Some(500) }),
        // `waiting`, `approved`, `done`, `failed`, `unknown`, `refused`, `expired` or `ended`.
        Column::new("state", Type::Text { max: Some(16) }),
        Column::new("created_at", Type::Timestamp),
        Column::new("expires_at", Type::Timestamp),
        // When it stopped waiting, and the account that decided it (null: the operator or nobody).
        Column::new("ended_at", Type::Timestamp).nullable(),
        Column::new("decided_by", Type::Uuid).nullable(),
        // What the person who refused it said, or why it ended by itself.
        Column::new("note", Type::Text { max: Some(500) }).nullable(),
        // Whether the audit log says that it ended by itself (the next sweep writes what is missing).
        Column::new("logged", Type::Bool),
    ])
    .primary_key(&["id"]);

pub const STATE_INDEX: Index = Index::new(
    "approval_requests_state_idx",
    REQUESTS_TABLE,
    &["state", "created_at"],
);
pub const ASKER_INDEX: Index = Index::new(
    "approval_requests_asker_idx",
    REQUESTS_TABLE,
    &["account_id", "state"],
);

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    /// Approved, and nobody said how it ended: it runs now, or the server stopped.
    Approved,
    Done,
    Failed,
    /// Approved, and nobody will say how it ended: the server stopped while it ran.
    Unknown,
    Refused,
    Expired,
    /// It ended with its asker, or requests were turned off.
    Ended,
}

impl State {
    pub const ALL: [Self; 8] = [
        Self::Waiting,
        Self::Approved,
        Self::Done,
        Self::Failed,
        Self::Unknown,
        Self::Refused,
        Self::Expired,
        Self::Ended,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Approved => "approved",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Refused => "refused",
            Self::Expired => "expired",
            Self::Ended => "ended",
        }
    }

    /// The state `text` names; one this version does not know has ended.
    pub fn parse(text: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
            .unwrap_or(Self::Ended)
    }
}

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asker {
    pub account: Uuid,
    pub token: Uuid,
    pub agent: Option<Uuid>,
}

impl Asker {
    /// The asker `actor` is: a token's request, and nobody else's.
    fn of(actor: &Actor) -> Result<Self> {
        let origin = actor.origin();
        match (origin.bearer(), actor.user_id(), origin.token) {
            (Bearer::Token, Some(account), Some(token)) => Ok(Self {
                account,
                token,
                agent: origin.agent(),
            }),
            _ => Err(Error::access_denied(said(msg!(
                "kernel-approvals-only-tokens-ask"
            )))),
        }
    }
}

/// A request, as stored. Its input, plan and reason are what the asker wrote or caused: data.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Uuid,
    pub asker: Asker,
    /// The front it was asked through: `api` or `agent`.
    pub front: String,
    pub tool: String,
    pub input: Value,
    pub plan: Proposal,
    pub plan_digest: String,
    pub reason: String,
    pub state: State,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub decided_by: Option<Uuid>,
    pub note: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    account_id: Uuid,
    token_id: Uuid,
    agent_id: Option<Uuid>,
    front: String,
    tool: String,
    input: String,
    plan: String,
    plan_digest: String,
    reason: String,
    state: String,
    created_at: Timestamp,
    expires_at: Timestamp,
    ended_at: Option<Timestamp>,
    decided_by: Option<Uuid>,
    note: Option<String>,
}

const COLUMNS: [&str; 16] = [
    "id",
    "account_id",
    "token_id",
    "agent_id",
    "front",
    "tool",
    "input",
    "plan",
    "plan_digest",
    "reason",
    "state",
    "created_at",
    "expires_at",
    "ended_at",
    "decided_by",
    "note",
];

fn plan_text(plan: &Proposal) -> Result<String> {
    serde_json::to_string(&json!({
        "output": plan.output,
        "text": plan.text,
        "basis": plan.basis,
    }))
    .map_err(Error::internal)
}

fn plan_of(text: &str) -> Result<Proposal> {
    #[derive(serde::Deserialize)]
    struct Stored {
        output: Value,
        text: Vec<String>,
        basis: String,
    }
    let stored: Stored = serde_json::from_str(text).map_err(Error::internal)?;
    Ok(Proposal {
        output: stored.output,
        text: stored.text,
        basis: stored.basis,
    })
}

fn request(row: Row) -> Result<Request> {
    let expires_at = row.expires_at.as_datetime();
    let state = match State::parse(&row.state) {
        State::Waiting if expires_at <= Utc::now() => State::Expired,
        state => state,
    };
    Ok(Request {
        id: row.id,
        asker: Asker {
            account: row.account_id,
            token: row.token_id,
            agent: row.agent_id,
        },
        front: row.front,
        input: serde_json::from_str(&row.input).map_err(Error::internal)?,
        plan: plan_of(&row.plan)?,
        tool: row.tool,
        plan_digest: row.plan_digest,
        reason: row.reason,
        state,
        created_at: row.created_at.as_datetime(),
        expires_at,
        ended_at: row.ended_at.map(|at| at.as_datetime()),
        decided_by: row.decided_by,
        note: row.note,
    })
}

/// The digest of the call: the tool and the input's own text.
fn call_digest(tool: &str, input: &str) -> String {
    crate::tools::digest(&format!("corlith.approval-call.1\n{tool}\n{input}"))
}

/// What an approver sends back: the call and the plan they were shown. Of the plan it holds what
/// two are compared by ([`Proposal::same_as`]), not its lines, which are in somebody's language: it
/// is the same digest whoever the plan was made as.
fn plan_digest(call: &str, plan: &Proposal) -> Result<String> {
    let plan = serde_json::to_string(&json!({ "output": plan.output, "basis": plan.basis }))
        .map_err(Error::internal)?;
    Ok(crate::tools::digest(&format!(
        "corlith.approval-plan.2\n{call}\n{plan}"
    )))
}

/// The digest of `request`'s call with `plan`.
fn digest_with(request: &Request, plan: &Proposal) -> Result<String> {
    let input = serde_json::to_string(&request.input).map_err(Error::internal)?;
    plan_digest(&call_digest(&request.tool, &input), plan)
}

/// `text` as one bounded paragraph with nothing in it that is not seen (`crate::events::plain`).
fn plain(text: &str, field: &'static str) -> Result<String> {
    let text = crate::events::plain(text);
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(Error::invalid(
            field,
            msg!("kernel-approvals-too-long", max = MAX_TEXT_CHARS),
        ));
    }
    Ok(text)
}

fn conflict(message: corlith_core::Message) -> Error {
    Error::conflict(Text::from(message).current())
}

/// Refuse whoever is not a person: only the operator and a signed-in session decide.
fn person(actor: &Actor) -> Result<()> {
    agents::refuse_agent(actor)?;
    if actor.is_operator()
        || (actor.origin().bearer() == Bearer::Session && actor.origin().token.is_none())
    {
        return Ok(());
    }
    Err(Error::access_denied(said(msg!(
        "kernel-approvals-only-a-person"
    ))))
}

/// The switch's entry, over `db`.
fn switch(ctx: &AppContext, db: Db) -> Result<corlith_entity::KvNamespace> {
    Ok(ctx
        .kv
        .on(db)
        .namespace(Identifier::new(crate::maintenance::NAMESPACE)?))
}

async fn switched_on(ctx: &AppContext, db: Db) -> Result<bool> {
    Ok(switch(ctx, db)?
        .get(SWITCH_KEY)
        .await?
        .is_some_and(|entry| entry["on"] == json!(true)))
}

/// Whether the site takes requests: off unless a person turned them on.
pub async fn enabled(ctx: &AppContext) -> Result<bool> {
    switched_on(ctx, ctx.db.clone()).await
}

/// Commit what `result` made under `lock`, or roll it back.
async fn settle<T>(lock: RecordLock, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            lock.release().await?;
            Ok(value)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// Take requests from now on: full authority, with the step-up.
pub async fn enable(ctx: &AppContext, actor: &Actor) -> Result<()> {
    require_step_up(actor)?;
    person(actor)?;
    let lock = ctx.governance.lock_for_records().await?;
    let result = async {
        if lock.0.require(actor, APPROVALS_DECIDE).await? != Authority::Full {
            return Err(Error::access_denied(said(msg!(
                "kernel-approvals-enable-admin"
            ))));
        }
        switch(ctx, lock.0.db())?
            .set(
                SWITCH_KEY,
                &json!({ "on": true, "since": Timestamp::now().to_text() }),
            )
            .await?;
        lock.record(
            actor,
            actions::APPROVAL_ENABLE,
            Target::of("site", "approvals"),
            json!({}),
        )
        .await
    }
    .await;
    settle(lock, result).await
}

/// Take no more requests, and end every one that waits: how many did.
pub async fn disable(ctx: &AppContext, actor: &Actor) -> Result<u64> {
    person(actor)?;
    let lock = ctx.governance.lock_for_records().await?;
    let result = async {
        lock.0.require(actor, APPROVALS_DECIDE).await?;
        switch(ctx, lock.0.db())?
            .set(
                SWITCH_KEY,
                &json!({ "on": false, "since": Timestamp::now().to_text() }),
            )
            .await?;
        let ended = end_waiting(&lock.0.db(), Condition::all(), TURNED_OFF).await?;
        record_endings(&lock).await?;
        lock.record(
            actor,
            actions::APPROVAL_DISABLE,
            Target::of("site", "approvals"),
            json!({ "ended": ended }),
        )
        .await?;
        Ok(ended)
    }
    .await;
    settle(lock, result).await
}

/// Why a request ended by itself, as its note says it (fixed words, shown to the asker).
const TURNED_OFF: &str = "requests were turned off";
const ASKER_GONE: &str = "who asked may no longer act";
const TOO_MUCH: &str = "it would remove or change too much at once";
/// What a restore writes to the requests that waited in the backup.
pub const RESTORED: &str = "the site was put back from a backup";

/// Write to the audit log, once each, the requests that ended by themselves — with their asker,
/// past their time, turned off, put back from a backup —: whoever ended them wrote no record that
/// names them.
async fn record_endings(lock: &RecordLock) -> Result<()> {
    type Ended = (
        Uuid,
        String,
        String,
        Option<String>,
        Uuid,
        Uuid,
        Option<Uuid>,
    );
    let db = lock.0.db();
    loop {
        let ended: Vec<Ended> = db
            .fetch_all(
                &Query::select()
                    .columns([
                        "id",
                        "tool",
                        "state",
                        "note",
                        "account_id",
                        "token_id",
                        "agent_id",
                    ])
                    .from(REQUESTS_TABLE)
                    .and_where(
                        Expr::col("state").is_in([State::Ended.as_str(), State::Expired.as_str()]),
                    )
                    .and_where(Expr::col("logged").eq(false))
                    .order_by("id", Order::Asc)
                    .limit(MAX_LISTED)
                    .to_owned(),
            )
            .await?;
        if ended.is_empty() {
            return Ok(());
        }
        let mut told = Vec::with_capacity(ended.len());
        for (id, tool, state, why, account, token, agent) in ended {
            let asker = Asker {
                account,
                token,
                agent,
            };
            lock.record(
                &Actor::system(),
                actions::APPROVAL_END,
                target(&tool, id),
                json!({
                    "request": id,
                    "tool": tool,
                    "state": state,
                    "why": why,
                    "asker": asker_summary(&asker),
                }),
            )
            .await?;
            told.push(id);
        }
        db.execute(
            &Query::update()
                .table(REQUESTS_TABLE)
                .value("logged", true)
                .and_where(Expr::col("id").is_in(told))
                .to_owned(),
        )
        .await?;
    }
}

/// End the waiting requests that `which` selects.
async fn end_waiting(db: &Db, which: Condition, why: &str) -> Result<u64> {
    db.execute(
        &Query::update()
            .table(REQUESTS_TABLE)
            .value("state", State::Ended.as_str())
            .value("ended_at", Timestamp::now())
            .value("note", why)
            .and_where(Expr::col("state").eq(State::Waiting.as_str()))
            .cond_where(which)
            .to_owned(),
    )
    .await
}

/// The audit actions after which an asker may no longer be one, by prefix.
const ASKER_CHANGES: [&str; 4] = ["agent.", "api.token.", "user.", "site.key_reset"];

/// End the requests of every asker a change took the right to act from, in that change's own
/// transaction: an agent paused or deleted, a token revoked, an account blocked, deleted or given
/// other credentials. Resuming the agent later revives none. (Registered when the gate is made.)
/// It looks at the requests that wait, at most [`MAX_WAITING`], and for each up its token, its
/// account and its agent by their keys: never at every token of the site (seventy-fifth review
/// BP12). The next sweep records what ended.
pub(crate) fn follow_askers(governance: &Governance) {
    governance.on_change(std::sync::Arc::new(|db: Db, actions: Vec<String>| {
        Box::pin(async move {
            if !actions
                .iter()
                .any(|action| ASKER_CHANGES.iter().any(|p| action.starts_with(p)))
            {
                return Ok(());
            }
            let every_agent = actions
                .iter()
                .any(|action| action == actions::AGENT_PAUSE_ALL.name());
            let living_token = Query::select()
                .column((TOKENS_TABLE, "id"))
                .from(TOKENS_TABLE)
                .inner_join(
                    "users",
                    Expr::col(("users", "id")).equals((TOKENS_TABLE, "user_id")),
                )
                .and_where(Expr::col((TOKENS_TABLE, "id")).equals((REQUESTS_TABLE, "token_id")))
                .and_where(Expr::col((TOKENS_TABLE, "revoked_at")).is_null())
                .and_where(Expr::col(("users", "status")).eq("active"))
                .and_where(
                    Expr::col(("users", "credential_epoch"))
                        .equals((TOKENS_TABLE, "credential_epoch")),
                )
                .to_owned();
            let living_agent = Query::select()
                .column((agents::AGENTS_TABLE, "id"))
                .from(agents::AGENTS_TABLE)
                .and_where(
                    Expr::col((agents::AGENTS_TABLE, "id")).equals((REQUESTS_TABLE, "agent_id")),
                )
                .and_where(Expr::col((agents::AGENTS_TABLE, "state")).eq("active"))
                .and_where(Expr::col((agents::AGENTS_TABLE, "deleted_at")).is_null())
                .to_owned();
            let mut gone = Condition::any().add(Expr::exists(living_token).not()).add(
                Condition::all()
                    .add(Expr::col("agent_id").is_not_null())
                    .add(Expr::exists(living_agent).not()),
            );
            if every_agent {
                gone = gone.add(Expr::col("agent_id").is_not_null());
            }
            end_waiting(&db, gone, ASKER_GONE).await.map(drop)
        })
    }));
}

/// `asker` as the web API would let it in with its token now, as things are in `db`
/// ([`crate::api::token_caller`], the one function that decides whom a token stands for): `None`
/// when a request of its would be refused. It is asked what it may do, and planned as; nothing is
/// ever run as it ([`Invoker::asking`] binds it to reading).
async fn standing(
    ctx: &AppContext,
    db: &Db,
    access: &AccessService,
    asker: &Asker,
) -> Result<Option<Caller>> {
    let Some(token) = api_tokens::living(db, asker.token, Utc::now()).await? else {
        return Ok(None);
    };
    if token.owner != asker.account || token.agent != asker.agent {
        return Ok(None);
    }
    let Some(caller) = crate::api::token_caller(ctx, db, access, token, None).await? else {
        return Ok(None);
    };
    if let Some(agent) = &caller.agent
        && agents::stopped(ctx, db, agent).await?.is_some()
    {
        return Ok(None);
    }
    Ok(Some(caller))
}

async fn standing_now(ctx: &AppContext, asker: &Asker) -> Result<Option<Caller>> {
    standing(ctx, &ctx.db, &ctx.access, asker).await
}

/// The definition of `tool`, if it may be asked for; else why not.
fn askable(tool: &str) -> Result<&'static Definition> {
    let described = crate::tools::registry()?
        .get(tool)
        .ok_or_else(|| Error::not_found(format!("tool `{tool}`")))?;
    if ASKABLE.contains(&tool) {
        return Ok(described.definition);
    }
    let why = NOT_ASKABLE
        .iter()
        .find(|(name, _)| *name == tool)
        .map_or("it needs no person: call it", |(_, why)| *why);
    Err(Error::access_denied(format!(
        "the tool `{tool}` cannot be asked for: {why}"
    )))
}

/// A call to be asked for, considered: every check that can be made by reading.
#[derive(Debug, Clone)]
pub struct Asked {
    asker: Asker,
    tool: &'static str,
    input: String,
    reason: String,
    pub(crate) plan: Proposal,
    /// What it is about, by its id.
    target: String,
}

impl Asked {
    pub fn tool(&self) -> &'static str {
        self.tool
    }
}

/// Why a call that would do `plan`, touching `touches` things, cannot be asked for: a person could
/// not look through it, or it could not be kept.
fn beyond(plan: &Proposal, touches: usize) -> Result<Option<Error>> {
    if touches > MAX_TOUCHED {
        return Ok(Some(Error::invalid(
            "input",
            msg!("kernel-approvals-too-much", max = MAX_TOUCHED),
        )));
    }
    if plan_text(plan)?.len() > MAX_PLAN_BYTES {
        return Ok(Some(Error::invalid(
            "input",
            msg!("kernel-approvals-too-large", max = MAX_PLAN_BYTES),
        )));
    }
    Ok(None)
}

/// What `invoker`, a token's, would ask: `tool` with `input`, planned as the invoker.
pub(crate) async fn consider(
    ctx: &AppContext,
    invoker: &Invoker,
    tool: &str,
    input: Value,
    reason: &str,
) -> Result<Asked> {
    let asker = Asker::of(invoker.actor())?;
    if !enabled(ctx).await? {
        return Err(Error::access_denied(said(msg!("kernel-approvals-off"))));
    }
    let definition = askable(tool)?;
    let text = serde_json::to_string(&input).map_err(Error::internal)?;
    if text.len() > MAX_INPUT_BYTES {
        return Err(Error::invalid(
            "input",
            msg!("kernel-approvals-too-large", max = MAX_INPUT_BYTES),
        ));
    }
    let reason = plain(reason, "reason")?;
    let (plan, told) = crate::tools::registry()?
        .describe(ctx, invoker, tool, input)
        .await?;
    if let Some(refused) = beyond(&plan, told.touches)? {
        return Err(refused);
    }
    Ok(Asked {
        asker,
        tool: definition.name,
        input: text,
        reason,
        plan,
        target: told.target,
    })
}

async fn waiting(db: &Db, which: Condition) -> Result<u64> {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("id").count())
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                .and_where(Expr::col("expires_at").gt(Timestamp::now()))
                .cond_where(which)
                .to_owned(),
        )
        .await?;
    Ok(u64::try_from(count).unwrap_or(u64::MAX))
}

/// The waiting request of the same call by the same agent or token, if there is one.
async fn same_call(db: &Db, asked: &Asked, call: &str) -> Result<Option<Uuid>> {
    let found: Option<(Uuid,)> = db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                .and_where(Expr::col("expires_at").gt(Timestamp::now()))
                .and_where(Expr::col("call_digest").eq(call))
                .and_where(Expr::col("token_id").eq(asked.asker.token))
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(found.map(|(id,)| id))
}

/// Store what was considered as a request that waits for a person; the same call that waits
/// already is answered with, not stored twice.
pub(crate) async fn ask(ctx: &AppContext, actor: &Actor, asked: Asked) -> Result<Request> {
    let asker = Asker::of(actor)?;
    if asker != asked.asker {
        return Err(Error::internal("a request of another asker"));
    }
    let call = call_digest(asked.tool, &asked.input);
    let plan = plan_text(&asked.plan)?;
    let digest = plan_digest(&call, &asked.plan)?;
    let lock = ctx.governance.lock_for_records().await?;
    let db = lock.0.db();
    let result = async {
        // Both read again where nothing can change them: a token revoked or requests turned off
        // while the plan was made leave nothing waiting.
        if !switched_on(ctx, db.clone()).await?
            || standing(ctx, &db, &lock.0.access, &asker).await?.is_none()
        {
            return Err(Error::access_denied(said(msg!("kernel-approvals-off"))));
        }
        if let Some(id) = same_call(&db, &asked, &call).await? {
            return Ok((id, false));
        }
        let own = match asker.agent {
            Some(agent) => Condition::all().add(Expr::col("agent_id").eq(agent)),
            None => Condition::all()
                .add(Expr::col("account_id").eq(asker.account))
                .add(Expr::col("agent_id").is_null()),
        };
        if waiting(&db, own).await? >= MAX_PER_ASKER {
            return Err(conflict(msg!(
                "kernel-approvals-too-many",
                max = MAX_PER_ASKER
            )));
        }
        if waiting(&db, Condition::all()).await? >= MAX_WAITING {
            return Err(conflict(msg!("kernel-approvals-full")));
        }
        let id = Uuid::now_v7();
        let now = Utc::now();
        db.execute(
            &Query::insert()
                .into_table(REQUESTS_TABLE)
                .columns([
                    "id",
                    "account_id",
                    "token_id",
                    "agent_id",
                    "front",
                    "tool",
                    "input",
                    "call_digest",
                    "plan",
                    "plan_digest",
                    "reason",
                    "state",
                    "created_at",
                    "expires_at",
                    "logged",
                ])
                .values([
                    id.into(),
                    asker.account.into(),
                    asker.token.into(),
                    asker.agent.into(),
                    actor.source().as_str().into(),
                    asked.tool.into(),
                    asked.input.as_str().into(),
                    call.as_str().into(),
                    plan.as_str().into(),
                    digest.as_str().into(),
                    asked.reason.as_str().into(),
                    State::Waiting.as_str().into(),
                    Timestamp::from_datetime(now)?.into(),
                    Timestamp::from_datetime(now + LIFETIME)?.into(),
                    false.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
        lock.record(
            actor,
            actions::APPROVAL_ASK,
            target(asked.tool, id),
            json!({
                "request": id,
                "tool": asked.tool,
                "plan": digest,
                "target": asked.target,
            }),
        )
        .await?;
        Ok((id, true))
    }
    .await;
    match result {
        Ok((id, stored)) => {
            if stored {
                lock.release().await?;
            } else {
                lock.let_go().await?;
            }
            find(ctx, id).await
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

fn target(tool: &str, id: Uuid) -> Target {
    Target::of("approval", format!("{tool} ({id})"))
}

async fn find(ctx: &AppContext, id: Uuid) -> Result<Request> {
    let row: Option<Row> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(COLUMNS)
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    request(row.ok_or_else(|| Error::not_found("approval request"))?)
}

async fn select(ctx: &AppContext, which: Condition, limit: u64) -> Result<Vec<Request>> {
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(REQUESTS_TABLE)
                .cond_where(which)
                .order_by("created_at", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(limit)
                .to_owned(),
        )
        .await?;
    rows.into_iter().map(request).collect()
}

/// The asker's own requests, newest first: an agent's, or this token's.
pub(crate) async fn own(ctx: &AppContext, actor: &Actor) -> Result<Vec<Request>> {
    let asker = Asker::of(actor)?;
    let which = match asker.agent {
        Some(agent) => Expr::col("agent_id").eq(agent),
        None => Expr::col("token_id").eq(asker.token),
    };
    select(ctx, Condition::all().add(which), MAX_LISTED).await
}

/// What a request is shown as to one person.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub request: Request,
    /// The asking account's name, and the agent's.
    pub account: Option<String>,
    pub agent: Option<String>,
    pub decided_by: Option<String>,
    /// Whether its input, plan and reason may be shown to this person: whoever could not make the
    /// call is told that there is one, and no more. The request's own are then empty.
    pub readable: bool,
    /// What the site itself says the call is and does, as this person may see it: while the
    /// request waits.
    pub site: Option<Description>,
    /// Why the site cannot say it: the call would be refused as things are now.
    pub site_refuses: Option<String>,
    /// Whether what is shown is another plan than the one it was asked with: something changed
    /// since. The request's plan and digest here are those of what is shown.
    pub changed: bool,
}

impl Shown {
    /// The digest an approval of what is shown names: none while nothing is, since the call would
    /// be refused, and none for whoever may not read the request.
    pub fn plan(&self) -> Option<&str> {
        let shown = self.request.state != State::Waiting || self.site.is_some();
        (self.readable && shown).then_some(self.request.plan_digest.as_str())
    }
}

async fn username(ctx: &AppContext, id: Option<Uuid>) -> Option<String> {
    match id {
        Some(id) => ctx.users.get(id).await.ok().map(|user| user.username),
        None => None,
    }
}

async fn shown(ctx: &AppContext, mut request: Request, readable: bool) -> Result<Shown> {
    if !readable {
        request.input = Value::Null;
        request.reason = String::new();
        // Whoever refused it could read it, and may have written of what it says (BR3).
        request.note = None;
        request.plan = Proposal {
            output: Value::Null,
            text: Vec::new(),
            basis: String::new(),
        };
    }
    let agent = match request.asker.agent {
        Some(id) => agents::names(ctx, &[id]).await?.remove(&id),
        None => None,
    };
    Ok(Shown {
        account: username(ctx, Some(request.asker.account)).await,
        decided_by: username(ctx, request.decided_by).await,
        agent,
        readable,
        site: None,
        site_refuses: None,
        changed: false,
        request,
    })
}

/// The requests on the site, newest first — those waiting, or every one kept —, each without its
/// text: for a person who may decide. Never for a token, whatever its scope: who else works here,
/// and what they ask, is for people (seventy-fifth review BP4).
pub async fn list(ctx: &AppContext, actor: &Actor, all: bool) -> Result<Vec<Shown>> {
    person(actor)?;
    require_now(ctx, actor, APPROVALS_DECIDE).await?;
    let which = if all {
        Condition::all()
    } else {
        Condition::all()
            .add(Expr::col("state").eq(State::Waiting.as_str()))
            .add(Expr::col("expires_at").gt(Timestamp::now()))
    };
    let mut listed = Vec::new();
    for request in select(ctx, which, MAX_LISTED).await? {
        listed.push(shown(ctx, request, false).await?);
    }
    Ok(listed)
}

/// Whether `viewer` could still make a call like `request`'s, as far as their rights go: what the
/// tool asks for, and for an item's tool the operation on an item of that type. (The item itself
/// may be gone: it was deleted.)
async fn still_may(ctx: &AppContext, viewer: &Invoker, request: &Request) -> Result<bool> {
    let principal = viewer.principal();
    let definition = askable(&request.tool)?;
    if !definition
        .permissions
        .iter()
        .all(|permission| principal.can(permission))
    {
        return Ok(false);
    }
    let Some((entity_type @ (crate::CONTENT | crate::terms::TERM), verb)) =
        request.tool.split_once('.')
    else {
        return Ok(true);
    };
    let Some(subtype) = request
        .input
        .get("type")
        .and_then(Value::as_str)
        .and_then(|name| Identifier::new(name).ok())
    else {
        return Ok(false);
    };
    let entity_type = Identifier::new(entity_type)?;
    let operation = if verb == "delete" {
        crate::Operation::Delete
    } else {
        crate::Operation::Update
    };
    let target = crate::access::Target {
        // The most an item of the type could allow them: their own.
        owner: principal.user_id(),
        ..crate::access::Target::new_entity(&entity_type, &subtype)
    };
    ctx.entity_access
        .allows(principal, operation, &target)
        .await
}

/// Request `id` as `viewer`, a person who may decide, may see it: whole for a full administrator,
/// while it waits for whoever could make the call themselves, and afterwards for whoever approved
/// it and could make such a call still. Refusing a request opens it to nobody (seventy-fifth
/// review BP2), nor does one that touches more than [`MAX_TOUCHED`] things by now: only a full
/// administrator reads it (seventy-eighth review BS14).
///
/// While it waits the call is planned anew, and that plan is what the page describes, what its
/// digest names and what an approval is of ([`approve`] compares it with the plan as it is then,
/// made as the asker), whatever plan the request was asked with (seventy-seventh review BR1).
/// Nothing is written: looking at a request does not change it.
pub async fn show(ctx: &AppContext, viewer: &Invoker, id: Uuid) -> Result<Shown> {
    let actor = viewer.actor();
    person(actor)?;
    require_now(ctx, actor, APPROVALS_DECIDE).await?;
    let mut request = find(ctx, id).await?;
    let everything = viewer.principal().is_admin;
    if request.state == State::Waiting {
        let told = crate::tools::registry()?
            .describe(ctx, viewer, &request.tool, request.input.clone())
            .await;
        let (mut changed, mut could) = (false, false);
        let (site, refused) = match told {
            Ok((plan, told)) => {
                // Of a call beyond the bound nobody was asked whether they may delete each of
                // the things that go ([`crate::told::deleted`]): it opens to nobody by that.
                could = told.touches <= MAX_TOUCHED;
                match beyond(&plan, told.touches)? {
                    Some(refused) => (None, Some(refused.to_string())),
                    None => {
                        let digest = digest_with(&request, &plan)?;
                        changed = digest != request.plan_digest;
                        request.plan = plan;
                        request.plan_digest = digest;
                        (Some(told), None)
                    }
                }
            }
            Err(
                error @ (Error::NotFound(_)
                | Error::AccessDenied(_)
                | Error::Conflict(_)
                | Error::Validation(_)),
            ) => (None, Some(error.to_string())),
            Err(error) => return Err(error),
        };
        let readable = everything || could;
        let mut shown = shown(ctx, request, readable).await?;
        shown.site = site;
        shown.site_refuses = refused.filter(|_| readable);
        shown.changed = changed && readable;
        return Ok(shown);
    }
    let approved = matches!(
        request.state,
        State::Approved | State::Done | State::Failed | State::Unknown
    ) && request.decided_by.is_some()
        && request.decided_by == actor.user_id();
    let readable = everything || (approved && still_may(ctx, viewer, &request).await?);
    shown(ctx, request, readable).await
}

/// How an approval ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Decided {
    pub request: Uuid,
    pub tool: String,
    pub ran: Ran,
}

fn no_longer_waiting(state: State) -> Error {
    conflict(msg!("kernel-approvals-not-waiting", state = state.as_str()))
}

/// Move request `id` out of `waiting` as `values` say, if it waits with plan `digest` still: the
/// one statement that decides, so of two decisions at once one finds nothing.
async fn decide(
    db: &Db,
    id: Uuid,
    digest: Option<&str>,
    state: State,
    by: Option<Uuid>,
    note: Option<&str>,
) -> Result<bool> {
    let now = Timestamp::now();
    let mut update = Query::update();
    update
        .table(REQUESTS_TABLE)
        .value("state", state.as_str())
        .value("ended_at", now)
        .value("decided_by", by)
        .value("note", note.map(str::to_owned))
        .and_where(Expr::col("id").eq(id))
        .and_where(Expr::col("state").eq(State::Waiting.as_str()))
        .and_where(Expr::col("expires_at").gt(now));
    if let Some(digest) = digest {
        update.and_where(Expr::col("plan_digest").eq(digest));
    }
    Ok(db.execute(&update).await? == 1)
}

/// Put `plan`, made as the asker and touching `touches` things, in the place of the one `request`
/// was stored with, while it waits: the request with it. A plan that could not have been asked for
/// ends the request, and is refused.
async fn replan(
    ctx: &AppContext,
    request: Request,
    plan: &Proposal,
    touches: usize,
) -> Result<Request> {
    if let Some(refused) = beyond(plan, touches)? {
        end_for_good(ctx, request.id, TOO_MUCH).await?;
        return Err(refused);
    }
    let text = plan_text(plan)?;
    let digest = digest_with(&request, plan)?;
    let lock = ctx.governance.lock_for_records().await?;
    let done = lock
        .0
        .db()
        .execute(
            &Query::update()
                .table(REQUESTS_TABLE)
                .value("plan", text)
                .value("plan_digest", digest.as_str())
                .and_where(Expr::col("id").eq(request.id))
                .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                .and_where(Expr::col("plan_digest").eq(request.plan_digest.as_str()))
                .to_owned(),
        )
        .await
        .map(drop);
    settle(lock, done).await?;
    Ok(Request {
        plan: plan.clone(),
        plan_digest: digest,
        ..request
    })
}

/// End request `id`, which nobody can approve any more, and record it.
async fn end_for_good(ctx: &AppContext, id: Uuid, why: &str) -> Result<()> {
    let lock = ctx.governance.lock_for_records().await?;
    let ended = async {
        end_waiting(
            &lock.0.db(),
            Condition::all().add(Expr::col("id").eq(id)),
            why,
        )
        .await?;
        record_endings(&lock).await
    }
    .await;
    settle(lock, ended).await
}

/// End request `id`, whose asker may no longer act or make the call.
async fn asker_gone(ctx: &AppContext, id: Uuid) -> Result<Error> {
    end_for_good(ctx, id, ASKER_GONE).await?;
    Ok(conflict(msg!("kernel-approvals-asker-gone")))
}

/// Approve request `id` as `approver`, who was shown the plan with digest `shown`, and run it once
/// as them within what the asker may do too (the steps are ARCHITECTURE's, "The approval inbox").
pub async fn approve(
    ctx: &AppContext,
    approver: &Invoker,
    id: Uuid,
    shown: &str,
) -> Result<Decided> {
    let actor = approver.actor();
    person(actor)?;
    require_now(ctx, actor, APPROVALS_DECIDE).await?;
    let request = find(ctx, id).await?;
    if request.state != State::Waiting {
        return Err(no_longer_waiting(request.state));
    }
    askable(&request.tool)?;
    let tools = crate::tools::registry()?;
    let (tool, input) = (request.tool.as_str(), request.input.clone());

    // The approver first, with their own eyes: whoever could not make the call themselves, or does
    // not see all of what goes, learns nothing here and changes nothing (BR9). The request goes on
    // waiting for somebody who may.
    let (seen, told) = tools.describe(ctx, approver, tool, input.clone()).await?;
    if !told.unseen.is_empty() {
        return Err(Error::access_denied(said(msg!("kernel-approvals-unseen"))));
    }
    // The asker as it stands now, and the plan as it is now.
    let Some(held) = standing_now(ctx, &request.asker).await? else {
        return Err(asker_gone(ctx, id).await?);
    };
    let (plan, touches) = match tools
        .describe(ctx, &Invoker::asking(&held), tool, input.clone())
        .await
    {
        Ok((plan, told)) => (plan, told.touches),
        Err(Error::AccessDenied(_)) => return Err(asker_gone(ctx, id).await?),
        Err(error) => return Err(error),
    };
    // What the request stands on is that plan from now on, and the approval is of it only if it is
    // what the page showed.
    let request = if digest_with(&request, &plan)? == request.plan_digest {
        request
    } else {
        replan(ctx, request, &plan, touches).await?
    };
    if shown != request.plan_digest {
        return Err(conflict(msg!("kernel-approvals-plan-changed")));
    }
    // What both may do: refused here, the request goes on waiting for somebody who may.
    let both = approver.within_both(&held.principal);
    let (theirs, _) = tools
        .describe(ctx, &both, request.tool.as_str(), input)
        .await?;
    if !theirs.same_as(&plan) || !seen.same_as(&plan) {
        return Err(conflict(msg!("kernel-approvals-plan-changed")));
    }

    // From the decision on it runs in a task of its own: whoever goes away — a browser, a request
    // out of time — leaves nothing half done, and how it ended is recorded (BP10).
    let work = decided(ctx.clone(), approver.clone(), request, plan);
    let messages = corlith_i18n::current();
    let class = corlith_core::hooks::acting_class();
    tokio::spawn(agents::carried(corlith_i18n::within(
        messages,
        corlith_core::hooks::acting(async move {
            if let Some(class) = class {
                corlith_core::hooks::set_acting_class(class);
            }
            work.await
        }),
    )))
    .await
    .map_err(Error::internal)?
}

/// Decide `request`, whose plan `approver` was shown and is `plan` still, run it and record how it
/// ended.
async fn decided(
    ctx: AppContext,
    approver: Invoker,
    request: Request,
    plan: Proposal,
) -> Result<Decided> {
    let ctx = &ctx;
    let actor = approver.actor();
    let (id, tool) = (request.id, request.tool.as_str());
    let shown = request.plan_digest.as_str();
    let lock = ctx.governance.lock_for_records().await?;
    let db = lock.0.db();
    let result = async {
        lock.0.require(actor, APPROVALS_DECIDE).await?;
        let Some(held) = standing(ctx, &db, &lock.0.access, &request.asker).await? else {
            return Err(conflict(msg!("kernel-approvals-asker-gone")));
        };
        if !decide(&db, id, Some(shown), State::Approved, actor.user_id(), None).await? {
            return Err(no_longer_waiting(State::Ended));
        }
        lock.record(
            actor,
            actions::APPROVAL_APPROVE,
            target(tool, id),
            json!({
                "request": id,
                "tool": tool,
                "plan": shown,
                "asker": asker_summary(&request.asker),
            }),
        )
        .await?;
        Ok(held)
    }
    .await;
    // The one call is made for this request: every record and revision of it says so.
    let both = approver
        .within_both(&settle(lock, result).await?.principal)
        .approving(id);

    let ran = crate::tools::registry()?
        .run_approved(ctx, &both, tool, request.input.clone(), &plan)
        .await;
    let ran = match ran {
        Ok(Approved::Ran(ran)) => Ok(ran),
        Ok(Approved::Changed(_)) => Err(conflict(msg!("kernel-approvals-changed-while-running"))),
        Err(error) => Err(error),
    };
    if let Err(error) = outcome(ctx, actor, &request, ran.as_ref().err()).await {
        tracing::warn!(%error, request = %id, "could not record how an approved request ended");
    }
    Ok(Decided {
        request: id,
        tool: request.tool,
        ran: ran?,
    })
}

fn asker_summary(asker: &Asker) -> Value {
    json!({ "account": asker.account, "agent": asker.agent, "token": asker.token })
}

/// The kind of `error`, which is all of it the asker and the log are told.
fn kind(error: &Error) -> &'static str {
    match error {
        Error::NotFound(_) => "not found",
        Error::Unauthenticated | Error::AccessDenied(_) => "not allowed",
        Error::Validation(_) => "refused",
        Error::Conflict(_) => "conflict",
        _ => "failed",
    }
}

/// Record how the approved `request` ended.
async fn outcome(
    ctx: &AppContext,
    actor: &Actor,
    request: &Request,
    error: Option<&Error>,
) -> Result<()> {
    let state = if error.is_some() {
        State::Failed
    } else {
        State::Done
    };
    let lock = ctx.governance.lock_for_records().await?;
    let result = async {
        lock.0
            .db()
            .execute(
                &Query::update()
                    .table(REQUESTS_TABLE)
                    .value("state", state.as_str())
                    .value("note", error.map(|error| kind(error).to_owned()))
                    .and_where(Expr::col("id").eq(request.id))
                    .and_where(
                        Expr::col("state")
                            .is_in([State::Approved.as_str(), State::Unknown.as_str()]),
                    )
                    .to_owned(),
            )
            .await?;
        lock.record(
            actor,
            actions::APPROVAL_OUTCOME,
            target(&request.tool, request.id),
            json!({
                "request": request.id,
                "tool": request.tool,
                "outcome": state.as_str(),
                "error": error.map(kind),
                "asker": asker_summary(&request.asker),
            }),
        )
        .await
    }
    .await;
    settle(lock, result).await
}

/// Refuse request `id` as `actor`, with a note for the asker.
pub async fn refuse(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    note: Option<&str>,
) -> Result<Request> {
    person(actor)?;
    require_now(ctx, actor, APPROVALS_DECIDE).await?;
    let note = plain(note.unwrap_or_default(), "note")?;
    let request = find(ctx, id).await?;
    if request.state != State::Waiting {
        return Err(no_longer_waiting(request.state));
    }
    let lock = ctx.governance.lock_for_records().await?;
    let result = async {
        lock.0.require(actor, APPROVALS_DECIDE).await?;
        let note = (!note.is_empty()).then_some(note.as_str());
        if !decide(
            &lock.0.db(),
            id,
            None,
            State::Refused,
            actor.user_id(),
            note,
        )
        .await?
        {
            return Err(no_longer_waiting(State::Ended));
        }
        lock.record(
            actor,
            actions::APPROVAL_REFUSE,
            target(&request.tool, id),
            json!({
                "request": id,
                "tool": request.tool,
                "asker": asker_summary(&request.asker),
            }),
        )
        .await
    }
    .await;
    settle(lock, result).await?;
    find(ctx, id).await
}

/// Request `id`, for a person who would decide it: refused as the decision would be.
pub(crate) async fn undecided(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<Request> {
    person(actor)?;
    require_now(ctx, actor, APPROVALS_DECIDE).await?;
    let request = find(ctx, id).await?;
    if request.state != State::Waiting {
        return Err(no_longer_waiting(request.state));
    }
    Ok(request)
}

/// What a sweep did ([`sweep`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Swept {
    /// Requests that waited too long.
    pub expired: u64,
    /// Approved ones nobody said the end of.
    pub unknown: u64,
    /// Those that ended [`KEPT`] ago, deleted.
    pub deleted: u64,
}

/// Mark the approved requests that began [`MAX_RUNNING`] ago and have no end — the server stopped
/// while they ran, or the end could not be written —, and record each: a person looks at what they
/// were about.
async fn mark_unknown(lock: &RecordLock) -> Result<u64> {
    let db = lock.0.db();
    let left: Vec<Row> = db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("state").eq(State::Approved.as_str()))
                .and_where(
                    Expr::col("ended_at").lt(Timestamp::from_datetime(Utc::now() - MAX_RUNNING)?),
                )
                .limit(MAX_LISTED)
                .to_owned(),
        )
        .await?;
    let count = left.len() as u64;
    for row in left {
        let request = request(row)?;
        db.execute(
            &Query::update()
                .table(REQUESTS_TABLE)
                .value("state", State::Unknown.as_str())
                .and_where(Expr::col("id").eq(request.id))
                .to_owned(),
        )
        .await?;
        lock.record(
            &Actor::system(),
            actions::APPROVAL_OUTCOME,
            target(&request.tool, request.id),
            json!({
                "request": request.id,
                "tool": request.tool,
                "outcome": State::Unknown.as_str(),
                "asker": asker_summary(&request.asker),
            }),
        )
        .await?;
    }
    Ok(count)
}

/// Mark the requests that waited too long and the approved ones whose end nobody told, record
/// every ending no one recorded, and delete those that ended [`KEPT`] ago. (The hourly job's; a
/// request past its time is expired for every reader before that.)
pub async fn sweep(ctx: &AppContext) -> Result<Swept> {
    let lock = ctx.governance.lock_for_records().await?;
    let db = lock.0.db();
    let result = async {
        let now = Utc::now();
        let expired = db
            .execute(
                &Query::update()
                    .table(REQUESTS_TABLE)
                    .value("state", State::Expired.as_str())
                    .value("ended_at", Timestamp::from_datetime(now)?)
                    .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                    .and_where(Expr::col("expires_at").lte(Timestamp::from_datetime(now)?))
                    .to_owned(),
            )
            .await?;
        let unknown = mark_unknown(&lock).await?;
        record_endings(&lock).await?;
        let deleted = db
            .execute(
                &Query::delete()
                    .from_table(REQUESTS_TABLE)
                    .and_where(Expr::col("state").ne(State::Waiting.as_str()))
                    .and_where(Expr::col("ended_at").lt(Timestamp::from_datetime(now - KEPT)?))
                    .to_owned(),
            )
            .await?;
        Ok(Swept {
            expired,
            unknown,
            deleted,
        })
    }
    .await;
    settle(lock, result).await
}

/// Mark and delete old requests (hourly).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SweepApprovals {}

impl crate::jobs::Job for SweepApprovals {
    const TYPE: &'static str = "approvals.sweep";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tool that needs a person is on one of the two lists, once, and what may be asked for
    /// changes no authority and takes no secret.
    #[test]
    fn every_tool_that_needs_a_person_is_listed() {
        let registry = crate::tools::registry().expect("the tools");
        for described in registry.described() {
            let definition = described.definition;
            let listed = usize::from(ASKABLE.contains(&definition.name))
                + NOT_ASKABLE
                    .iter()
                    .filter(|(name, _)| *name == definition.name)
                    .count();
            assert_eq!(
                listed,
                usize::from(corlith_tools::needs_approval(definition)),
                "`{}`: say in ASKABLE or NOT_ASKABLE whether a token may ask a person for it",
                definition.name
            );
        }
        for name in ASKABLE {
            let described = registry.get(name).expect("a tool");
            assert!(described.dry_run, "{name}");
            assert!(!described.definition.authority, "{name}");
            assert!(described.definition.cli.secret.is_none(), "{name}");
        }
        for (name, _) in NOT_ASKABLE {
            assert!(registry.get(name).is_some(), "{name} is gone");
        }
    }

    /// A site that takes requests, with a content type, an agent's token of an administrator and
    /// one item: what the tests below ask to delete.
    struct Fixture {
        app: crate::App,
        caller: Caller,
        asker: Invoker,
        item: corlith_entity::Entity,
    }

    fn operator() -> Invoker {
        Invoker::operator_in_unit_tests()
    }

    impl Fixture {
        async fn new(db: Db) -> Self {
            let app = crate::AppBuilder::testing(db)
                .build()
                .await
                .expect("builds");
            let ctx = app.context();
            let by = operator();
            enable(ctx, by.actor()).await.expect("on");
            let name = |value: &str| Identifier::new(value).expect("identifier");
            ctx.entity_access
                .create_subtype(
                    by.actor(),
                    corlith_entity::Subtype::new(name("content"), name("note"), "Note").with_field(
                        corlith_entity::FieldDefinition::new(
                            name("to"),
                            "To",
                            name("entity_reference"),
                        )
                        .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
                    ),
                )
                .await
                .expect("subtype");
            let gate = corlith_auth::testing::authorized();
            let owner = ctx
                .users
                .create(
                    &gate,
                    corlith_auth::NewUser::new("ada", "ada@example.com", "correct horse battery"),
                )
                .await
                .expect("ada");
            ctx.users
                .assign_roles(&gate, owner.id, ["administrator"])
                .await
                .expect("roles");
            let made = api_tokens::create(
                ctx,
                by.actor(),
                api_tokens::NewToken {
                    owner: owner.id,
                    name: "worker".to_owned(),
                    scopes: None,
                    expires_in_days: None,
                },
            )
            .await
            .expect("token");
            let asker = Asker {
                account: owner.id,
                token: made.record.id,
                agent: None,
            };
            let caller = standing_now(ctx, &asker)
                .await
                .expect("read")
                .expect("stands");
            let item = ctx
                .entity_access
                .create(
                    by.principal(),
                    name("content"),
                    name("note"),
                    crate::EntityEdit {
                        title: "Old".to_owned(),
                        published: false,
                        fields: serde_json::Map::new(),
                    },
                )
                .await
                .expect("item");
            Self {
                asker: Invoker::asking(&caller),
                caller,
                app,
                item,
            }
        }

        async fn asks(&self) -> Request {
            let ctx = self.app.context();
            let input = json!({ "type": "note", "id": self.item.id });
            let asked = consider(ctx, &self.asker, "content.delete", input, "")
                .await
                .expect("may ask");
            let actor = self.caller.actor(crate::governance::Source::Api);
            ask(ctx, &actor, asked).await.expect("asked")
        }

        async fn there(&self) -> bool {
            let ctx = self.app.context();
            ctx.entities.get_raw(self.item.id).await.is_ok()
        }
    }

    /// Exploit: the invoker that plans for an asker who sends no request is handed to what writes.
    /// It is a token's, bound to reading: neither the item nor a setting is changed as it.
    #[corlith_db::test]
    async fn the_asker_as_the_inbox_sees_them_writes_nothing(db: Db) {
        let site = Fixture::new(db).await;
        let ctx = site.app.context();
        let run = crate::tools::run(
            ctx,
            &site.asker,
            "content.unpublish",
            json!({ "type": "note", "id": site.item.id }),
            crate::tools::Flags {
                confirmed: true,
                dry_run: false,
            },
        )
        .await;
        assert!(matches!(run, Err(Error::AccessDenied(_))), "{run:?}");
        // What a token may run itself: nothing but the binding refuses it here (BR10).
        let input = json!({ "type": "note", "id": site.item.id, "title": "Written" });
        let flags = crate::tools::Flags::default();
        let written = crate::tools::run(ctx, &site.asker, "content.update", input.clone(), flags);
        let written = written.await;
        assert!(
            matches!(written, Err(Error::AccessDenied(_))),
            "{written:?}"
        );
        let now = ctx.entities.get_raw(site.item.id).await.expect("item");
        assert_eq!(now.revision_id, site.item.revision_id);
        let own = Invoker::caller(&site.caller, corlith_tools::Front::Api);
        let written = crate::tools::run(ctx, &own, "content.update", input, flags).await;
        written.expect("the token itself may");
        let settings = crate::editorial::Settings::default();
        let saved = crate::editorial::save_settings(ctx, site.asker.actor(), settings).await;
        assert!(matches!(saved, Err(Error::AccessDenied(_))), "{saved:?}");
        assert!(disable(ctx, site.asker.actor()).await.is_err());
    }

    /// BP5: the statement that decides says itself that the time is not over.
    #[corlith_db::test]
    async fn a_request_past_its_time_is_not_decided(db: Db) {
        let site = Fixture::new(db.clone()).await;
        let request = site.asks().await;
        let digest = Some(request.plan_digest.as_str());
        let past =
            Timestamp::from_datetime(Utc::now() - chrono::TimeDelta::minutes(1)).expect("a time");
        db.execute(
            &Query::update()
                .table(REQUESTS_TABLE)
                .value("expires_at", past)
                .to_owned(),
        )
        .await
        .expect("changed");
        assert!(
            !decide(&db, request.id, digest, State::Approved, None, None)
                .await
                .expect("asked")
        );
    }

    /// BP5: two approvals that both passed every check and wait at the gate run one call.
    #[corlith_db::test]
    async fn two_approvals_held_at_the_gate_run_one_call(db: Db) {
        let site = Fixture::new(db).await;
        let ctx = site.app.context();
        let request = site.asks().await;
        let approver = operator();
        let work = || {
            decided(
                ctx.clone(),
                approver.clone(),
                request.clone(),
                request.plan.clone(),
            )
        };
        let (one, two) = tokio::join!(work(), work());
        assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");
        assert!(!site.there().await);
    }

    /// BP10: whoever approves goes away while the call waits for the gate. It runs, and how it
    /// ended is recorded.
    #[corlith_db::test]
    async fn an_approver_who_goes_away_stops_nothing_half_way(db: Db) {
        let site = Fixture::new(db).await;
        let ctx = site.app.context();
        let request = site.asks().await;
        let lock = ctx.governance.lock_for_records().await.expect("the gate");
        let approver = operator();
        let gone = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            approve(ctx, &approver, request.id, &request.plan_digest),
        )
        .await;
        assert!(gone.is_err(), "it waits for the gate: {gone:?}");
        lock.release().await.expect("released");
        for _ in 0..200 {
            if find(ctx, request.id).await.expect("kept").state == State::Done {
                assert!(!site.there().await);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("{:?}", find(ctx, request.id).await);
    }

    /// BP10, BR10: how an approved call ended may be known only after it was marked `unknown`; it is
    /// written over the mark, once, and over nothing else.
    #[corlith_db::test]
    async fn an_end_that_comes_late_is_written_over_the_mark(db: Db) {
        let site = Fixture::new(db.clone()).await;
        let ctx = site.app.context();
        let request = site.asks().await;
        let long_ago = Timestamp::from_datetime(Utc::now() - MAX_RUNNING * 2).expect("a time");
        db.execute(
            &Query::update()
                .table(REQUESTS_TABLE)
                .value("state", State::Approved.as_str())
                .value("ended_at", long_ago)
                .to_owned(),
        )
        .await
        .expect("changed");
        assert_eq!(sweep(ctx).await.expect("swept").unknown, 1);
        let state = async || find(ctx, request.id).await.expect("kept").state;
        assert_eq!(state().await, State::Unknown);
        let by = operator();
        outcome(ctx, by.actor(), &request, None)
            .await
            .expect("told");
        assert_eq!(state().await, State::Done);
        let failed = Error::conflict("later");
        outcome(ctx, by.actor(), &request, Some(&failed))
            .await
            .expect("told");
        assert_eq!(state().await, State::Done);
    }

    /// BP5: a plan too large to keep is not kept in the place of the old one either.
    #[corlith_db::test]
    async fn a_new_plan_is_bounded_like_the_first(db: Db) {
        let site = Fixture::new(db).await;
        let ctx = site.app.context();
        let request = site.asks().await;
        let mut plan = request.plan.clone();
        plan.text = vec!["x".repeat(MAX_PLAN_BYTES)];
        let refused = replan(ctx, request.clone(), &plan, 1).await;
        assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
        let now = find(ctx, request.id).await.expect("kept");
        assert_eq!(now.state, State::Ended);
        assert_eq!(now.plan_digest, request.plan_digest);
    }

    /// BP1: the deletion itself is held to the set the plan listed, in its own transaction: an
    /// item pointed at the one to delete after the plan was made last is not rewritten.
    #[corlith_db::test]
    async fn a_deletion_is_held_to_the_set_that_was_planned(db: Db) {
        let site = Fixture::new(db).await;
        let ctx = site.app.context();
        let by = operator();
        let effects = ctx
            .entities
            .deletion_effects(site.item.id)
            .await
            .expect("read");
        let held = corlith_entity::DeletionHold::of(&effects);
        let mut fields = serde_json::Map::new();
        fields.insert("to".to_owned(), json!(site.item.id));
        let later = ctx
            .entity_access
            .create(
                by.principal(),
                site.item.entity_type.clone(),
                site.item.subtype.clone(),
                crate::EntityEdit {
                    title: "Later".to_owned(),
                    published: false,
                    fields,
                },
            )
            .await
            .expect("item");
        let deleted = crate::items::delete_set(ctx, by.principal(), site.item.id, &held).await;
        assert!(matches!(deleted, Err(Error::Conflict(_))), "{deleted:?}");
        assert!(site.there().await);
        let kept = ctx.entities.get_raw(later.id).await.expect("kept");
        assert_eq!(kept.revision_id, later.revision_id);
    }
}
