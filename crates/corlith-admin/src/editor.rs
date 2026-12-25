//! The content editor's server side: working copies (autosave), the live preview, and
//! scheduled publishing (`Admin/Content/Scheduled`). The rules live in
//! `corlith_kernel::editorial`; these handlers parse, gate on `admin.access` and shape answers.
//!
//! * `POST …/working-copy` saves the requesting account's working copy (JSON, CSRF-checked like
//!   every unsafe request; rate-limited per account) and answers `{saved_at, conflict}`;
//!   `POST …/working-copy/discard` deletes it.
//! * `GET …/preview?presentation=` renders the requesting account's own working copy through
//!   the public page pipeline as `Site/Preview`: `Cache-Control: no-store`,
//!   `X-Robots-Tag: noindex, nofollow`, page metadata `noindex`. There is no id of the copy in
//!   the address: another account asking gets its own copy or nothing (not found).
//! * `PUT /admin/content/{type}/{id}/schedule` sets or clears publish-at and unpublish-at
//!   (times in the site's zone, stored in UTC).

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderValue;
use axum::http::header::CACHE_CONTROL;
use axum::response::Response;
use corlith_core::{Error, Identifier, msg};
use corlith_entity::Subtype;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::display::Kind;
use corlith_kernel::editorial::schedule::{self, Action};
use corlith_kernel::editorial::working::{self, Draft, Subject};
use corlith_kernel::editorial::{self as editorial, PUBLISHING_ADMINISTER, PUBLISHING_SCHEDULE};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::permissions::{ADMIN_ACCESS, CONFIG_ADMINISTER};
use crate::presented::{Finished, finish_page};
use crate::support::{Params, done, entity_type, parse_id, text};
use crate::view::{SubtypeView, entity_view};

/// The page listing scheduled changes.
pub const SCHEDULED_URL: &str = "/admin/scheduled";
/// Where the site's time zone is set, among the site settings.
pub const TIME_ZONE_SETTINGS: &str = "/admin/config#time-zone";

/// An autosave: the content form's values and what they were based on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkingCopyInput {
    #[serde(default)]
    title: String,
    #[serde(default)]
    published: bool,
    #[serde(default)]
    fields: Map<String, Value>,
    #[serde(default)]
    revision_id: Option<Uuid>,
    #[serde(default)]
    entry_form: Option<String>,
    /// When the copy was saved that this window has seen last.
    #[serde(default)]
    saved_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// A copy to be thrown away: the one this window has seen, and no other.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscardInput {
    #[serde(default)]
    saved_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn item_subject(ctx: &AppContext, kind: &str, id: &str) -> Result<Subject, HttpError> {
    Ok(Subject::Item {
        entity_type: entity_type(ctx, kind)?,
        id: parse_id(id)?,
    })
}

fn new_subject(ctx: &AppContext, kind: &str, subtype: &str) -> Result<Subject, HttpError> {
    Ok(Subject::New {
        entity_type: entity_type(ctx, kind)?,
        subtype: Identifier::new(subtype).map_err(|_| Error::not_found("page"))?,
    })
}

async fn save(
    ctx: &AppContext,
    principal: &Principal,
    subject: Subject,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: WorkingCopyInput = input.parse()?;
    let form = input
        .entry_form
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(corlith_display::DEFAULT_FORM)
        .to_owned();
    let saved = working::save(
        ctx,
        principal,
        &subject,
        &form,
        input.revision_id,
        input.saved_at,
        Draft {
            title: input.title,
            published: input.published,
            fields: input.fields,
        },
    )
    .await?;
    Ok(Json(json!({
        "id": saved.id,
        "saved_at": saved.saved_at,
        "conflict": saved.conflict,
    })))
}

pub async fn save_item(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    let subject = item_subject(&ctx, &kind, &id)?;
    save(&ctx, &principal, subject, input).await
}

pub async fn save_new(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, subtype)): Path<(String, String)>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    let subject = new_subject(&ctx, &kind, &subtype)?;
    save(&ctx, &principal, subject, input).await
}

pub async fn discard_item(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let subject = item_subject(&ctx, &kind, &id)?;
    let sent: DiscardInput = input.parse()?;
    let discarded = working::discard_seen(&ctx, &principal, &subject, sent.saved_at).await?;
    Ok(Json(json!({ "discarded": discarded })))
}

pub async fn discard_new(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, subtype)): Path<(String, String)>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let subject = new_subject(&ctx, &kind, &subtype)?;
    let sent: DiscardInput = input.parse()?;
    let discarded = working::discard_seen(&ctx, &principal, &subject, sent.saved_at).await?;
    Ok(Json(json!({ "discarded": discarded })))
}

pub async fn preview_item(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let subject = item_subject(&ctx, &kind, &id)?;
    preview(&ctx, &principal, subject, &params, inertia).await
}

pub async fn preview_new(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, subtype)): Path<(String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let subject = new_subject(&ctx, &kind, &subtype)?;
    preview(&ctx, &principal, subject, &params, inertia).await
}

/// `Site/Preview`: the requesting account's working copy of `subject`, unsaved, through the
/// public page pipeline in presentation `?presentation=` (default `full`).
async fn preview(
    ctx: &AppContext,
    principal: &Principal,
    subject: Subject,
    params: &Params,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    // `present` handlers are told it is a preview, and its text is rendered uncached.
    corlith_kernel::display::as_preview(render_preview(ctx, principal, subject, params, inertia))
        .await
}

async fn render_preview(
    ctx: &AppContext,
    principal: &Principal,
    subject: Subject,
    params: &Params,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let (item, subtype) = working::preview_item(ctx, principal, &subject).await?;
    let new = matches!(subject, Subject::New { .. });
    let name = match text(params, "presentation") {
        name if name.is_empty() => corlith_display::FULL.to_owned(),
        name => name,
    };
    // Field access is decided on the item as stored (or, for a new one, an unsaved one).
    let decided_on = if new {
        corlith_kernel::display::unsaved_item(&subtype, principal)
    } else {
        ctx.entities.get_raw(item.id).await?
    };
    // A translation is previewed as its item in its language: completed with the original's
    // shared values the account may see on the original (and nothing of an original it may
    // not view; thirteenth review D3).
    let item = if decided_on.is_translation() {
        corlith_kernel::language::translation::completed(ctx, principal, &decided_on, &item)
            .await?
            .ok_or_else(|| Error::not_found("page"))?
    } else {
        item
    };
    let mut presented =
        crate::presented::present_as(ctx, principal, &item, &decided_on, &subtype, &name).await?;
    // Only files the stored item already shows them, or that they may view (twelfth review C1).
    let media = ctx
        .media
        .previewable(
            ctx,
            principal,
            &subtype,
            (!new).then_some(&decided_on),
            presented.media.files.clone(),
        )
        .await?;
    let fields = BTreeMap::from([(item.id, presented.entity.fields.clone())]);
    let Finished {
        markup,
        urls,
        outline,
    } = finish_page(ctx, &mut presented.tree, &[], &fields).await?;
    let entity = serde_json::to_value(entity_view(ctx, &presented.entity).await?)
        .map_err(Error::internal)?;
    let page = if new {
        LayoutPage::Page {
            path: "/",
            title: &item.title,
        }
    } else {
        LayoutPage::Entity {
            entity: &entity,
            outline: &outline,
        }
    };
    let display = serde_json::to_value(&presented.tree).map_err(Error::internal)?;
    let layout = paths::layout(ctx, principal, page);
    let mut layout = corlith_kernel::design::live::round(Some(&display), layout).await?;
    if let Some(meta) = layout.get_mut("meta").and_then(Value::as_object_mut) {
        meta.insert("noindex".to_owned(), Value::Bool(true));
    }
    let presentations: Vec<Value> = ctx
        .display
        .names(Kind::Presentation, &subtype)
        .await?
        .into_iter()
        .map(|(name, _)| json!({ "name": name }))
        .collect();
    let edit_url = match &subject {
        Subject::Item { entity_type, id } => format!("/admin/content/{entity_type}/{id}/edit"),
        Subject::New {
            entity_type,
            subtype,
        } => format!("/admin/content/{entity_type}/new/{subtype}"),
    };
    let tree = serde_json::to_value(&presented.tree).map_err(Error::internal)?;
    let shown = [("display", &tree), ("layout", &layout)];
    let styles = corlith_kernel::design::serve::page_styles(
        &shown
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.clone()))
            .collect(),
    );
    let mut props = Props::new();
    if let Some(styles) = styles {
        props = props.value("page_styles", styles);
    }
    let mut response = inertia
        .render(
            "Site/Preview",
            props
                .value("subtype", SubtypeView::from(&subtype))
                .value("entity", entity)
                .value("display", tree)
                .value("byline", presented.byline)
                .value("media", Value::Object(media))
                .value("markup", markup)
                .value("urls", urls)
                .value("layout", layout)
                .value(
                    "preview",
                    json!({
                        "presentation": name,
                        "presentations": presentations,
                        "edit_url": edit_url,
                    }),
                ),
        )
        .await?;
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    Ok(response)
}

// ---------------------------------------------------------------------------------------
// The content form's props and what happens after a save
// ---------------------------------------------------------------------------------------

/// The content form's editor props: the requesting account's working copy (`working_copy`,
/// with whether the item changed since it was made), the composer's rules per composition
/// field (`composition`) and, for an item, its schedule (`schedule`).
pub async fn form_props(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    item: Option<Uuid>,
    offered: &BTreeSet<String>,
) -> corlith_core::Result<Vec<(&'static str, Value)>> {
    let subject = match item {
        Some(id) => Subject::Item {
            entity_type: subtype.entity_type.clone(),
            id,
        },
        None => Subject::New {
            entity_type: subtype.entity_type.clone(),
            subtype: subtype.name.clone(),
        },
    };
    let mut copy = working::find(ctx, principal, &subject).await?;
    let saved_at = working::last_saved(ctx, principal, &subject).await?;
    // A copy that only a preview was made of has nothing to continue with.
    if let (Some(found), Some(id)) = (&copy, item) {
        let (_, latest) = ctx.entity_access.load_latest(principal, id).await?;
        if found.draft.says_what(&latest) {
            copy = None;
        }
    }
    // Only the fields the form offers (a field hidden by field access is not even named).
    let mut composition = corlith_kernel::composition::form_props(ctx, principal, subtype).await?;
    if let Value::Object(map) = &mut composition {
        map.retain(|field, _| offered.contains(field));
    }
    let mut props = vec![
        (
            "working_copy",
            copy.map_or(Ok(Value::Null), serde_json::to_value)
                .map_err(Error::internal)?,
        ),
        ("draft_saved_at", json!(saved_at)),
        ("composition", composition),
    ];
    if let Some(id) = item {
        props.push(("schedule", schedule_props(ctx, principal, id).await?));
    }
    Ok(props)
}

/// The editor props of a form adding a translation: what the composer offers its fields, and
/// no working copy or schedule (the translation exists once it is saved).
pub async fn translation_form_props(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    offered: &BTreeSet<String>,
) -> corlith_core::Result<Vec<(&'static str, Value)>> {
    let mut composition = corlith_kernel::composition::form_props(ctx, principal, subtype).await?;
    if let Value::Object(map) = &mut composition {
        map.retain(|field, _| offered.contains(field));
    }
    Ok(vec![
        ("working_copy", Value::Null),
        ("draft_saved_at", Value::Null),
        ("composition", composition),
    ])
}

async fn schedule_props(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
) -> corlith_core::Result<Value> {
    let settings = editorial::settings(ctx).await?;
    let pending = schedule::pending_for(ctx, id).await?;
    let revision = ctx.entities.get_raw(id).await?.latest_revision_id();
    let at = |action: Action| {
        pending
            .iter()
            .find(|schedule| schedule.action == action)
            .map(|schedule| {
                json!({
                    "at": schedule.run_at,
                    "local": settings.local(schedule.run_at),
                    // Set on the item as it is now; otherwise a publish waits for being
                    // set again (see `schedule`).
                    "current": schedule.base_revision == Some(revision),
                })
            })
            .unwrap_or(Value::Null)
    };
    Ok(json!({
        "allowed": principal.can(PUBLISHING_SCHEDULE),
        "time_zone": settings.time_zone,
        // What the schedule form sends back: a schedule binds to the revision its author saw.
        "revision_id": revision,
        "publish": at(Action::Publish),
        "unpublish": at(Action::Unpublish),
    }))
}

/// After the content form saved `subtype`'s item `item` (or created one): the account's working
/// copy of it is done with, if it is the one the form has seen last (saved at `seen`). One that
/// another window has saved since holds work this save knows nothing of: it stays.
pub async fn after_save(
    ctx: &AppContext,
    principal: &Principal,
    subtype_entity_type: &Identifier,
    subtype: &Identifier,
    item: Option<Uuid>,
    seen: Option<chrono::DateTime<chrono::Utc>>,
) {
    let subject = match item {
        Some(id) => Subject::Item {
            entity_type: subtype_entity_type.clone(),
            id,
        },
        None => Subject::New {
            entity_type: subtype_entity_type.clone(),
            subtype: subtype.clone(),
        },
    };
    match working::discard_seen(ctx, principal, &subject, seen).await {
        // Another window's.
        Ok(_) | Err(Error::Validation(_)) => {}
        Err(error) => {
            tracing::warn!(%error, "the working copy of a saved item could not be deleted");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Scheduled publishing
// ---------------------------------------------------------------------------------------

/// `{publish_at, unpublish_at, revision_id}`: wall-clock times in the site's zone, empty to
/// clear, and the revision of the item the form was rendered with (a schedule binds to what
/// its author saw; thirteenth review D11).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleInput {
    #[serde(default)]
    publish_at: Option<String>,
    #[serde(default)]
    unpublish_at: Option<String>,
    #[serde(default)]
    revision_id: Option<String>,
    /// The zone the form showed its times in; refused when the site has another since.
    #[serde(default)]
    time_zone: Option<String>,
}

pub async fn save_schedule(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(PUBLISHING_SCHEDULE)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let id = parse_id(&id)?;
    let input: ScheduleInput = input.parse()?;
    let settings = editorial::settings(&ctx).await?;
    let mut errors = corlith_core::ValidationErrors::new();
    if (input.time_zone.as_ref()).is_some_and(|zone| *zone != settings.time_zone) {
        let zone = settings.time_zone;
        return Err(Error::invalid(
            "publish_at",
            msg!("admin-schedule-zone-changed", zone = zone),
        )
        .into());
    }
    let mut wanted = Vec::new();
    for (action, field, text) in [
        (Action::Publish, "publish_at", &input.publish_at),
        (Action::Unpublish, "unpublish_at", &input.unpublish_at),
    ] {
        let text = text.as_deref().map(str::trim).unwrap_or_default();
        if text.is_empty() {
            wanted.push((action, None));
            continue;
        }
        match settings.parse_local(text) {
            Ok(at) => wanted.push((action, Some(at))),
            Err(problem) => {
                errors.add(field, problem);
            }
        }
    }
    let current = schedule::pending_for(&ctx, id).await?;
    // The times the item will have: an unpublish must follow a publish (twelfth review C12).
    let effective = |action: Action| {
        wanted
            .iter()
            .find(|(wanted, _)| *wanted == action)
            .map(|(_, at)| *at)
            .unwrap_or_else(|| {
                current
                    .iter()
                    .find(|s| s.action == action)
                    .map(|s| s.run_at)
            })
    };
    if let (Some(publish), Some(unpublish)) =
        (effective(Action::Publish), effective(Action::Unpublish))
        && unpublish <= publish
    {
        errors.add(
            "unpublish_at",
            msg!("admin-schedule-unpublish-after-publish"),
        );
    }
    errors.into_result()?;
    let actor = principal.actor();
    // Saving the schedule again confirms it for the item as its author saw it: a publish
    // schedule publishes the revision the form was rendered with, and is refused when the
    // item changed since (twelfth review C6, thirteenth review D11).
    let seen = input
        .revision_id
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            Uuid::parse_str(text)
                .map_err(|_| Error::invalid("revision_id", msg!("admin-not-a-revision")))
        })
        .transpose()?;
    for (action, at) in wanted {
        let unchanged = match at {
            None => !current.iter().any(|s| s.action == action),
            Some(at) => current.iter().any(|s| {
                s.action == action && s.run_at == at && seen.is_some() && s.base_revision == seen
            }),
        };
        if unchanged {
            continue;
        }
        schedule::set(&ctx, &principal, &actor, &entity_type, id, action, at, seen).await?;
    }
    done(
        &inertia,
        &session,
        msg!("admin-schedule-saved"),
        &format!("/admin/content/{entity_type}/{id}/edit"),
    )
    .await
}

/// `Admin/Content/Scheduled`: the pending scheduled changes of the items the account may view,
/// soonest first, in the site's time zone; the zone itself (changed by `publishing.administer`).
pub async fn scheduled(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let settings = editorial::settings(&ctx).await?;
    let list = schedule::pending_list(&ctx, &principal).await?;
    let ids: BTreeSet<Uuid> = list.iter().map(|(s, _)| s.scheduled_by).collect();
    let names = crate::view::usernames(&ctx, ids.into_iter().map(Some)).await?;
    let items: Vec<Value> = list
        .into_iter()
        .map(|(schedule, title)| {
            json!({
                "id": schedule.id,
                "item": schedule.entity_id,
                "entity_type": schedule.entity_type,
                "title": title,
                "action": schedule.action,
                "run_at": schedule.run_at,
                "local": settings.local(schedule.run_at),
                "scheduled_by": names.get(&schedule.scheduled_by),
                "edit_url": format!("/admin/content/{}/{}/edit", schedule.entity_type, schedule.entity_id),
            })
        })
        .collect();
    inertia
        .render(
            "Admin/Content/Scheduled",
            Props::new()
                .value("items", items)
                .value("time_zone", &settings.time_zone)
                .value("can_administer", principal.can(PUBLISHING_ADMINISTER))
                .value(
                    "settings_url",
                    principal
                        .can(CONFIG_ADMINISTER)
                        .then_some(TIME_ZONE_SETTINGS),
                ),
        )
        .await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsInput {
    time_zone: String,
}

pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let input: SettingsInput = input.parse()?;
    let before = editorial::settings(&ctx).await?.time_zone;
    let saved = editorial::save_settings(
        &ctx,
        &principal.actor(),
        editorial::Settings {
            time_zone: input.time_zone.trim().to_owned(),
        },
    )
    .await?;
    // What is planned keeps its moment, which the new clock shows as another time of day.
    let planned = if saved.time_zone == before {
        0
    } else {
        schedule::pending_count(&ctx).await?
    };
    let zone = saved.time_zone;
    let said = if planned == 0 {
        msg!("admin-schedule-time-zone-saved", zone = zone)
    } else {
        msg!(
            "admin-schedule-time-zone-saved-planned",
            zone = zone,
            planned = planned
        )
    };
    let back = if principal.can(CONFIG_ADMINISTER) {
        crate::config::INDEX
    } else {
        SCHEDULED_URL
    };
    done(&inertia, &session, said, back).await
}
