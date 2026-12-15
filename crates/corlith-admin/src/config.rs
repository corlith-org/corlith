//! `Admin/Config/Index`: site name and front page bundle, and configuration export and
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
use corlith_core::{Error, ValidationErrors};
use corlith_entity::ImportSummary;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::config_transfer::{self, ARCHIVE_FILE_NAME, ConfigArchive, Documents, FIELD};
use corlith_kernel::governance;
use corlith_kernel::step_up::{self, StepUp};
use corlith_kernel::{AppContext, Input, Principal, SiteConfig};
use serde::Serialize;

use crate::permissions::CONFIG_ADMINISTER;
use crate::support::{admin, done};

const INDEX: &str = "/admin/config";
/// Multipart field carrying the current password on apply.
pub const PASSWORD_FIELD: &str = "password";
/// Multipart field carrying the previewed digest on apply.
pub const DIGEST_FIELD: &str = "digest";
/// The `password` message of a failed step-up check.
pub const WRONG_PASSWORD: &str = "This is not your current password.";

/// `ImportPreview`.
#[derive(Debug, Serialize)]
pub struct ImportPreview {
    digest: String,
    created: Vec<String>,
    updated: Vec<String>,
    deleted: Vec<String>,
}

impl ImportPreview {
    fn new(archive: &ConfigArchive, summary: ImportSummary) -> Self {
        Self {
            digest: archive.digest().to_owned(),
            created: summary.created,
            updated: summary.updated,
            deleted: summary.deleted,
        }
    }
}

async fn render(
    ctx: &AppContext,
    inertia: Inertia,
    preview: Option<ImportPreview>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/Config/Index",
            Props::new()
                // Not `site`: that shared prop belongs to the kernel (tenth review A17).
                .value("site_settings", ctx.site().await?)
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
    render(&ctx, inertia, None).await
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
    done(&inertia, &session, "Configuration saved.", INDEX).await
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

/// `POST /admin/config/import/preview` (multipart `archive`): what an import would change.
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
    let actor = principal.actor().via(governance::Source::Import);
    let summary = governance::import_config(&ctx, &actor, documents, true).await?;
    render(&ctx, inertia, Some(ImportPreview::new(&archive, summary))).await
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
        errors.add(
            PASSWORD_FIELD,
            "Enter your current password to apply the import.",
        );
    }
    if upload.digest.is_empty() {
        errors.add(FIELD, "Preview the import before applying it.");
    }
    errors.into_result()?;
    let archive = config_transfer::read_archive(&upload.archive)?;
    if archive.digest() != upload.digest {
        return Err(Error::invalid(
            FIELD,
            "This is not the archive that was previewed. Preview it again.",
        )
        .into());
    }
    // Step-up: the acting user re-enters their password, under a budget of its own (not
    // the anonymous login throttle; see `corlith_kernel::step_up`).
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    match step_up::confirm_password(&ctx, user, &upload.password).await? {
        StepUp::Confirmed => {}
        StepUp::WrongPassword => {
            return Err(Error::invalid(PASSWORD_FIELD, WRONG_PASSWORD).into());
        }
        StepUp::Throttled(retry_after) => {
            return Err(Error::invalid(PASSWORD_FIELD, crate::auth::throttled(retry_after)).into());
        }
    }
    let documents = Documents::from_archive(&archive)?;
    let actor = principal.actor().via(governance::Source::Import);
    let summary = governance::import_config(&ctx, &actor, documents, false).await?;
    let changed = summary.created.len() + summary.updated.len() + summary.deleted.len();
    let message = if changed == 0 {
        "Nothing to import: the configuration already matches.".to_owned()
    } else {
        format!(
            "Configuration imported: {} created, {} updated, {} deleted.",
            summary.created.len(),
            summary.updated.len(),
            summary.deleted.len()
        )
    };
    done(&inertia, &session, message, INDEX).await
}
