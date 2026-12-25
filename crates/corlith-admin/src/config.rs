//! `Admin/Config/Index`: site name and front page subtype, and configuration export and
//! import.
//!
//! Import is two requests: a preview (the uploaded archive is checked and compared with
//! the stored configuration; nothing changes) and an apply, which sends the same archive
//! again together with the digest the preview reported and the administrator's current
//! password. The server keeps nothing between the two, so the flow works with several
//! server instances, and the digest guarantees that what is applied is exactly what was
//! previewed. An import applies completely or not at all.

use axum::body::Bytes;
use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, Text, ValidationErrors, msg};
use corlith_entity::ImportSummary;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::config_transfer::{self, ARCHIVE_FILE_NAME, ConfigArchive, Documents, FIELD};
use corlith_kernel::editorial::{self, PUBLISHING_ADMINISTER};
use corlith_kernel::governance;
use corlith_kernel::step_up::{self, StepUp};
use corlith_kernel::{AppContext, Input, Principal, SiteConfig};
use serde::Serialize;
use serde_json::{Value, json};

use crate::permissions::CONFIG_ADMINISTER;
use crate::support::{admin, done};

pub(crate) const INDEX: &str = "/admin/config";
/// Multipart field carrying the current password on apply.
pub const PASSWORD_FIELD: &str = "password";
/// Multipart field carrying the previewed digest on apply.
pub const DIGEST_FIELD: &str = "digest";
/// The `password` message of a failed step-up check.
pub fn wrong_password() -> Text {
    msg!("admin-wrong-password").into()
}

/// `ImportPreview`.
#[derive(Debug, Serialize)]
pub struct ImportPreview {
    digest: String,
    created: Vec<String>,
    updated: Vec<String>,
    deleted: Vec<String>,
    warnings: Vec<String>,
}

impl ImportPreview {
    fn new(archive: &ConfigArchive, summary: ImportSummary) -> Self {
        Self {
            digest: archive.digest().to_owned(),
            created: summary.created,
            updated: summary.updated,
            deleted: summary.deleted,
            warnings: summary.warnings,
        }
    }
}

async fn render(
    ctx: &AppContext,
    inertia: Inertia,
    principal: &Principal,
    preview: Option<ImportPreview>,
) -> Result<Response, HttpError> {
    // Public raster images of the library, newest first, for the icon.
    let images = crate::themes::public_images(ctx).await?;
    // The zone is set by whoever administers publishing, who alone is shown it here.
    let time_zone = if principal.can(PUBLISHING_ADMINISTER) {
        json!({ "chosen": editorial::chosen_zone(ctx).await? })
    } else {
        Value::Null
    };
    inertia
        .render(
            "Admin/Config/Index",
            Props::new()
                // Not `site`: that shared prop belongs to the kernel (tenth review A17).
                .value("site_settings", ctx.site().await?)
                .value("images", images)
                // What the home page can be chosen from, and the item chosen now.
                .value("home_item", corlith_kernel::home::chosen_item(ctx).await?)
                .value(
                    "home_listings",
                    corlith_kernel::home::choices(ctx)
                        .await?
                        .into_iter()
                        .map(|listing| json!({ "name": listing.name, "label": listing.label }))
                        .collect::<Vec<_>>(),
                )
                .value("time_zone", time_zone)
                .value("export_available", true)
                .value("import_preview", preview)
                .value(
                    "max_archive_bytes",
                    config_transfer::MAX_ARCHIVE_BYTES.min(ctx.body_limit),
                ),
        )
        .await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, CONFIG_ADMINISTER)?;
    render(&ctx, inertia, &principal, None).await
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, CONFIG_ADMINISTER)?;
    let input: SiteConfig = input.parse()?;
    ctx.save_site(input).await?;
    done(&inertia, &session, msg!("admin-config-saved"), INDEX).await
}

/// `GET /admin/config/export`: the archive as a download.
pub async fn export(
    State(ctx): State<AppContext>,
    principal: Principal,
) -> Result<Response, HttpError> {
    admin(&principal, CONFIG_ADMINISTER)?;
    let archive = config_transfer::export_archive(&ctx, &principal.actor()).await?;
    Ok((
        [
            (CONTENT_TYPE, "application/gzip".to_owned()),
            (
                CONTENT_DISPOSITION,
                format!("attachment; filename=\"{ARCHIVE_FILE_NAME}\""),
            ),
            (CACHE_CONTROL, "no-store".to_owned()),
        ],
        archive,
    )
        .into_response())
}

/// The text fields and the archive of an import form. Read only after the gate.
struct Upload {
    archive: Bytes,
    password: String,
    digest: String,
}

async fn upload(request: Request) -> Result<Upload, Error> {
    let problem = |message: String| Error::invalid(FIELD, message);
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|error| problem(error.body_text()))?;
    let mut upload = Upload {
        archive: Bytes::new(),
        password: String::new(),
        digest: String::new(),
    };
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| problem(error.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        let data = field
            .bytes()
            .await
            .map_err(|error| problem(error.body_text()))?;
        match name.as_str() {
            FIELD => upload.archive = data,
            PASSWORD_FIELD => upload.password = String::from_utf8_lossy(&data).into_owned(),
            DIGEST_FIELD => upload.digest = String::from_utf8_lossy(&data).trim().to_owned(),
            _ => {}
        }
    }
    Ok(upload)
}

/// The importer's actor once its account re-entered its password in this request (under the
/// step-up budget, not the anonymous login throttle; see `corlith_kernel::step_up`): the gate
/// asks for that proof of the import and of its preview alike (thirty-eighth review AE5).
async fn importer(
    ctx: &AppContext,
    principal: &Principal,
    password: &str,
) -> Result<governance::Actor, HttpError> {
    if password.is_empty() {
        return Err(
            Error::invalid(PASSWORD_FIELD, msg!("admin-config-import-password-needed")).into(),
        );
    }
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    let proof = match step_up::confirm_password(ctx, user, password).await? {
        StepUp::Confirmed(proof) => proof,
        StepUp::WrongPassword => {
            return Err(Error::invalid(PASSWORD_FIELD, wrong_password()).into());
        }
        StepUp::Throttled(retry_after) => {
            return Err(Error::invalid(PASSWORD_FIELD, crate::auth::throttled(retry_after)).into());
        }
    };
    Ok(principal
        .actor()
        .via(governance::Source::Import)
        .with_password(proof)?)
}

/// `POST /admin/config/import/preview` (multipart `archive`, `password`): what an import would
/// change. It asks for the password as the import does: a preview compares what is sent with
/// what is stored.
pub async fn preview(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    request: Request,
) -> Result<Response, HttpError> {
    admin(&principal, CONFIG_ADMINISTER)?;
    let upload = upload(request).await?;
    let archive = config_transfer::read_archive(&upload.archive)?;
    let documents = Documents::from_archive(&archive)?;
    let actor = importer(&ctx, &principal, &upload.password).await?;
    let summary = governance::preview_import(&ctx, &actor, documents).await?;
    render(
        &ctx,
        inertia,
        &principal,
        Some(ImportPreview::new(&archive, summary)),
    )
    .await
}

/// `POST /admin/config/import` (multipart `archive`, `digest`, `password`): apply.
pub async fn import(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    request: Request,
) -> Result<Response, HttpError> {
    admin(&principal, CONFIG_ADMINISTER)?;
    let upload = upload(request).await?;
    let mut errors = ValidationErrors::new();
    if upload.password.is_empty() {
        errors.add(PASSWORD_FIELD, msg!("admin-config-import-password-needed"));
    }
    if upload.digest.is_empty() {
        errors.add(FIELD, msg!("admin-config-import-preview-needed"));
    }
    errors.into_result()?;
    let archive = config_transfer::read_archive(&upload.archive)?;
    if archive.digest() != upload.digest {
        return Err(Error::invalid(FIELD, msg!("admin-config-import-not-previewed")).into());
    }
    // Step-up: the acting user re-enters their password, and the gate is shown the proof.
    let actor = importer(&ctx, &principal, &upload.password).await?;
    let documents = Documents::from_archive(&archive)?;
    let summary = governance::import_config(&ctx, &actor, documents, false).await?;
    let changed = summary.created.len() + summary.updated.len() + summary.deleted.len();
    let message = if changed == 0 {
        msg!("admin-config-import-nothing")
    } else {
        msg!(
            "admin-config-imported",
            created = summary.created.len(),
            updated = summary.updated.len(),
            deleted = summary.deleted.len()
        )
    };
    done(&inertia, &session, message, INDEX).await
}
