//! What a person sent to packages and holds of them, for [`crate::plugin_personal`]: uploads in
//! the holding area, files that left it for the library, private files made for them, file grants
//! and submissions.
//!
//! It is theirs when the row says so (`holder`), or when it is an upload that a record, a job or a
//! value about them names: somebody without an account or guest id sent it.
//!
//! What a browser is remembered for ([`super::guests::remember`]) is in the visitor's own cookie
//! and nowhere here: there is nothing to export or erase.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use corlith_core::{Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use corlith_media::Visibility;
use serde::Serialize;
use uuid::Uuid;

use super::schema::{GRANTS, SUBMISSIONS, UPLOADS};
use super::{guests, uploads};
use crate::context::AppContext;
use crate::plugin_media::PLUGIN_MEDIA;

/// The tables whose `holder` moves from a guest to an account.
pub(crate) const HELD: [&str; 4] = [GRANTS, UPLOADS, SUBMISSIONS, PLUGIN_MEDIA];

/// Whose data is looked for, as these tables know them.
#[derive(Debug, Default)]
pub(crate) struct Holders {
    /// `account:<id>` and `guest:<id>`.
    pub names: Vec<String>,
    /// The ids each package names together with the person.
    pub named: BTreeMap<Identifier, BTreeSet<Uuid>>,
    /// What `file_references` calls the records about them.
    pub records: BTreeSet<Uuid>,
}

/// Where a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shelf {
    /// Sent, and in no library.
    Held,
    Library,
}

/// A file a person sent, or that was made for them alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonalFile {
    pub plugin: Identifier,
    pub id: Uuid,
    pub name: String,
    pub bytes: u64,
    pub place: Shelf,
    #[serde(skip)]
    backend: String,
}

/// A private file a person may download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonalGrant {
    pub plugin: Identifier,
    pub id: Uuid,
    pub file: Uuid,
    pub downloads: i64,
    pub until: DateTime<Utc>,
}

/// A form a person sent within the day: that they did, never what was in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonalSubmission {
    pub plugin: Identifier,
    pub id: Uuid,
    pub sent_at: DateTime<Utc>,
}

/// Rows held by one of `names`, or with an id in `column` that their package names beside the
/// person, unless an account of somebody else holds them.
fn theirs(holders: &Holders, column: &'static str) -> Cond {
    let mut any = Cond::any().add(Expr::col("holder").is_in(holders.names.iter().cloned()));
    for (plugin, ids) in &holders.named {
        any = any.add(
            Expr::col("plugin")
                .eq(plugin.as_str())
                .and(Expr::col(column).is_in(ids.iter().copied()))
                .and(
                    Expr::col("holder")
                        .is_null()
                        .or(Expr::col("holder").not_like("account:%")),
                ),
        );
    }
    any
}

fn size(bytes: i64) -> u64 {
    u64::try_from(bytes).unwrap_or(0)
}

pub(crate) async fn files(ctx: &AppContext, holders: &Holders) -> Result<Vec<PersonalFile>> {
    let mut found = Vec::new();
    let rows: Vec<(Uuid, String, String, String, i64)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "plugin", "name", "backend", "bytes"])
                .from(UPLOADS)
                .cond_where(theirs(holders, "id"))
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await?;
    for (id, plugin, name, backend, bytes) in rows {
        found.push(PersonalFile {
            plugin: Identifier::new(plugin)?,
            id,
            name,
            bytes: size(bytes),
            place: Shelf::Held,
            backend,
        });
    }
    // Whoever sent it, and what the package saved and names beside the person: that is theirs
    // only if nothing else names it.
    let rows: Vec<(Uuid, String, Option<String>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["file_id", "plugin", "holder"])
                .from(PLUGIN_MEDIA)
                .and_where(Expr::col("saved").eq(true))
                .cond_where(theirs(holders, "file_id"))
                .order_by("file_id", Order::Asc)
                .to_owned(),
        )
        .await?;
    for (id, plugin, sender) in rows {
        let plugin = Identifier::new(plugin)?;
        let Some(file) = ctx.media.files().find(&[id]).await?.pop() else {
            continue;
        };
        if sender.is_none()
            && (file.visibility != Visibility::Private || !alone(ctx, holders, &plugin, id).await?)
        {
            continue;
        }
        found.push(PersonalFile {
            plugin,
            id,
            name: file.filename,
            bytes: file.size,
            place: Shelf::Library,
            backend: String::new(),
        });
    }
    Ok(found)
}

/// Whether nothing but the package that saved `file` and records about this person name it, and
/// nobody else may download it.
async fn alone(
    ctx: &AppContext,
    holders: &Holders,
    plugin: &Identifier,
    file: Uuid,
) -> Result<bool> {
    let own = corlith_media::holder_id(&crate::plugin_media::holder(plugin, file));
    let references = ctx.media.files().references(file).await?;
    if !references.iter().all(|reference| {
        reference.entity_id == own || holders.records.contains(&reference.entity_id)
    }) {
        return Ok(false);
    }
    let others: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(GRANTS)
                .and_where(Expr::col("file_id").eq(file))
                .and_where(Expr::col("holder").is_not_in(holders.names.iter().cloned()))
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(others.is_none())
}

pub(crate) async fn grants(ctx: &AppContext, holders: &Holders) -> Result<Vec<PersonalGrant>> {
    let rows: Vec<(String, Uuid, Uuid, i64, Timestamp)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["plugin", "id", "file_id", "downloads", "until"])
                .from(GRANTS)
                .cond_where(theirs(holders, "id"))
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(|(plugin, id, file, downloads, until)| {
            Ok(PersonalGrant {
                plugin: Identifier::new(plugin)?,
                id,
                file,
                downloads,
                until: until.as_datetime(),
            })
        })
        .collect()
}

pub(crate) async fn submissions(
    ctx: &AppContext,
    holders: &Holders,
) -> Result<Vec<PersonalSubmission>> {
    let rows: Vec<(String, Uuid, Timestamp)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["plugin", "id", "sent_at"])
                .from(SUBMISSIONS)
                .and_where(Expr::col("holder").is_in(holders.names.iter().cloned()))
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(|(plugin, id, sent_at)| {
            Ok(PersonalSubmission {
                plugin: Identifier::new(plugin)?,
                id,
                sent_at: sent_at.as_datetime(),
            })
        })
        .collect()
}

/// Delete `file`, whatever names it: its bytes and what is known of it.
pub(crate) async fn erase_file(ctx: &AppContext, file: &PersonalFile) -> Result<()> {
    if file.place == Shelf::Held {
        return uploads::remove(ctx, file.id, &file.backend).await;
    }
    let storages = ctx.media.media().service.storages();
    ctx.media.files().delete(file.id, storages).await?;
    ctx.db
        .execute(
            &Query::delete()
                .from_table(PLUGIN_MEDIA)
                .and_where(Expr::col("file_id").eq(file.id))
                .to_owned(),
        )
        .await
        .map(drop)
}

/// Delete the grants and submissions of the person, and end their guest ids. How many went.
pub(crate) async fn erase_rows(
    ctx: &AppContext,
    holders: &Holders,
    guests: &[Uuid],
) -> Result<(u64, u64)> {
    let grants = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(GRANTS)
                .cond_where(theirs(holders, "id"))
                .to_owned(),
        )
        .await?;
    let submissions = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(SUBMISSIONS)
                .and_where(Expr::col("holder").is_in(holders.names.iter().cloned()))
                .to_owned(),
        )
        .await?;
    for guest in guests {
        guests::end(ctx, *guest).await?;
    }
    Ok((grants, submissions))
}
