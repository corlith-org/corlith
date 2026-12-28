//! Confirming the address of an account that is there already: the one it has, when that is not
//! confirmed (an administrator changed it), or a new one, which takes the old one's place only
//! when the link sent to it is used.
//!
//! * **The ask** ([`UserService::start_address_confirmation`]) runs in a request job like the
//!   other self-service requests. It writes the same whatever the address is: a token, and with
//!   it the address that waits. One that belongs to another account gets a token too, which is
//!   thrown away unsent; its owner is told instead ([`AccountNotice::AddressInUse`]). So neither
//!   the answer nor what the account's own page shows tells whether an address has an account.
//! * **The link** is bound to the account, to the very address and to the credential epoch, and
//!   is used up by a request signed in as that account ([`UserService::confirm_address`]): with a
//!   mistyped address, whoever reads that mailbox gains nothing by it.
//! * **Limits** (eighty-second review BW1). A request for the address the account has counts against
//!   that account alone: nobody else's requests, for this address or any other, use it up. One to
//!   change to another address counts three times: by the account and the address, by the account,
//!   and by the address whoever asks. The last bounds what one inbox gets, the notices to an owner
//!   too. It is no limit of the owner's own, for that would be one more thing that differs between
//!   an address with an account and one without.
//! * **Somebody who changes to a new address** can still be kept waiting, by several accounts
//!   together that know the address and use up its limit: one alone cannot. That is on purpose.
//!   Whoever reads the address has asked for nothing, so the limit protects them first; until the
//!   link is used nothing tells the site which of the accounts is theirs. The old address stays in
//!   force meanwhile, and the audit log names the accounts that asked (`user.address_link`).
//! * **An ask that waits** because its message could not be delivered is run again as every request
//!   is (see `account.rs`). It ends when the account changed, and when the link it left is not the
//!   one the account waits for any more: another address was asked for since, or somebody had the
//!   one that waited erased.
//! * **Who comes first.** An address is nobody's until a link to it is used. Of two accounts that
//!   ask for one, the first to use its link has it, and the other's link then says what every
//!   unusable link says. An unconfirmed sign-up holds no address against somebody who proved it:
//!   it is deleted.

use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Timestamp, Tx};
use uuid::Uuid;

use crate::account::{
    Bound, RequestEffect, RequestOutcome, Requested, Standing, consume, deliver, expiry,
    found_token, invalid_token, token_throttled,
};
use crate::db::is_unique;
use crate::notify::AccountNotice;
use crate::throttle::{self, Limit};
use crate::token::TokenPurpose;
use crate::user::{
    User, UserService, UserStatus, end_credentials, fetch_user, fold, same_address, validate_email,
};

/// What an account asks for ([`UserService::start_address_confirmation`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressAsk {
    pub account: Uuid,
    /// The account's credential epoch when it asked: with another one now, nothing is sent.
    pub credential_epoch: i64,
    /// The address to confirm: the account's own, or the one to change to.
    pub address: String,
}

/// An address that waits for its link to be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitedAddress {
    pub address: String,
    pub expires_at: DateTime<Utc>,
}

/// What a used link did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressConfirmed {
    /// The account as it was, and whether its address was confirmed then.
    pub before: User,
    pub was_confirmed: bool,
    /// The account as it is.
    pub user: User,
    /// Whether it is another address than before ([`same_address`]). The account's sessions, API
    /// tokens and links ended with the old one.
    pub changed: bool,
    /// The unconfirmed sign-up that had the address, and is deleted.
    pub ended_sign_up: Option<Uuid>,
}

/// A link that can be used, as found by [`usable`].
struct Usable {
    token_id: Uuid,
    address: String,
    account: User,
    was_confirmed: bool,
}

impl UserService {
    /// Send a link that confirms `ask.address` for its account (raw: the authority gate runs it),
    /// good for [`SelfServiceConfig::verification_ttl`](crate::SelfServiceConfig::verification_ttl)
    /// and replacing any earlier one. Nothing happens for an account that is not active, or whose
    /// credentials changed since it asked. How often it is done is limited (see the module
    /// documentation). With `earlier`, the request was counted already and is run again.
    pub async fn start_address_confirmation(
        &self,
        gate: &crate::Authorized,
        ask: AddressAsk,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        gate.admitted_by(self.mint.as_ref())?;
        let notifier = self.notifier()?;
        let address = ask.address.trim();
        validate_email(address).into_result()?;
        let gone = || match earlier {
            Some(_) => Requested::ended(),
            None => Requested::nothing(RequestOutcome::Accepted),
        };
        let account = match self.get(ask.account).await {
            Ok(account) => account,
            Err(Error::NotFound(_)) => return Ok(gone()),
            Err(error) => return Err(error),
        };
        if !account.is_active() || self.credential_epoch(account.id).await? != ask.credential_epoch
        {
            return Ok(gone());
        }
        let now = Utc::now();
        if earlier.is_some() {
            if !self.waits_for(account.id, address).await? {
                return Ok(gone());
            }
        } else {
            let limits = self.address_limits(&account, address);
            if let Some(retry_after) = throttle::admit_under_all(&self.db, &limits, now).await? {
                tracing::warn!(account = %account.id, "a request to confirm an address was throttled");
                return Ok(Requested::nothing(RequestOutcome::Throttled {
                    retry_after,
                }));
            }
        }
        let owner: Option<(Uuid, String, String)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["id", "email", "status"])
                    .from("users")
                    .and_where(Expr::col("email_folded").eq(fold(address)))
                    .and_where(Expr::col("id").ne(account.id))
                    .to_owned(),
            )
            .await?;
        let expires_at = expiry(now, self.self_service.verification_ttl);
        let bound = Bound {
            address,
            credential_epoch: ask.credential_epoch,
        };
        // Also when the address is another account's: the page of whoever asks shows the same.
        let token = self
            .issue_token(
                account.id,
                TokenPurpose::ConfirmAddress,
                now,
                expires_at,
                Some(bound),
            )
            .await?;
        let notice = match owner {
            Some((user_id, email, status)) if status != UserStatus::Pending.as_str() => {
                AccountNotice::AddressInUse { user_id, email }
            }
            _ => AccountNotice::ConfirmAddress {
                user_id: account.id,
                email: address.to_owned(),
                token,
                expires_at,
            },
        };
        deliver(notifier.as_ref(), notice).await;
        Ok(Requested {
            outcome: RequestOutcome::Accepted,
            effect: RequestEffect::LinkIssued {
                user_id: account.id,
                purpose: TokenPurpose::ConfirmAddress,
            },
            pruned: 0,
            standing: Some(Standing {
                account: account.id,
                credential_epoch: ask.credential_epoch,
            }),
        })
    }

    /// Whether a request of an account for `address` that was counted as `earlier` would be carried
    /// out if it were run again ([`start_address_confirmation`](Self::start_address_confirmation)):
    /// the account is active, its credentials are the same, and it asked for no other address since.
    /// A read.
    pub async fn address_stands(&self, address: &str, earlier: &Standing) -> Result<bool> {
        let account = match self.get(earlier.account).await {
            Ok(account) => account,
            Err(Error::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        Ok(account.is_active()
            && self.credential_epoch(account.id).await? == earlier.credential_epoch
            && self.waits_for(account.id, address.trim()).await?)
    }

    /// Whether `address` is the one account `id` has a link for, over or not.
    async fn waits_for(&self, id: Uuid, address: &str) -> Result<bool> {
        let found: Option<(Uuid,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("id")
                    .from("user_tokens")
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("purpose").eq(TokenPurpose::ConfirmAddress.as_str()))
                    .and_where(Expr::col("address_folded").eq(fold(address)))
                    .to_owned(),
            )
            .await?;
        Ok(found.is_some())
    }

    /// The limits a request of `account` for `address` counts against, and the keys it counts by.
    fn address_limits(&self, account: &User, address: &str) -> Vec<(Limit, String)> {
        let config = &self.self_service;
        let limit = |action, max| by_key(action, max, config.request_window);
        let each = config.max_requests_per_email;
        if same_address(address, &account.email) {
            return vec![(limit(throttle::OWN_ADDRESS, each), account.id.to_string())];
        }
        let folded = fold(address);
        vec![
            (
                limit(throttle::ADDRESS, each),
                format!("{}/{folded}", account.id),
            ),
            (
                limit(
                    throttle::ADDRESS_ASKER,
                    config.max_address_requests_per_account,
                ),
                account.id.to_string(),
            ),
            (
                limit(throttle::ADDRESS_ASKED, config.max_requests_for_address),
                // Of the mailbox: `ann+1@` and `ann+2@` are read by one person (BW9).
                corlith_core::mailbox_key(&folded),
            ),
        ]
    }

    /// Whether `account`, which is signed in, could use the link `token` now: asked before the
    /// gate's lock is taken. Its attempts are counted by the account alone
    /// ([`SelfServiceConfig::max_redemptions_per_ip`](crate::SelfServiceConfig::max_redemptions_per_ip)),
    /// not by its client: what others behind the same address try keeps it from nothing (BW1).
    pub async fn admit_address_confirmation(&self, account: Uuid, token: &str) -> Result<()> {
        let config = &self.self_service;
        let limit = by_key(
            throttle::ADDRESS_LINK,
            config.max_redemptions_per_ip,
            config.redemption_window,
        );
        let limits = [(limit, account.to_string())];
        if throttle::admit_under_all(&self.db, &limits, Utc::now())
            .await?
            .is_some()
        {
            tracing::warn!(%account, "attempts to use a link to an address throttled");
            return Err(Error::invalid("token", token_throttled()));
        }
        let mut tx = self.db.begin().await?;
        let found = usable(&mut tx, account, token).await;
        tx.rollback().await?;
        found.map(drop)
    }

    /// Use the link `token` up for `account`, which is signed in (raw: the authority gate runs
    /// it): its address is the one the link was sent to, and confirmed. Every link that cannot be
    /// used gives the same error, also one whose address is another account's by now.
    ///
    /// Another address than before ends what the old one stood for, as
    /// [`update`](Self::update) does; confirming the address the account has ends nothing.
    pub async fn confirm_address(
        &self,
        gate: &crate::Authorized,
        account: Uuid,
        token: &str,
    ) -> Result<AddressConfirmed> {
        gate.admitted_by(self.mint.as_ref())?;
        // A write transaction from the start, as in `verify_email`.
        let mut tx = self.db.begin_write().await?;
        let Usable {
            token_id,
            address,
            account: before,
            was_confirmed,
        } = usable(&mut tx, account, token).await?;
        consume(&mut tx, token_id).await?;
        let folded = fold(&address);
        let holder: Option<(Uuid,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("id")
                    .from("users")
                    .and_where(Expr::col("email_folded").eq(folded.as_str()))
                    .and_where(Expr::col("id").ne(before.id))
                    .to_owned(),
            )
            .await?;
        // Only an unconfirmed sign-up makes way. Any other holder stays, and the write below
        // finds the address taken.
        let mut ended_sign_up = None;
        if let Some((id,)) = holder {
            let ended = tx
                .execute(
                    &Query::delete()
                        .from_table("users")
                        .and_where(Expr::col("id").eq(id))
                        .and_where(Expr::col("status").eq(UserStatus::Pending.as_str()))
                        .to_owned(),
                )
                .await?;
            ended_sign_up = (ended > 0).then_some(id);
        }
        let now = Timestamp::now();
        let written = tx
            .execute(
                &Query::update()
                    .table("users")
                    .value("email", address.as_str())
                    .value("email_folded", folded)
                    .value("email_verified_at", now)
                    .value("updated_at", now)
                    .and_where(Expr::col("id").eq(before.id))
                    .to_owned(),
            )
            .await;
        match written {
            Ok(_) => {}
            // Another account has it, since the link was sent or since the look above.
            Err(error) if is_unique(&error, "users_email_key") => return Err(invalid_token()),
            Err(error) => return Err(error),
        }
        let changed = !same_address(&address, &before.email);
        if changed {
            end_credentials(&mut tx, before.id).await?;
        }
        let user = fetch_user(&mut tx, before.id).await?;
        tx.commit().await?;
        Ok(AddressConfirmed {
            before,
            was_confirmed,
            user,
            changed,
            ended_sign_up,
        })
    }

    /// The address that waits to be confirmed for account `id`, while its link can be used.
    pub async fn awaited_address(&self, id: Uuid) -> Result<Option<AwaitedAddress>> {
        let found: Option<(String, Timestamp)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["address", "expires_at"])
                    .from("user_tokens")
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("purpose").eq(TokenPurpose::ConfirmAddress.as_str()))
                    .and_where(Expr::col("expires_at").gt(Timestamp::now()))
                    .and_where(Expr::col("credential_epoch").eq(self.credential_epoch(id).await?))
                    .to_owned(),
            )
            .await?;
        Ok(found.map(awaited))
    }

    /// Every address kept because it waits to be confirmed, for one of `accounts` or equal to
    /// `address` whoever's account asked for it; over or not.
    pub async fn awaited_addresses_about(
        &self,
        accounts: &[Uuid],
        address: &str,
    ) -> Result<Vec<AwaitedAddress>> {
        let found: Vec<(String, Timestamp)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["address", "expires_at"])
                    .from("user_tokens")
                    .cond_where(about(accounts, address))
                    .order_by("id", corlith_db::sea_query::Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(found.into_iter().map(awaited).collect())
    }

    /// Delete what [`awaited_addresses_about`](Self::awaited_addresses_about) finds, and with it
    /// the links (raw: the authority gate runs it). How many there were.
    pub async fn forget_awaited_addresses(
        &self,
        gate: &crate::Authorized,
        accounts: &[Uuid],
        address: &str,
    ) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        self.db
            .execute(
                &Query::delete()
                    .from_table("user_tokens")
                    .cond_where(about(accounts, address))
                    .to_owned(),
            )
            .await
    }

    /// Delete the links whose time is over, and with them the addresses that waited (raw: the
    /// gate runs it on a schedule). How many there were.
    pub async fn prune_links(&self, gate: &crate::Authorized) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        self.db
            .execute(
                &Query::delete()
                    .from_table("user_tokens")
                    .and_where(Expr::col("expires_at").lte(Timestamp::now()))
                    .to_owned(),
            )
            .await
    }
}

/// A limit that counts by its key alone.
fn by_key(action: &'static str, max: i64, window: Duration) -> Limit {
    Limit {
        action,
        max_per_key: max,
        max_per_ip: i64::MAX,
        window,
    }
}

fn awaited((address, expires_at): (String, Timestamp)) -> AwaitedAddress {
    AwaitedAddress {
        address,
        expires_at: expires_at.as_datetime(),
    }
}

fn about(accounts: &[Uuid], address: &str) -> Expr {
    let theirs = Expr::col("user_id").is_in(accounts.iter().copied());
    Expr::col("purpose")
        .eq(TokenPurpose::ConfirmAddress.as_str())
        .and(theirs.or(Expr::col("address_folded").eq(fold(address))))
}

/// The link `token`, if `account` can use it now.
async fn usable(tx: &mut Tx, account: Uuid, token: &str) -> Result<Usable> {
    let found = found_token(tx, token, TokenPurpose::ConfirmAddress, Timestamp::now()).await?;
    let (epoch, confirmed_at): (i64, Option<Timestamp>) = tx
        .fetch_optional(
            &Query::select()
                .columns(["credential_epoch", "email_verified_at"])
                .from("users")
                .and_where(Expr::col("id").eq(found.user.id))
                .to_owned(),
        )
        .await?
        .ok_or_else(invalid_token)?;
    if found.user.id != account || !found.user.is_active() || found.credential_epoch != Some(epoch)
    {
        return Err(invalid_token());
    }
    Ok(Usable {
        token_id: found.id,
        address: found.address.ok_or_else(invalid_token)?,
        account: found.user,
        was_confirmed: confirmed_at.is_some(),
    })
}
