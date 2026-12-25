//! **Notices of new approval requests** (ARCHITECTURE "Notices of new requests"): whoever may
//! decide a request that waits is told of it by mail, so that nobody has to keep looking.
//!
//! * **Who**: an active account that holds [`APPROVALS_DECIDE`] and could approve the request as
//!   it stands: it may make the call, and sees all that the call removes or changes. Each request
//!   is looked at with that person's own rights ([`Invoker::looking_as`], bound to reading).
//! * **What**: how many there are, and links to their pages. Nothing of what is asked, by whom or
//!   about what: a mailbox is not the site, and rights may end before a message is read. A link
//!   opens a page behind the sign-in; none decides.
//! * **How often**: at most one message to a person in `approvals.notice_interval_minutes`,
//!   whatever comes in meanwhile, and each request is told of once. An agent that files hundreds
//!   costs each mailbox one message an hour. One that a person could not decide is looked at again
//!   when what they may do has changed.
//! * **One's own choice**: an account turns them off for itself ([`choose`]); they are on until
//!   it does. What was not told meanwhile is told when it turns them on again.
//! * **Off** with `approvals.notices = false`, while requests are turned off, and in a preview.

use std::collections::BTreeSet;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::{Principal, ROLE_LOANS_TABLE};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Condition, Expr, ExprTrait, Order, Query, SelectStatement};
use corlith_entity::KvNamespace;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::approvals::{APPROVALS_DECIDE, MAX_WAITING, REQUESTS_TABLE, State, enabled};
use crate::context::AppContext;
use crate::jobs::{Every, Job, JobError};
use crate::module::Registrar;
use crate::tools::Invoker;

/// Where requests are decided; one has its id behind it.
pub const INBOX: &str = "/admin/approvals";
/// How often the site looks for people to tell.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a request waits before anybody is told, so that those filed together are told
/// together and none is passed over that was being written.
const SETTLED: TimeDelta = TimeDelta::minutes(1);
/// The most requests looked at for one person at a time; the others are for the next message.
const MAX_LOOKED_AT: usize = 100;
/// The most links in one message.
const MAX_LINKS: usize = 10;

/// Look for requests nobody was told of.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TellDeciders {}

impl Job for TellDeciders {
    const TYPE: &'static str = "approvals.tell";
}

pub(crate) fn register(registrar: &mut Registrar) {
    registrar.job::<TellDeciders, _, _>(|_, _, app| async move {
        tell(&app).await.map(drop).map_err(JobError::retry)
    });
    if let Ok(every) = Every::interval(EVERY) {
        registrar.schedule(TellDeciders::TYPE, every, TellDeciders::default());
    }
}

/// What was looked at for a person, and when they were told.
///
/// By id and not "up to this one": the ids of two servers whose clocks differ are in no order of
/// filing, and one that a person could not decide may become theirs. Bounded by the requests that
/// wait ([`MAX_WAITING`]): what ended is forgotten.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Told {
    /// The requests they were told of.
    told: BTreeSet<Uuid>,
    /// Those they could not decide, with the rights of `rights`: looked at again when they have
    /// others.
    passed: BTreeSet<Uuid>,
    /// A digest of the rights they had then.
    rights: String,
    /// When they were last sent a message.
    sent_at: Option<DateTime<Utc>>,
}

/// What `principal` may do, as one word.
fn rights(principal: &Principal) -> String {
    let all = json!([principal.is_admin, principal.roles, principal.permissions]);
    crate::tools::digest(&all.to_string())
}

fn store(ctx: &AppContext) -> Result<KvNamespace> {
    Ok(ctx.kv.namespace(Identifier::new("approval_notices")?))
}

fn key(account: Uuid) -> String {
    format!("told:{}", account.hyphenated())
}

/// Where it is kept that an account wants no notices.
fn off(account: Uuid) -> String {
    format!("off:{}", account.hyphenated())
}

/// Whether `account` wants these notices: every one does until it says otherwise.
pub async fn wanted(ctx: &AppContext, account: Uuid) -> Result<bool> {
    Ok(store(ctx)?.get(&off(account)).await?.is_none())
}

/// Keep what `account` chose for itself. Whoever calls this has established that it is the
/// account that asks.
pub async fn choose(ctx: &AppContext, account: Uuid, wanted: bool) -> Result<()> {
    let store = store(ctx)?;
    if wanted {
        store.delete(&off(account)).await?;
    } else {
        store.set(&off(account), &json!(true)).await?;
    }
    Ok(())
}

/// Forget what was told to whoever decides no longer, whether or not notices are sent: should they
/// decide again, they are told from the beginning.
async fn forget(ctx: &AppContext, store: &KvNamespace) -> Result<()> {
    let kept = store.keys("told:").await?;
    if kept.is_empty() {
        return Ok(());
    }
    let known: BTreeSet<String> = deciders(ctx).await?.into_iter().map(key).collect();
    for gone in kept.iter().filter(|key| !known.contains(*key)) {
        store.delete(gone).await?;
    }
    Ok(())
}

/// Tell everybody who may decide of the requests they were not told of; how many messages were
/// queued.
pub async fn tell(ctx: &AppContext) -> Result<usize> {
    let settings = &ctx.settings.approvals;
    if ctx.settings.preview.is_on() {
        return Ok(0);
    }
    let store = store(ctx)?;
    forget(ctx, &store).await?;
    if !settings.notices || !ctx.mail.is_configured() || !enabled(ctx).await? {
        return Ok(0);
    }
    let now = ctx.clock.now();
    let waiting = waiting(ctx, now).await?;
    if waiting.is_empty() {
        return Ok(0);
    }
    let interval = TimeDelta::minutes(i64::from(settings.notice_interval_minutes));
    let mut sent = 0;
    for account in deciders(ctx).await? {
        if !wanted(ctx, account).await? {
            continue;
        }
        let key = key(account);
        let told: Told = match store.get(&key).await? {
            // One that cannot be read is begun anew: told twice rather than never.
            Some(entry) => serde_json::from_value(entry).unwrap_or_default(),
            None => Told::default(),
        };
        if told
            .sent_at
            .is_some_and(|at| now - at < interval && at <= now)
        {
            continue;
        }
        // One person's trouble keeps nobody else from being told.
        match tell_one(ctx, account, &told, &waiting, now).await {
            Ok(next) if next == told => {}
            Ok(next) => {
                sent += usize::from(next.sent_at == Some(now));
                let next = serde_json::to_value(&next).map_err(Error::internal)?;
                store.set(&key, &next).await?;
            }
            Err(error) => {
                tracing::warn!(%error, "somebody could not be told of the requests that wait");
            }
        }
    }
    Ok(sent)
}

/// Tell `account` of those of the requests `waiting` which it may decide and was not told of: what
/// was looked at for it now.
async fn tell_one(
    ctx: &AppContext,
    account: Uuid,
    told: &Told,
    waiting: &BTreeSet<Uuid>,
    now: DateTime<Utc>,
) -> Result<Told> {
    let principal = ctx.access.principal_for(Some(account)).await?;
    if !principal.can(APPROVALS_DECIDE) {
        return Ok(told.clone());
    }
    let rights = rights(&principal);
    let mut next = Told {
        told: &told.told & waiting,
        passed: &told.passed & waiting,
        rights,
        sent_at: told.sent_at,
    };
    if next.rights != told.rights {
        next.passed.clear();
    }
    let new: Vec<Uuid> = waiting
        .iter()
        .filter(|id| !next.told.contains(id) && !next.passed.contains(id))
        .take(MAX_LOOKED_AT)
        .copied()
        .collect();
    if new.is_empty() {
        return Ok(next);
    }
    let user = ctx.users.get(account).await?;
    let person = Invoker::looking_as(principal);
    let mut theirs = Vec::new();
    for (id, tool, input) in asked(ctx, &new).await? {
        if may_decide(ctx, &person, &tool, &input).await? {
            theirs.push(id);
        } else {
            next.passed.insert(id);
        }
    }
    if let Some(last) = theirs.last() {
        let links: Vec<String> = theirs
            .iter()
            .take(MAX_LINKS)
            .map(|id| format!("{INBOX}/{id}"))
            .collect();
        // Each request is told of once, so no two messages end with the same one.
        let key = format!("requests-{last}");
        if ctx
            .mail
            .requests_waiting(&user, &key, theirs.len(), &links, INBOX)
            .await?
        {
            next.sent_at = Some(now);
        }
    }
    next.told.extend(theirs);
    Ok(next)
}

/// The requests that wait and are no longer being written, by id: at most [`MAX_WAITING`].
async fn waiting(ctx: &AppContext, now: DateTime<Utc>) -> Result<BTreeSet<Uuid>> {
    let rows: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                .and_where(Expr::col("expires_at").gt(Timestamp::saturating(now)))
                .and_where(Expr::col("created_at").lte(Timestamp::saturating(now - SETTLED)))
                .order_by("id", Order::Asc)
                .limit(MAX_WAITING)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// What is asked for by the requests `ids`, by id: tool and input.
async fn asked(ctx: &AppContext, ids: &[Uuid]) -> Result<Vec<(Uuid, String, String)>> {
    ctx.db
        .fetch_all(
            &Query::select()
                .columns(["id", "tool", "input"])
                .from(REQUESTS_TABLE)
                .and_where(Expr::col("id").is_in(ids.iter().copied()))
                .and_where(Expr::col("state").eq(State::Waiting.as_str()))
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await
}

/// Whether `person`, who may decide requests, could approve the call `tool` with `input`: they may
/// make it, and nothing that goes with it is kept from them.
async fn may_decide(ctx: &AppContext, person: &Invoker, tool: &str, input: &str) -> Result<bool> {
    let input = serde_json::from_str(input).map_err(Error::internal)?;
    match crate::tools::registry()?
        .describe(ctx, person, tool, input)
        .await
    {
        Ok((_, told)) => Ok(told.unseen.is_empty()),
        Err(
            Error::NotFound(_)
            | Error::AccessDenied(_)
            | Error::Unauthenticated
            | Error::Conflict(_)
            | Error::Validation(_),
        ) => Ok(false),
        Err(error) => Err(error),
    }
}

/// The active accounts with a role of their own, or one lent to them, that decides requests. A
/// site that gives the permission to everybody who signs in does not have all of them mailed.
async fn deciders(ctx: &AppContext) -> Result<Vec<Uuid>> {
    let deciding = || {
        Query::select()
            .column("name")
            .from("roles")
            .cond_where(
                Condition::any().add(Expr::col("is_admin").eq(true)).add(
                    Expr::col("name").in_subquery(
                        Query::select()
                            .column("role")
                            .from("role_permissions")
                            .and_where(Expr::col("permission").eq(APPROVALS_DECIDE))
                            .to_owned(),
                    ),
                ),
            )
            .to_owned()
    };
    let holding = |table: &'static str| -> SelectStatement {
        Query::select()
            .column("user_id")
            .from(table)
            .and_where(Expr::col("role").in_subquery(deciding()))
            .to_owned()
    };
    let mut lent = holding(ROLE_LOANS_TABLE);
    lent.and_where(Expr::col("ends_at").gt(Timestamp::now()));
    let rows: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from("users")
                .and_where(Expr::col("status").eq("active"))
                .cond_where(
                    Condition::any()
                        .add(Expr::col("id").in_subquery(holding("user_roles")))
                        .add(Expr::col("id").in_subquery(lent)),
                )
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}
