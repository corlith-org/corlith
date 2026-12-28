//! `Admin/Content/*`: list, create, edit, delete, revisions and revert. Every entity read
//! and write goes through the kernel's `EntityAccess`.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, Identifier, Text, msg};
use corlith_entity::{Entity, EntityQuery, Restriction, Subtype};
use corlith_http::session::{self, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::access::Target;
use corlith_kernel::display::{Kind, apply_offer};
use corlith_kernel::{AppContext, EntityEdit, LargeInput, Operation, Principal, keys};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use corlith_kernel::stages::items::MoveRequest;

use crate::permissions::{ADMIN_ACCESS, AUDIT_VIEW};
use crate::support::{Params, done, entity_type, offset, parse_id, subtype, text};
use crate::view::{
    Paginated, SubtypeView, entity_errors, entity_summaries, entity_view, subtype_views, usernames,
};

/// Items per page of the content list.
pub const PAGE_SIZE: u32 = 50;

/// The `revision_id` message of a stale edit.
pub fn stale() -> Text {
    msg!("admin-content-stale").into()
}

/// `{ title, published, fields, key?, revision_id?, entry_form?, saved_at? }`.
#[derive(Debug, Deserialize)]
pub(crate) struct EntityInput {
    #[serde(default)]
    title: String,
    #[serde(default)]
    published: bool,
    #[serde(default)]
    fields: Map<String, Value>,
    /// The item's stable key, for one that has none (`corlith_kernel::keys::asked_in_form`).
    #[serde(default)]
    pub(crate) key: Option<String>,
    #[serde(default)]
    revision_id: Option<String>,
    /// The entry form the values were entered in (`default` when absent).
    #[serde(default)]
    entry_form: Option<String>,
    /// A translation's edit leaves it marked outdated (its original changed since).
    #[serde(default)]
    keep_outdated: bool,
    /// The language a new translation was translated from (the original's when absent).
    #[serde(default)]
    source: Option<String>,
    /// A move to make with the save (a content type with review stages), and its note.
    #[serde(default, rename = "move")]
    stage_move: Option<String>,
    #[serde(default)]
    note: Option<String>,
    /// The field to go on designing once a new item is saved.
    #[serde(default)]
    design: Option<String>,
    /// When the account's working copy was saved that the form has seen last: that one is done
    /// with by the save, one another window has saved since stays.
    #[serde(default)]
    saved_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl EntityInput {
    /// The language a new translation was translated from, if the form named one.
    pub(crate) fn source(&self) -> Option<String> {
        self.source
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(str::to_owned)
    }

    /// The move the form asks for, if any.
    pub(crate) fn move_request(&self) -> Option<MoveRequest> {
        let name = self.stage_move.as_deref().map(str::trim).unwrap_or("");
        (!name.is_empty()).then(|| MoveRequest::new(name, self.note.clone().unwrap_or_default()))
    }

    pub(crate) fn edit(self) -> (EntityEdit, Option<String>) {
        (
            EntityEdit {
                title: self.title,
                published: self.published,
                fields: self.fields,
            },
            self.revision_id,
        )
    }

    pub(crate) fn form_name(&self) -> String {
        self.entry_form
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(corlith_display::DEFAULT_FORM)
            .to_owned()
    }
}

/// The name of the entry form a form page shows (`?form=`; `default` when absent).
pub(crate) fn requested_form(params: &Params) -> String {
    let name = text(params, "form");
    if name.is_empty() {
        corlith_display::DEFAULT_FORM.to_owned()
    } else {
        name
    }
}

/// `entry_form`: what the form offers (components in order, with their control, settings,
/// requiredness and texts), its sections and the other forms to switch to.
pub(crate) async fn entry_form_prop(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    entity: Option<&Entity>,
    name: &str,
) -> Result<Value, HttpError> {
    let form = ctx.display.entry_form(subtype, name).await?;
    let offer = ctx.display.offer(principal, subtype, entity, name).await?;
    let registry = ctx.display.registry();
    let components: Vec<Value> = offer
        .components
        .iter()
        .map(|offered| {
            let component = &offered.component;
            json!({
                "field": component.field,
                "input": component.input,
                "control": registry.input(component.input.as_str()).map(|input| input.control()),
                "settings": component.settings,
                "required": component.required,
                "label": component.label,
                "help": component.help,
                "placeholder": offered.placeholder,
                "section": component.section,
            })
        })
        .collect();
    let choices: Vec<Value> = ctx
        .display
        .names(corlith_kernel::display::Kind::EntryForm, subtype)
        .await?
        .into_iter()
        .map(|(name, _)| json!({ "name": name }))
        .collect();
    Ok(json!({
        "name": form.name,
        "label": form.label,
        "components": components,
        "sections": form.sections,
        "choices": choices,
    }))
}

/// The fields to save: the submission held to what entry form `name` offers `principal`
/// (fields it does not offer keep `stored`; fields it requires must have values), with new
/// terms typed into a term input that may create them created first.
pub(crate) async fn offered_fields(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    name: &str,
    submitted: Map<String, Value>,
) -> corlith_core::Result<Map<String, Value>> {
    let offer = ctx.display.offer(principal, subtype, stored, name).await?;
    // A key that is no field of the subtype at all stays, so the save reports it ("is not a
    // field of this subtype"); fields the form does not offer are held to their stored values.
    let unknown: Vec<(String, Value)> = submitted
        .iter()
        .filter(|(key, _)| subtype.field(key).is_none())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut fields = apply_offer(&offer, submitted, stored.map(|entity| &entity.fields))?;
    fields.extend(unknown);
    corlith_kernel::terms::create_typed_terms(ctx, principal, subtype, &offer, fields).await
}

fn index_path(entity_type: &Identifier) -> String {
    format!("/admin/content/{entity_type}")
}

/// Load an entity of the type in the path, authorized for `operation`.
async fn load(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    id: &str,
    operation: Operation,
) -> Result<Entity, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity = ctx
        .entity_access
        .load(principal, parse_id(id)?, operation)
        .await?;
    if &entity.entity_type != entity_type {
        return Err(Error::not_found("page").into());
    }
    Ok(entity)
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(kind): Path<String>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(&ctx, &kind)?;
    // Account cards are no content: the same answer as their other addresses here.
    if corlith_core::is_closed_entity_type(entity_type.as_str()) {
        return Err(Error::not_found("page").into());
    }
    let (columns, actions) = corlith_kernel::plugin_admin::list_parts(&ctx, &entity_type).await?;
    let subtypes = ctx.subtypes.list(&entity_type).await?;
    let mut filters =
        json!({ "subtype": "", "status": "", "stage": "", "q": text(&params, "q"), "text": "" });
    let mut query = EntityQuery::new(entity_type.clone());
    let subtype = text(&params, "subtype");
    if let Some(found) = subtypes.iter().find(|b| b.name.as_str() == subtype) {
        query = query.subtype(found.name.clone());
        filters["subtype"] = json!(subtype);
    }
    let status = text(&params, "status");
    let published = match status.as_str() {
        "published" => Some(true),
        "unpublished" => Some(false),
        _ => None,
    };
    if published.is_some() {
        filters["status"] = json!(status);
    }
    let q = text(&params, "q");
    if !q.is_empty() {
        query = query.title_contains(q);
    }
    // Review stages: the stages of the sets covering this type's subtypes. An item matches by
    // its current stage, or — for those who may view every unpublished item of the type — by
    // its pending version's stage too (whether a published item has one is not shown to
    // anyone else).
    let sets = ctx.stages.sets().await?;
    let mut stage_filters: Vec<Value> = Vec::new();
    for set in sets.into_iter().filter(|set| {
        entity_type.as_str() == corlith_kernel::stages::STAGED_TYPE
            && set
                .subtypes
                .iter()
                .any(|b| subtypes.iter().any(|subtype| &subtype.name == b))
    }) {
        // Its labels in the request's language (configuration translation).
        for stage in &ctx.stages.shown(set).await.stages {
            if !stage_filters
                .iter()
                .any(|known| known["name"] == json!(stage.name))
            {
                stage_filters.push(json!({ "name": stage.name, "label": stage.label }));
            }
        }
    }
    let stage = text(&params, "stage");
    let mut staged = None;
    if stage_filters
        .iter()
        .any(|known| known["name"] == json!(stage))
    {
        let current = Restriction::Stages(vec![stage.clone()]);
        let unpublished = corlith_kernel::access::view_permission(entity_type.as_str(), false);
        let restriction = if principal.can(&unpublished) {
            Restriction::AnyOf(vec![
                current,
                Restriction::PendingStages(vec![stage.clone()]),
            ])
        } else {
            current
        };
        query = query.restrict(restriction.clone());
        staged = Some(restriction);
        filters["stage"] = json!(stage);
    }
    // Full-text search: the items whose text the principal may see holds every word, most
    // relevant first (every result through the item's own view decision, as on the search
    // page); every language, each item once as its original. The stage filter restricts the
    // rows searched; the words are matched in the current version, which is what the index
    // holds, also where it is the pending version that has the stage.
    let words = text(&params, "text");
    if !words.is_empty() && corlith_search::settings::SEARCHED_TYPES.contains(&entity_type.as_str())
    {
        filters["text"] = json!(words);
        let parts = inertia.parts();
        let client =
            corlith_kernel::client::request_client_ip(&ctx, &parts.extensions, &parts.headers);
        ctx.search.admit(&ctx, &principal, client).map_err(|wait| {
            Error::invalid(
                "text",
                msg!(
                    "admin-search-throttled",
                    seconds = wait.as_secs().saturating_add(1)
                ),
            )
        })?;
        let page_number = offset(&params) / u64::from(PAGE_SIZE);
        let found = corlith_kernel::search::run(
            &ctx,
            &principal,
            &corlith_kernel::search::Request {
                text: &words,
                page: page_number,
                page_size: Some(PAGE_SIZE),
                languages: corlith_kernel::search::Languages::Every,
                entity_type: Some(entity_type.as_str()),
                subtype: filters["subtype"].as_str().filter(|b| !b.is_empty()),
                status: published,
                restriction: staged.as_ref(),
            },
        )
        .await?;
        let ids: Vec<uuid::Uuid> = found.hits.iter().map(|hit| hit.item_id).collect();
        let mut originals = ctx.entities.get_many_raw(&ids).await?;
        originals.sort_by_key(|item| ids.iter().position(|id| *id == item.id));
        let items = Paginated::new(
            entity_summaries(&ctx, &originals).await?,
            found.total,
            u64::from(PAGE_SIZE),
            found.page * u64::from(PAGE_SIZE),
        );
        return inertia
            .render(
                "Admin/Content/Index",
                Props::new()
                    .value("entity_type", &entity_type)
                    .value("subtypes", subtype_views(&subtypes))
                    .value("items", items)
                    .value("stages", stage_filters)
                    .value("columns", &columns)
                    .value("actions", &actions)
                    .value("filters", filters),
            )
            .await;
    }
    // Exactly the items the principal may view (own drafts included), counted the same way.
    let page = ctx
        .entity_access
        .list(&principal, query, published, offset(&params), PAGE_SIZE)
        .await?;
    let items = Paginated::from_page(&page, entity_summaries(&ctx, &page.items).await?);
    inertia
        .render(
            "Admin/Content/Index",
            Props::new()
                .value("entity_type", &entity_type)
                .value("subtypes", subtype_views(&subtypes))
                .value("items", items)
                .value("stages", stage_filters)
                .value("columns", &columns)
                .value("actions", &actions)
                .value("filters", filters),
        )
        .await
}

pub async fn create_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(&ctx, &kind)?;
    let subtype = subtype(&ctx, &entity_type, &name).await?;
    ctx.entity_access
        .authorize(
            &principal,
            Operation::Create,
            &Target::new_entity(&entity_type, &subtype.name),
        )
        .await?;
    let entry_form =
        entry_form_prop(&ctx, &principal, &subtype, None, &requested_form(&params)).await?;
    form(
        &ctx,
        &principal,
        inertia,
        &subtype,
        None,
        Map::new(),
        entry_form,
        Value::Null,
    )
    .await
}

/// `Admin/Content/Form`: the subtype, the entity (when editing), the entry form it is edited
/// in (`entry_form`), the text formats the principal may pick for formatted text (every
/// format, each marked `permitted`), the files its file and image fields reference (`media`,
/// by id), what the upload controls offer (`upload`) and, for term inputs, the term sets
/// their fields pick from (`terms`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn form(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    subtype: &Subtype,
    entity: Option<crate::view::EntityView>,
    media: Map<String, Value>,
    entry_form: Value,
    translation: Value,
) -> Result<Response, HttpError> {
    let formats = ctx.text.choices(principal).await?;
    let terms = crate::terms::form_terms(ctx, principal, subtype, &entry_form).await?;
    let subtype_definition = subtype;
    let subtype = SubtypeView::from(subtype);
    // The item's alias, page metadata and menu link (`content_paths`); a translation being
    // added starts without an alias of its own.
    let adding_translation = translation.get("mode").and_then(Value::as_str) == Some("add");
    let paths = if adding_translation {
        crate::content_paths::translation_props(None)
    } else {
        crate::content_paths::props(
            ctx,
            principal,
            &subtype.entity_type,
            &subtype.name,
            entity.as_ref().map(|entity| entity.summary.id),
        )
        .await?
    };
    // The editor's working copy, the composer's rules and the item's schedule.
    let offered: std::collections::BTreeSet<String> = entry_form["components"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|component| component["field"].as_str().map(str::to_owned))
        .collect();
    let editor = if adding_translation {
        crate::editor::translation_form_props(ctx, principal, subtype_definition, &offered).await?
    } else {
        crate::editor::form_props(
            ctx,
            principal,
            subtype_definition,
            entity.as_ref().map(|entity| entity.summary.id),
            &offered,
        )
        .await?
    };
    // The item's review stage, its moves and its history (or the starting stage of a new one;
    // a translation being added begins there too, its moves made once it is saved).
    let mut stages = match (&entity, adding_translation) {
        (Some(entity), false) => {
            let stored = ctx.entities.get_raw(entity.summary.id).await?;
            crate::stages::form_prop(ctx, principal, subtype_definition, Some(&stored)).await?
        }
        _ => crate::stages::form_prop(ctx, principal, subtype_definition, None).await?,
    };
    if adding_translation && let Value::Object(stages) = &mut stages {
        stages.insert("moves".to_owned(), json!([]));
    }
    // Keys are the originals': a translation has none, and is offered none.
    let key = if translation.is_null() {
        let id = entity.as_ref().map(|entity| entity.summary.id);
        Some(corlith_kernel::keys::form_key(ctx, principal, id).await?)
    } else {
        None
    };
    let panels = if adding_translation {
        Vec::new()
    } else {
        let (kind, name) = (&subtype_definition.entity_type, &subtype_definition.name);
        corlith_kernel::plugin_admin::panels(ctx, kind, name).await?
    };
    let mut props = Props::new()
        .value("panels", panels)
        .value("stages", stages)
        .value("subtype", subtype)
        .value("entity", entity)
        .value("entry_form", entry_form)
        .value("terms", terms)
        .value("text_formats", formats)
        .value("media", media)
        .value("upload", crate::media::upload_rules(ctx, principal))
        .value("translation", translation)
        .value("item_key", key);
    for (key, value) in paths.into_iter().chain(editor) {
        props = props.value(key, value);
    }
    inertia.render("Admin/Content/Form", props).await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let paths = crate::content_paths::check(&ctx, &principal, &kind, &input).await?;
    let input: EntityInput = input.parse()?;
    let entity_type = entity_type(&ctx, &kind)?;
    let subtype = subtype(&ctx, &entity_type, &name).await?;
    ctx.entity_access
        .authorize(
            &principal,
            Operation::Create,
            &Target::new_entity(&entity_type, &subtype.name),
        )
        .await?;
    let form_name = input.form_name();
    let request = input.move_request();
    let design = input.design.clone();
    let seen = input.saved_at;
    let key = keys::asked_in_form(
        &ctx,
        &principal,
        (&entity_type, &subtype.name),
        None,
        input.key.as_deref(),
    )
    .await?;
    let (mut edit, _) = input.edit();
    edit.fields = offered_fields(
        &ctx,
        &principal,
        &subtype,
        None,
        &form_name,
        std::mem::take(&mut edit.fields),
    )
    .await
    .map_err(entity_errors)?;
    // The form sets the alias itself, after the save (`content_paths`).
    let entity = corlith_kernel::paths::by_form(keys::create_in_form(
        &ctx,
        &principal,
        (entity_type.clone(), subtype.name),
        edit,
        request.as_ref(),
        key,
    ))
    .await
    .map_err(entity_errors)?;
    let address = crate::content_paths::apply(&ctx, &principal, &entity, paths).await?;
    crate::editor::after_save(
        &ctx,
        &principal,
        &entity.entity_type,
        &entity.subtype,
        None,
        seen,
    )
    .await;
    let designed: Vec<String> = match design {
        Some(_) => crate::design::designed_fields(&ctx, &principal, &entity)
            .await?
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect(),
        None => Vec::new(),
    };
    done(
        &inertia,
        &session,
        crate::content_paths::with_address(
            msg!("admin-content-created", title = entity.title),
            address,
        ),
        &match design {
            Some(field) if designed.contains(&field) => {
                format!(
                    "/admin/content/{entity_type}/{}/design?field={field}",
                    entity.id
                )
            }
            _ => index_path(&entity_type),
        },
    )
    .await
}

pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let stored = load(&ctx, &principal, &entity_type, &id, Operation::Update).await?;
    // An item with review stages is edited in its latest version (its pending one, for those
    // who may view the item unpublished).
    let (stored, latest) = ctx.entity_access.load_latest(&principal, stored.id).await?;
    let subtype = ctx
        .subtypes
        .get(&stored.entity_type, &stored.subtype)
        .await?;
    // Only the fields the principal may see: a field they cannot see is neither shown nor
    // offered (field access; eleventh review B5), its files neither described nor signed.
    let entity = ctx
        .display
        .restrict(&principal, &latest, &stored, &subtype)
        .await?;
    let media = ctx.media.page_media(&subtype, &entity.fields).await?;
    let entry_form = entry_form_prop(
        &ctx,
        &principal,
        &subtype,
        Some(&stored),
        &requested_form(&params),
    )
    .await?;
    let translation = crate::translations::form_prop(&ctx, &stored, false).await?;
    form(
        &ctx,
        &principal,
        inertia,
        &subtype,
        Some(entity_view(&ctx, &entity).await?),
        media.files,
        entry_form,
        translation,
    )
    .await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::Update).await?;
    let paths = crate::content_paths::check(&ctx, &principal, &kind, &input).await?;
    let input: EntityInput = input.parse()?;
    let form_name = input.form_name();
    let keep_outdated = input.keep_outdated;
    let request = input.move_request();
    let seen = input.saved_at;
    // A published item in review keeps its address, metadata and menu place until a version is
    // published (sixteenth review G2).
    corlith_kernel::paths::check_held(&ctx, entity.id, &paths, request.as_ref()).await?;
    let key = keys::asked_in_form(
        &ctx,
        &principal,
        (&entity.entity_type, &entity.subtype),
        Some(&entity),
        input.key.as_deref(),
    )
    .await?;
    let (mut edit, revision) = input.edit();
    // Held to the form: what it does not offer keeps the stored value (`entity` is the latest
    // version as stored: the pending one of an item in review stages).
    let (_, entity) = ctx.entity_access.load_latest(&principal, entity.id).await?;
    let subtype = ctx
        .subtypes
        .get(&entity.entity_type, &entity.subtype)
        .await?;
    edit.fields = offered_fields(
        &ctx,
        &principal,
        &subtype,
        Some(&entity),
        &form_name,
        std::mem::take(&mut edit.fields),
    )
    .await
    .map_err(entity_errors)?;
    let revision = match revision.as_deref().map(str::trim) {
        None | Some("") => {
            return Err(Error::invalid("revision_id", crate::support::required()).into());
        }
        Some(revision) => Uuid::parse_str(revision)
            .map_err(|_| Error::invalid("revision_id", msg!("admin-not-a-revision-id")))?,
    };
    // A translation's save also records that it is current again (unless kept outdated).
    let saved = corlith_kernel::paths::by_form(async {
        if entity.is_translation() {
            corlith_kernel::language::translation::save_moving(
                &ctx,
                &principal,
                entity.id,
                revision,
                edit,
                keep_outdated,
                request.as_ref(),
            )
            .await
        } else {
            keys::update_in_form(
                &ctx,
                &principal,
                (&entity, revision),
                edit,
                request.as_ref(),
                key,
            )
            .await
        }
    })
    .await
    .map_err(|error| match error {
        Error::Conflict(_) => Error::invalid("revision_id", stale()),
        other => entity_errors(other),
    })?;
    let address = crate::content_paths::apply(&ctx, &principal, &saved, paths).await?;
    crate::editor::after_save(
        &ctx,
        &principal,
        &saved.entity_type,
        &saved.subtype,
        Some(saved.id),
        seen,
    )
    .await;
    // A pending unpublish still runs over this save (thirteenth review D13: said, not silent).
    let notice =
        corlith_kernel::editorial::schedule::pending_unpublish_notice(&ctx, &saved).await?;
    done(
        &inertia,
        &session,
        crate::content_paths::with_address(
            msg!(
                "admin-content-saved-notice",
                title = saved.title,
                has_notice = u8::from(notice.is_some()),
                notice = notice.map(|text| text.current()).unwrap_or_default()
            ),
            address,
        ),
        &index_path(&entity_type),
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::Delete).await?;
    let deleted = match ctx.entity_access.delete(&principal, entity.id).await {
        Ok(deleted) => deleted,
        // Refused because something references it: show what does.
        // (The entity crate's message names referrers the account may not see: the References
        // page lists what they may see; twelfth review C14.)
        Err(Error::Conflict(_)) if !ctx.entities.references_to(entity.id).await?.is_empty() => {
            session::flash(
                &session,
                Flash::error(msg!("admin-content-referenced", title = entity.title)),
            )
            .await?;
            return Ok(inertia.redirect(&format!(
                "{}/{}/references",
                index_path(&entity_type),
                entity.id
            )));
        }
        Err(error) => return Err(error.into()),
    };
    done(
        &inertia,
        &session,
        msg!("admin-content-deleted", title = deleted.title),
        &index_path(&entity_type),
    )
    .await
}

/// `Admin/Content/Show`: an item as presentation `?presentation=` (default `full`) shows it to
/// the principal — the same render tree the public pages use, with the principal's field
/// access — plus the presentations to switch to.
pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::View).await?;
    let subtype = ctx
        .subtypes
        .get(&entity.entity_type, &entity.subtype)
        .await?;
    let name = match text(&params, "presentation") {
        name if name.is_empty() => corlith_display::FULL.to_owned(),
        name => name,
    };
    let presented = crate::presented::present(&ctx, &principal, &entity, &subtype, &name).await?;
    let fields = std::collections::BTreeMap::from([(entity.id, presented.entity.fields.clone())]);
    let (markup, urls) =
        crate::presented::finish(&ctx, std::slice::from_ref(&presented.tree), &fields).await?;
    let presentations: Vec<Value> = ctx
        .display
        .names(Kind::Presentation, &subtype)
        .await?
        .into_iter()
        .map(|(name, _)| json!({ "name": name }))
        .collect();
    let editable = ctx
        .entity_access
        .allows(
            &principal,
            Operation::Update,
            &Target::entity(&ctx.entities.get_raw(entity.id).await?),
        )
        .await?;
    let summary = entity_summaries(&ctx, std::slice::from_ref(&presented.entity)).await?;
    inertia
        .render(
            "Admin/Content/Show",
            Props::new()
                .value("entity", summary.first())
                .value("subtype", SubtypeView::from(&subtype))
                .value("presentation", &name)
                .value("presentations", presentations)
                .value("display", &presented.tree)
                .value("markup", markup)
                .value("urls", urls)
                .value("media", Value::Object(presented.media.files))
                .value("editable", editable),
        )
        .await
}

/// One entry of `Admin/Content/Revisions`.
#[derive(Debug, Serialize)]
struct RevisionView {
    id: Uuid,
    title: String,
    author: Option<String>,
    message: String,
    created_at: chrono::DateTime<chrono::Utc>,
    current: bool,
    /// The item's pending version (review stages).
    pending: bool,
    /// The stage the revision was saved in (review stages).
    stage: Option<String>,
    /// How it was made, as the save recorded it (`None` for a revision written before that was
    /// recorded).
    by: Option<RevisionBy>,
}

/// How a revision was made: who (by kind), through which front, with which tool, and — for a
/// reader of the audit log, who sees it there too — with which API token (its id, never its
/// secret).
#[derive(Debug, Serialize)]
struct RevisionBy {
    kind: String,
    front: Option<String>,
    tool: Option<String>,
    token: Option<Uuid>,
    /// The name of the agent, when one made it (the author is its owner).
    agent: Option<String>,
}

impl RevisionBy {
    fn of(
        attribution: &corlith_entity::Attribution,
        sees_tokens: bool,
        agents: &BTreeMap<Uuid, String>,
    ) -> Self {
        Self {
            kind: attribution.kind.clone(),
            front: attribution.front.clone(),
            tool: attribution.tool.clone(),
            token: attribution.token.filter(|_| sees_tokens),
            agent: attribution.agent.and_then(|id| agents.get(&id).cloned()),
        }
    }
}

/// The revisions of `entity` with their authors' names, the newest first, as far as `principal`,
/// who may edit it, may see them: a pending version's only when they may view the item
/// unpublished.
pub(crate) async fn seen_revisions(
    ctx: &AppContext,
    principal: &Principal,
    entity: &Entity,
) -> Result<Vec<(corlith_entity::Revision, Option<String>)>, Error> {
    let mut revisions = ctx.entities.revisions(entity.id).await?;
    let hidden = ctx
        .entity_access
        .hidden_revisions(principal, entity, &revisions)
        .await?;
    revisions.retain(|revision| !hidden.contains(&revision.id));
    let authors = usernames(ctx, revisions.iter().map(|r| r.author_id)).await?;
    Ok(revisions
        .into_iter()
        .map(|revision| {
            let author = revision.author_id.and_then(|id| authors.get(&id).cloned());
            (revision, author)
        })
        .collect())
}

pub async fn revisions(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::Update).await?;
    let revisions = seen_revisions(&ctx, &principal, &entity).await?;
    let pending = entity.pending.as_ref().map(|pending| pending.revision_id);
    let agents: Vec<Uuid> = revisions
        .iter()
        .filter_map(|(revision, _)| revision.attribution.as_ref()?.agent)
        .collect();
    let agents = corlith_kernel::governance::agents::names(&ctx, &agents).await?;
    let sees_tokens = principal.can(AUDIT_VIEW);
    let revisions: Vec<RevisionView> = revisions
        .into_iter()
        .map(|(revision, author)| RevisionView {
            by: revision
                .attribution
                .as_ref()
                .map(|attribution| RevisionBy::of(attribution, sees_tokens, &agents)),
            pending: Some(revision.id) == pending,
            stage: revision.stage.clone(),
            current: revision.id == entity.revision_id,
            author,
            id: revision.id,
            title: revision.title,
            message: revision.log,
            created_at: revision.created_at,
        })
        .collect();
    let summary = entity_summaries(&ctx, std::slice::from_ref(&entity)).await?;
    inertia
        .render(
            "Admin/Content/Revisions",
            Props::new()
                .value("entity", summary.first())
                .value("revisions", revisions),
        )
        .await
}

pub async fn revert(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id, revision)): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::Update).await?;
    let reverted = ctx
        .entity_access
        .revert(&principal, entity.id, parse_id(&revision)?)
        .await
        .map_err(entity_errors)?;
    done(
        &inertia,
        &session,
        msg!("admin-content-reverted", title = reverted.title),
        &format!("{}/{}/revisions", index_path(&entity_type), entity.id),
    )
    .await
}

/// Referrers listed on `Admin/Content/References` at most.
pub const REFERRERS_SHOWN: usize = 100;

/// One entity that references another, as far as the principal may see it.
#[derive(Debug, Serialize)]
struct ReferrerView {
    id: Uuid,
    entity_type: Identifier,
    subtype: Identifier,
    title: String,
    /// The referencing field.
    field: Identifier,
    /// Edit page, when the principal may edit it.
    edit_url: Option<String>,
}

/// `Admin/Content/References`: what references an entity (and so blocks deleting it when
/// the reference's `on_delete` is `restrict`). Referrers the principal may not view are
/// only counted.
pub async fn references(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let entity_type = entity_type(&ctx, &kind)?;
    let entity = load(&ctx, &principal, &entity_type, &id, Operation::View).await?;
    let referrers = ctx.entities.references_to(entity.id).await?;
    let ids: Vec<Uuid> = referrers.iter().map(|r| r.source_id).collect();
    let stored = ctx.entities.get_many_raw(&ids).await?;
    let mut shown = Vec::new();
    let mut hidden = 0_usize;
    for referrer in &referrers {
        let Some(source) = stored.iter().find(|e| e.id == referrer.source_id) else {
            continue;
        };
        let target = Target::entity(source);
        if shown.len() >= REFERRERS_SHOWN
            || !ctx
                .entity_access
                .allows(&principal, Operation::View, &target)
                .await?
            || !field_visible(&ctx, &principal, source, &referrer.field).await?
            // A pending version's reference is that version's content: shown only to those
            // who may see it (seventeenth review H9).
            || (referrer.pending
                && !ctx
                    .entity_access
                    .may_view_unpublished(&principal, source)
                    .await?)
        {
            hidden += 1;
            continue;
        }
        let editable = ctx
            .entity_access
            .allows(&principal, Operation::Update, &target)
            .await?;
        shown.push(ReferrerView {
            id: source.id,
            entity_type: source.entity_type.clone(),
            subtype: source.subtype.clone(),
            title: source.title.clone(),
            field: referrer.field.clone(),
            edit_url: editable
                .then(|| format!("{}/{}/edit", index_path(&source.entity_type), source.id)),
        });
    }
    let summary = entity_summaries(&ctx, std::slice::from_ref(&entity)).await?;
    inertia
        .render(
            "Admin/Content/References",
            Props::new()
                .value("entity", summary.first())
                .value("referrers", shown)
                .value("hidden", hidden),
        )
        .await
}

/// Whether `principal` may see `field` of `source` (as stored): a referrer through a field
/// they may not see is only counted, like one they may not view (eleventh review B3).
async fn field_visible(
    ctx: &AppContext,
    principal: &Principal,
    source: &Entity,
    field: &Identifier,
) -> corlith_core::Result<bool> {
    let subtype = match ctx.subtypes.get(&source.entity_type, &source.subtype).await {
        Ok(subtype) => subtype,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(ctx
        .display
        .visible_fields(principal, source, &subtype)
        .await?
        .contains(field.as_str()))
}

/// Items a reference search returns at most.
pub const REFERENCE_SEARCH_LIMIT: u32 = 20;

/// One candidate of the reference picker.
#[derive(Debug, Serialize)]
struct Candidate {
    id: Uuid,
    title: String,
    subtype: Identifier,
    published: bool,
}

/// `GET /admin/references?type=&subtypes=a,b&q=&ids=` (JSON, for the reference picker):
/// entities of `type` (in `subtypes`, if given) whose title contains `q`, or the entities
/// `ids` (to label current values), restricted like every list to what the principal may
/// view.
pub async fn reference_search(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
) -> Result<Json<serde_json::Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = entity_type(&ctx, &text(&params, "type"))?;
    let list = |key: &str| -> Vec<String> {
        text(&params, key)
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let subtypes = list("subtypes")
        .into_iter()
        .map(|name| {
            Identifier::new(name)
                .map_err(|_| Error::invalid("subtypes", msg!("admin-not-a-list-of-subtypes")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ids = list("ids")
        .into_iter()
        .take(REFERENCE_SEARCH_LIMIT as usize)
        .map(|id| {
            Uuid::parse_str(&id).map_err(|_| Error::invalid("ids", msg!("admin-not-a-list-of-ids")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut query = EntityQuery::new(entity_type)
        .subtypes(subtypes)
        .limit(REFERENCE_SEARCH_LIMIT);
    if params.contains_key("ids") {
        query = query.restrict(Restriction::Ids(ids));
    } else {
        let q = text(&params, "q");
        if !q.is_empty() {
            query = query.title_contains(q);
        }
    }
    let page = ctx.entity_access.query(&principal, query).await?;
    let items: Vec<Candidate> = page
        .items
        .into_iter()
        .map(|entity| Candidate {
            id: entity.id,
            title: entity.title,
            subtype: entity.subtype,
            published: entity.status,
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}
