//! Files visitors send to a package, in a **holding area** outside the media library.
//!
//! * **Before it is accepted** a file is only bytes: it has no address, is no file of the
//!   library, and is never decoded, drawn or run. Only the package it was sent to knows its id and
//!   can read it, in parts.
//! * **What is taken** is decided by the form ([`hold`]): how many, how large, which types. The
//!   type is read from the bytes and must fit the name; every scanner of the site is asked.
//! * **How much**: a client may send [`MAX_CLIENT_FILES`] files and [`MAX_CLIENT_BYTES`] to a
//!   package in 24 hours, and a package holds at most its share (`plugins.quotas.max_media_bytes`).
//! * **For how long**: 24 hours, unless the package keeps it. After that nobody can read it, and
//!   an hourly job deletes the bytes.
//! * **How it leaves**: into the library through the library's own checks ([`promote`]), or as a
//!   download for whoever may use the administration route that names it ([`download`]).

use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderValue, Response};
use chrono::TimeDelta;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use corlith_media::storage::ByteRange;
use corlith_media::{Requester, StorageKey, UploadPolicy};
use corlith_plugin::ServiceResult;
use corlith_plugin::services::{MediaItem, NewMedia, ServiceError};
use corlith_plugin::ui::Input;
use corlith_plugin::visitors::Upload;
use tokio::io::AsyncReadExt;
use uuid::Uuid;

use super::schema::UPLOADS;
use super::{Keys, LOCK_WAIT, after, here};
use crate::context::AppContext;

pub const MAX_CLIENT_FILES: usize = 100;
pub const MAX_CLIENT_BYTES: u64 = 200 * 1024 * 1024;
const HELD: TimeDelta = TimeDelta::hours(24);
/// A row whose bytes never arrived is what a stopped server left behind.
const UNFINISHED: TimeDelta = TimeDelta::hours(1);
const BATCH: u64 = 200;
/// The holder of a file of the library that a visitor nobody knew sent.
const UNKNOWN: &str = "visitor";

/// A file as the browser sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Where the bytes of the file `id` a visitor sent are.
pub fn key(id: Uuid) -> Result<StorageKey> {
    let id = id.simple().to_string();
    StorageKey::parse(&format!("holding/{}/{id}", &id[..2]))
}

fn size(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// Who fills in a form with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Visitors,
    /// Whoever may use the package's administration route: they may send data as JSON too.
    Administration,
}

/// Whether `bytes` are one JSON value and nothing else. It is data: nothing here, and nothing that
/// serves it, runs it or shows it as a page.
fn is_json(bytes: &[u8]) -> bool {
    // Skipped values are not looked at as text, so that is asked first.
    std::str::from_utf8(bytes)
        .is_ok_and(|text| serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok())
}

/// `file`, sent for the field `name` of a form, through the content checks of the media library:
/// what it is, read from its bytes, must fit its name; pages, scripts and programs are refused;
/// a picture loses all its file says beside it (place, camera, comments) but the colour profile,
/// and stands upright. An error is under the field's name.
pub async fn examine(
    ctx: &AppContext,
    name: &str,
    file: Sent,
    max_bytes: u64,
    from: From,
) -> Result<(Sent, &'static str)> {
    if size(file.bytes.len()) > max_bytes {
        let message = msg!("kernel-plugin-upload-size", max = max_bytes);
        return Err(Error::invalid(name, message));
    }
    let extension = corlith_media::filename::extension(&file.name).unwrap_or_default();
    if from == From::Administration && extension.eq_ignore_ascii_case("json") {
        return if is_json(&file.bytes) {
            Ok((file, "application/json"))
        } else {
            Err(Error::invalid(name, msg!("kernel-plugin-upload-json")))
        };
    }
    let service = &ctx.media.media().service;
    let requester = Requester::anonymous(here().client());
    let Sent {
        name: called,
        bytes,
    } = file;
    // Whatever the library keeps of its editors' pictures: a visitor is not asked.
    let policy = UploadPolicy {
        strip_metadata: true,
        ..ctx.media.policy().clone()
    };
    let found = service.examine(requester, &called, bytes, &policy).await;
    match found {
        Ok((_, bytes)) if size(bytes.len()) > max_bytes => {
            let message = msg!("kernel-plugin-upload-grown", max = max_bytes);
            Err(Error::invalid(name, message))
        }
        Ok((media_type, bytes)) => {
            let name = called;
            Ok((Sent { name, bytes }, media_type))
        }
        Err(Error::Validation(errors)) => {
            // The library names its own field.
            let mut own = ValidationErrors::new();
            for (_, texts) in errors.iter() {
                for text in texts {
                    own.add(name.to_owned(), text.clone());
                }
            }
            Err(Error::Validation(own))
        }
        Err(error) => Err(error),
    }
}

/// Hold the files sent for the field `name` of a form, whose input is `input`: all of them, or
/// none and an error under the field's name. What the package gets as the values of the field is
/// each [`Upload::id`]. In the task that answers the request.
pub async fn hold(
    ctx: &AppContext,
    plugin: &Identifier,
    name: &str,
    input: &Input,
    files: Vec<Sent>,
    from: From,
) -> Result<Vec<Upload>> {
    let Input::File {
        accept,
        max_bytes,
        max_files,
    } = input
    else {
        return Err(Error::internal("the field takes no files"));
    };
    let refuse = |message| {
        let mut errors = ValidationErrors::new();
        errors.add(name.to_owned(), message);
        Error::Validation(errors)
    };
    if files.len() > usize::try_from(*max_files).unwrap_or(usize::MAX) {
        return Err(refuse(msg!("kernel-plugin-upload-count", max = *max_files)));
    }
    let service = &ctx.media.media().service;
    let mut checked = Vec::with_capacity(files.len());
    for file in files {
        let extension = corlith_media::filename::extension(&file.name).unwrap_or_default();
        if !accept
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&extension))
        {
            let types = accept.join(", ");
            return Err(refuse(msg!("kernel-plugin-upload-type", types = types)));
        }
        checked.push(examine(ctx, name, file, *max_bytes, from).await?);
    }
    let visit = here();
    let client = Keys::of(ctx).await?.client(plugin, visit.client());
    let holder = super::holder(ctx, plugin, &visit).await?;
    let (backend, storage) = service.private_storage()?;
    let uploads =
        match reserve(ctx, plugin, (&client, holder.as_deref()), backend, &checked).await? {
            Ok(uploads) => uploads,
            Err(message) => return Err(refuse(message)),
        };
    super::locked(&visit.sent).extend(uploads.iter().map(|(id, _)| (UPLOADS, *id)));
    for ((file, _), (id, _)) in checked.into_iter().zip(&uploads) {
        let body = Box::pin(std::io::Cursor::new(file.bytes));
        storage.put(&key(*id)?, body).await?;
        ctx.db
            .execute(
                &Query::update()
                    .table(UPLOADS)
                    .value("stored", true)
                    .and_where(Expr::col("id").eq(*id))
                    // Not if the package was uninstalled meanwhile.
                    .and_where(Expr::col("name").ne(""))
                    .to_owned(),
            )
            .await?;
    }
    Ok(uploads.into_iter().map(|(_, upload)| upload).collect())
}

type Reserved = std::result::Result<Vec<(Uuid, Upload)>, corlith_core::Message>;

/// Write the rows of files whose bytes follow, if there is room for them: counted and written
/// while the package's row is held, so that requests at the same time cannot exceed a limit
/// together.
async fn reserve(
    ctx: &AppContext,
    plugin: &Identifier,
    (client, holder): (&str, Option<&str>),
    backend: &str,
    files: &[(Sent, &'static str)],
) -> Result<Reserved> {
    if files.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let sent: u64 = files.iter().map(|(file, _)| size(file.bytes.len())).sum();
    let total = |rows: &[(i64,)]| -> u64 {
        rows.iter()
            .map(|(bytes,)| u64::try_from(*bytes).unwrap_or(0))
            .sum()
    };
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            crate::plugin_records::lock(&mut tx, plugin).await?;
            let held = Query::select()
                .column("bytes")
                .from(UPLOADS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned();
            let mine: Vec<(i64,)> = tx
                .fetch_all(
                    &held
                        .clone()
                        .and_where(Expr::col("client").eq(client))
                        .and_where(Expr::col("sent_at").gt(after(ctx, -HELD)))
                        .to_owned(),
                )
                .await?;
            if mine.len() + files.len() > MAX_CLIENT_FILES
                || total(&mine).saturating_add(sent) > MAX_CLIENT_BYTES
            {
                return Ok(Err(msg!("kernel-plugin-upload-too-many")));
            }
            let all: Vec<(i64,)> = tx.fetch_all(&held).await?;
            if total(&all).saturating_add(sent) > ctx.settings.plugins.quotas.max_media_bytes {
                tracing::warn!(%plugin, "a plugin holds as many uploaded files as it may");
                return Ok(Err(msg!("kernel-plugin-upload-full")));
            }
            let mut rows = Vec::with_capacity(files.len());
            for (file, media_type) in files {
                let id = Uuid::new_v4();
                let upload = Upload {
                    id: id.to_string(),
                    name: corlith_media::filename::sanitize(&file.name),
                    media_type: (*media_type).to_owned(),
                    bytes: size(file.bytes.len()),
                    kept: false,
                };
                tx.execute(
                    &Query::insert()
                        .into_table(UPLOADS)
                        .columns([
                            "id",
                            "plugin",
                            "client",
                            "name",
                            "media_type",
                            "backend",
                            "bytes",
                            "stored",
                            "kept",
                            "sent_at",
                            "holder",
                        ])
                        .values([
                            id.into(),
                            plugin.as_str().into(),
                            client.into(),
                            upload.name.as_str().into(),
                            (*media_type).into(),
                            backend.into(),
                            i64::try_from(upload.bytes).unwrap_or(i64::MAX).into(),
                            false.into(),
                            false.into(),
                            after(ctx, TimeDelta::zero()).into(),
                            holder.into(),
                        ])
                        .map_err(Error::internal)?
                        .to_owned(),
                )
                .await?;
                rows.push((id, upload));
            }
            tx.commit().await?;
            Ok(Ok(rows))
        })
        .await
}

struct Held {
    id: Uuid,
    backend: String,
    holder: Option<String>,
    upload: Upload,
}

/// Still to be read: kept, or not a day old.
fn alive(ctx: &AppContext) -> Cond {
    Cond::all().add(Expr::col("stored").eq(true)).add(
        Cond::any()
            .add(Expr::col("kept").eq(true))
            .add(Expr::col("sent_at").gt(after(ctx, -HELD))),
    )
}

fn unknown() -> ServiceError {
    ServiceError::not_found("no such file")
}

/// File `id`, if it was sent to `plugin`.
async fn find(ctx: &AppContext, plugin: &Identifier, id: &str) -> ServiceResult<Held> {
    let id = Uuid::parse_str(id).map_err(|_| unknown())?;
    let row: Option<(String, String, String, i64, bool, Option<String>)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["name", "media_type", "backend", "bytes", "kept", "holder"])
                .from(UPLOADS)
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .cond_where(alive(ctx))
                .to_owned(),
        )
        .await?;
    let (name, media_type, backend, bytes, kept, holder) = row.ok_or_else(unknown)?;
    Ok(Held {
        id,
        backend,
        holder,
        upload: Upload {
            id: id.to_string(),
            name,
            media_type,
            bytes: u64::try_from(bytes).unwrap_or(0),
            kept,
        },
    })
}

pub(super) async fn info(ctx: &AppContext, plugin: &Identifier, id: &str) -> ServiceResult<Upload> {
    Ok(find(ctx, plugin, id).await?.upload)
}

async fn part(ctx: &AppContext, held: &Held, start: u64, end: u64) -> Result<Vec<u8>> {
    let storage = ctx.media.media().service.storages().get(&held.backend)?;
    let mut body = storage
        .get(&key(held.id)?, Some(ByteRange { start, end }))
        .await?;
    let mut bytes = Vec::new();
    body.read_to_end(&mut bytes).await.map_err(Error::storage)?;
    Ok(bytes)
}

pub(super) async fn read(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    offset: u64,
    length: u32,
) -> ServiceResult<Vec<u8>> {
    let held = find(ctx, plugin, id).await?;
    let end = Ord::min(offset.saturating_add(u64::from(length)), held.upload.bytes);
    if offset >= end {
        return Ok(Vec::new());
    }
    Ok(part(ctx, &held, offset, end).await?)
}

pub(super) async fn keep(ctx: &AppContext, plugin: &Identifier, id: &str) -> ServiceResult<()> {
    let held = find(ctx, plugin, id).await?;
    ctx.db
        .execute(
            &Query::update()
                .table(UPLOADS)
                .value("kept", true)
                .and_where(Expr::col("id").eq(held.id))
                .cond_where(alive(ctx))
                .to_owned(),
        )
        .await?;
    // Its day may have ended in between.
    if find(ctx, plugin, id).await?.upload.kept {
        Ok(())
    } else {
        Err(unknown())
    }
}

/// Have nobody read it from now on, then delete the bytes, then the row.
pub(super) async fn remove(ctx: &AppContext, id: Uuid, backend: &str) -> Result<()> {
    let row = Expr::col("id").eq(id);
    ctx.db
        .execute(
            &Query::update()
                .table(UPLOADS)
                .value("stored", false)
                .value("kept", false)
                .and_where(row.clone())
                .to_owned(),
        )
        .await?;
    let storage = ctx.media.media().service.storages().get(backend)?;
    storage.delete(&key(id)?).await?;
    ctx.db
        .execute(
            &Query::delete()
                .from_table(UPLOADS)
                .and_where(row)
                .to_owned(),
        )
        .await
        .map(drop)
}

pub(super) async fn delete(ctx: &AppContext, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
    let held = match find(ctx, plugin, id).await {
        Ok(held) => held,
        Err(error) if error.code == corlith_plugin::codes::NOT_FOUND => return Ok(false),
        Err(error) => return Err(error),
    };
    remove(ctx, held.id, &held.backend).await?;
    Ok(true)
}

/// Move it into the media library, through every check of the library.
pub(super) async fn promote(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    file: NewMedia,
) -> ServiceResult<MediaItem> {
    let held = find(ctx, plugin, id).await?;
    let bytes = part(ctx, &held, 0, held.upload.bytes).await?;
    let item = {
        let sender = held.holder.as_deref().unwrap_or(UNKNOWN);
        crate::plugin_media::save(ctx, plugin, file, bytes, Some(sender)).await?
    };
    if let Err(error) = remove(ctx, held.id, &held.backend).await {
        // It is in the library; what is left is deleted later.
        tracing::warn!(%error, %plugin, "an uploaded file could not be deleted yet");
    }
    Ok(item)
}

/// File `id` of `plugin` as a download, whatever it is: never shown in the page, never under an
/// address of its own. The caller has checked that the visitor may use the **administration
/// route** whose answer names it ([`corlith_plugin::TypedReply::File`]).
pub async fn download(ctx: &AppContext, plugin: &Identifier, id: &str) -> Result<Response<Body>> {
    let held = find(ctx, plugin, id).await.map_err(Error::from)?;
    let bytes = part(ctx, &held, 0, held.upload.bytes).await?;
    let name = corlith_media::filename::content_disposition("attachment", &held.upload.name);
    let mut response = Response::new(Body::empty());
    let headers = response.headers_mut();
    headers.insert(CONTENT_LENGTH, bytes.len().into());
    for (header, value) in [
        (CONTENT_DISPOSITION, name.as_str()),
        // Not its type: nothing is to open it by itself.
        (CONTENT_TYPE, "application/octet-stream"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (CONTENT_SECURITY_POLICY, corlith_media::serve::FILE_CSP),
        (CACHE_CONTROL, "private, no-store"),
    ] {
        headers.insert(
            header,
            HeaderValue::from_str(value).map_err(Error::internal)?,
        );
    }
    *response.body_mut() = Body::from(bytes);
    Ok(response)
}

/// Delete the files whose day has ended, those a package gave up and those that never arrived.
pub(super) async fn prune(ctx: &AppContext) -> Result<()> {
    let ended = |column: &'static str, before: Timestamp| {
        Cond::all()
            .add(Expr::col(column).eq(false))
            .add(Expr::col("sent_at").lte(before))
    };
    // Uninstalled packages' files have no name.
    let over = Cond::any()
        .add(ended("kept", after(ctx, -HELD)))
        .add(ended("stored", after(ctx, -UNFINISHED)))
        .add(Expr::col("name").eq(""));
    let mut last = Uuid::nil();
    loop {
        let rows: Vec<(Uuid, String)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "backend"])
                    .from(UPLOADS)
                    .cond_where(over.clone())
                    .and_where(Expr::col("id").gt(last))
                    .order_by("id", Order::Asc)
                    .limit(BATCH)
                    .to_owned(),
            )
            .await?;
        let Some((id, _)) = rows.last() else {
            return Ok(());
        };
        last = *id;
        for (id, backend) in rows {
            if let Err(error) = remove(ctx, id, &backend).await {
                tracing::warn!(%error, upload = %id, "an uploaded file could not be deleted yet");
            }
        }
    }
}
