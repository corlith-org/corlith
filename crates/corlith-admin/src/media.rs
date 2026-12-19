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
//! * Deleting goes through the kernel (audited, refused while anything references the file).

use axum::Json;
use axum::extract::{FromRequest, Multipart, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, msg};
use corlith_http::session::{Flash, Session};
use corlith_http::{HttpError, Inertia, Props, session};
use corlith_kernel::media::{
    FileView, LIBRARY_PAGE_SIZE, MEDIA_ADMINISTER, MEDIA_UPLOAD, NewUpload,
};
use corlith_kernel::{AppContext, Operation, Principal};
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
                .value("all_files", principal.can(MEDIA_ADMINISTER)),
        )
        .await
}

/// Whether `value` holds the id `file` anywhere (a file or image field's value names it).
fn mentions(value: &Value, file: uuid::Uuid) -> bool {
    match value {
        Value::String(text) => uuid::Uuid::parse_str(text).is_ok_and(|id| id == file),
        Value::Array(items) => items.iter().any(|item| mentions(item, file)),
        Value::Object(map) => map.values().any(|item| mentions(item, file)),
        _ => false,
    }
}

/// One place a file is used, as `Admin/Media/Show` lists it.
#[derive(Debug, Serialize)]
struct Usage {
    entity_type: String,
    field: String,
    /// The item, when the principal may view it.
    entity: Option<Value>,
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    gate(&principal)?;
    let file = ctx.media.manageable(&principal, parse_id(&id)?).await?;
    let references = ctx.media.files().references(file.id).await?;
    let mut usage = Vec::new();
    for reference in &references {
        let entity = match ctx
            .entity_access
            .load(&principal, reference.entity_id, Operation::View)
            .await
        {
            // A file only the item's pending version uses is that version's content: named
            // only to those who may see it (seventeenth review H9).
            Ok(entity)
                if entity.pending.is_some()
                    && !mentions(&Value::Object(entity.fields.clone()), file.id)
                    && !ctx
                        .entity_access
                        .may_view_unpublished(&principal, &entity)
                        .await? =>
            {
                None
            }
            // A file only an earlier revision names is that revision's content: named, like a
            // pending version's, only to those who may see more than the published item.
            Ok(entity)
                if reference.field_name == corlith_media::REVISION
                    && !ctx
                        .entity_access
                        .may_view_unpublished(&principal, &entity)
                        .await? =>
            {
                None
            }
            Ok(entity) => Some(json!({
                "id": entity.id,
                "title": entity.title,
                "entity_type": entity.entity_type,
            })),
            Err(Error::NotFound(_) | Error::AccessDenied(_)) => None,
            Err(error) => return Err(error.into()),
        };
        usage.push(Usage {
            entity_type: reference.entity_type.clone(),
            field: reference.field_name.clone(),
            entity,
        });
    }
    let owner = usernames(&ctx, [file.owner_id]).await?;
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
                .value("can_delete", references.is_empty()),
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
