//! A new site's first moments through the gate (ARCHITECTURE "Setting up a new site"): one setup
//! claims the site, and makes the first administrator while there is no account. Both ask under
//! the site-wide lock, so of two setups at once, on however many servers, one gets the site.

use chrono::{DateTime, Utc};
use corlith_auth::{User, UserQuery, UserStatus};
use corlith_core::{Error, Identifier, Result, msg};
use corlith_entity::KvNamespace;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    Actor, GovernanceLock, Target, UserChange, actions, create_user_locked, no_authority,
    prepare_password, require_step_up, said,
};
use crate::context::AppContext;
use crate::maintenance::NAMESPACE;

/// The kernel's key/value entry about the site's setup.
pub const KEY: &str = "setup";

/// Which setup the site belongs to, and when it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Setup {
    /// The random id of the setup (`corlith setup` keeps it on the server's disk).
    run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    done_at: Option<DateTime<Utc>>,
}

fn entries(ctx: &AppContext, lock: &GovernanceLock) -> Result<KvNamespace> {
    Ok(ctx.kv.on(lock.db()).namespace(Identifier::new(NAMESPACE)?))
}

async fn stored(entries: &KvNamespace) -> Result<Option<Setup>> {
    entries
        .get(KEY)
        .await?
        .map(serde_json::from_value)
        .transpose()
        .map_err(Error::storage)
}

/// Refuse a site that has an account: it is set up, whoever did it.
async fn nobody_yet(lock: &GovernanceLock) -> Result<()> {
    let one = UserQuery {
        limit: 1,
        ..UserQuery::default()
    };
    if lock.users.list(&one).await?.total == 0 {
        return Ok(());
    }
    Err(Error::conflict(said(msg!("kernel-first-run-taken"))))
}

/// Refuse whoever is not the operator: nobody else sets a site up.
fn operators_own(actor: &Actor) -> Result<()> {
    require_step_up(actor)?;
    if actor.is_operator() {
        return Ok(());
    }
    Err(Error::access_denied(said(no_authority())))
}

fn ended() -> Error {
    Error::conflict(said(msg!("kernel-first-run-ended")))
}

/// Claim the site for the setup `run`: refused once there is an account, when another setup has
/// claimed it, or when one has ended there. Claiming it again changes nothing.
pub async fn begin(ctx: &AppContext, actor: &Actor, run: &str) -> Result<()> {
    operators_own(actor)?;
    let lock = ctx.governance.lock().await?;
    nobody_yet(&lock).await?;
    let entries = entries(ctx, &lock)?;
    match stored(&entries).await? {
        Some(setup) if setup.done_at.is_some() => return Err(ended()),
        Some(setup) if setup.run == run => return lock.release().await,
        Some(_) => return Err(Error::conflict(said(msg!("kernel-first-run-another")))),
        None => {}
    }
    let setup = Setup {
        run: run.to_owned(),
        done_at: None,
    };
    let value = serde_json::to_value(&setup).map_err(Error::internal)?;
    entries.set(KEY, &value).await?;
    drop(entries);
    lock.record(
        actor,
        actions::SITE_SETUP,
        Target::of("site", "setup"),
        json!({ "phase": "begun" }),
    )
    .await?;
    lock.release().await
}

/// Make the first administrator of the site the setup `run` has claimed: the account, its role,
/// the end of the setup and their audit records in one transaction. Refused once there is an
/// account or the setup has ended.
pub async fn create_administrator(
    ctx: &AppContext,
    actor: &Actor,
    run: &str,
    change: UserChange,
) -> Result<User> {
    operators_own(actor)?;
    let change = UserChange {
        status: UserStatus::Active,
        roles: vec![corlith_auth::ADMINISTRATOR_ROLE.to_owned()],
        ..change
    };
    let prepared = match &change.password {
        Some(password) => {
            prepare_password(ctx, actor, password, &change.username, &change.email).await
        }
        None => None,
    };
    let lock = ctx.governance.lock().await?;
    nobody_yet(&lock).await?;
    let entries = entries(ctx, &lock)?;
    match stored(&entries).await? {
        Some(setup) if setup.done_at.is_some() => return Err(ended()),
        Some(setup) if setup.run == run => {}
        _ => return Err(Error::conflict(said(msg!("kernel-first-run-another")))),
    }
    let user = create_user_locked(&lock, actor, change, prepared).await?;
    let setup = Setup {
        run: run.to_owned(),
        done_at: Some(ctx.clock.now()),
    };
    let value = serde_json::to_value(&setup).map_err(Error::internal)?;
    entries.set(KEY, &value).await?;
    drop(entries);
    lock.record(
        actor,
        actions::SITE_SETUP,
        Target::of("site", "setup"),
        json!({ "phase": "completed" }),
    )
    .await?;
    lock.release().await?;
    Ok(user)
}

/// When the site was set up with `corlith setup`; `None` for a site made otherwise.
pub async fn set_up_at(ctx: &AppContext) -> Result<Option<DateTime<Utc>>> {
    let entries = ctx.kv.namespace(Identifier::new(NAMESPACE)?);
    Ok(stored(&entries).await?.and_then(|setup| setup.done_at))
}

/// Whether the setup `run` has claimed the site of `kv` and not ended.
pub async fn is_claimed_by(kv: &corlith_entity::KvStore, run: &str) -> Result<bool> {
    let entries = kv.namespace(Identifier::new(NAMESPACE)?);
    Ok(stored(&entries)
        .await?
        .is_some_and(|setup| setup.run == run && setup.done_at.is_none()))
}
