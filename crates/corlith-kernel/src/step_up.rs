//! Step-up re-authentication: a signed-in user re-enters their password before a
//! sensitive change (configuration import).
//!
//! It has a budget of its own, separate from the login throttle. Sharing the login's
//! budget would let any anonymous visitor who knows (or guesses) an administrator's
//! username lock that administrator out of step-up for the whole window by failing logins,
//! and would let failed step-ups count against the shared per-address login budget of
//! everyone behind the same address. Here failures are counted per signed-in user only
//! (only that user's own session can spend them): at most [`MAX_FAILURES`] within
//! [`WINDOW`], after which the password is not even checked until the oldest failure
//! expires. A success clears the count. Every check costs one password-hash computation
//! (a dummy one when the account has no usable hash), like a login.
//!
//! The count is kept in the database and each attempt is recorded before the count is
//! read (`corlith_auth::UserService::confirm_password`), so concurrent attempts on any
//! number of server instances are never admitted past the limit (third review T16: a
//! read-modify-write of one counter lost updates across instances).

use std::time::Duration;

use corlith_auth::Confirmation;
use corlith_core::{Message, Result, msg};
use uuid::Uuid;

use crate::context::AppContext;

/// Failed step-ups allowed per user within [`WINDOW`].
pub const MAX_FAILURES: usize = 5;
/// How long a failure counts.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);
/// How long a [`PasswordConfirmed`] proof is good for, on the kernel's clock: long enough for
/// the change the page asked the password for, too short to keep.
pub const PROOF_LIFETIME: Duration = Duration::from_secs(30);

/// Proof that account [`account`](Self::account)'s password was confirmed at a moment of the
/// kernel's clock (made by nothing but [`confirm_password`]; thirty-ninth review AF4): what
/// [`crate::governance::Actor::with_password`] takes — only for an actor of that account —, so
/// the gate can tell a page that took the password just now from a session that gave none
/// (thirty-eighth review AE5). Neither `Copy` nor `Clone`: one proof is given to one actor, and
/// the gate that accepts it uses it up ([`crate::governance::two_step::require_second_factor`]),
/// within [`PROOF_LIFETIME`] of its making. "One proof, one gate" means one gate *call*: a tool's
/// plan and its commit are two, so for a tool call the executor asks the gate once, before the
/// plan, and both halves are admitted by the witness of that one call — the plan without using
/// it, the commit using it up, within the proof's lifetime (forty-first review AH5). No caller
/// reaches that today (forty-second review AI5): the executor's decision asks the step-up of a
/// tool that changes authority first, and no front carries a proof.
#[derive(Debug, PartialEq, Eq)]
pub struct PasswordConfirmed {
    account: Uuid,
    /// When it was made, on the kernel's monotonic clock.
    at: Duration,
}

impl PasswordConfirmed {
    /// The account whose password was confirmed.
    pub fn account(&self) -> Uuid {
        self.account
    }

    /// Whether it is still good at `now` (a reading of the kernel's monotonic clock).
    pub(crate) fn fresh_at(&self, now: Duration) -> bool {
        now >= self.at && now - self.at <= PROOF_LIFETIME
    }
}

/// The outcome of [`confirm_password`].
#[derive(Debug, PartialEq, Eq)]
pub enum StepUp {
    /// The password is right: the proof of it.
    Confirmed(PasswordConfirmed),
    WrongPassword,
    /// Too many failures; try again after this long (at least a second).
    Throttled(Duration),
}

/// The message of a refused attempt: too many tries, again after `retry_after` (at least a
/// second).
pub fn throttled(retry_after: Duration) -> Message {
    msg!(
        "kernel-step-up-throttled",
        seconds = retry_after.as_secs().max(1)
    )
}

/// Check that `password` is the current password of active user `user`, under the step-up
/// budget (see the module documentation).
pub async fn confirm_password(ctx: &AppContext, user: Uuid, password: &str) -> Result<StepUp> {
    let max = i64::try_from(MAX_FAILURES).unwrap_or(i64::MAX);
    Ok(
        match ctx
            .users
            .confirm_password(user, password, max, WINDOW)
            .await?
        {
            Confirmation::Confirmed => StepUp::Confirmed(PasswordConfirmed {
                account: user,
                at: ctx.clock.monotonic(),
            }),
            Confirmation::WrongPassword => StepUp::WrongPassword,
            Confirmation::Throttled(retry_after) => StepUp::Throttled(retry_after),
        },
    )
}
