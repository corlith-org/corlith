//! Translations of an item: `Admin/Content/Translations` (one row per configured language)
//! and adding a translation through the content form (`Admin/Content/Form` with a
//! `translation` prop). Editing and deleting a translation are the content form's and the
//! content list's own routes on the translation's id: it is an item row like any other, held
//! to the same access and author rules (`corlith_kernel::language::translation`).

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, Text, msg};
use corlith_entity::Entity;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::language::translation;
use corlith_kernel::{AppContext, LargeInput, Operation, Principal, Target};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::content::{EntityInput, entry_form_prop, form, offered_fields, requested_form};
use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, done, entity_type, parse_id};
use crate::view::{entity_errors, entity_view};

/// `/admin/content/<type>/<item>/translations`.
pub fn overview_url(entity_type: &str, item: Uuid) -> String {
    format!("/admin/content/{entity_type}/{item}/translations")
}

/// The `translation` prop of the content form for `entity` (a stored translation, or an
/// unsaved one being added), `null` for an original.
pub async fn form_prop(
    ctx: &AppContext,
    entity: &Entity,
    adding: bool,
) -> corlith_core::Result<Value> {
    let Some(original_id) = entity.translation_of else {
        return Ok(Value::Null);
    };
    let settings = ctx.languages.settings().await?;
    let original = ctx.entities.get_raw(original_id).await?;
    let language = settings.language(&entity.language);
    let outdated = if adding {
        false
    } else {
        translation::states(&ctx.db, original_id)
            .await?
            .iter()
            .any(|state| state.translation_id == entity.id && state.outdated)
    };
    Ok(json!({
        "mode": if adding { "add" } else { "edit" },
        "action": if adding {
            format!("{}/{}", overview_url(entity.entity_type.as_str(), original_id), entity.language)
        } else {
            format!("/admin/content/{}/{}", entity.entity_type, entity.id)
        },
        "language": {
            "code": entity.language,
            "name": language.map_or_else(|| entity.language.clone(), |language| language.name.clone()),
            "dir": language.map_or("ltr", |language| language.direction.as_str()),
        },
        "original": {
            "id": original.id,
            "title": original.title,
            "language": translation::original_language(&original, &settings),
        },
        "overview": overview_url(entity.entity_type.as_str(), original_id),
        "outdated": outdated,
    }))
}

/// `Admin/Content/Translations`.
pub async fn overview(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let (original, rows) = translation::overview(&ctx, &principal, parse_id(&id)?).await?;
    if original.entity_type != entity_type {
        return Err(Error::not_found("page").into());
    }
    let settings = ctx.languages.settings().await?;
    inertia
        .render(
            "Admin/Content/Translations",
            Props::new()
                .value("entity_type", &entity_type)
                .value(
                    "item",
                    json!({
                        "id": original.id,
                        "title": original.title,
                        "subtype": original.subtype,
                        "language": translation::original_language(&original, &settings),
                    }),
                )
                .value("languages", rows),
        )
        .await
}

/// The unsaved translation of `original` into `code` the add form starts from: the original's
/// title and per-language values as the principal may see them, unpublished.
async fn unsaved(
    ctx: &AppContext,
    principal: &Principal,
    original: &Entity,
    code: &str,
) -> corlith_core::Result<Entity> {
    let subtype = ctx
        .subtypes
        .get(&original.entity_type, &original.subtype)
        .await?;
    let visible = ctx
        .display
        .restrict(principal, original, original, &subtype)
        .await?;
    let mut draft = visible;
    draft
        .fields
        .retain(|name, _| subtype.field(name).is_some_and(|field| field.per_language));
    draft.translation_of = Some(original.id);
    draft.language = code.to_owned();
    draft.status = false;
    Ok(draft)
}

/// The original `id` of the type in the path, if the principal may view it, and a language
/// the item may be translated into. An item the principal may not view is answered exactly as
/// one that does not exist, before anything else is decided about it (twenty-first review M2).
async fn target(
    ctx: &AppContext,
    principal: &Principal,
    kind: &str,
    id: &str,
    code: &str,
) -> Result<Entity, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(ctx, kind)?;
    let not_found = || HttpError::from(Error::not_found("page"));
    let original = match ctx.entities.get_raw(parse_id(id)?).await {
        Ok(original) => original,
        Err(Error::NotFound(_)) => return Err(not_found()),
        Err(error) => return Err(error.into()),
    };
    if original.entity_type != entity_type
        || original.is_translation()
        || !ctx
            .entity_access
            .allows(principal, Operation::View, &Target::entity(&original))
            .await?
    {
        return Err(not_found());
    }
    let settings = ctx.languages.settings().await?;
    if settings.language(code).is_none()
        || translation::original_language(&original, &settings) == code
    {
        return Err(Error::not_found("page").into());
    }
    Ok(original)
}

/// `Admin/Content/Form` adding a translation of item `id` into `lang`.
pub async fn new_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id, code)): Path<(String, String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let original = target(&ctx, &principal, &kind, &id, &code).await?;
    // Who may add it (the original's editors and the language's translators) is the save's
    // decision; the form needs a view of the original at least.
    let (_, rows) = translation::overview(&ctx, &principal, original.id).await?;
    if !rows.iter().any(|row| row.code == code && row.can_add) {
        return Err(Error::access_denied(
            Text::from(msg!("admin-translations-forbidden", code = code)).current(),
        )
        .into());
    }
    let draft = unsaved(&ctx, &principal, &original, &code).await?;
    let subtype = ctx
        .subtypes
        .get(&original.entity_type, &original.subtype)
        .await?;
    let media = ctx.media.page_media(&subtype, &draft.fields).await?;
    let entry_form = entry_form_prop(
        &ctx,
        &principal,
        &subtype,
        Some(&draft),
        &requested_form(&params),
    )
    .await?;
    let prop = form_prop(&ctx, &draft, true).await?;
    form(
        &ctx,
        &principal,
        inertia,
        &subtype,
        Some(entity_view(&ctx, &draft).await?),
        media.files,
        entry_form,
        prop,
    )
    .await
}

/// Add the translation (`POST` of the add form); then the overview.
pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id, code)): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    let original = target(&ctx, &principal, &kind, &id, &code).await?;
    let paths = crate::content_paths::check(&ctx, &principal, &kind, &input).await?;
    let input: EntityInput = input.parse()?;
    corlith_kernel::keys::none_for_translation(input.key.as_deref())?;
    let source = input.source();
    let form_name = input.form_name();
    let (mut edit, _) = input.edit();
    let subtype = ctx
        .subtypes
        .get(&original.entity_type, &original.subtype)
        .await?;
    let draft = unsaved(&ctx, &principal, &original, &code).await?;
    // Held to the translation's form: its per-language fields only.
    edit.fields = offered_fields(
        &ctx,
        &principal,
        &subtype,
        Some(&Entity {
            fields: serde_json::Map::new(),
            ..draft
        }),
        &form_name,
        std::mem::take(&mut edit.fields),
    )
    .await
    .map_err(entity_errors)?;
    let created = corlith_kernel::paths::by_form(translation::add(
        &ctx,
        &principal,
        original.id,
        &code,
        source.as_deref(),
        edit,
    ))
    .await
    .map_err(entity_errors)?;
    let address = crate::content_paths::apply(&ctx, &principal, &created, paths).await?;
    done(
        &inertia,
        &session,
        crate::content_paths::with_address(
            msg!("admin-translation-added", title = created.title),
            address,
        ),
        &overview_url(original.entity_type.as_str(), original.id),
    )
    .await
}
