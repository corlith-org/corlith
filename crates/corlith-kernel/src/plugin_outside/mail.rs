//! `mail-deliver`: a message to an address, an account or everyone with a role, with files, and
//! the event `mail.result`.
//!
//! What a package can learn of the readers is nothing. An account that is blocked, gone or has
//! no confirmed address, and a role nobody has, are answered like any other: with an id, and
//! `sent` once the queue is done. A message to a role counts once against the package's hourly
//! quota, so the quota does not tell how many got it; each reader gets a message of their own.
//! `failed` is only ever said of a message to one address or account.
//!
//! The queue, the suppression list and the site's limits per reader are the mailer's
//! ([`crate::plugin_mail`]).

use chrono::TimeDelta;
use corlith_auth::UserStatus;
use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Index, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::{Db, Timestamp, Tx};
use corlith_mail::{Attachment as File, Mailbox};
use corlith_plugin::ServiceResult;
use corlith_plugin::outside::{
    Attachment, Delivery, MAX_ATTACHED_BYTES, MailOutcome, MailResult, Recipient,
};
use corlith_plugin::services::ServiceError;
use serde_json::json;
use uuid::Uuid;

use crate::context::AppContext;
use crate::host::Site;
use crate::jobs::JobState;
use crate::plugin_mail::Extras;

pub(crate) const MESSAGES: &str = "plugin_deliveries";
/// The event, for the package whose message it was.
const RESULT: &str = "mail.result";
/// People one message to a role reaches at most.
const MAX_READERS: u64 = 1_000;
/// Messages looked at in one run.
const BATCH: u64 = 200;
/// A message with no end by then is forgotten.
const KEPT: TimeDelta = TimeDelta::days(7);

/// The queued messages of `mail-deliver`: never whom they went to. One row per reader; a delivery
/// with no reader has one without a job. A row stays until its job has left the queue, so that
/// whose message it is stays known to [`crate::plugin_personal`].
pub(crate) const TABLE: Table = Table::new(MESSAGES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("delivery", Type::Uuid),
        Column::new("job", Type::Uuid).nullable(),
        // Whether its failure may be told: not of one reader among a role's.
        Column::new("single", Type::Bool),
        // Whether the package has heard of its end.
        Column::new("told", Type::Bool),
        Column::new("queued_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

pub(crate) const BY_DELIVERY: Index = Index::new("plugin_deliveries_idx", MESSAGES, &["delivery"]);

/// Note in the transaction that queues them what the messages of `delivery` are. `jobs`: one per
/// reader.
pub(crate) async fn note(
    tx: &mut Tx,
    plugin: &Identifier,
    delivery: Uuid,
    jobs: &[Uuid],
    single: bool,
    at: Timestamp,
) -> Result<()> {
    let mut rows: Vec<Option<Uuid>> = jobs.iter().copied().map(Some).collect();
    if rows.is_empty() {
        rows.push(None);
    }
    for job in rows {
        tx.execute(
            &Query::insert()
                .into_table(MESSAGES)
                .columns([
                    "id",
                    "plugin",
                    "delivery",
                    "job",
                    "single",
                    "told",
                    "queued_at",
                ])
                .values([
                    Uuid::now_v7().into(),
                    plugin.as_str().into(),
                    delivery.into(),
                    job.into(),
                    single.into(),
                    false.into(),
                    at.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    }
    Ok(())
}

/// The confirmed address of account `id`, if it is in use.
async fn address_of(ctx: &AppContext, id: Uuid) -> Result<Option<Mailbox>> {
    let user = match ctx.users.get(id).await {
        Ok(user) => user,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let confirmed = ctx.users.email_verified_at(id).await?.is_some();
    if user.status != UserStatus::Active || !confirmed {
        return Ok(None);
    }
    Ok(Mailbox::parse(&user.email).ok())
}

async fn readers(ctx: &AppContext, recipient: &Recipient) -> ServiceResult<Vec<Mailbox>> {
    let accounts: Vec<Uuid> = match recipient {
        Recipient::Address { address } => return Ok(vec![Mailbox::parse(address)?]),
        Recipient::Account { id } => Uuid::parse_str(id).ok().into_iter().collect(),
        Recipient::Role { name } => {
            let rows: Vec<(Uuid,)> = ctx
                .db
                .fetch_all(
                    &Query::select()
                        .column("user_id")
                        .from("user_roles")
                        .and_where(Expr::col("role").eq(name.as_str()))
                        .order_by("user_id", Order::Asc)
                        .limit(MAX_READERS + 1)
                        .to_owned(),
                )
                .await?;
            if rows.len() as u64 > MAX_READERS {
                // Said to the site; to the package it is a message like any other.
                tracing::warn!(role = %name, "a package's message reaches the first {MAX_READERS} people of a role only");
            }
            let first = usize::try_from(MAX_READERS).unwrap_or(usize::MAX);
            rows.into_iter().take(first).map(|(id,)| id).collect()
        }
    };
    let mut readers = Vec::with_capacity(accounts.len());
    for account in accounts {
        readers.extend(address_of(ctx, account).await?);
    }
    Ok(readers)
}

async fn files(
    ctx: &AppContext,
    site: &Site,
    plugin: &Identifier,
    attachments: &[Attachment],
) -> ServiceResult<Vec<File>> {
    let mut left = usize::try_from(MAX_ATTACHED_BYTES).unwrap_or(usize::MAX);
    let mut files = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let too_large = || ServiceError::too_large("the files together are over 5 MiB");
        let (name, content_type, data) = match attachment {
            Attachment::Media { id, name } => {
                let file =
                    crate::plugin_media::seen(ctx, plugin, id, corlith_plugin::MediaReach::Seen)
                        .await?
                        .ok_or_else(|| ServiceError::not_found("no such file"))?;
                let media = &ctx.media.media().service;
                let source = media.storage_of(&file)?.get(&file.storage_key, None);
                let data = super::read(source.await?, left).await;
                (name, file.mime, data.map_err(|_| too_large())?)
            }
            Attachment::Upload { id, name } => {
                let uploads = crate::plugin_visitors::service(site.clone());
                let info = uploads.upload_info(plugin, id).await?;
                let mut data = Vec::new();
                loop {
                    let at = data.len() as u64;
                    let part = corlith_plugin::visitors::MAX_UPLOAD_PART;

                    let more = uploads.upload_read(plugin, id, at, part).await?;
                    if more.is_empty() {
                        break;
                    }
                    data.extend(more);
                    if data.len() > left {
                        return Err(too_large());
                    }
                }
                (name, info.media_type, data)
            }
        };
        left -= data.len();
        files.push(File {
            filename: name.clone(),
            content_type,
            data,
        });
    }
    Ok(files)
}

pub(crate) async fn deliver(
    ctx: &AppContext,
    site: &Site,
    plugin: &Identifier,
    delivery: Delivery,
) -> ServiceResult<String> {
    let role = matches!(delivery.recipient, Recipient::Role { .. });
    if delivery.mail.bulk && role {
        // Its unsubscribe route could not tell which of them asked.
        return Err(ServiceError::invalid(
            "a bulk message goes to one reader at a time",
        ));
    }
    if delivery.tracking {
        return Err(ServiceError::unavailable(
            "this site does not count who opens a message",
        ));
    }
    let from = match &delivery.sender {
        None => ctx.mail.mailer().config().from.clone(),
        Some(sender) => super::senders::named(ctx, sender)
            .await?
            .ok_or_else(|| ServiceError::invalid("the sender is not in the site's list"))?,
    };
    let parse = |addresses: &[String]| -> Result<Vec<Mailbox>> {
        addresses.iter().map(|one| Mailbox::parse(one)).collect()
    };
    let extras = Extras {
        to: readers(ctx, &delivery.recipient).await?,
        from,
        reply_to: delivery
            .reply_to
            .as_deref()
            .map(Mailbox::parse)
            .transpose()?,
        cc: parse(&delivery.cc)?,
        bcc: parse(&delivery.bcc)?,
        files: files(ctx, site, plugin, &delivery.attachments).await?,
        single: !role,
    };
    crate::plugin_mail::send_with(ctx, plugin, &delivery.mail, extras).await
}

/// Tell packages what became of messages that are done. How many messages ended.
pub async fn tell_results(ctx: &AppContext) -> Result<u64> {
    let now = ctx.clock.now();
    let waiting: Vec<(String, Uuid)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .distinct()
                .columns(["plugin", "delivery"])
                .from(MESSAGES)
                .and_where(Expr::col("told").eq(false))
                .order_by("delivery", Order::Asc)
                .limit(BATCH)
                .to_owned(),
        )
        .await?;
    let mut told = 0;
    for (plugin, delivery) in waiting {
        let rows: Vec<(Option<Uuid>, bool, Timestamp)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["job", "single", "queued_at"])
                    .from(MESSAGES)
                    .and_where(Expr::col("delivery").eq(delivery))
                    .to_owned(),
            )
            .await?;
        let mut open = false;
        let mut failed = false;
        for (job, single, _) in &rows {
            let Some(job) = job else { continue };
            // A job that is gone was done long ago.
            let Some(info) = ctx.jobs.jobs().get(*job).await? else {
                continue;
            };
            match info.state {
                JobState::Pending | JobState::Running => open = true,
                JobState::Dead | JobState::Cancelled => failed |= *single,
                JobState::Succeeded => {}
            }
        }
        let old = rows
            .iter()
            .all(|(_, _, queued)| now - queued.as_datetime() > KEPT);
        if open && !old {
            continue;
        }
        // Taken by one server: whoever marks the rows tells of them.
        let taken = ctx
            .db
            .execute(
                &Query::update()
                    .table(MESSAGES)
                    .value("told", true)
                    .and_where(Expr::col("delivery").eq(delivery))
                    .and_where(Expr::col("told").eq(false))
                    .to_owned(),
            )
            .await?;
        if taken == 0 || open {
            continue;
        }
        told += 1;
        let result = MailResult {
            at: now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            message: delivery.to_string(),
            result: if failed {
                MailOutcome::Failed
            } else {
                MailOutcome::Sent
            },
        };
        let payload = json!({ "package": plugin, "events": [result] });
        let plugin = Identifier::new(plugin)?;
        match ctx.plugins.call_hook(&plugin, RESULT, payload).await {
            Ok(_) | Err(Error::NotFound(_)) => {}
            Err(error) => tracing::warn!(%plugin, %error, "a package was not told of its message"),
        }
    }
    Ok(told)
}

/// Delete the rows of messages that have left the queue. How many went.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    ctx.db
        .execute(
            &Query::delete()
                .from_table(MESSAGES)
                .and_where(Expr::col("told").eq(true))
                .and_where(crate::plugin_mail::left_the_queue("job"))
                .to_owned(),
        )
        .await
}

pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    db.execute(
        &Query::delete()
            .from_table(MESSAGES)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .to_owned(),
    )
    .await
}
