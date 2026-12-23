//! `Admin/Media/*`: the media library — list, upload, view metadata and usage, delete.
//!
//! * Who: `media.upload` (one's own files) or `media.administer` (every file), both
//!   restricted and never held by `anonymous` or `authenticated` (`corlith_kernel::media`).
//! * `POST /admin/media` is the one upload route (the library and the content form's file
//!   and image inputs both use it): a `multipart/form-data` body with an optional
//!   `visibility` part (`public` or `private`, before the file) and the `file` part, streamed
//!   into the kernel's [`MediaService::upload`](corlith_kernel::media::MediaService::upload)
//!   with the client address resolved behind trusted proxies. It answers JSON
//!   (`201 { "file": FileView }`, or the usual error body with errors keyed `file`), so a
//!   page can show the progress of the request. CSRF applies as to every unsafe request.
//! * Deleting goes through the kernel (audited, refused while anything uses the file live: a
//!   field, a name introduced by someone who could attach the file, the site's configuration;
//!   an earlier revision, an unsaved working copy or a name introduced by someone who could not
//!   attach it never refuse it — the delete dialog says how many places the user may not see
//!   name it).
//! * Erasing (`POST /admin/media/<id>/purge`, `media.purge` — checked before the step-up — and
//!   a stepped-up session) deletes the file whatever names it and removes its stored copies,
//!   after the page has listed what names it and the identical files the user may manage
//!   (thirty-second review Y1; thirty-third review Z2, Z7); the flash says "Erased" only once
//!   storage has confirmed every copy gone, that a last pass follows before the erasure is
//!   recorded complete (thirty-fifth review AB3), and that copies cached elsewhere may outlive
//!   it for the public lifetime (Z3); the step-up dialog asks for the password when it is
//!   needed.

use axum::Json;
use axum::extract::{FromRequest, Multipart, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, msg};
use corlith_http::session::{Flash, Session};
use corlith_http::{HttpError, Inertia, Props, session};
use corlith_kernel::media::{
    FileView, LIBRARY_PAGE_SIZE, MEDIA_ADMINISTER, MEDIA_PURGE, MEDIA_UPLOAD, NewUpload,
};
use corlith_kernel::{AppContext, Principal};
use corlith_media::Visibility;
use futures::TryStreamExt;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::io::StreamReader;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, done, offset, parse_id};
use crate::view::{Paginated, usernames};

const INDEX: &str = "/admin/media";
/// The multipart part carrying the file.
pub const FILE_FIELD: &str = "file";
/// The optional part choosing the visibility (sent before the file).
pub const VISIBILITY_FIELD: &str = "visibility";

/// The library gate: the admin area plus uploading or administering files.
fn gate(principal: &Principal) -> Result<(), Error> {
    principal.require(ADMIN_ACCESS)?;
    if principal.can(MEDIA_UPLOAD) || principal.can(MEDIA_ADMINISTER) {
        Ok(())
    } else {
        principal.require(MEDIA_UPLOAD)
    }
}

/// What the upload controls offer: the largest file and the accepted types.
pub(crate) fn upload_rules(ctx: &AppContext, principal: &Principal) -> Value {
    let policy = ctx.media.policy();
    let extensions: Vec<&str> = policy
        .allowed_types
        .iter()
        .filter_map(|mime| corlith_media::sniff::supported(mime))
        .flat_map(|file_type| file_type.extensions.iter().copied())
        .collect();
    json!({
        "allowed": principal.can(MEDIA_UPLOAD),
        "max_bytes": policy.max_bytes,
        "types": policy.allowed_types,
        "extensions": extensions,
        "url": INDEX,
    })
}

/// One row of `Admin/Media/Index`.
#[derive(Debug, Serialize)]
struct Row {
    #[serde(flatten)]
    file: FileView,
    owner: Option<String>,
    usage: u64,
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    gate(&principal)?;
    let start = offset(&params);
    let (files, total) = ctx.media.library(&principal, start).await?;
    let owners = usernames(&ctx, files.iter().map(|file| file.owner_id)).await?;
    let rows: Vec<Row> = files
        .into_iter()
        .map(|file| Row {
            owner: file.owner_id.and_then(|id| owners.get(&id).cloned()),
            usage: file.usage,
            file: file.file,
        })
        .collect();
    inertia
        .render(
            "Admin/Media/Index",
            Props::new()
                .value(
                    "files",
                    Paginated::new(rows, total, LIBRARY_PAGE_SIZE, start),
                )
                .value("upload", upload_rules(&ctx, &principal))
                .value("all_files", principal.can(MEDIA_ADMINISTER))
                .value(
                    "suggested_renditions",
                    corlith_kernel::media::suggested_renditions(&ctx)
                        .filter(|_| principal.can(MEDIA_ADMINISTER)),
                ),
        )
        .await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    gate(&principal)?;
    let file = ctx.media.manageable(&principal, parse_id(&id)?).await?;
    // Each place as this principal may see it (thirty-second review Y9).
    let (usage, usage_more) = ctx.media.usage(&ctx, &principal, file.id).await?;
    let in_use = usage.iter().any(|place| place.live);
    // What an erasure of this copy leaves (thirty-third review Z7; to `media.purge` only).
    let same = ctx.media.same_content(&principal, &file).await?;
    let owner = usernames(
        &ctx,
        std::iter::once(file.owner_id).chain(same.iter().map(|other| other.owner_id)),
    )
    .await?;
    let same_content: Vec<Value> = same
        .iter()
        .map(|other| {
            json!({
                "id": other.id,
                "filename": other.filename,
                "owner": other.owner_id.and_then(|id| owner.get(&id).cloned()),
            })
        })
        .collect();
    inertia
        .render(
            "Admin/Media/Show",
            Props::new()
                .value("file", ctx.media.view(&file))
                .value(
                    "owner",
                    file.owner_id.and_then(|id| owner.get(&id).cloned()),
                )
                .value("status", file.status)
                .value("sha256", &file.sha256)
                .value("usage", usage)
                .value("usage_more", usage_more)
                .value("can_delete", !in_use)
                .value("can_purge", principal.can(MEDIA_PURGE))
                .value("cache_minutes", cached_minutes(&ctx))
                .value("same_content", same_content),
        )
        .await
}

/// A problem with the upload request itself, shown on the `file` field.
fn file_error(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid(FILE_FIELD, message)
}

pub async fn upload(
    State(ctx): State<AppContext>,
    principal: Principal,
    request: Request,
) -> Result<Response, HttpError> {
    // Gate before reading anything of the body (an extractor would run before it).
    principal.require(ADMIN_ACCESS)?;
    principal.require(MEDIA_UPLOAD)?;
    // The address resolved behind trusted proxies, never a header taken as it came.
    let client =
        corlith_kernel::client::request_client_ip(&ctx, request.extensions(), request.headers());
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|error| file_error(error.body_text()))?;
    let mut visibility = Visibility::Public;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| file_error(error.body_text()))?
    {
        match field.name() {
            Some(VISIBILITY_FIELD) => {
                let text = field
                    .text()
                    .await
                    .map_err(|error| file_error(error.body_text()))?;
                visibility = match text.trim() {
                    "public" => Visibility::Public,
                    "private" => Visibility::Private,
                    _ => {
                        return Err(Error::invalid(
                            VISIBILITY_FIELD,
                            msg!("admin-media-visibility-invalid"),
                        )
                        .into());
                    }
                };
            }
            Some(FILE_FIELD) => {
                let upload = NewUpload {
                    filename: field.file_name().unwrap_or_default().to_owned(),
                    declared_type: field.content_type().map(str::to_owned),
                    visibility,
                };
                let body = StreamReader::new(field.map_err(std::io::Error::other));
                let file = ctx
                    .media
                    .upload(&ctx, &principal, &principal.actor(), client, upload, body)
                    .await?;
                return Ok((
                    StatusCode::CREATED,
                    Json(json!({ "file": ctx.media.view(&file) })),
                )
                    .into_response());
            }
            _ => {}
        }
    }
    Err(file_error(msg!("admin-media-choose-file-notice")).into())
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    gate(&principal)?;
    let id = parse_id(&id)?;
    match ctx
        .media
        .delete(&ctx, &principal, &principal.actor(), id)
        .await
    {
        Ok(file) => {
            done(
                &inertia,
                &session,
                msg!("admin-media-deleted", name = file.filename),
                INDEX,
            )
            .await
        }
        Err(Error::Conflict(message)) => {
            session::flash(&session, Flash::error(message)).await?;
            Ok(inertia.redirect(&format!("{INDEX}/{id}")))
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn purge(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    gate(&principal)?;
    let id = parse_id(&id)?;
    let purged = ctx
        .media
        .purge(&ctx, &principal, &principal.actor(), id)
        .await?;
    // "Erased" only once the store has confirmed every object gone (thirty-third review Z2),
    // saying that a last pass follows before the erasure is recorded complete (thirty-fifth
    // review AB3); either way, copies cached elsewhere may outlive it for the public lifetime
    // (Z3).
    let minutes = cached_minutes(&ctx);
    let message = if purged.pending == 0 {
        msg!(
            "admin-media-purged",
            name = purged.file.filename,
            hours = corlith_media::FINAL_PASS_AFTER.as_secs().div_ceil(3600),
            minutes = minutes
        )
    } else {
        msg!(
            "admin-media-purge-requested",
            name = purged.file.filename,
            count = purged.pending,
            minutes = minutes
        )
    };
    done(&inertia, &session, message, INDEX).await
}

/// How long, in whole minutes rounded up, a public file may stay in a cache elsewhere
/// (`media.serve.public_max_age`).
fn cached_minutes(ctx: &AppContext) -> u64 {
    u64::from(ctx.media.settings().serve.public_max_age).div_ceil(60)
}
