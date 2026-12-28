//! Where a signed-in person is signed in, and ending those sessions themselves: a browser they
//! left somewhere, or everywhere but where they are.
//!
//! Only for the person, in a session of their own ([`super::address::own`]): never for an agent or
//! an API token of theirs, and never for another account ([`super::accounts::end_sessions`] is the
//! administrators'). Ending one is a change of sign-in security like the others of that page: the
//! password and, with an authenticator, a code, an audit record, and a message to the owner, for
//! whoever holds a copied session would first of all end the owner's.

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result, msg};
use corlith_http::session::{self, Session};
use serde::Serialize;
use serde_json::json;

use super::credentials::Subject;
use super::two_step::{notify, own_account, step_up};
use super::{Actor, Target, actions, address};
use crate::context::AppContext;

/// The most session rows looked at for one page: an account has a handful, and the rows an earlier
/// version of Corlith left, which do not say whose they are, are gone within hours.
const MOST_ROWS: u64 = 1_000;

/// The session of the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Here {
    pub signed_in_at: Option<DateTime<Utc>>,
}

/// Another session of the same account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Elsewhere {
    /// The key it is stored under, which cannot be used as a session.
    pub key: String,
    pub signed_in_at: Option<DateTime<Utc>>,
    /// When it runs out unless it is used.
    pub expires_at: DateTime<Utc>,
}

/// Where an account is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnSessions {
    pub here: Here,
    pub others: Vec<Elsewhere>,
    /// Whether `others` are all of them.
    pub complete: bool,
}

/// The sessions of the account of `actor`, whose browser's session `session` is.
pub async fn list(ctx: &AppContext, session: &Session, actor: &Actor) -> Result<OwnSessions> {
    let user = address::own(ctx, actor).await?;
    let here = session::stored_key(session);
    let (found, complete) = if ctx.sessions_in_database {
        crate::principal::sessions_of(ctx, user.id, MOST_ROWS).await?
    } else {
        // There may be others, which cannot be named.
        (Vec::new(), false)
    };
    let others = found
        .into_iter()
        .filter(|found| Some(&found.key) != here.as_ref())
        .map(|found| Elsewhere {
            key: found.key,
            signed_in_at: found.signed_in_at,
            expires_at: found.expires_at,
        })
        .collect();
    Ok(OwnSessions {
        here: Here {
            signed_in_at: session::signed_in_at(session).await?,
        },
        others,
        complete,
    })
}

/// End another session of `actor`'s account, the one stored under `key`, or with `None` every
/// one but `session`, this browser's: the account's credential epoch then moves on, so its API
/// tokens end too, and this browser is signed in anew. The links to previews that were made in a
/// session end with it ([`crate::editorial::share`]). The step-up is `password` and, with an
/// authenticator, `otp`. Audited `user.sessions.end`, and the owner is told.
pub async fn end(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    key: Option<&str>,
    password: &str,
    otp: Option<&str>,
) -> Result<()> {
    let user = address::own(ctx, actor).await?.id;
    step_up(ctx, actor, Some(password), otp).await?;
    let lock = ctx.governance.lock().await?;
    let account = own_account(&lock, actor).await?;
    let mut target = Target::user(&account);
    match key {
        Some(key) => {
            // This browser's is ended by signing out.
            let elsewhere =
                ctx.sessions_in_database && session::stored_key(session).as_deref() != Some(key);
            if !elsewhere || !session::end_stored(&lock.db(), user, key).await? {
                return Err(Error::invalid("session", msg!("kernel-own-session-gone")));
            }
            target = target.about([Subject::Session(key.to_owned())]);
        }
        None => {
            lock.users.end_sessions(&lock.witness(), user).await?;
        }
    }
    lock.record(
        actor,
        actions::USER_SESSIONS_END,
        target,
        json!({ "sessions": if key.is_some() { "one" } else { "all" } }),
    )
    .await?;
    lock.release().await?;
    let change = if key.is_some() {
        msg!("kernel-two-step-change-session-ended")
    } else {
        msg!("kernel-two-step-change-sessions-ended")
    };
    notify(ctx, actor, user, change).await;
    if key.is_none() {
        crate::two_step::stay_signed_in(ctx, session, user).await?;
    }
    Ok(())
}
