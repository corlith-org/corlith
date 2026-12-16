//! Review stages: the stage set pages (`Admin/Stages/Index`, `Admin/Stages/Form`,
//! `stages.administer`), the review queue (`Admin/Stages/Queue`), moves made from the admin,
//! and the stage part of the content form (`stages` prop). Everything is decided by
//! `corlith_kernel::stages`; this module only maps it to pages.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, MachineName, msg};
use corlith_entity::{Entity, Subtype};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::stages::items::{MoveRequest, StageView, Version};
use corlith_kernel::stages::{self, STAGES_ADMINISTER, StageSet};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{admin, done, entity_type, parse_id, parse_name};
use crate::view::usernames;

/// The stage sets page.
pub const INDEX: &str = "/admin/stages";
/// The review queue.
pub const QUEUE: &str = "/admin/review";

/// `Admin/Stages/Index`: every stage set.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    let sets = ctx.stages.sets().await?;
    inertia
        .render(
            "Admin/Stages/Index",
            Props::new()
                .value("sets", sets)
                .value("max_sets", stages::MAX_SETS),
        )
        .await
}

/// The content types a set may cover, each with the set that covers it now.
async fn content_types(ctx: &AppContext) -> corlith_core::Result<Vec<Value>> {
    let sets = ctx.stages.sets().await?;
    Ok(ctx
        .subtypes
        .list(&MachineName::new(stages::STAGED_TYPE)?)
        .await?
        .into_iter()
        .map(|subtype| {
            let set = sets
                .iter()
                .find(|set| set.subtypes.contains(&subtype.name))
                .map(|set| set.name.clone());
            json!({ "name": subtype.name, "label": subtype.label, "set": set })
        })
        .collect())
}

async fn form(
    ctx: &AppContext,
    inertia: Inertia,
    set: Option<StageSet>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/Stages/Form",
            Props::new()
                .value("set", set)
                .value("content_types", content_types(ctx).await?)
                .value(
                    "limits",
                    json!({
                        "max_stages": stages::MAX_STAGES,
                        "max_moves": stages::MAX_MOVES,
                        "max_label": stages::MAX_LABEL_CHARS,
                    }),
                ),
        )
        .await
}

/// `Admin/Stages/Form` for a new set.
pub async fn create_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    form(&ctx, inertia, None).await
}

/// `Admin/Stages/Form` for set `name`.
pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    let set = ctx
        .stages
        .get(parse_name(&name)?.as_str())
        .await?
        .ok_or_else(|| Error::not_found("stage set"))?;
    form(&ctx, inertia, Some(set)).await
}

/// `POST /admin/stages` with a set: a new one.
pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    let set: StageSet = input.parse()?;
    let saved = stages::config::save(&ctx, &principal.actor(), set, true).await?;
    done(
        &inertia,
        &session,
        msg!("admin-stages-created", label = saved.label.trim()),
        &format!("{INDEX}/{}", saved.name),
    )
    .await
}

/// `PUT /admin/stages/{name}` with the set (its name cannot change).
pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    let name = parse_name(&name)?;
    let set: StageSet = input.parse()?;
    if set.name != name {
        return Err(Error::invalid("name", msg!("admin-cannot-be-changed")).into());
    }
    let saved = stages::config::save(&ctx, &principal.actor(), set, false).await?;
    done(
        &inertia,
        &session,
        msg!("admin-stages-saved", label = saved.label.trim()),
        &format!("{INDEX}/{}", saved.name),
    )
    .await
}

/// `DELETE /admin/stages/{name}`.
pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, STAGES_ADMINISTER)?;
    let name = parse_name(&name)?;
    stages::config::delete(&ctx, &principal.actor(), name.as_str()).await?;
    done(&inertia, &session, msg!("admin-stages-deleted"), INDEX).await
}

/// `Admin/Stages/Queue`: the items awaiting a move the account may make.
pub async fn queue(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let items = ctx.entity_access.review_queue(&principal).await?;
    let items: Vec<Value> = items
        .into_iter()
        .map(|item| {
            let mut value = serde_json::to_value(&item).unwrap_or(Value::Null);
            value["edit_url"] = json!(format!(
                "/admin/content/{}/{}/edit",
                stages::STAGED_TYPE,
                item.id
            ));
            value
        })
        .collect();
    inertia
        .render("Admin/Stages/Queue", Props::new().value("items", items))
        .await
}

/// `{ move, version?, note?, revision_id }`: a move made from the admin.
#[derive(Debug, Deserialize)]
struct MoveInput {
    #[serde(rename = "move", default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    revision_id: String,
}

/// `POST /admin/content/{type}/{id}/moves`: make one of the item's moves without editing it,
/// then back to its form.
pub async fn make_move(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let id = parse_id(&id)?;
    let input: MoveInput = input.parse()?;
    let version = Version::parse(input.version.trim())
        .ok_or_else(|| Error::invalid("version", msg!("admin-stages-version-invalid")))?;
    let revision = Uuid::parse_str(input.revision_id.trim())
        .map_err(|_| Error::invalid("revision_id", msg!("admin-not-a-revision-id")))?;
    let stored = ctx.entities.get_raw(id).await?;
    if stored.entity_type != entity_type {
        return Err(Error::not_found("page").into());
    }
    let moved = ctx
        .entity_access
        .make_move(
            &principal,
            id,
            revision,
            version,
            &MoveRequest::new(input.name, input.note),
        )
        .await
        .map_err(|error| match error {
            Error::Conflict(_) => Error::invalid("revision_id", crate::content::stale()),
            other => other,
        })?;
    let stage = ctx
        .entities
        .get_raw(moved.id)
        .await
        .ok()
        .and_then(|row| row.pending.map(|pending| pending.stage).or(row.stage))
        .unwrap_or_default();
    done(
        &inertia,
        &session,
        msg!("admin-stages-moved", title = moved.title, stage = stage),
        &format!("/admin/content/{entity_type}/{id}/edit"),
    )
    .await
}

/// The `stages` prop of the content form: the item's stage, the moves the account may make
/// and its history (authors by name) — or, for a new item of a staged content type, the
/// starting stage and the moves that can be made as it is created. `Null` without stages.
pub(crate) async fn form_prop(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
) -> corlith_core::Result<Value> {
    let Some(stored) = stored else {
        let Some(set) = ctx
            .stages
            .for_subtype(&subtype.entity_type, &subtype.name)
            .await?
        else {
            return Ok(Value::Null);
        };
        // Its labels in the request's language (configuration translation).
        let set = ctx.stages.shown(set).await;
        let Some(start) = set.effective(None, false) else {
            return Ok(Value::Null);
        };
        // The creator wrote the version: moves under the own-work rule are someone else's.
        let moves: Vec<Value> = set
            .moves
            .iter()
            .filter(|mv| {
                mv.from.contains(&start.name)
                    && !mv.not_by_author
                    && principal.can(&stages::move_permission(
                        set.name.as_str(),
                        mv.name.as_str(),
                    ))
            })
            .filter_map(|mv| {
                let to = set.stage(mv.to.as_str())?;
                Some(json!({
                    "name": mv.name,
                    "label": mv.label,
                    "to": StageView::from(to),
                    "version": Version::Latest,
                    "note_required": mv.note_required,
                    "own_work": false,
                }))
            })
            .collect();
        return Ok(json!({
            "set": set.name,
            "set_label": set.label,
            "stage": StageView::from(start),
            "pending": null,
            "latest_revision_id": null,
            "moves": moves,
            "history": [],
        }));
    };
    let Some(state) = ctx.entity_access.item_stage(principal, stored).await? else {
        return Ok(Value::Null);
    };
    let history = ctx.entity_access.stage_history(principal, stored).await?;
    let authors = usernames(ctx, history.iter().map(|entry| entry.author_id)).await?;
    let history: Vec<Value> = history
        .into_iter()
        .map(|entry| {
            let author = entry.author_id.and_then(|id| authors.get(&id).cloned());
            let mut value = serde_json::to_value(&entry).unwrap_or(Value::Null);
            value["author"] = json!(author);
            value
        })
        .collect();
    let mut value = serde_json::to_value(&state).map_err(Error::internal)?;
    value["history"] = json!(history);
    Ok(value)
}
