//! Visitors without an account, and browsers that come back.
//!
//! A **guest id** is random, carried in a cookie sealed by the site, and says nothing: another
//! package's id for the same browser is another one, unless both share a `guest_scope`. The cookie
//! is set on the first request that changes something and works for [`DAYS`] days.
//!
//! When the visitor signs in — whichever way — the next request brings the cookie and the account
//! together: each package that declares `guest_moved` is told once, file grants, uploads and submissions
//! follow, and the
//! guest id is over, also in a copy of the cookie somebody kept. If a package fails, the whole is
//! tried again later, so what a package does then must bear being done twice.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use axum::http::request::Parts;
use chrono::TimeDelta;
use corlith_core::{Identifier, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_plugin::packages::{ActionCall, CallFrom, HostFeature};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{NestedCall, RequestScope, ServiceResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{Keys, Visit, after, is_spent, locked, looks, scope, spend, spend_until};
use crate::context::AppContext;

pub const DAYS: i64 = 30;
/// Most things remembered of one browser for one package.
const MAX_REMEMBERED: usize = 20;
/// Most guest cookies looked at in one request.
const MAX_SCOPES: usize = 20;
const GUEST: &str = "corlith-guest-";
const REMEMBERED: &str = "corlith-seen-";
const GUEST_PURPOSE: &str = "corlith-plugin-guest-v1";
const REMEMBERED_PURPOSE: &str = "corlith-plugin-remembered-v1";
/// How long moving a guest may take before another request may try, and how long after a failure.
const MOVING: TimeDelta = TimeDelta::minutes(2);
const RETRY: TimeDelta = TimeDelta::minutes(1);

#[derive(Debug, Serialize, Deserialize)]
struct Guest {
    id: Uuid,
    until: i64,
}

fn spent_name(guest: Uuid) -> String {
    format!("guest:{guest}")
}

/// Who `visit`'s cookie for `whose` says it is; `None` for a forged or old one.
fn cookie(ctx: &AppContext, keys: &Keys, visit: &Visit, whose: &Identifier) -> Option<Uuid> {
    let text = visit.cookie(&format!("{GUEST}{whose}"))?;
    let guest: Guest = keys.open(GUEST_PURPOSE, whose.as_str(), &text)?;
    (guest.until > ctx.clock.now().timestamp()).then_some(guest.id)
}

/// The guest id of `visit` for `whose`, if it is one that still counts.
pub(super) async fn current(
    ctx: &AppContext,
    visit: &Visit,
    whose: &Identifier,
) -> Result<Option<Uuid>> {
    let Some(id) = cookie(ctx, &Keys::of(ctx).await?, visit, whose) else {
        return Ok(None);
    };
    Ok((!is_spent(ctx, &spent_name(id)).await?).then_some(id))
}

pub(super) async fn id(
    ctx: &AppContext,
    whose: &Identifier,
    scope: &RequestScope,
    create: bool,
) -> ServiceResult<Option<String>> {
    let visit = ctx.visitors.of(scope)?;
    if scope.account.is_some() {
        // They have an account: a guest id would be moved to it with the next request.
        return if create {
            Err(ServiceError::invalid(
                "the visitor is signed in, so they are no guest",
            ))
        } else {
            Ok(None)
        };
    }
    if let Some(id) = current(ctx, &visit, whose).await? {
        return Ok(Some(id.to_string()));
    }
    // The broker lets only a request that changes something ask for one; no cookie otherwise.
    if !create || !scope.changes {
        return Ok(None);
    }
    let guest = Guest {
        id: Uuid::new_v4(),
        until: after(ctx, TimeDelta::days(DAYS)).as_datetime().timestamp(),
    };
    let text = Keys::of(ctx)
        .await?
        .seal(GUEST_PURPOSE, whose.as_str(), &guest)?;
    visit.set_cookie(format!("{GUEST}{whose}"), text, DAYS);
    // What this request sent before it had an id is theirs too.
    let sent = locked(&visit.sent).clone();
    for (table, id) in sent {
        ctx.db
            .execute(
                &Query::update()
                    .table(table)
                    .value("holder", format!("guest:{}", guest.id))
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("holder").is_null())
                    .to_owned(),
            )
            .await?;
    }
    Ok(Some(guest.id.to_string()))
}

/// Hand the guests of a request over to the account it is signed in to.
pub(super) async fn signed_in(ctx: &AppContext, parts: &Parts, visit: &Visit) {
    let scopes: Vec<Identifier> = visit
        .cookies
        .values()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix(GUEST)?.split('=').next())
        .filter_map(|whose| Identifier::new(whose).ok())
        .take(MAX_SCOPES)
        .collect();
    if scopes.is_empty() {
        return;
    }
    let account = match crate::principal::resolve(ctx, parts).await {
        Ok(principal) => principal.user_id(),
        Err(error) => {
            tracing::warn!(%error, "a guest could not be handed over yet");
            return;
        }
    };
    let Some(account) = account else { return };
    for whose in scopes {
        match hand_over(ctx, visit, &whose, account, !looks(&parts.method)).await {
            Ok(true) => visit.forget_cookie(format!("{GUEST}{whose}")),
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, scope = %whose, "a guest could not be handed over yet");
            }
        }
    }
}

/// Whether the cookie is of no more use.
async fn hand_over(
    ctx: &AppContext,
    visit: &Visit,
    whose: &Identifier,
    account: Uuid,
    changes: bool,
) -> Result<bool> {
    let Some(guest) = cookie(ctx, &Keys::of(ctx).await?, visit, whose) else {
        return Ok(true);
    };
    let name = spent_name(guest);
    // Two requests at once, or a copy of the cookie: the first moves the guest.
    let Some(claim) = spend(ctx, &name, after(ctx, MOVING)).await? else {
        return Ok(false);
    };
    match tell(ctx, whose, guest, account, changes).await {
        Ok(()) => {
            let until = after(ctx, TimeDelta::days(DAYS + 1));
            spend_until(ctx, &name, claim, until).await?;
            Ok(true)
        }
        Err(error) => {
            spend_until(ctx, &name, claim, after(ctx, RETRY)).await?;
            Err(error)
        }
    }
}

async fn tell(
    ctx: &AppContext,
    whose: &Identifier,
    guest: Uuid,
    account: Uuid,
    changes: bool,
) -> Result<()> {
    let manager = ctx.plugins.manager();
    let mut failed = None;
    for id in ctx.plugins.ids() {
        let Some(manifest) = manager.running_manifest(&id) else {
            continue;
        };
        let Some(action) = &manifest.guest_moved else {
            continue;
        };
        if manifest.guest_scope.as_ref().unwrap_or(&id) != whose {
            continue;
        }
        let told = manager
            .run_action(NestedCall {
                callee: id.clone(),
                name: action.clone(),
                call: ActionCall {
                    from: CallFrom::Host {
                        feature: HostFeature::GuestMoved,
                    },
                    payload: json!({ "guest": guest, "account": account }),
                },
                chain: Vec::new(),
                entity_hook: false,
                class: None,
                scope: Some(Arc::new(scope(Some(account), changes))),
                // The package's own limit is shorter.
                deadline: Instant::now() + std::time::Duration::from_secs(60),
            })
            .await;
        if let Err(error) = told {
            tracing::warn!(%error, plugin = %id, "a plugin did not take over a guest who signed in");
            failed = Some(error);
        }
    }
    if let Some(error) = failed {
        return Err(error);
    }
    for table in super::personal::HELD {
        ctx.db
            .execute(
                &Query::update()
                    .table(table)
                    .value("holder", format!("account:{account}"))
                    .and_where(Expr::col("holder").eq(format!("guest:{guest}")))
                    .to_owned(),
            )
            .await?;
    }
    Ok(())
}

/// Have guest id `guest` count no more, also in a copy of its cookie: what it held is erased.
pub(super) async fn end(ctx: &AppContext, guest: Uuid) -> Result<()> {
    spend(
        ctx,
        &spent_name(guest),
        after(ctx, TimeDelta::days(DAYS + 1)),
    )
    .await
    .map(drop)
}

type Seen = BTreeMap<String, i64>;

/// What the browser of `visit` is remembered for by `plugin`, without what has ended.
async fn seen(ctx: &AppContext, plugin: &Identifier, visit: &Visit) -> Result<Seen> {
    let Some(text) = visit.cookie(&format!("{REMEMBERED}{plugin}")) else {
        return Ok(Seen::new());
    };
    let keys = Keys::of(ctx).await?;
    let mut seen: Seen = keys
        .open(REMEMBERED_PURPOSE, plugin.as_str(), &text)
        .unwrap_or_default();
    let now = ctx.clock.now().timestamp();
    seen.retain(|_, until| *until > now);
    Ok(seen)
}

pub(super) async fn remember(
    ctx: &AppContext,
    plugin: &Identifier,
    scope: &RequestScope,
    key: &str,
    days: u32,
) -> ServiceResult<()> {
    let visit = ctx.visitors.of(scope)?;
    let mut seen = seen(ctx, plugin, &visit).await?;
    let until = after(ctx, TimeDelta::days(i64::from(days)));
    seen.insert(key.to_owned(), until.as_datetime().timestamp());
    while seen.len() > MAX_REMEMBERED {
        // What ends first makes room, but never what was just asked for.
        let first = seen
            .iter()
            .filter(|(known, _)| *known != key)
            .min_by_key(|(_, until)| **until)
            .map(|(known, _)| known.clone());
        let Some(first) = first else { break };
        seen.remove(&first);
    }
    let last = seen.values().max().copied().unwrap_or_default();
    let left = (last - ctx.clock.now().timestamp()) / 86_400 + 1;
    let text = Keys::of(ctx)
        .await?
        .seal(REMEMBERED_PURPOSE, plugin.as_str(), &seen)?;
    visit.set_cookie(format!("{REMEMBERED}{plugin}"), text, left);
    Ok(())
}

pub(super) async fn remembered(
    ctx: &AppContext,
    plugin: &Identifier,
    scope: &RequestScope,
    key: &str,
) -> ServiceResult<bool> {
    let visit = ctx.visitors.of(scope)?;
    Ok(seen(ctx, plugin, &visit).await?.contains_key(key))
}
