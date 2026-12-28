//! The Page Designer's server side (docs/design/page-designer.md, section 6; docs/PAGES.md,
//! "Designer"): the page `Admin/Design/Edit`, and saving what is designed.
//!
//! The designer holds one composition field of an item, never the whole form. So its saves name
//! that field alone, and are merged here into the item (or into the account's working copy of it)
//! as it is now: the title and every other field stay as they are.
//!
//! * `POST …/design/working-copy` keeps the design in the account's working copy, the same one the
//!   content form uses: preview shows it, and the form offers to continue with it.
//! * `POST …/design/working-copy/discard` takes the design out of the working copy; the copy goes
//!   when nothing else in it differs from the item.
//! * `POST …/design` saves the item, over the revision the edit started from only.
//! * `GET …/design/revisions` and `/{revision}` are the saved versions, to look at and bring back.
//! * `POST …/design/render` is what the site puts in listings, menus and the like, for the canvas.
//! * `POST /admin/design/site-styles` saves the styles every designed page shares.
//!
//! What is read, saved and compiled is `corlith_kernel::design`'s; the form's own concerns (its
//! working copy, its messages) are here.
//!
//! Without `design.use` the words, pictures and links may change and nothing else; a design a
//! newer Corlith wrote is never saved over. Both are checked before a draft is kept too, so a draft
//! can always be published.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::request::Parts;
use axum::response::Response;
use corlith_composition::model::Part;
use corlith_composition::{CompositionSettings, OwnDesign};
use corlith_core::{Error, Identifier};
use corlith_entity::{Cardinality, Entity};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::design::live;
use corlith_kernel::design::prefs;
use corlith_kernel::design::site::{self, DESIGN_SITE_ADMINISTER, SiteStyles};
use corlith_kernel::design::starters::{self, DESIGN_STARTERS};
use corlith_kernel::design::survey::{piece_key, survey};
use corlith_kernel::design::{self, Edited};
use corlith_kernel::editorial::working::{self, Draft, Subject, WorkingCopy};
use corlith_kernel::{AppContext, Input, LargeInput, Operation, Principal};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, entity_type, parse_id, text};
use crate::view::entity_errors;

/// The item being designed, as `principal` may edit it now, and the field that is designed.
struct Designed {
    subject: Subject,
    /// The latest version of the item with the field, as the kernel gives both.
    edited: Edited,
    field: Identifier,
    settings: CompositionSettings,
}

impl Designed {
    /// The item at `kind` and `id` with its field `field` (empty: the first that can be
    /// designed). Not found when there is no such field, or the content form does not offer it.
    async fn load(
        ctx: &AppContext,
        principal: &Principal,
        kind: &str,
        id: &str,
        field: &str,
    ) -> Result<Self, HttpError> {
        principal.require(ADMIN_ACCESS)?;
        let entity_type = entity_type(ctx, kind)?;
        let stored = ctx
            .entity_access
            .load(principal, parse_id(id)?, Operation::Update)
            .await?;
        if stored.entity_type != entity_type {
            return Err(Error::not_found("page").into());
        }
        let (field, settings) = designed_fields(ctx, principal, &stored)
            .await?
            .into_iter()
            .find(|(name, _)| field.is_empty() || name.as_str() == field)
            .ok_or_else(|| Error::not_found("page"))?;
        Ok(Self {
            subject: Subject::Item {
                entity_type,
                id: stored.id,
            },
            edited: design::read(ctx, principal, stored.id, &field).await?,
            field,
            settings,
        })
    }

    fn item(&self) -> &Entity {
        &self.edited.item
    }

    /// Refuse a value `principal` may not put in the place of the stored one, or that could not
    /// be shown as it is designed.
    async fn check(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        sent: &Value,
    ) -> Result<(), Error> {
        self.edited.check(principal, &self.field, sent)?;
        design::compile_draft(ctx, principal, self.item().id, &self.field, sent).await?;
        Ok(())
    }

    /// The files `values` of the field show, for the canvas (file id → view): only those the item
    /// already shows `principal`, or that they may view anyway.
    async fn files(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        values: [&Value; 3],
    ) -> Result<Map<String, Value>, Error> {
        let mut files = Map::new();
        for value in values {
            let field = Map::from_iter([(self.field.to_string(), value.clone())]);
            files.extend(
                ctx.media
                    .page_media(&self.edited.subtype, &field)
                    .await?
                    .files,
            );
        }
        ctx.media
            .previewable(
                ctx,
                principal,
                &self.edited.subtype,
                Some(self.item()),
                files,
            )
            .await
    }

    /// The account's edit in progress: its working copy, or else the item as it is.
    fn draft(&self, copy: Option<&WorkingCopy>) -> Draft {
        copy.map_or_else(
            || Draft {
                title: self.item().title.clone(),
                published: self.item().status,
                fields: self.item().fields.clone(),
            },
            |copy| copy.draft.clone(),
        )
    }

    /// [`Self::draft`] brought to the item's latest version: whatever the account did not change
    /// since the version its copy was made from is what the item says now. A copy holds the whole
    /// form, so without this the next save would put back what someone else changed elsewhere.
    async fn draft_now(
        &self,
        ctx: &AppContext,
        copy: Option<&WorkingCopy>,
    ) -> Result<Draft, Error> {
        let mut draft = self.draft(copy);
        let Some(base) = copy.and_then(|copy| copy.base_revision) else {
            return Ok(draft);
        };
        let base = match ctx.entities.get_revision(base).await {
            Ok(base) if base.entity_id == self.item().id => base,
            Ok(_) | Err(Error::NotFound(_)) => return Ok(draft),
            Err(error) => return Err(error),
        };
        if draft.title == base.title {
            draft.title.clone_from(&self.item().title);
        }
        if draft.published == base.status {
            draft.published = self.item().status;
        }
        for (name, value) in &mut draft.fields {
            if base.fields.get(name).unwrap_or(&Value::Null) == value {
                *value = self.item().fields.get(name).cloned().unwrap_or(Value::Null);
            }
        }
        Ok(draft)
    }

    /// Keep `draft`, or no working copy at all when it differs in nothing from the item.
    async fn keep(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        copy: Option<&WorkingCopy>,
        base: Option<Uuid>,
        seen: Seen,
        draft: Draft,
    ) -> Result<Option<working::Saved>, Error> {
        if draft.says_what(self.item()) {
            working::discard_seen(ctx, principal, &self.subject, seen).await?;
            return Ok(None);
        }
        self.put(ctx, principal, copy, base, seen, draft)
            .await
            .map(Some)
    }

    /// Keep `draft` as the account's working copy, in the form the copy was made in.
    async fn put(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        copy: Option<&WorkingCopy>,
        base: Option<Uuid>,
        seen: Seen,
        draft: Draft,
    ) -> Result<working::Saved, Error> {
        let form = copy.map_or(corlith_display::DEFAULT_FORM, |copy| &copy.entry_form);
        working::save(ctx, principal, &self.subject, form, base, seen, draft).await
    }
}

/// `GET /admin/content/{type}/{id}/design?field=`: `Admin/Design/Edit`.
pub async fn edit(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(params): Query<Params>,
    parts: Parts,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let designed = Designed::load(&ctx, &principal, &kind, &id, &text(&params, "field")).await?;
    let stored = designed.edited.value.clone();
    let draft_saved_at = working::last_saved(&ctx, &principal, &designed.subject).await?;
    let copy = working::find(&ctx, &principal, &designed.subject)
        .await?
        .and_then(|copy| {
            // A copy that changes only other fields is none of the designer's.
            let value = copy.draft.fields.get(designed.field.as_str())?;
            (!value.is_null() && *value != stored).then(|| {
                json!({
                    "value": value,
                    "updated_at": copy.updated_at,
                    "conflict": copy.conflict,
                })
            })
        });
    let theme = corlith_kernel::themes::prop(&ctx, &parts, &principal).await;
    let site_sheet = json!(site::sheet_address(&ctx).await);
    let sheets: Vec<&Value> = theme
        .get("tokens")
        .into_iter()
        .filter(|tokens| tokens.is_string())
        .chain(
            theme
                .get("stylesheets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        // After the theme's, as on a public page.
        .chain([&site_sheet])
        .collect();
    // The site round the page, as a visitor sees it.
    let view = crate::view::public_entity_view(&ctx, designed.item()).await?;
    let entity = serde_json::to_value(&view).map_err(Error::internal)?;
    let layout = corlith_kernel::paths::visitor_layout(&ctx, &entity).await?;
    let round =
        design::serve::page_styles(&Map::from_iter([("layout".to_owned(), layout.clone())]));
    let sheets_round = round
        .as_ref()
        .and_then(|styles| styles["sheets"].as_array());
    let mut sheets: Vec<&Value> = sheets;
    for sheet in sheets_round.into_iter().flatten() {
        if !sheets.contains(&sheet) {
            sheets.push(sheet);
        }
    }
    let mut rules =
        corlith_kernel::composition::form_props(&ctx, &principal, &designed.edited.subtype).await?;
    let mut rule = |name: &str| rules[designed.field.as_str()][name].take();
    let written = json!({ "marks": rule("marks"), "links": rule("links") });
    let drafted = copy.as_ref().map_or(&Value::Null, |copy| &copy["value"]);
    let files = designed
        .files(
            &ctx,
            &principal,
            [
                &stored,
                drafted,
                &json!({ "parts": [], "design": designed.edited.followed }),
            ],
        )
        .await?;
    let item = designed.item();
    inertia
        .render(
            "Admin/Design/Edit",
            Props::new()
                .value(
                    "item",
                    json!({
                        "entity_type": item.entity_type,
                        "subtype": item.subtype,
                        "id": item.id,
                        "title": item.title,
                        "published": item.status,
                        "language": item.language,
                    }),
                )
                .value("field", &designed.field)
                .value("revision_id", designed.edited.revision_id)
                .value("value", &stored)
                .value("followed", &designed.edited.followed)
                .value("working_copy", copy)
                .value("draft_saved_at", draft_saved_at)
                // `app` is empty: Corlith's own sheet is the one this page links itself.
                .value(
                    "canvas",
                    json!({
                        "app": "",
                        "sheets": sheets,
                        "theme": theme,
                        "files": files,
                        "round": {
                            "layout": layout,
                            "subtype": designed.edited.subtype.label,
                            "owner": entity["owner"],
                            "owner_url": entity["owner_url"],
                            "created_at": entity["created_at"],
                        },
                    }),
                )
                .value("site_styles", site::styles(&ctx).await.written_out())
                .value("offered", offered(&ctx, &designed.settings).await?)
                .value("text", written)
                .value("prefs", prefs::get(&ctx, &principal).await?)
                .value("defaults", starters::defaults(&ctx, &principal).await?)
                .value(
                    "may",
                    json!({
                        "design": designed.edited.may.design,
                        "overlay": designed.edited.may.overlay,
                        "site_styles": principal.can(DESIGN_SITE_ADMINISTER),
                        "starters": designed.edited.may.design && principal.can(DESIGN_STARTERS),
                    }),
                ),
        )
        .await
}

/// The fields of `item` that `principal` can design: single compositions whose settings allow it
/// and that the content form offers them. In the order of the content type.
pub(crate) async fn designed_fields(
    ctx: &AppContext,
    principal: &Principal,
    item: &Entity,
) -> Result<Vec<(Identifier, CompositionSettings)>, Error> {
    let subtype = ctx.subtypes.get(&item.entity_type, &item.subtype).await?;
    let offered = ctx
        .display
        .offer(
            principal,
            &subtype,
            Some(item),
            corlith_display::DEFAULT_FORM,
        )
        .await?
        .fields();
    Ok(subtype
        .fields
        .iter()
        .filter(|field| {
            field.field_type.as_str() == corlith_composition::COMPOSITION
                && field.cardinality == Cardinality::SINGLE
                && offered.contains(field.name.as_str())
        })
        .filter_map(|field| {
            let settings = CompositionSettings::parse(&field.settings).ok()?;
            settings.design.then(|| (field.name.clone(), settings))
        })
        .collect())
}

/// The kinds the field offers, and in the place of `piece` each piece of the running packages.
async fn offered(ctx: &AppContext, settings: &CompositionSettings) -> Result<Vec<Value>, Error> {
    let kinds = settings.kinds.keys().filter(|kind| *kind != "piece");
    let off = site::styles(ctx).await.parts_off;
    let mut out: Vec<Value> = kinds
        .filter(|kind| !off.contains(kind.as_str()))
        .map(|kind| json!({ "kind": kind }))
        .collect();
    if settings.kind("piece").is_some()
        && let Value::Array(pieces) = corlith_kernel::plugin_public::pieces::choices(ctx).await?
    {
        for mut piece in pieces {
            // One a package of an older interface names itself cannot be offered by name.
            let (Some(plugin), Some(name)) = (piece["plugin"].as_str(), piece["name"].as_str())
            else {
                continue;
            };
            if !off.contains(&piece_key(plugin, name)) {
                piece["kind"] = json!("piece");
                out.push(piece);
            }
        }
    }
    Ok(out)
}

/// When the account's draft was saved that the window has seen last. One another window has saved
/// since is not written over (`editorial::working::save`).
type Seen = Option<chrono::DateTime<chrono::Utc>>;

/// What the designer sends: the field's value and the revision the edit started from.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    field: String,
    value: Value,
    revision_id: Uuid,
    /// Keep a copy even when it says what the item says: a preview shows the copy.
    #[serde(default)]
    keep: bool,
    #[serde(default)]
    saved_at: Seen,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Published {
    field: String,
    value: Value,
    revision_id: Uuid,
    published: bool,
    #[serde(default)]
    saved_at: Seen,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Discarded {
    field: String,
    #[serde(default)]
    saved_at: Seen,
}

/// `POST …/design/working-copy` → `{saved_at, conflict}`.
pub async fn save_draft(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    let sent: Sent = input.parse()?;
    let designed = Designed::load(&ctx, &principal, &kind, &id, &sent.field).await?;
    designed.check(&ctx, &principal, &sent.value).await?;
    let copy = working::find(&ctx, &principal, &designed.subject).await?;
    let base = Some(sent.revision_id);
    let conflict = base != Some(designed.edited.revision_id);
    let mut draft = if conflict {
        designed.draft(copy.as_ref())
    } else {
        designed.draft_now(&ctx, copy.as_ref()).await?
    };
    draft.fields.insert(designed.field.to_string(), sent.value);
    let saved = if sent.keep {
        designed
            .put(&ctx, &principal, copy.as_ref(), base, sent.saved_at, draft)
            .await
            .map(Some)
    } else {
        designed
            .keep(&ctx, &principal, copy.as_ref(), base, sent.saved_at, draft)
            .await
    }?;
    Ok(Json(json!({
        "saved_at": saved.map_or_else(chrono::Utc::now, |saved| saved.saved_at),
        "conflict": conflict,
    })))
}

/// `GET …/design/working-copy?field=` → `{value, saved_at}`: the account's draft of the field as
/// it is now, for a window that is told another one has saved it. Without a draft of the field, the
/// field itself; `saved_at` is `null` when the account keeps no draft of the item.
pub async fn draft(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(of): Query<OfField>,
) -> Result<Json<Value>, HttpError> {
    let designed = Designed::load(&ctx, &principal, &kind, &id, &of.field).await?;
    // The time first: a draft saved between the two is refused once more, not written over.
    let saved_at = working::last_saved(&ctx, &principal, &designed.subject).await?;
    let copy = working::find(&ctx, &principal, &designed.subject).await?;
    let value = copy
        .as_ref()
        .and_then(|copy| copy.draft.fields.get(designed.field.as_str()))
        .filter(|value| !value.is_null())
        .unwrap_or(&designed.edited.value);
    Ok(Json(json!({ "value": value, "saved_at": saved_at })))
}

/// `POST …/design/working-copy/discard` → `{discarded, draft_saved_at}`, the latter for what is
/// left of the draft.
pub async fn discard(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    let sent: Discarded = input.parse()?;
    let designed = Designed::load(&ctx, &principal, &kind, &id, &sent.field).await?;
    let Some(copy) = working::find(&ctx, &principal, &designed.subject).await? else {
        // One that no longer passes its checks is not found, and goes too.
        let discarded =
            working::discard_seen(&ctx, &principal, &designed.subject, sent.saved_at).await?;
        return Ok(Json(
            json!({ "discarded": discarded, "draft_saved_at": null }),
        ));
    };
    let mut draft = copy.draft.clone();
    let stored = designed.item().fields.get(designed.field.as_str());
    draft.fields.insert(
        designed.field.to_string(),
        stored.cloned().unwrap_or(Value::Null),
    );
    let rest = designed
        .keep(
            &ctx,
            &principal,
            Some(&copy),
            copy.base_revision,
            sent.saved_at,
            draft,
        )
        .await?;
    Ok(Json(json!({
        "discarded": true,
        "draft_saved_at": rest.map(|rest| rest.saved_at),
    })))
}

/// `POST …/design` → `{revision_id, published, saved_at, draft_saved_at}`, the latter for what is
/// left of the draft.
pub async fn publish(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    let sent: Published = input.parse()?;
    let designed = Designed::load(&ctx, &principal, &kind, &id, &sent.field).await?;
    // Before anything is said of the value: it was made from another version.
    if sent.revision_id != designed.edited.revision_id {
        return Err(Error::invalid("revision_id", crate::content::stale()).into());
    }
    designed.check(&ctx, &principal, &sent.value).await?;
    let copy = working::find(&ctx, &principal, &designed.subject).await?;
    let id = designed.item().id;
    let saved = design::save(
        &ctx,
        &principal,
        id,
        &designed.field,
        sent.revision_id,
        sent.value,
        Some(sent.published),
    )
    .await
    .map_err(|error| match error {
        Error::Conflict(_) => Error::invalid("revision_id", crate::content::stale()),
        other => entity_errors(other),
    })?;
    // The design is done with; what the account changed elsewhere in the item is not.
    let now = Designed {
        edited: design::read(&ctx, &principal, id, &designed.field).await?,
        ..designed
    };
    let revision = now.edited.revision_id;
    let brought = async {
        let mut rest = now.draft_now(&ctx, copy.as_ref()).await?;
        rest.fields.insert(
            now.field.to_string(),
            now.item()
                .fields
                .get(now.field.as_str())
                .cloned()
                .unwrap_or(Value::Null),
        );
        rest.published = now.item().status;
        now.keep(
            &ctx,
            &principal,
            copy.as_ref(),
            Some(revision),
            sent.saved_at,
            rest,
        )
        .await
    }
    .await;
    let draft_saved_at = match brought {
        Ok(rest) => rest.map(|rest| rest.saved_at),
        // The draft of another window stays as it is, too: this one has still not seen it.
        Err(error) => {
            tracing::warn!(%error, "the working copy of a designed item could not be brought up to date");
            sent.saved_at
        }
    };
    Ok(Json(json!({
        "revision_id": revision,
        "published": now.item().status,
        "saved_at": saved.updated_at,
        "draft_saved_at": draft_saved_at,
    })))
}

/// `?field=` of the saved versions.
#[derive(Debug, Deserialize)]
pub struct OfField {
    #[serde(default)]
    field: String,
}

/// `GET …/design/revisions?field=` → `{revisions: [{id, created_at, author, message, current,
/// pending}]}`, the newest first.
pub async fn revisions(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    Query(OfField { field }): Query<OfField>,
) -> Result<Json<Value>, HttpError> {
    let designed = Designed::load(&ctx, &principal, &kind, &id, &field).await?;
    let stored = ctx
        .entity_access
        .load(&principal, designed.item().id, Operation::Update)
        .await?;
    let revisions: Vec<Value> = crate::content::seen_revisions(&ctx, &principal, &stored)
        .await?
        .into_iter()
        .map(|(revision, author)| {
            json!({
                "id": revision.id,
                "created_at": revision.created_at,
                "author": author,
                "message": revision.log,
                "current": revision.id == stored.revision_id,
                "pending": stored.pending.as_ref().is_some_and(|pending| pending.revision_id == revision.id),
            })
        })
        .collect();
    Ok(Json(json!({ "revisions": revisions })))
}

/// `GET …/design/revisions/{revision}?field=` → `{value, followed}`.
pub async fn revision(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id, revision)): Path<(String, String, String)>,
    Query(OfField { field }): Query<OfField>,
) -> Result<Json<Value>, HttpError> {
    let designed = Designed::load(&ctx, &principal, &kind, &id, &field).await?;
    let (value, followed): (Value, Option<OwnDesign>) = design::read_revision(
        &ctx,
        &principal,
        designed.item().id,
        &designed.field,
        parse_id(&revision)?,
    )
    .await?;
    Ok(Json(json!({ "value": value, "followed": followed })))
}

/// Most parts one request asks for.
const MAX_RENDERED: usize = live::MAX_LIVE;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SentParts {
    #[serde(default)]
    field: String,
    parts: Vec<Value>,
}

/// `POST …/design/render` with `{field, parts}` → `{parts, later, sheets}`: what listings, menus and the
/// other parts the site fills in show a visitor who is not signed in, by part id, for the canvas,
/// and the sheets of the designed items among them. One that shows nothing is not in the answer.
/// Nothing is stored; what is not a part of such a kind is ignored. `later` names the parts to ask
/// for again: one request does no more than one page may cost, and an account may ask only as often
/// as it may save.
pub async fn render(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, id)): Path<(String, String)>,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    let sent: SentParts = input.parse()?;
    let designed = Designed::load(&ctx, &principal, &kind, &id, &sent.field).await?;
    working::admit_canvas(&ctx, &principal)?;
    let parts: Vec<Part> = sent
        .parts
        .into_iter()
        .take(MAX_RENDERED)
        .filter_map(|part| serde_json::from_value(part).ok())
        .collect();
    let item = designed.item();
    let stored = ctx.entities.get_raw(item.id).await?;
    let live::ForVisitors { shown, later } =
        live::for_visitors(&ctx, item, &stored, &designed.edited.subtype, &parts).await?;
    let props = Map::from_iter([("displays".to_owned(), Value::Object(shown.clone()))]);
    let sheets = design::serve::page_styles(&props).map(|mut styles| styles["sheets"].take());
    Ok(Json(json!({
        "parts": shown,
        "later": later,
        "sheets": sheets.unwrap_or_else(|| json!([])),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SentStyles {
    value: SiteStyles,
    before: SiteStyles,
}

/// `POST /admin/design/site-styles` with `{value, before}` → `{saved_at}`; 409 when the stored
/// styles are not `before` any more.
pub async fn save_site_styles(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(DESIGN_SITE_ADMINISTER)?;
    let sent: SentStyles = input.parse()?;
    site::save(&ctx, &principal.actor(), sent.before, sent.value).await?;
    Ok(Json(json!({ "saved_at": chrono::Utc::now() })))
}

/// `GET /admin/design/survey` → which kinds of parts pages use, and the pages with problems.
pub async fn survey_site(
    State(ctx): State<AppContext>,
    principal: Principal,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    Ok(Json(json!(survey(&ctx, &principal).await?)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SentPrefs {
    prefs: Map<String, Value>,
}

/// `POST /admin/design/prefs`: how the account likes the designer.
pub async fn save_prefs(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: Input,
) -> Result<Json<Value>, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let sent: SentPrefs = input.parse()?;
    prefs::set(&ctx, &principal, sent.prefs).await?;
    Ok(Json(json!({ "saved_at": chrono::Utc::now() })))
}
