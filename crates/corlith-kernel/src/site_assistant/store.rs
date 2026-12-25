//! Where conversations are kept: at most one of each account, private to it, and as little of it
//! as goes on working: what was said, the drafted steps and how far they came. What the tools
//! answered the model is never stored. A row is deleted [`LIFETIME`] after its last change.
//!
//! Each change is one conditional statement, so two windows, two servers and a person who gives
//! up half way cannot do two things at once: a turn or a run holds the row by a lease that only
//! it knows, and what comes back to a row it no longer holds writes nothing.

use std::collections::BTreeSet;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::settings::DataClass;
use corlith_core::{Error, Result};
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Condition, Expr, ExprTrait, Query, UpdateStatement};
use corlith_db::{Db, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::plan::{Progress, Step};

/// The conversations.
pub const CONVERSATIONS_TABLE: &str = "site_assistant_conversations";

/// How long a conversation is kept after its last change.
pub const LIFETIME: TimeDelta = TimeDelta::hours(24);

pub const CONVERSATIONS: Table = Table::new(CONVERSATIONS_TABLE)
    .columns(&[
        // Whose it is: the account, or the nil id for the command line's operator.
        Column::new("account_id", Type::Uuid),
        // The conversation: another one after it was begun again.
        Column::new("id", Type::Uuid),
        // `ready`, `thinking` (the model is asked) or `running` (the plan is carried out).
        Column::new("state", Type::Text { max: Some(16) }),
        // What was said and drafted, as JSON (`Body`).
        Column::new("body", Type::Text { max: None }),
        // The digest of the plan that waits (null: there is none to carry out).
        Column::new("plan_digest", Type::Text { max: Some(64) }).nullable(),
        // Tokens used on `tokens_day` (days since 1970, UTC).
        Column::new("tokens", Type::BigInt),
        Column::new("tokens_day", Type::BigInt),
        // Who holds the row while it is `thinking` or `running`, and until when at most.
        Column::new("lease", Type::Uuid).nullable(),
        Column::new("lease_until", Type::Timestamp).nullable(),
        // The person asked the run to stop.
        Column::new("stop", Type::Bool),
        Column::new("updated_at", Type::Timestamp),
        Column::new("expires_at", Type::Timestamp),
    ])
    .primary_key(&["account_id"]);

pub const EXPIRY_INDEX: Index = Index::new(
    "site_assistant_conversations_expiry_idx",
    CONVERSATIONS_TABLE,
    &["expires_at"],
);

/// Who said something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Person,
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub who: Who,
    pub text: String,
}

/// How a plan's run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    Done,
    /// A step failed; none after it was run.
    Failed,
    /// The person stopped it between two steps.
    Stopped,
    /// The server stopped while it ran.
    Unknown,
}

impl Ended {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Unknown => "unknown",
        }
    }
}

/// What a conversation holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Body {
    pub said: Vec<Said>,
    pub steps: Vec<Step>,
    /// Which classes of the site's data the model's words may repeat: stated again with every
    /// request that carries them.
    pub holds: BTreeSet<DataClass>,
    /// A digest of where the model was that said and drafted this: it goes to no other one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Why the last turn ended before the model had finished, in the person's language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The plan was carried out, as `run`, and how that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Ended>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Ready,
    Thinking,
    Running,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Thinking => "thinking",
            Self::Running => "running",
        }
    }
}

/// A stored conversation.
#[derive(Debug, Clone)]
pub(super) struct Conversation {
    pub account: Uuid,
    pub id: Uuid,
    pub state: State,
    /// Whoever held it is gone: its lease has run out.
    pub lost: bool,
    pub body: Body,
    pub digest: Option<String>,
    tokens: i64,
    tokens_day: i64,
    pub stopping: bool,
    pub updated_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl Conversation {
    /// Tokens used today.
    pub fn tokens_today(&self) -> u64 {
        if self.tokens_day == today() {
            u64::try_from(self.tokens).unwrap_or(0)
        } else {
            0
        }
    }
}

fn today() -> i64 {
    Utc::now().timestamp().div_euclid(24 * 60 * 60)
}

#[derive(sqlx::FromRow)]
struct Row {
    account_id: Uuid,
    id: Uuid,
    state: String,
    body: String,
    plan_digest: Option<String>,
    tokens: i64,
    tokens_day: i64,
    lease_until: Option<Timestamp>,
    stop: bool,
    updated_at: Timestamp,
    expires_at: Timestamp,
}

const COLUMNS: [&str; 11] = [
    "account_id",
    "id",
    "state",
    "body",
    "plan_digest",
    "tokens",
    "tokens_day",
    "lease_until",
    "stop",
    "updated_at",
    "expires_at",
];

fn conversation(row: Row) -> Result<Conversation> {
    let state = match row.state.as_str() {
        "thinking" => State::Thinking,
        "running" => State::Running,
        _ => State::Ready,
    };
    Ok(Conversation {
        account: row.account_id,
        id: row.id,
        state,
        lost: state != State::Ready
            && row
                .lease_until
                .is_none_or(|until| until.as_datetime() <= Utc::now()),
        body: serde_json::from_str(&row.body).map_err(Error::internal)?,
        digest: row.plan_digest,
        tokens: row.tokens,
        tokens_day: row.tokens_day,
        stopping: row.stop,
        updated_at: row.updated_at.as_datetime(),
        expires_at: row.expires_at.as_datetime(),
    })
}

fn text_of(body: &Body) -> Result<String> {
    serde_json::to_string(body).map_err(Error::internal)
}

fn at(time: DateTime<Utc>) -> Result<Timestamp> {
    Timestamp::from_datetime(time)
}

/// An update of `account`'s conversation as last changed now.
fn update(account: Uuid) -> Result<UpdateStatement> {
    let now = Utc::now();
    Ok(Query::update()
        .table(CONVERSATIONS_TABLE)
        .value("updated_at", at(now)?)
        .value("expires_at", at(now + LIFETIME)?)
        .and_where(Expr::col("account_id").eq(account))
        .to_owned())
}

/// The conversation of `account`, if it has one that is not past its time.
pub(super) async fn of_account(db: &Db, account: Uuid) -> Result<Option<Conversation>> {
    let row: Option<Row> = db
        .fetch_optional(
            &Query::select()
                .columns(COLUMNS)
                .from(CONVERSATIONS_TABLE)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("expires_at").gt(at(Utc::now())?))
                .to_owned(),
        )
        .await?;
    row.map(conversation).transpose()
}

/// Take `account`'s conversation for a turn of the model, for at most `time`, making it where
/// there is none: `None` when a turn or a run holds it.
pub(super) async fn begin_turn(
    db: &Db,
    account: Uuid,
    time: TimeDelta,
) -> Result<Option<(Uuid, Conversation)>> {
    let now = Utc::now();
    // One past its time is no longer there for anybody, also before the sweep comes by.
    db.execute(
        &Query::delete()
            .from_table(CONVERSATIONS_TABLE)
            .and_where(Expr::col("account_id").eq(account))
            .and_where(Expr::col("expires_at").lte(at(now)?))
            .to_owned(),
    )
    .await?;
    db.execute(
        &Query::insert()
            .into_table(CONVERSATIONS_TABLE)
            .columns([
                "account_id",
                "id",
                "state",
                "body",
                "tokens",
                "tokens_day",
                "stop",
                "updated_at",
                "expires_at",
            ])
            .values([
                account.into(),
                Uuid::now_v7().into(),
                State::Ready.as_str().into(),
                text_of(&Body::default())?.into(),
                0_i64.into(),
                today().into(),
                false.into(),
                at(now)?.into(),
                at(now + LIFETIME)?.into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(corlith_db::insert_ignore(&["account_id"]))
            .to_owned(),
    )
    .await?;
    let lease = Uuid::new_v4();
    let taken = db
        .execute(
            &update(account)?
                .value("state", State::Thinking.as_str())
                .value("lease", lease)
                .value("lease_until", at(now + time)?)
                .cond_where(
                    Condition::any()
                        .add(Expr::col("state").eq(State::Ready.as_str()))
                        .add(
                            Condition::all()
                                .add(Expr::col("state").eq(State::Thinking.as_str()))
                                .add(Expr::col("lease_until").lte(at(now)?)),
                        ),
                )
                .to_owned(),
        )
        .await?;
    if taken != 1 {
        return Ok(None);
    }
    Ok(of_account(db, account)
        .await?
        .map(|conversation| (lease, conversation)))
}

/// Count `tokens` on the day of whoever holds `lease`: before a turn the most it may use, after
/// it what it did use (a turn that nobody ended keeps the most).
pub(super) async fn count_tokens(db: &Db, account: Uuid, lease: Uuid, tokens: u64) -> Result<()> {
    db.execute(
        &update(account)?
            .value("tokens", i64::try_from(tokens).unwrap_or(i64::MAX))
            .value("tokens_day", today())
            .and_where(Expr::col("lease").eq(lease))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Write `body` and the plan's digest and give the row back, if `lease` still holds conversation
/// `id`. Whether it did: a conversation that was cleared meanwhile takes nothing.
pub(super) async fn give_back(
    db: &Db,
    (account, id, lease): (Uuid, Uuid, Uuid),
    body: &Body,
    digest: Option<&str>,
) -> Result<bool> {
    let written = db
        .execute(
            &released(account)?
                .value("body", text_of(body)?)
                .value("plan_digest", digest.map(str::to_owned))
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("lease").eq(lease))
                .to_owned(),
        )
        .await?;
    Ok(written == 1)
}

fn released(account: Uuid) -> Result<UpdateStatement> {
    Ok(update(account)?
        .value("state", State::Ready.as_str())
        .value("lease", Option::<Uuid>::None)
        .value("lease_until", Option::<Timestamp>::None)
        .value("stop", false)
        .to_owned())
}

/// Give the row back as it was: its holder went away.
pub(super) async fn let_go(db: &Db, account: Uuid, lease: Uuid) -> Result<()> {
    db.execute(
        &released(account)?
            .and_where(Expr::col("lease").eq(lease))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Put `body`, with its plan's `digest`, in the place of the conversation whose waiting plan has
/// digest `shown`: whether that one was still there.
pub(super) async fn replace(
    db: &Db,
    conversation: &Conversation,
    shown: &str,
    body: &Body,
    digest: Option<&str>,
) -> Result<bool> {
    let written = db
        .execute(
            &update(conversation.account)?
                .value("body", text_of(body)?)
                .value("plan_digest", digest.map(str::to_owned))
                .and_where(Expr::col("id").eq(conversation.id))
                .and_where(Expr::col("state").eq(State::Ready.as_str()))
                .and_where(Expr::col("plan_digest").eq(shown))
                .to_owned(),
        )
        .await?;
    Ok(written == 1)
}

/// Take the conversation to carry out its plan `shown`, once: `None` when it is no longer there
/// or somebody has begun.
pub(super) async fn begin_run(
    db: &Db,
    conversation: &Conversation,
    shown: &str,
    body: &Body,
    time: TimeDelta,
) -> Result<Option<Uuid>> {
    let lease = Uuid::new_v4();
    let taken = db
        .execute(
            &update(conversation.account)?
                .value("state", State::Running.as_str())
                .value("body", text_of(body)?)
                .value("plan_digest", Option::<String>::None)
                .value("lease", lease)
                .value("lease_until", at(Utc::now() + time)?)
                .value("stop", false)
                .and_where(Expr::col("id").eq(conversation.id))
                .and_where(Expr::col("state").eq(State::Ready.as_str()))
                .and_where(Expr::col("plan_digest").eq(shown))
                .to_owned(),
        )
        .await?;
    Ok((taken == 1).then_some(lease))
}

/// Write how far the run came and hold the row for `time` more: `false` when the person asked it
/// to stop or the row is no longer this run's.
pub(super) async fn go_on(
    db: &Db,
    (account, lease): (Uuid, Uuid),
    body: &Body,
    time: TimeDelta,
) -> Result<bool> {
    let held = db
        .execute(
            &update(account)?
                .value("body", text_of(body)?)
                .value("lease_until", at(Utc::now() + time)?)
                .and_where(Expr::col("lease").eq(lease))
                .and_where(Expr::col("stop").eq(false))
                .to_owned(),
        )
        .await?;
    Ok(held == 1)
}

/// Hold the row for `time` more while a step of the run that has `lease` goes on.
pub(super) async fn hold(db: &Db, account: Uuid, lease: Uuid, time: TimeDelta) -> Result<()> {
    db.execute(
        &update(account)?
            .value("lease_until", at(Utc::now() + time)?)
            .and_where(Expr::col("state").eq(State::Running.as_str()))
            .and_where(Expr::col("lease").eq(lease))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Write how far a run came, whether or not it was asked to stop.
pub(super) async fn note(db: &Db, (account, lease): (Uuid, Uuid), body: &Body) -> Result<()> {
    db.execute(
        &update(account)?
            .value("body", text_of(body)?)
            .and_where(Expr::col("lease").eq(lease))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Ask the run of `account` to stop after the step it is at: whether one runs.
pub(super) async fn stop(db: &Db, account: Uuid) -> Result<bool> {
    let asked = db
        .execute(
            &Query::update()
                .table(CONVERSATIONS_TABLE)
                .value("stop", true)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .and_where(Expr::col("lease_until").gt(at(Utc::now())?))
                .to_owned(),
        )
        .await?;
    Ok(asked == 1)
}

/// Empty the conversation of `account` unless a plan runs: another one begins. The count of the
/// day's tokens stays.
pub(super) async fn clear(db: &Db, account: Uuid) -> Result<()> {
    db.execute(
        &released(account)?
            .value("id", Uuid::now_v7())
            .value("body", text_of(&Body::default())?)
            .value("plan_digest", Option::<String>::None)
            .and_where(Expr::col("state").ne(State::Running.as_str()))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Delete the conversation of `account`, whatever it is at: a run that goes on writes nothing
/// back and ends before its next step.
pub(super) async fn delete(db: &Db, account: Uuid) -> Result<bool> {
    let deleted = db
        .execute(
            &Query::delete()
                .from_table(CONVERSATIONS_TABLE)
                .and_where(Expr::col("account_id").eq(account))
                .to_owned(),
        )
        .await?;
    Ok(deleted > 0)
}

/// Delete the conversations of accounts that are no more.
pub(super) async fn delete_of_nobody(db: &Db) -> Result<()> {
    let account = Query::select()
        .column(("users", "id"))
        .from("users")
        .and_where(Expr::col(("users", "id")).equals((CONVERSATIONS_TABLE, "account_id")))
        .to_owned();
    db.execute(
        &Query::delete()
            .from_table(CONVERSATIONS_TABLE)
            .and_where(Expr::col("account_id").ne(Uuid::nil()))
            .and_where(Expr::exists(account).not())
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Delete the conversations past their time that nobody holds: how many.
pub(super) async fn delete_expired(db: &Db) -> Result<u64> {
    let now = at(Utc::now())?;
    db.execute(
        &Query::delete()
            .from_table(CONVERSATIONS_TABLE)
            .and_where(Expr::col("expires_at").lte(now))
            .and_where(Expr::col("state").ne(State::Running.as_str()))
            .to_owned(),
    )
    .await
}

/// The runs whose server stopped: held by nobody any more.
pub(super) async fn lost_runs(db: &Db, account: Option<Uuid>) -> Result<Vec<Conversation>> {
    let mut select = Query::select()
        .columns(COLUMNS)
        .from(CONVERSATIONS_TABLE)
        .and_where(Expr::col("state").eq(State::Running.as_str()))
        .and_where(Expr::col("lease_until").lte(at(Utc::now())?))
        .limit(100)
        .to_owned();
    if let Some(account) = account {
        select.and_where(Expr::col("account_id").eq(account));
    }
    let rows: Vec<Row> = db.fetch_all(&select).await?;
    rows.into_iter().map(conversation).collect()
}

/// Give the row of a lost run back, saying so of the step it was at: whether this call did (two
/// servers may look at once).
pub(super) async fn end_lost(db: &Db, lost: &Conversation) -> Result<Option<Body>> {
    let mut body = lost.body.clone();
    body.ended = Some(Ended::Unknown);
    for step in &mut body.steps {
        step.progress = match step.progress {
            Progress::Running => Progress::Unknown,
            Progress::Waiting => Progress::NotRun,
            ref other => other.clone(),
        };
    }
    let ended = db
        .execute(
            &released(lost.account)?
                .value("body", text_of(&body)?)
                .and_where(Expr::col("id").eq(lost.id))
                .and_where(Expr::col("state").eq(State::Running.as_str()))
                .and_where(Expr::col("lease_until").lte(at(Utc::now())?))
                .to_owned(),
        )
        .await?;
    Ok((ended == 1).then_some(body))
}
