//! An item's translations as sub-resources of the item
//! (`/api/v1/types/{type}/items/{id}/translations[/{language}]`), through exactly the path the
//! admin's translation form takes: `crate::language::translation::add` and `save_moving` (the
//! entity access rules — the subtype's `translate_own`/`translate_any` with the language's
//! `language.<code>.translate`, or edit rights on the item; the original's `update` hooks; only
//! an editor of the item publishes a translation of an unpublished item — then the one save
//! pipeline with its hooks, validation, field access, text formats and the media writer rule as
//! the author, review stages, the outdated state), held to the entry form a translation offers
//! (its per-language fields only: a shared field, or one the caller may not see, is 422 —
//! never dropped silently).
//!
//! **Existence.** The item comes first: an item the caller may not view is not found, whatever
//! its translations. Then only a translation the caller may view is ever looked at
//! ([`translation::visible_translation_in`]): one it may not view answers exactly like one that
//! does not exist — status, headers and body. A write's right is decided on the item alone
//! before the slot is read (`EntityAccess::authorize_versions`, twenty-third review P1): a
//! caller who may not change or delete versions of the item in that language is refused (403)
//! before its body is read, and no decision or hook call is made on a translation it cannot
//! see. Only then is the slot looked at: a read or a delete of a hidden translation is not
//! found; a `PUT` to it is an add, whose own decision (`authorize_translation`) comes before
//! `If-Match`, the title, the fields, the idempotency claim and the add, and whoever may add
//! learns only that the language is taken (422 on `language`), whatever the hidden translation
//! is (twenty-first review M1). A `source_language` the caller may not view is no source (M2).
//! A caller who may view a translation but not change it gets 403. A language the site does
//! not have is not found.

use axum::http::header::{IF_MATCH, LOCATION};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_api::input::{TranslationBody, known_fields, merge};
use corlith_api::shape;
use corlith_api::{ApiError, Code, body};
use corlith_auth::Principal;
use corlith_core::{Error, msg};
use corlith_entity::{Entity, Subtype};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::framework_error;
use super::handlers::{
    Call, Claim, claim, credential_key, hidden, idempotency_key, if_match, json, may_write,
    move_request, offered_fields, served_in, settle, viewable, visible_type, with_etag,
};
use crate::access::{Operation as Access, Target};
use crate::context::AppContext;
use crate::language::translation;

type Outcome = std::result::Result<Response, ApiError>;

/// The item of the call (as stored), if the caller may view it; else not found.
async fn item(call: &Call) -> std::result::Result<(Subtype, Entity), ApiError> {
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    viewable(call.ctx(), call.principal(), &subtype, id).await?;
    let stored = call
        .ctx()
        .entities
        .get_raw(id)
        .await
        .map_err(framework_error)?;
    Ok((subtype, stored))
}

/// The language in the path: one the site has (else not found).
async fn path_language(call: &Call) -> std::result::Result<String, ApiError> {
    let settings = call
        .ctx()
        .languages
        .settings()
        .await
        .map_err(framework_error)?;
    let code =
        crate::language::code::parse(call.param("language")).map_err(|_| ApiError::not_found())?;
    settings
        .language(&code)
        .map(|language| language.code.clone())
        .ok_or_else(ApiError::not_found)
}

/// `original`'s translation into `code` as stored, when the caller may view it; `None` when
/// there is none or the caller may not view it (the two are answered alike).
async fn visible_translation(
    ctx: &AppContext,
    principal: &Principal,
    original: &Entity,
    code: &str,
) -> std::result::Result<Option<Entity>, ApiError> {
    translation::visible_translation_in(ctx, principal, original, code)
        .await
        .map_err(framework_error)
}

/// `stored` (a translation) as the caller sees it: its own title, state and per-language values
/// (after the `load` hooks, cut to the fields the caller may see on it and its original, without
/// the items a reference field names that they may not view).
async fn shown(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: &Entity,
) -> std::result::Result<Value, ApiError> {
    let loaded = ctx
        .entity_access
        .load(principal, stored.id, Access::View)
        .await
        .map_err(hidden)?;
    let editable = ctx
        .entity_access
        .allows(principal, Access::Update, &Target::entity(stored))
        .await
        .map_err(framework_error)?;
    let mut restricted = ctx
        .display
        .restrict(principal, &loaded, stored, subtype)
        .await
        .map_err(framework_error)?;
    restricted
        .fields
        .retain(|name, _| subtype.field(name).is_some_and(|field| field.per_language));
    crate::items::withhold_references(ctx, principal, &mut [(subtype, &mut restricted.fields)])
        .await
        .map_err(framework_error)?;
    if !editable {
        crate::design::render::withhold(
            &ctx.entities,
            subtype,
            stored.item_id(),
            &mut restricted.fields,
        )
        .await
        .map_err(framework_error)?;
        crate::composition::viewable_embeds(ctx, principal, subtype, &mut restricted.fields)
            .await
            .map_err(framework_error)?;
    }
    let rendered = ctx
        .text
        .rendered_fields(subtype, &restricted.fields)
        .await
        .map_err(framework_error)?;
    let original = stored.translation_of.ok_or_else(ApiError::not_found)?;
    let state = translation::states(&ctx.db, original)
        .await
        .map_err(framework_error)?
        .into_iter()
        .find(|state| state.translation_id == stored.id);
    let mut out = json!({
        "id": stored.id,
        "item": original,
        "type": stored.subtype,
        "language": stored.language,
        "source_language": state.as_ref().map(|state| state.source_language.clone()),
        "outdated": state.is_some_and(|state| state.outdated),
        "revision": stored.revision_id,
        "editable": editable,
        "title": restricted.title,
        "published": restricted.status,
        "created_at": stored.created_at,
        "updated_at": stored.updated_at,
        "fields": shape::fields(subtype, &restricted.fields, &rendered, editable, None),
    });
    if let Some(stage) = ctx
        .entity_access
        .item_stage(principal, stored)
        .await
        .map_err(framework_error)?
    {
        out["stage"] =
            serde_json::to_value(stage).map_err(|error| framework_error(Error::internal(error)))?;
    }
    Ok(out)
}

/// `{"translation"}` for `stored` with its `ETag` and `status`.
async fn respond(call: &Call, subtype: &Subtype, stored: &Entity, status: StatusCode) -> Outcome {
    let value = shown(call.ctx(), call.principal(), subtype, stored).await?;
    Ok(served_in(
        with_etag(
            json(status, &json!({ "translation": value })),
            stored.revision_id,
        ),
        [stored.language.as_str()],
    ))
}

/// `GET …/translations`: the item's language versions the caller may view.
pub(super) async fn list(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let (_, original) = item(call).await?;
    let settings = ctx.languages.settings().await.map_err(framework_error)?;
    let states = translation::states(&ctx.db, original.id)
        .await
        .map_err(framework_error)?;
    let mut items = Vec::new();
    for stored in translation::translations_of(ctx, &original)
        .await
        .map_err(framework_error)?
    {
        let target = Target::entity(&stored);
        if !ctx
            .entity_access
            .allows(principal, Access::View, &target)
            .await
            .map_err(framework_error)?
        {
            continue;
        }
        let state = states
            .iter()
            .find(|state| state.translation_id == stored.id);
        items.push(json!({
            "language": stored.language,
            "name": settings
                .language(&stored.language)
                .map_or_else(|| stored.language.clone(), |language| language.name.clone()),
            "published": stored.status,
            "outdated": state.is_some_and(|state| state.outdated),
            "source_language": state.map(|state| state.source_language.clone()),
            "revision": stored.revision_id,
            "editable": ctx
                .entity_access
                .allows(principal, Access::Update, &target)
                .await
                .map_err(framework_error)?,
            "updated_at": stored.updated_at,
        }));
    }
    Ok(json(
        StatusCode::OK,
        &json!({
            "item": original.id,
            "language": translation::original_language(&original, &settings),
            "items": items,
        }),
    ))
}

/// `GET …/translations/{language}`.
pub(super) async fn get(call: &Call) -> Outcome {
    call.no_query()?;
    let (subtype, original) = item(call).await?;
    let code = path_language(call).await?;
    let stored = visible_translation(call.ctx(), call.principal(), &original, &code)
        .await?
        .ok_or_else(ApiError::not_found)?;
    respond(call, &subtype, &stored, StatusCode::OK).await
}

/// The translation's location.
fn location(response: &mut Response, subtype: &Subtype, item: Uuid, code: &str) {
    let location = format!(
        "{}/types/{}/items/{item}/translations/{code}",
        corlith_api::BASE,
        subtype.name
    );
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(LOCATION, value);
    }
}

/// `PUT …/translations/{language}`: add the translation (201) or change it (200). Each access
/// decision is made once in the request (twenty-fourth review Q8).
pub(super) async fn put(call: &Call) -> Outcome {
    crate::access::EntityAccess::deciding_once(put_deciding(call)).await
}

async fn put_deciding(call: &Call) -> Outcome {
    call.no_query()?;
    let (subtype, original) = item(call).await?;
    // Before the language: only a writer tells a configured language from an unknown one
    // (twenty-first review M5; the admin's translation overview shows them all to writers).
    may_write(call.principal())?;
    let code = path_language(call).await?;
    // Decided on the item alone, before the body or the slot (twenty-third review P1).
    call.ctx()
        .entity_access
        .authorize_versions(call.principal(), &original, &code, Access::Update)
        .await
        .map_err(framework_error)?;
    let input: TranslationBody = body::decode(&call.body)?;
    if let Some(fields) = &input.fields {
        known_fields(&subtype, fields).map_err(framework_error)?;
    }
    // Only a translation the caller may view is looked at: one it may not view is an empty
    // slot to it (twenty-first review M1).
    let existing = visible_translation(call.ctx(), call.principal(), &original, &code).await?;
    // A retried add (its `Idempotency-Key`, no `If-Match`) is answered by the add it repeats.
    let retried = !call.headers.contains_key(IF_MATCH) && idempotency_key(&call.headers)?.is_some();
    match existing {
        Some(stored) if !retried => change(call, &subtype, &original, stored, input).await,
        existing => add(call, &subtype, &original, &code, input, existing).await,
    }
}

/// Add `original`'s translation into `code` (`If-Match` names nothing yet: given, it fails).
/// `existing`: the translation already there that the caller may view, when a request with an
/// `Idempotency-Key` that is not a retry of the add finds one (a change needs `If-Match`).
/// Whether the caller may add into `code` is decided before anything else, on the item alone:
/// a slot holding a translation the caller may not view and an empty one are answered alike
/// up to that decision, and after it only by `translation::add`'s "taken".
async fn add(
    call: &Call,
    subtype: &Subtype,
    original: &Entity,
    code: &str,
    input: TranslationBody,
    existing: Option<Entity>,
) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    let user = principal.user_id().ok_or(Code::Unauthenticated)?;
    if existing.is_none() {
        ctx.entity_access
            .authorize_translation(principal, original, code)
            .await
            .map_err(framework_error)?;
    }
    if if_match(&call.headers, false)?.is_some() {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    let title = input
        .title
        .clone()
        .ok_or_else(|| framework_error(Error::invalid("title", msg!("kernel-api-title-needed"))))?;
    if move_request(input.stage_move.as_deref(), None).is_some() {
        return Err(framework_error(Error::invalid(
            "move",
            msg!("kernel-api-translation-move-later"),
        )));
    }
    // Held to the translation's entry form: its per-language fields the caller may see.
    let unsaved = Entity {
        translation_of: Some(original.id),
        language: code.to_owned(),
        fields: Map::new(),
        status: false,
        stage: None,
        pending: None,
        ..original.clone()
    };
    let submitted = input.fields.clone().unwrap_or_default();
    let named: Vec<String> = submitted.keys().cloned().collect();
    let fields = offered_fields(
        ctx,
        principal,
        subtype,
        Some(&unsaved),
        named.iter(),
        submitted,
    )
    .await?;
    let claimed = match idempotency_key(&call.headers)? {
        Some(key) => {
            let mut hasher = Sha256::new();
            for part in [subtype.name.as_str(), &original.id.to_string(), code] {
                hasher.update(part.as_bytes());
                hasher.update(b"\0");
            }
            hasher.update(&call.body);
            let digest = hex::encode(hasher.finalize());
            let key = credential_key(&call.caller.credential, &format!("translation:{key}"));
            match claim(ctx, user, &key, &digest).await? {
                Claim::Replay(id) => return replay(call, subtype, original, id).await,
                Claim::Run(id) => Some(id),
            }
        }
        None => None,
    };
    if existing.is_some() {
        if let Some(id) = claimed {
            settle(ctx, id, None).await;
        }
        return Err(ApiError::new(Code::PreconditionRequired));
    }
    let added = translation::add(
        ctx,
        principal,
        original.id,
        code,
        input.source_language.as_deref(),
        crate::EntityEdit {
            title,
            published: input.published.unwrap_or(false),
            fields,
        },
    )
    .await;
    let created = match added {
        Ok(created) => created,
        Err(error) => {
            if let Some(id) = claimed {
                settle(ctx, id, None).await;
            }
            return Err(framework_error(error));
        }
    };
    let mut response = match respond(call, subtype, &created, StatusCode::CREATED).await {
        Ok(response) => response,
        Err(error) => {
            if let Some(id) = claimed {
                settle(ctx, id, None).await;
            }
            return Err(error);
        }
    };
    location(&mut response, subtype, original.id, code);
    if let Some(id) = claimed {
        settle(
            ctx,
            id,
            Some((StatusCode::CREATED, &json!({ "id": created.id }))),
        )
        .await;
    }
    Ok(response)
}

/// The answer to a repeated add: the translation it made, read now as the caller may see it.
async fn replay(call: &Call, subtype: &Subtype, original: &Entity, id: Uuid) -> Outcome {
    let ctx = call.ctx();
    let stored = ctx.entities.get_raw(id).await.map_err(hidden)?;
    if stored.translation_of != Some(original.id)
        || !ctx
            .entity_access
            .allows(call.principal(), Access::View, &Target::entity(&stored))
            .await
            .map_err(framework_error)?
    {
        return Err(ApiError::not_found());
    }
    let mut response = respond(call, subtype, &stored, StatusCode::CREATED).await?;
    location(&mut response, subtype, original.id, &stored.language);
    response
        .headers_mut()
        .insert("idempotent-replayed", HeaderValue::from_static("true"));
    Ok(response)
}

/// Change translation `stored` of `original`: as the admin's content form changes it (its
/// latest version for a content type with review stages, whose revision `If-Match` names).
async fn change(
    call: &Call,
    subtype: &Subtype,
    original: &Entity,
    stored: Entity,
    input: TranslationBody,
) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    if !ctx
        .entity_access
        .allows(principal, Access::View, &Target::entity(&stored))
        .await
        .map_err(framework_error)?
    {
        return Err(ApiError::not_found());
    }
    if !ctx
        .entity_access
        .allows(principal, Access::Update, &Target::entity(&stored))
        .await
        .map_err(framework_error)?
    {
        return Err(ApiError::with_message(
            Code::Forbidden,
            msg!("kernel-api-translation-forbidden"),
        ));
    }
    let expected = if_match(&call.headers, true)?.ok_or(Code::PreconditionRequired)?;
    if input.source_language.is_some() {
        return Err(framework_error(Error::invalid(
            "source_language",
            msg!("kernel-api-source-when-added"),
        )));
    }
    let staged = ctx
        .entity_access
        .stage_set_of(&stored)
        .await
        .map_err(framework_error)?
        .is_some();
    let base = if staged {
        if input
            .published
            .is_some_and(|published| published != stored.status)
        {
            return Err(framework_error(Error::invalid(
                "published",
                crate::stages::needs_a_move(),
            )));
        }
        ctx.entity_access
            .load_latest(principal, stored.id)
            .await
            .map_err(framework_error)?
            .1
    } else {
        stored.clone()
    };
    if expected != base.revision_id {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    let changed = input.fields.unwrap_or_default();
    let named: Vec<String> = changed.keys().cloned().collect();
    let merged = merge(&base.fields, changed);
    let fields = offered_fields(ctx, principal, subtype, Some(&base), named.iter(), merged).await?;
    let request = move_request(input.stage_move.as_deref(), input.note.as_deref());
    let saved = translation::save_moving(
        ctx,
        principal,
        stored.id,
        expected,
        crate::EntityEdit {
            title: input.title.unwrap_or_else(|| base.title.clone()),
            published: input.published.unwrap_or(stored.status),
            fields,
        },
        input.keep_outdated,
        request.as_ref(),
    )
    .await
    .map_err(|error| match error {
        Error::Conflict(_) => ApiError::new(Code::PreconditionFailed),
        other => framework_error(other),
    })?;
    let current = ctx
        .entities
        .get_raw(saved.id)
        .await
        .map_err(framework_error)?;
    let mut response = respond(call, subtype, &current, StatusCode::OK).await?;
    location(&mut response, subtype, original.id, &current.language);
    Ok(response)
}

/// `DELETE …/translations/{language}`: the translation only (the item and its other
/// translations stay), as the admin deletes it.
pub(super) async fn delete(call: &Call) -> Outcome {
    crate::access::EntityAccess::deciding_once(delete_deciding(call)).await
}

async fn delete_deciding(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let (_, original) = item(call).await?;
    let code = path_language(call).await?;
    let forbidden =
        || ApiError::with_message(Code::Forbidden, msg!("kernel-api-translation-forbidden"));
    // Decided on the item alone, before the slot is read (twenty-third review P1).
    ctx.entity_access
        .authorize_versions(principal, &original, &code, Access::Delete)
        .await
        .map_err(|error| match error {
            Error::AccessDenied(_) => forbidden(),
            other => framework_error(other),
        })?;
    let stored = visible_translation(ctx, principal, &original, &code)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if !ctx
        .entity_access
        .allows(principal, Access::Delete, &Target::entity(&stored))
        .await
        .map_err(framework_error)?
    {
        return Err(forbidden());
    }
    may_write(principal)?;
    if let Some(expected) = if_match(&call.headers, false)?
        && expected != stored.revision_id
    {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    ctx.entity_access
        .delete(principal, stored.id)
        .await
        .map_err(|error| match error {
            Error::Conflict(_) => {
                ApiError::with_message(Code::Conflict, msg!("kernel-api-referenced"))
            }
            Error::AccessDenied(message) => ApiError::with_message(Code::Forbidden, message),
            other => framework_error(other),
        })?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
