//! An account's own address, confirmed and changed by the account itself (`/account/address`).
//!
//! * **Only for oneself, by a person in a session** ([`own`]): never an agent, an API token or
//!   the command line. Changing somebody else's address stays [`super::update_user`]: at once,
//!   unconfirmed; the person then confirms it here.
//! * **Asking** ([`ask_to_confirm`], [`ask_to_change`]) only queues a request, whoever has the
//!   address; the mail worker's job ([`start`]) finds that out. Changing asks for the step-up,
//!   password and code, in the same request.
//! * **Using the link** ([`confirm`]) needs the session of the account that asked: the message
//!   may have gone to a stranger, who must not come into the account by it nor change its
//!   address to theirs. The step-up was at the asking, and the link ends with the credentials it
//!   was given by. The old address stays in force until then and is told afterwards.

use corlith_auth::{
    AddressAsk, AddressConfirmed, AwaitedAddress, RequestOutcome, Requested, Standing, User,
};
use corlith_core::{Error, Result, msg};
use corlith_http::session::Session;
use serde_json::json;

use super::two_step::{own_account, step_up};
use super::{Actor, Bearer, Governance, Target, actions, no_authority, record_request, said};
use crate::context::AppContext;

/// The account `actor` is, for its own address and sign-in security: a person in a session of
/// their own, never an agent or a token.
pub async fn own(ctx: &AppContext, actor: &Actor) -> Result<User> {
    let own = actor
        .user_id()
        .filter(|id| actor.is_unnarrowed_self(*id) && actor.origin().bearer == Bearer::Session);
    let Some(id) = own else {
        return Err(Error::access_denied(said(no_authority())));
    };
    let user = ctx.users.get(id).await?;
    if !user.is_active() {
        return Err(Error::access_denied(said(no_authority())));
    }
    Ok(user)
}

/// The address that waits to be confirmed for the account of `actor`: for the person, like the
/// rest. An agent or a token is refused, for what somebody is about to use is not its business.
pub async fn awaited(ctx: &AppContext, actor: &Actor) -> Result<Option<AwaitedAddress>> {
    let user = own(ctx, actor).await?;
    ctx.users.awaited_address(user.id).await
}

/// Store whether the account of `actor` wants update emails. To want them, its address must be
/// confirmed: nobody asks for mail to an address that may be a stranger's (eighty-third review BX3).
pub async fn choose_updates(ctx: &AppContext, actor: &Actor, wanted: bool) -> Result<()> {
    let user = own(ctx, actor).await?;
    if wanted && ctx.users.email_verified_at(user.id).await?.is_none() {
        return Err(Error::invalid(
            "updates_opt_in",
            msg!("kernel-address-unconfirmed-updates"),
        ));
    }
    ctx.users.choose_updates(user.id, wanted).await
}

/// Send a link to the address the account of `actor` has, which is not confirmed. No step-up:
/// the address is the one that is there.
pub async fn ask_to_confirm(ctx: &AppContext, actor: &Actor) -> Result<RequestOutcome> {
    let user = own(ctx, actor).await?;
    if ctx.users.email_verified_at(user.id).await?.is_some() {
        return Err(Error::invalid(
            "address",
            msg!("kernel-address-already-confirmed"),
        ));
    }
    let epoch = ctx.users.credential_epoch(user.id).await?;
    ctx.mail.request_address(&user, epoch, &user.email).await
}

/// Send a link to `address`, which becomes the address of `actor`'s account when the link is
/// used and not before. Its step-up is `password` and, with an authenticator, `otp`. The answer
/// is the same whether or not another account has the address.
pub async fn ask_to_change(
    ctx: &AppContext,
    actor: &Actor,
    address: &str,
    password: &str,
    otp: Option<&str>,
) -> Result<RequestOutcome> {
    let user = own(ctx, actor).await?;
    let address = address.trim();
    // As a sign-up's, for anybody chooses it here. A mistyped one costs no attempt at the password.
    corlith_auth::validate_sign_up_email(address).into_result()?;
    if address == user.email && ctx.users.email_verified_at(user.id).await?.is_some() {
        return Err(Error::invalid(
            "email",
            msg!("kernel-address-already-yours"),
        ));
    }
    let epoch = ctx.users.credential_epoch(user.id).await?;
    step_up(ctx, actor, Some(password), otp).await?;
    ctx.mail.request_address(&user, epoch, address).await
}

/// Issue the link of a queued request, from the mail worker's job: audited as
/// `user.address_link`, without the address. `earlier` as in [`super::start_registration`].
pub(crate) async fn start(
    governance: &Governance,
    ask: AddressAsk,
    earlier: Option<&Standing>,
) -> Result<Requested> {
    let lock = governance.lock().await?;
    let requested = lock
        .users
        .start_address_confirmation(&lock.witness(), ask, earlier)
        .await?;
    record_request(governance, &lock, &requested, earlier).await?;
    lock.release().await?;
    Ok(requested)
}

/// Use the link `token` up for `actor`, whose browser's session `session` is. Audited as
/// `user.address`. With another address than before every other session of the account ends, and
/// its API tokens and mailed links and codes do; this browser stays signed in, and the old
/// address is told if it was confirmed.
pub async fn confirm(
    ctx: &AppContext,
    session: &Session,
    actor: &Actor,
    token: &str,
) -> Result<AddressConfirmed> {
    let account = own(ctx, actor).await?.id;
    // As `reset_password`: the budgets and a link that cannot be used come before the lock.
    ctx.users.admit_address_confirmation(account, token).await?;
    let lock = ctx.governance.lock().await?;
    // Nothing changes if this is left out, and no test can show that it is there: `own` asked the
    // same a moment ago, and under this lock the link is refused to an account that is not active
    // or whose credentials moved since. It stays because every write decides under the lock.
    own_account(&lock, actor).await?;
    let done = lock
        .users
        .confirm_address(&lock.witness(), account, token)
        .await?;
    if done.changed {
        lock.users
            .void_enrolment_codes(&lock.witness(), account)
            .await?;
    }
    lock.record(
        actor,
        actions::USER_ADDRESS,
        Target::user(&done.user),
        json!({
            "before": { "email": done.before.email, "confirmed": done.was_confirmed },
            "after": { "email": done.user.email, "confirmed": true },
            "ended_sign_up": done.ended_sign_up,
        }),
    )
    .await?;
    lock.release().await?;
    if done.changed {
        if done.was_confirmed {
            ctx.mail.address_changed(&done.before).await;
        }
        crate::two_step::stay_signed_in(ctx, session, account).await?;
    }
    Ok(done)
}

/// Delete the addresses that wait to be confirmed for `accounts`, or are `address`, for the
/// erasure of personal data (which records it).
pub(crate) async fn forget(
    ctx: &AppContext,
    accounts: &[uuid::Uuid],
    address: &str,
) -> Result<u64> {
    let lock = ctx.governance.lock().await?;
    let gone = lock
        .users
        .forget_awaited_addresses(&lock.witness(), accounts, address)
        .await?;
    if gone > 0 {
        lock.release().await?;
    }
    Ok(gone)
}
