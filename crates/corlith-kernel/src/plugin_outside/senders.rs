//! Senders beside the site's own: addresses an administrator added to the mail settings and
//! whoever reads their mail proved, through a link sent there. A package may name one as the
//! `sender` of a message and is given the list (`mail-senders`).
//!
//! * **Who proves it.** Only a `POST` of the page behind the link does: programs that open every
//!   link of a message must not. The page looks the same whatever the token is, the table holds
//!   the token's digest, and it works once, within [`WAITS`]. An address never proved is
//!   forgotten after that.
//! * **Exactly that address.** `sales+x@…` is not `sales@…`: another reader may stand behind it.
//! * **What it does not prove** is that other servers take mail in that name from this one: that
//!   is for the mail records of its domain, and no server says when it refused.
//! * An address may be a person's: it is in their export and goes with their erasure
//!   ([`crate::plugin_personal`]). The mail sent from it is its readers'.

use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Result, msg};
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Order, Query};
use corlith_db::{Timestamp, Tx};
use corlith_mail::{Email, Mailbox};
use corlith_plugin::services::Mail;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, MAIL_SENDER_CONFIRM, Target};
use crate::plugin_mail::{new_token, page, render, say, token_digest};
use crate::plugin_services::PLUGIN_SERVICES_MODULE;

/// Where the host answers for the links (`-` is no plugin's id).
pub(crate) const CONFIRM: &str = "/plugins/-/sender/";
/// Days a link works.
const DAYS: i64 = 3;
const WAITS: TimeDelta = TimeDelta::days(DAYS);
/// Addresses a site has at most, proved or not.
const MOST: i64 = 50;
const LOCK_WAIT: Duration = Duration::from_secs(10);

const SENDERS: &str = "mail_senders";

const TABLE: Table = Table::new(SENDERS)
    .columns(&[
        Column::new("id", Type::Uuid),
        // In lower case.
        Column::new("address", Type::Text { max: Some(320) }),
        // The digest of its link's token, while it is not proved.
        Column::new("token", Type::Text { max: Some(64) }).nullable(),
        Column::new("added_at", Type::Timestamp),
        Column::new("confirmed_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0013_senders",
    &[
        Step::CreateTable(TABLE),
        Step::CreateIndex(Index::new("mail_senders_address_idx", SENDERS, &["address"]).unique()),
    ],
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sender {
    pub address: String,
    pub added_at: DateTime<Utc>,
    /// `None` until its reader opened the link and said yes.
    pub confirmed_at: Option<DateTime<Utc>>,
}

fn invalid(message: corlith_core::Message) -> Error {
    Error::invalid("sender", message)
}

/// `address` as the list has it. A name is no part of it.
pub fn listed(address: &str) -> Result<Mailbox> {
    let mailbox =
        Mailbox::parse(address).map_err(|_| invalid(msg!("kernel-mail-sender-invalid")))?;
    Mailbox::new(None, &mailbox.folded())
}

/// Every address, proved or waiting.
pub async fn list(ctx: &AppContext) -> Result<Vec<Sender>> {
    let rows: Vec<(String, Timestamp, Option<Timestamp>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["address", "added_at", "confirmed_at"])
                .from(SENDERS)
                .order_by("address", Order::Asc)
                .to_owned(),
        )
        .await?;
    let sender = |(address, added, confirmed): (String, Timestamp, Option<Timestamp>)| Sender {
        address,
        added_at: added.as_datetime(),
        confirmed_at: confirmed.map(|at| at.as_datetime()),
    };
    Ok(rows.into_iter().map(sender).collect())
}

/// What a package may name as its sender: the site's own address first.
pub(crate) async fn usable(ctx: &AppContext) -> Result<Vec<String>> {
    let own = ctx.mail.mailer().config().from.folded();
    let others = list(ctx).await?.into_iter();
    let proved = others
        .filter(|sender| sender.confirmed_at.is_some() && sender.address != own)
        .map(|sender| sender.address);
    Ok(std::iter::once(own.clone()).chain(proved).collect())
}

/// Whom a message of a package that names `sender` is from; `None` when it may not.
pub(crate) async fn named(ctx: &AppContext, sender: &str) -> Result<Option<Mailbox>> {
    let own = &ctx.mail.mailer().config().from;
    let wanted = Mailbox::parse(sender)?.folded();
    if wanted == own.folded() {
        return Ok(Some(own.clone()));
    }
    if !usable(ctx).await?.contains(&wanted) {
        return Ok(None);
    }
    // The site's name, not one of the package's choice.
    Mailbox::new(own.name(), &wanted).map(Some)
}

async fn count(tx: &mut Tx) -> Result<i64> {
    let (count,): (i64,) = tx
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from(SENDERS)
                .to_owned(),
        )
        .await?;
    Ok(count)
}

/// Add `address` and send it the link; again for one that waits, whose earlier link ends. Who may
/// is decided by [`crate::governance::run_mail_action`].
pub async fn add(ctx: &AppContext, address: &str) -> Result<()> {
    let to = listed(address)?;
    let mailer = ctx.mail.mailer();
    if to.folded() == mailer.config().from.folded() {
        return Err(invalid(msg!("kernel-mail-sender-own")));
    }
    if mailer.is_suppressed(to.address()).await? {
        return Err(invalid(msg!("kernel-mail-sender-suppressed")));
    }
    let base = ctx.settings.app.base_url.trim_end_matches('/').to_owned();
    let token = new_token();
    let site = ctx.site_shown().await?.name;
    let mail = Mail::new(
        to.address(),
        say(msg!("kernel-mail-sender-subject", site = site.as_str())),
    )
    .text(say(msg!(
        "kernel-mail-sender-text",
        site = site.as_str(),
        address = to.address(),
        days = DAYS
    )))
    .button(
        say(msg!("kernel-mail-sender-button")),
        format!("{base}{CONFIRM}{token}"),
    );
    let made = render(&mail, &base, None)?;
    let mut email = Email::builder(mailer.config().from.clone())
        .to(to.clone())
        .subject(made.subject)
        .text(made.text)
        .sensitive();
    if let Some(html) = made.html {
        email = email.html(html);
    }
    let email = email.build()?;
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            let known: Option<(Option<Timestamp>,)> = tx
                .fetch_optional(
                    &Query::select()
                        .column("confirmed_at")
                        .from(SENDERS)
                        .and_where(Expr::col("address").eq(to.address()))
                        .to_owned(),
                )
                .await?;
            match known {
                Some((Some(_),)) => return Err(invalid(msg!("kernel-mail-sender-known"))),
                None if count(&mut tx).await? >= MOST => {
                    return Err(invalid(msg!("kernel-mail-sender-most", most = MOST)));
                }
                _ => {}
            }
            tx.execute(
                &Query::insert()
                    .into_table(SENDERS)
                    .columns(["id", "address", "token", "added_at"])
                    .values([
                        Uuid::now_v7().into(),
                        to.address().into(),
                        token_digest(&token).into(),
                        Timestamp::saturating(ctx.clock.now()).into(),
                    ])
                    .map_err(Error::internal)?
                    .on_conflict(corlith_db::upsert(&["address"], &["token", "added_at"]))
                    .to_owned(),
            )
            .await?;
            mailer.send_in(&mut tx, email.clone()).await?;
            tx.commit().await?;
            Ok(())
        })
        .await?;
    ctx.jobs.jobs().wake();
    Ok(())
}

/// Take `address` off the list, or its waiting link back. Whether it was there.
pub async fn remove(ctx: &AppContext, address: &str) -> Result<bool> {
    let query = Query::delete()
        .from_table(SENDERS)
        .and_where(Expr::col("address").eq(listed(address)?.address()))
        .to_owned();
    Ok(ctx.db.execute(&query).await? > 0)
}

/// Accept the address the link with `token` was sent to. Whether there was one waiting.
pub async fn confirm(ctx: &AppContext, token: &str) -> Result<bool> {
    let now = ctx.clock.now();
    let digest = token_digest(token);
    let waiting = || {
        Expr::col("token")
            .eq(digest.as_str())
            .and(Expr::col("confirmed_at").is_null())
            .and(Expr::col("added_at").gt(Timestamp::saturating(now - WAITS)))
    };
    let found: Option<(String,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("address")
                .from(SENDERS)
                .and_where(waiting())
                .to_owned(),
        )
        .await?;
    let Some((address,)) = found else {
        return Ok(false);
    };
    let proved = Query::update()
        .table(SENDERS)
        .value("confirmed_at", Timestamp::saturating(now))
        .value("token", Option::<String>::None)
        .and_where(waiting())
        .to_owned();
    // By whoever holds the link, whom the site does not know. Recorded with the change, or not
    // changed.
    let lock = ctx.governance.lock().await?;
    if lock.db().execute(&proved).await? == 0 {
        return Ok(false);
    }
    lock.record(
        &Actor::system(),
        MAIL_SENDER_CONFIRM,
        Target::mail(&address),
        json!({ "by": "link" }),
    )
    .await?;
    lock.release().await?;
    Ok(true)
}

/// Forget the addresses nobody proved in time. How many went.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    let end = Timestamp::saturating(ctx.clock.now() - WAITS);
    ctx.db
        .execute(
            &Query::delete()
                .from_table(SENDERS)
                .and_where(Expr::col("confirmed_at").is_null())
                .and_where(Expr::col("added_at").lte(end))
                .to_owned(),
        )
        .await
}

/// The links, outside the session and the CSRF check: the token is what allows it, and all it
/// allows is this.
pub(crate) fn router(ctx: AppContext) -> Router {
    Router::new()
        .route(&format!("{CONFIRM}{{token}}"), get(ask).post(accept))
        .with_state(ctx)
}

async fn ask() -> Response {
    page(
        StatusCode::OK,
        &say(msg!("kernel-mail-sender-question")),
        Some(&say(msg!("kernel-mail-sender-button"))),
    )
}

async fn accept(State(ctx): State<AppContext>, Path(token): Path<String>) -> Response {
    let (status, sentence) = match confirm(&ctx, &token).await {
        Ok(true) => (StatusCode::OK, msg!("kernel-mail-sender-done")),
        Ok(false) => (StatusCode::NOT_FOUND, msg!("kernel-mail-sender-over")),
        Err(error) => {
            tracing::warn!(%error, "a sender could not be confirmed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                msg!("kernel-mail-sender-failed"),
            )
        }
    };
    page(status, &say(sentence), None)
}
