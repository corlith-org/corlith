//! `Admin/Media/Renditions` and `Admin/Media/Rendition`: the image renditions of the media
//! library (`media.administer`). Every change goes through the kernel
//! (`corlith_kernel::renditions`: audited, refused where the server's settings decide, and no
//! rendition removed that a presentation names). The sample is a public picture of the library
//! as the saved rendition shows it: nothing is made of settings that are not saved.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::media::{FileView, MEDIA_ADMINISTER};
use corlith_kernel::renditions::{self, Change, MAX_LABEL_CHARS, MAX_RENDITIONS, Use};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_media::RasterFormat;
use corlith_media::rendition::{ImageRendition, MAX_OPERATIONS, MAX_SIDE};
use serde_json::{Map, Value, json};

use crate::permissions::STRUCTURE_ADMINISTER;
use crate::support::{admin, done, parse_name};

const INDEX: &str = "/admin/media/renditions";

/// A public picture of the library to show renditions on, if there is one.
async fn sample(ctx: &AppContext) -> Result<Option<FileView>, HttpError> {
    let Some(file) = ctx
        .media
        .files()
        .public_pictures(None, 1)
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    Ok(Some(ctx.media.view_now(&file).await?))
}

/// `sample` in the rendition `name`.
fn shown(sample: Option<&FileView>, name: &str) -> Value {
    let Some(file) = sample else {
        return Value::Null;
    };
    match (file.renditions.get(name), file.rendition_sizes.get(name)) {
        (Some(url), Some((width, height))) => {
            json!({ "url": url, "width": width, "height": height })
        }
        _ => Value::Null,
    }
}

/// A place naming a rendition, with its page for who may change it.
fn place(used: &Use, principal: &Principal) -> Value {
    let pages = if used.kind == "presentation" {
        "presentations"
    } else {
        "entry-forms"
    };
    let url = principal.can(STRUCTURE_ADMINISTER).then(|| {
        format!(
            "/admin/structure/{}/{}/{pages}/{}",
            used.entity_type, used.subtype, used.name
        )
    });
    json!({
        "entity_type": used.entity_type,
        "subtype": used.subtype,
        "name": used.name,
        "field": used.field,
        "url": url,
    })
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    let held = ctx.media.renditions().await?;
    let uses = renditions::uses(&ctx).await?;
    let sample = sample(&ctx).await?;
    let fixed = ctx.media.site_renditions().fixed();
    let mut rows = Vec::new();
    for rendition in held.iter() {
        let name = rendition.name.as_str();
        let used: Vec<Value> = uses
            .get(name)
            .into_iter()
            .flatten()
            .map(|used| place(used, &principal))
            .collect();
        let mut row = serde_json::to_value(rendition).map_err(Error::internal)?;
        row["used"] = json!(used);
        row["sample"] = shown(sample.as_ref(), name);
        rows.push(row);
    }
    inertia
        .render(
            "Admin/Media/Renditions",
            Props::new()
                .value("renditions", rows)
                .value("sample_file", sample.map(|file| file.filename))
                .value("fixed", fixed)
                .value("can_add", !fixed && held.len() < MAX_RENDITIONS),
        )
        .await
}

async fn form(
    ctx: &AppContext,
    rendition: Option<&ImageRendition>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let sample = sample(ctx).await?;
    let shown = rendition.map_or(Value::Null, |one| shown(sample.as_ref(), one.name.as_str()));
    inertia
        .render(
            "Admin/Media/Rendition",
            Props::new()
                .value("rendition", rendition)
                .value("sample", shown)
                .value("sample_file", sample.map(|file| file.filename))
                .value("fixed", ctx.media.site_renditions().fixed())
                .value("formats", RasterFormat::ALL)
                .value("max_side", MAX_SIDE)
                .value("max_operations", MAX_OPERATIONS)
                .value("max_label", MAX_LABEL_CHARS),
        )
        .await
}

/// The form of a new rendition.
pub async fn new(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    ctx.media.renditions().await?;
    form(&ctx, None, inertia).await
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    let name = parse_name(&name)?;
    let held = ctx.media.renditions().await?;
    let rendition = held
        .iter()
        .find(|one| one.name == name)
        .ok_or_else(|| Error::not_found("page"))?;
    form(&ctx, Some(rendition), inertia).await
}

/// `{ name?, label, operations, format, quality }`; a change takes the name from the path.
fn rendition(input: Input, name: Option<&str>) -> Result<ImageRendition, HttpError> {
    let mut document: Map<String, Value> = input.parse()?;
    if let Some(name) = name {
        document.insert("name".to_owned(), json!(name));
    }
    serde_json::from_value(Value::Object(document)).map_err(|error| {
        Error::invalid(
            "rendition",
            msg!("admin-renditions-invalid", error = error.to_string()),
        )
        .into()
    })
}

async fn save(
    ctx: AppContext,
    principal: Principal,
    made: Change,
    name: &str,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    renditions::change(&ctx, &principal.actor(), made).await?;
    done(
        &inertia,
        &session,
        msg!("admin-renditions-saved", name = name),
        INDEX,
    )
    .await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    let made = rendition(input, None)?;
    let name = made.name.to_string();
    save(ctx, principal, Change::Add(made), &name, inertia, session).await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    let made = rendition(input, Some(parse_name(&name)?.as_str()))?;
    save(
        ctx,
        principal,
        Change::Replace(made),
        &name,
        inertia,
        session,
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, MEDIA_ADMINISTER)?;
    let name = parse_name(&name)?;
    let gone = name.to_string();
    renditions::change(&ctx, &principal.actor(), Change::Remove(name)).await?;
    done(
        &inertia,
        &session,
        msg!("admin-renditions-deleted", name = gone),
        INDEX,
    )
    .await
}
