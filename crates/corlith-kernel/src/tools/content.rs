//! The content and term tools (ARCHITECTURE "Tools", "Content tools"): items of a content type
//! and terms of a term set, read and changed through the same save pipeline the admin's content
//! form and the content web API use (`crate::items`: entity access, the entry form's offer,
//! field access, formats, files, references, stages), with no second way to write.
//!
//! * **One tool, one effect** (forty-first review). `content.create` makes an unpublished item,
//!   `content.update` never changes whether it is published, `content.publish` publishes,
//!   `content.unpublish` takes it down (destructive: a takedown is a change a person must
//!   approve), `content.revert` refuses a revision whose restoring would publish or take down,
//!   `content.delete` and `term.delete` are destructive. An item of a type with review stages is
//!   published by a stage move, `content.move_stage`, which never takes anything down;
//!   `content.unpublish` takes such an item down by the move it is given.
//! * **Plan and commit.** The plan decides as the caller with nothing written — the item it may
//!   view and change, the fields the entry form offers it, every value through the save's own
//!   checks — and the commit decides again the same way, against the revision the plan read
//!   (a change made meanwhile is a conflict, never overwritten). A dry run is the plan,
//!   reported.
//! * **What a read answers.** Only what the caller may view: items restricted in the database,
//!   fields by field access, a composition's embeds, translations it may read; an item it may
//!   not view answers as one that does not exist. A value longer than a list's cap (2 KiB) or
//!   an item's (64 KiB) is replaced by `{"truncated": true, "bytes": n}` and named in
//!   `truncated`. Pages hold at most 50 items and continue from an opaque cursor (the last
//!   item's change time and id).
//! * **The record.** Each save is a revision naming who made it — kind, token, front — and this
//!   tool (the record of a content save); publishing, unpublishing and deleting are also in the
//!   audit log (`content.publish`, `content.unpublish`, `content.delete`), written in the
//!   change's own transaction.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{
    DeletionEffects, DeletionHold, Direction, EntityQuery, Restriction, SortKey, Subtype,
    TimeBound, TimeOp,
};
use corlith_tools::{CliShape, Definition, Description, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{Invoker, ItemChangeRequest, NewItemRequest, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::items::Save;
use crate::stages::items::{MoveRequest, Step, Version};

/// The entity type of content items.
const CONTENT: &str = crate::CONTENT;
/// The entity type of terms.
const TERM: &str = crate::terms::TERM;
/// What reading items needs (a view permission: what each item shows is decided item by item).
const CONTENT_VIEW: &str = "content.view_published";
/// What reading terms needs.
const TERM_VIEW: &str = "term.view_published";
/// What writing items or terms needs beside the item's own permissions — what the admin's
/// content forms need, as the content web API asks (eleventh review B4).
const ADMIN_ACCESS: &str = crate::items::ADMIN_ACCESS;
/// Who may see the API token an item's revision was made with (as on the admin's history).
const AUDIT_VIEW: &str = "audit.view";
/// The most items a page holds.
const MAX_PAGE: u32 = 50;
/// Items a page holds unless asked.
const DEFAULT_PAGE: u32 = 20;
/// The longest value a list shows whole, in bytes of JSON.
const LIST_CAP: usize = 2 * 1024;
/// The longest value an item shows whole, in bytes of JSON.
const ITEM_CAP: usize = 64 * 1024;

/// The interim rule, in each destructive definition's summary.
macro_rules! needs_a_person {
    () => {
        " Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests."
    };
}

/// Every content and term tool, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(ContentTypes)?
        .with(ItemList(&CONTENT_LIST_TOOL))?
        .with(ItemList(&TERM_LIST_TOOL))?
        .with(ContentShow)?
        .with_preview(ItemCreate(&CONTENT_CREATE_TOOL))?
        .with_preview(ItemCreate(&TERM_CREATE_TOOL))?
        .with_preview(ItemUpdate(&CONTENT_UPDATE_TOOL))?
        .with_preview(ItemUpdate(&TERM_UPDATE_TOOL))?
        .with_preview(ContentPublish)?
        .with_preview(ContentUnpublish)?
        .with_preview(ContentMoveStage)?
        .with_preview(ItemDelete(&CONTENT_DELETE_TOOL))?
        .with_preview(ItemDelete(&TERM_DELETE_TOOL))?
        .with(ContentRevisions)?
        .with_preview(ContentRevert)?
        .with_preview(ItemRekey(&CONTENT_REKEY_TOOL))?
        .with_preview(ItemRekey(&TERM_REKEY_TOOL))?
        .with_preview(KeyRelease)
}

/// The entity type a content or term tool works on, by its name.
fn entity_type_of(definition: &Definition) -> &'static str {
    if definition.name.starts_with("term.") {
        TERM
    } else {
        CONTENT
    }
}

// ---------------------------------------------------------------------------------------
// What the tools answer
// ---------------------------------------------------------------------------------------

/// An item (or a term) as the caller may see it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct Item {
    id: String,
    /// Its content type (a term's: its term set).
    #[serde(rename = "type")]
    item_type: String,
    title: String,
    /// The language of the version shown.
    language: String,
    /// The languages the caller may read it in.
    languages: Vec<String>,
    published: bool,
    /// Its stable key, if it has one (`key:<key>` names it wherever an id is asked for).
    #[serde(default)]
    key: Option<String>,
    /// Its current stage (a type with review stages).
    #[serde(default)]
    stage: Option<String>,
    /// Its current revision.
    revision: String,
    created_at: String,
    updated_at: String,
    /// Who owns it, as the caller may know them.
    #[serde(default)]
    owner: Option<String>,
    /// Whether the caller may change it.
    editable: bool,
    /// The values of the fields the caller may see.
    fields: BTreeMap<String, Value>,
    /// Fields whose value was too long to show whole (each shows `{"truncated": true, "bytes": n}`).
    #[serde(default)]
    truncated: Vec<String>,
}

impl Item {
    /// `presented` (an item as `crate::items::present` makes it) with every value over `cap`
    /// bytes cut.
    fn of(presented: Value, cap: usize) -> Result<Self> {
        let mut item: Self = serde_json::from_value(presented).map_err(Error::internal)?;
        for (name, value) in &mut item.fields {
            let bytes = serde_json::to_vec(&*value).map_or(usize::MAX, |bytes| bytes.len());
            if bytes > cap {
                *value = json!({ "truncated": true, "bytes": bytes });
                item.truncated.push(name.clone());
            }
        }
        Ok(item)
    }

    fn line(&self) -> String {
        let state = match (&self.stage, self.published) {
            (Some(stage), _) => stage.clone(),
            (None, true) => "published".to_owned(),
            (None, false) => "unpublished".to_owned(),
        };
        format!(
            "{} ({} {}, {state}, {})",
            self.title, self.item_type, self.id, self.language
        )
    }
}

/// A page of items.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Items {
    items: Vec<Item>,
    /// Where the next page starts (`cursor`), if there is one.
    next_cursor: Option<String>,
}

/// What a write did, or — in a dry run — would do.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct ItemChange {
    /// `created`, `updated`, `published`, `unpublished`, `reverted`, `deleted` or `unchanged`.
    outcome: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    /// What changes: `title`, `published`, `fields.<name>`.
    changes: Vec<String>,
    /// The item as the caller may see it after the change (none in a dry run, or once deleted).
    item: Option<Item>,
    /// The item's id (none for an item a dry run would create).
    id: Option<String>,
    /// The revision this change made, or left as it was: `item` is read afterwards and may
    /// already be somebody else's (none in a dry run, or once deleted).
    revision: Option<String>,
}

fn change_text(output: &ItemChange) -> Vec<String> {
    let what = output
        .item
        .as_ref()
        .map_or_else(|| output.id.clone().unwrap_or_default(), Item::line);
    let mut lines = vec![if output.dry_run {
        format!(
            "Dry run: would be {}; nothing was changed. {what}",
            output.outcome
        )
    } else {
        format!("{}: {what}", capitalised(&output.outcome))
    }];
    if !output.changes.is_empty() {
        lines.push(format!("Changes: {}", output.changes.join(", ")));
    }
    lines
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// content.types
// ---------------------------------------------------------------------------------------

const CONTENT_TYPES_TOOL: Definition = Definition {
    name: "content.types",
    summary: "The content types the caller may see, with the fields it may see on a new item of each.",
    permissions: &[CONTENT_VIEW],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("types"),
        ..CliShape::words(&["content", "types"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct FieldRow {
    name: String,
    label: String,
    /// Its field type (`text`, `long_text`, `formatted_text`, `entity_reference`, …).
    field_type: String,
    required: bool,
    /// How many values it holds at most (none: any number).
    values: Option<u32>,
    /// Holds a value per language.
    per_language: bool,
    settings: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct TypeRow {
    name: String,
    label: String,
    description: String,
    fields: Vec<FieldRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Types {
    types: Vec<TypeRow>,
}

fn type_row(subtype: Subtype) -> TypeRow {
    TypeRow {
        name: subtype.name.to_string(),
        label: subtype.label,
        description: subtype.description,
        fields: subtype
            .fields
            .into_iter()
            .map(|field| FieldRow {
                name: field.name.to_string(),
                label: field.label,
                field_type: field.field_type.to_string(),
                required: field.required,
                values: match field.cardinality {
                    corlith_entity::Cardinality::Limited(max) => Some(max.get()),
                    corlith_entity::Cardinality::Unlimited => None,
                },
                per_language: field.per_language,
                settings: field.settings,
            })
            .collect(),
    }
}

struct ContentTypes;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentTypes {
    type Input = super::defs::Nothing;
    type Output = Types;
    type Plan = Types;

    fn definition(&self) -> &'static Definition {
        &CONTENT_TYPES_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: super::defs::Nothing) -> Result<Types> {
        Ok(Types {
            types: site
                .item_types(CONTENT)
                .await?
                .into_iter()
                .map(type_row)
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, types: Types) -> Result<Types> {
        Ok(types)
    }

    fn text(&self, output: &Types) -> Vec<String> {
        output
            .types
            .iter()
            .map(|row| {
                let fields: Vec<&str> = row.fields.iter().map(|f| f.name.as_str()).collect();
                format!("{} ({}): {}", row.name, row.label, fields.join(", "))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// content.list, term.list
// ---------------------------------------------------------------------------------------

const CONTENT_LIST_TOOL: Definition = Definition {
    name: "content.list",
    summary: "A page of the items of a content type the caller may view, oldest change first (at most 50; long values cut).",
    permissions: &[CONTENT_VIEW],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type"],
        rows: Some("items"),
        ..CliShape::words(&["content", "list"])
    },
    not_on: &[],
};

const TERM_LIST_TOOL: Definition = Definition {
    name: "term.list",
    summary: "A page of the terms of a term set the caller may view, oldest change first (at most 50; long values cut).",
    permissions: &[TERM_VIEW],
    cli: CliShape {
        positional: &["type"],
        rows: Some("items"),
        ..CliShape::words(&["term", "list"])
    },
    ..CONTENT_LIST_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListInput {
    /// The content type (for terms: the term set), e.g. `article`.
    #[serde(rename = "type")]
    item_type: String,
    /// Only `published` or `unpublished` items.
    #[serde(default)]
    status: Option<String>,
    /// Show each item in this language where the caller may read it so (default: the site's).
    #[serde(default)]
    language: Option<String>,
    /// Only items changed at or after this time (RFC 3339).
    #[serde(default)]
    updated_since: Option<String>,
    /// Where to continue: a previous page's `next_cursor`.
    #[serde(default)]
    cursor: Option<String>,
    /// How many items (default 20, at most 50).
    #[serde(default)]
    limit: Option<u32>,
}

/// A page's continuation: the last item's change time and id, written as hex.
fn cursor_of(at: DateTime<Utc>, id: Uuid) -> String {
    hex::encode(format!(
        "{}|{id}",
        at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
    ))
}

/// The position `cursor` names; anything else is refused. It can only move where a page
/// starts: what a page holds is restricted to what the caller may view whatever it says.
fn cursor_from(cursor: &str) -> Result<(DateTime<Utc>, Uuid)> {
    let bad = || Error::invalid("cursor", "not a cursor this tool gave");
    let text = hex::decode(cursor.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(bad)?;
    let (at, id) = text.split_once('|').ok_or_else(bad)?;
    let at = DateTime::parse_from_rfc3339(at).map_err(|_| bad())?;
    let id = Uuid::try_parse(id).map_err(|_| bad())?;
    Ok((at.with_timezone(&Utc), id))
}

/// `language`, if given, as a language of the site.
async fn language_of(site: &Reads<'_>, language: Option<String>) -> Result<Option<String>> {
    match language {
        Some(code) if !site.knows_language(&code).await? => Err(Error::invalid(
            "language",
            format!("`{code}` is not a language of the site"),
        )),
        other => Ok(other),
    }
}

struct ItemList(&'static Definition);

#[async_trait]
impl Tool<AppContext, Invoker> for ItemList {
    type Input = ListInput;
    type Output = Items;
    type Plan = Items;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: ListInput) -> Result<Items> {
        let entity_type = entity_type_of(self.0);
        let subtype = site.item_type(entity_type, &input.item_type).await?;
        let language = language_of(site, input.language).await?;
        let limit = input.limit.unwrap_or(DEFAULT_PAGE);
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(Error::invalid("limit", format!("between 1 and {MAX_PAGE}")));
        }
        let mut query = EntityQuery::new(Identifier::new(entity_type)?)
            .subtype(subtype.name.clone())
            .sort(SortKey::UpdatedAt, Direction::Asc)
            .limit(limit + 1);
        match input.status.as_deref() {
            None => {}
            Some("published") => query = query.status(true),
            Some("unpublished") => query = query.status(false),
            Some(_) => {
                return Err(Error::invalid("status", "`published` or `unpublished`"));
            }
        }
        if let Some(since) = input.updated_since {
            let at = DateTime::parse_from_rfc3339(&since)
                .map_err(|_| Error::invalid("updated_since", "an RFC 3339 time"))?;
            query = query.restrict(Restriction::Updated(TimeBound {
                op: TimeOp::Gte,
                at: at.with_timezone(&Utc),
            }));
        }
        if let Some(cursor) = input.cursor {
            let (at, id) = cursor_from(&cursor)?;
            query = query.after_updated(at, id);
        }
        let mut found = site.item_page(query).await?.items;
        let page = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = found.len() > page;
        found.truncate(page);
        let next_cursor = more
            .then(|| found.last().map(|last| cursor_of(last.updated_at, last.id)))
            .flatten();
        let items = site
            .presented_items(&subtype, found, language.as_deref())
            .await?
            .into_iter()
            .map(|value| Item::of(value, LIST_CAP))
            .collect::<Result<_>>()?;
        Ok(Items { items, next_cursor })
    }

    async fn commit(&self, _: &Writes<'_>, items: Items) -> Result<Items> {
        Ok(items)
    }

    fn text(&self, output: &Items) -> Vec<String> {
        let mut lines: Vec<String> = output.items.iter().map(Item::line).collect();
        if lines.is_empty() {
            lines.push("Nothing.".to_owned());
        }
        if let Some(cursor) = &output.next_cursor {
            lines.push(format!("More: --cursor {cursor}"));
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// content.show
// ---------------------------------------------------------------------------------------

const CONTENT_SHOW_TOOL: Definition = Definition {
    name: "content.show",
    summary: "One item as the caller may view it (values over 64 KiB cut).",
    permissions: &[CONTENT_VIEW],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "show"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ShowInput {
    /// The content type, e.g. `article`.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// Show it in this language where the caller may read it so (default: the site's).
    #[serde(default)]
    language: Option<String>,
}

struct ContentShow;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentShow {
    type Input = ShowInput;
    type Output = Item;
    type Plan = Item;

    fn definition(&self) -> &'static Definition {
        &CONTENT_SHOW_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ShowInput) -> Result<Item> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let language = language_of(site, input.language).await?;
        let found = site
            .viewable_item(&subtype, site.item_id(&subtype, &input.id).await?)
            .await?;
        let presented = site
            .presented_items(&subtype, vec![found], language.as_deref())
            .await?
            .pop()
            .ok_or_else(|| Error::not_found("item"))?;
        Item::of(presented, ITEM_CAP)
    }

    async fn commit(&self, _: &Writes<'_>, item: Item) -> Result<Item> {
        Ok(item)
    }

    fn text(&self, output: &Item) -> Vec<String> {
        let mut lines = vec![output.line()];
        for (name, value) in &output.fields {
            lines.push(format!("{name}: {value}"));
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// content.create, term.create
// ---------------------------------------------------------------------------------------

const CONTENT_CREATE_TOOL: Definition = Definition {
    name: "content.create",
    summary: "Create an unpublished item (in its type's starting stage, for a type with review stages) through the content form's checks.",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: None,
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "title"],
        ..CliShape::words(&["content", "create"])
    },
    not_on: &[],
};

const TERM_CREATE_TOOL: Definition = Definition {
    name: "term.create",
    summary: "Create a published term in a term set (its parent and position are its `parent` and `position` values).",
    audit: Some(actions::CONTENT_PUBLISH.name()),
    cli: CliShape {
        positional: &["type", "title"],
        ..CliShape::words(&["term", "create"])
    },
    ..CONTENT_CREATE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateInput {
    /// The content type (for a term: its term set), e.g. `article`.
    #[serde(rename = "type")]
    item_type: String,
    title: String,
    /// Its stable key: lower-case letters, digits and `_` (needs `content.set_keys`; never one
    /// another item of the type has or had).
    #[serde(default)]
    key: Option<String>,
    /// Field values by field name, as JSON (each field type's form: text a string, a reference
    /// an id, formatted text `{"format": …, "value": …}`).
    #[serde(default)]
    values: Map<String, Value>,
}

/// What a create was planned to make.
pub(super) struct CreatePlan {
    request: NewItemRequest,
    changes: Vec<String>,
}

/// `saved` as the caller may see it now.
async fn shown(
    site: &Writes<'_>,
    subtype: &Subtype,
    saved: corlith_entity::Entity,
) -> Result<Option<Item>> {
    site.presented_item(subtype, saved)
        .await?
        .map(|value| Item::of(value, ITEM_CAP))
        .transpose()
}

/// `content.create` (unpublished) or `term.create` (published).
struct ItemCreate(&'static Definition);

#[async_trait]
impl Tool<AppContext, Invoker> for ItemCreate {
    type Input = CreateInput;
    type Output = ItemChange;
    type Plan = CreatePlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: CreateInput) -> Result<CreatePlan> {
        let entity_type = entity_type_of(self.0);
        let published = entity_type == TERM;
        let subtype = site.item_type(entity_type, &input.item_type).await?;
        let given = input.values.clone();
        let save = site
            .new_item(&subtype, input.title.clone(), input.values, published)
            .await?;
        let mut changes = save.changes;
        if let Some(key) = &input.key {
            site.key_for(&subtype, key, None).await?;
            changes.push("key".to_owned());
        }
        Ok(CreatePlan {
            changes,
            request: NewItemRequest {
                entity_type: entity_type.to_owned(),
                subtype: subtype.name.to_string(),
                title: input.title,
                fields: given,
                published,
                key: input.key,
            },
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: CreatePlan) -> Result<ItemChange> {
        let subtype = site
            .item_type(&plan.request.entity_type, &plan.request.subtype)
            .await?;
        let saved = site.create_item(plan.request).await?;
        let id = saved.id.to_string();
        let revision = Some(saved.latest_revision_id().to_string());
        Ok(ItemChange {
            outcome: "created".to_owned(),
            dry_run: false,
            changes: plan.changes,
            item: shown(site, &subtype, saved).await?,
            id: Some(id),
            revision,
        })
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

impl Preview<AppContext, Invoker> for ItemCreate {
    fn preview(&self, plan: &CreatePlan) -> ItemChange {
        ItemChange {
            outcome: "created".to_owned(),
            dry_run: true,
            changes: plan.changes.clone(),
            item: None,
            id: None,
            revision: None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// content.update, term.update
// ---------------------------------------------------------------------------------------

const CONTENT_UPDATE_TOOL: Definition = Definition {
    name: "content.update",
    summary: "Change an item's title or values (only those given; `null` empties a value), never whether it is published, against the revision read (a change made meanwhile is a conflict).",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: None,
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "update"])
    },
    not_on: &[],
};

const TERM_UPDATE_TOOL: Definition = Definition {
    name: "term.update",
    summary: "Change a term's title or values (its parent and position included), against the revision read.",
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["term", "update"])
    },
    ..CONTENT_UPDATE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateInput {
    /// The content type (for a term: its term set).
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    #[serde(default)]
    title: Option<String>,
    /// The values to change, by field name (`null` empties one; a field not named keeps its
    /// value).
    #[serde(default)]
    values: Map<String, Value>,
    /// The revision the change is made against (default: the one read now); another is a
    /// conflict.
    #[serde(default)]
    expected_revision: Option<String>,
    /// Give it this key, when it has none (needs `content.set_keys`; never a key another item
    /// has or had). A key it has is changed by `content.rekey` / `term.rekey`.
    #[serde(default)]
    set_key: Option<String>,
}

/// A change planned: what to make, and what it changes.
pub(super) struct ChangePlan {
    request: ItemChangeRequest,
    changes: Vec<String>,
    /// The key the item has, for a plan that replaces it.
    key: Option<String>,
}

/// The revision `save` is made against.
fn revision_of(save: &Save) -> Result<Uuid> {
    save.expected
        .ok_or_else(|| Error::internal("a change of an item without its revision"))
}

/// The item's change as the commit made it.
async fn finished(
    site: &Writes<'_>,
    (entity_type, type_name, id): (&str, &str, Uuid),
    outcome: &str,
    (save, saved): (Save, Option<corlith_entity::Entity>),
) -> Result<ItemChange> {
    let item = (entity_type, type_name, id);
    answered(site, item, outcome, (save.changes, saved)).await
}

/// An item's change as it was made: `changes`, and the version it wrote.
async fn answered(
    site: &Writes<'_>,
    (entity_type, type_name, id): (&str, &str, Uuid),
    outcome: &str,
    (changes, saved): (Vec<String>, Option<corlith_entity::Entity>),
) -> Result<ItemChange> {
    let subtype = site.item_type(entity_type, type_name).await?;
    let revision = saved
        .as_ref()
        .map(|saved| saved.latest_revision_id().to_string());
    let item = match saved {
        Some(saved) => shown(site, &subtype, saved).await?,
        None => None,
    };
    Ok(ItemChange {
        outcome: if changes.is_empty() {
            "unchanged".to_owned()
        } else {
            outcome.to_owned()
        },
        dry_run: false,
        changes,
        item,
        id: Some(id.to_string()),
        revision,
    })
}

fn preview_change(changes: &[String], outcome: &str, id: Uuid) -> ItemChange {
    ItemChange {
        outcome: if changes.is_empty() {
            "unchanged".to_owned()
        } else {
            outcome.to_owned()
        },
        dry_run: true,
        changes: changes.to_vec(),
        item: None,
        id: Some(id.to_string()),
        revision: None,
    }
}

/// `content.update` or `term.update`.
struct ItemUpdate(&'static Definition);

#[async_trait]
impl Tool<AppContext, Invoker> for ItemUpdate {
    type Input = UpdateInput;
    type Output = ItemChange;
    type Plan = ChangePlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: UpdateInput) -> Result<ChangePlan> {
        let entity_type = entity_type_of(self.0);
        let subtype = site.item_type(entity_type, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let expected = input
            .expected_revision
            .as_deref()
            .map(|text| {
                Uuid::try_parse(text.trim())
                    .map_err(|_| Error::invalid("expected_revision", "a revision's id"))
            })
            .transpose()?;
        let given = input.values.clone();
        let save = site
            .changed_item(&subtype, id, expected, input.title.clone(), input.values)
            .await?;
        // The commit is made against the revision read now: a change made meanwhile is a
        // conflict, whoever calls (forty-first review, "plan time and commit time").
        let expected = revision_of(&save)?;
        let mut changes = save.changes;
        if let Some(key) = &input.set_key {
            let key = site.key_for(&subtype, key, Some(id)).await?;
            match site.key_of(id).await? {
                Some(held) if held == key.as_str() => {}
                // Replacing a key retires it for ever: the destructive rekey tools only
                // (forty-third review AJ3).
                Some(_) => {
                    return Err(Error::invalid(
                        "set_key",
                        corlith_core::msg!("kernel-keys-replace-needs-rekey"),
                    ));
                }
                None => changes.push("key".to_owned()),
            }
        }
        Ok(ChangePlan {
            changes,
            key: None,
            request: ItemChangeRequest {
                entity_type: entity_type.to_owned(),
                subtype: subtype.name.to_string(),
                id,
                expected,
                title: input.title,
                fields: given,
                set_key: input.set_key,
                replace_key: false,
            },
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ChangePlan) -> Result<ItemChange> {
        let entity_type = plan.request.entity_type.clone();
        let type_name = plan.request.subtype.clone();
        let id = plan.request.id;
        let made = site.change_item(plan.request).await?;
        finished(site, (&entity_type, &type_name, id), "updated", made).await
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

impl Preview<AppContext, Invoker> for ItemUpdate {
    fn preview(&self, plan: &ChangePlan) -> ItemChange {
        preview_change(&plan.changes, "updated", plan.request.id)
    }

    fn footing(&self, plan: &ChangePlan) -> String {
        format!("revision {}", plan.request.expected)
    }
}

// ---------------------------------------------------------------------------------------
// content.publish, content.unpublish
// ---------------------------------------------------------------------------------------

const CONTENT_PUBLISH_TOOL: Definition = Definition {
    name: "content.publish",
    summary: "Publish an item of a type without review stages (one with stages is published by a stage move, `content.move_stage`).",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::CONTENT_PUBLISH.name()),
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "publish"])
    },
    not_on: &[],
};

const CONTENT_UNPUBLISH_TOOL: Definition = Definition {
    name: "content.unpublish",
    summary: concat!(
        "Take a published item down (unpublish it). One of a type with review stages is taken down by a move of its published version: name it with `move`; a newer version in review stays as it is.",
        needs_a_person!()
    ),
    effect: Effect::Destructive,
    audit: Some(actions::CONTENT_UNPUBLISH.name()),
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "unpublish"])
    },
    ..CONTENT_PUBLISH_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemInput {
    /// The content type (for a term: its term set).
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
}

/// A publication planned: the item, and whether it changes.
pub(super) struct PublishPlan {
    item_type: String,
    id: Uuid,
    changes: Vec<String>,
    /// The revision the plan read: a change made since is a conflict.
    expected: Uuid,
}

struct ContentPublish;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentPublish {
    type Input = ItemInput;
    type Output = ItemChange;
    type Plan = PublishPlan;

    fn definition(&self) -> &'static Definition {
        &CONTENT_PUBLISH_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ItemInput) -> Result<PublishPlan> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let save = site.published_item(&subtype, id, true).await?;
        Ok(PublishPlan {
            item_type: subtype.name.to_string(),
            id,
            expected: revision_of(&save)?,
            changes: save.changes,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: PublishPlan) -> Result<ItemChange> {
        let made = site
            .publish_item(
                (CONTENT, &plan.item_type),
                plan.id,
                true,
                Some(plan.expected),
            )
            .await?;
        let item = (CONTENT, plan.item_type.as_str(), plan.id);
        finished(site, item, "published", made).await
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for ContentPublish {
    fn preview(&self, plan: &PublishPlan) -> ItemChange {
        preview_change(&plan.changes, "published", plan.id)
    }

    fn basis(&self, plan: &PublishPlan) -> Option<String> {
        Some(format!("revision {}", plan.expected))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UnpublishInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// For a type with review stages: the name of the move that takes the published version down.
    #[serde(default, rename = "move")]
    move_name: Option<String>,
    /// A note for the item's history, with `move` (some moves need one).
    #[serde(default)]
    note: Option<String>,
}

/// A takedown planned: the item, and the move that makes it, if one does.
pub(super) struct UnpublishPlan {
    item_type: String,
    id: Uuid,
    changes: Vec<String>,
    expected: Uuid,
    request: Option<MoveRequest>,
}

struct ContentUnpublish;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentUnpublish {
    type Input = UnpublishInput;
    type Output = ItemChange;
    type Plan = UnpublishPlan;

    fn definition(&self) -> &'static Definition {
        &CONTENT_UNPUBLISH_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: UnpublishInput) -> Result<UnpublishPlan> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let item_type = subtype.name.to_string();
        let Some(name) = input.move_name else {
            if input.note.is_some() {
                return Err(Error::invalid("note", "a note goes with `move`"));
            }
            let save = site.published_item(&subtype, id, false).await?;
            return Ok(UnpublishPlan {
                item_type,
                id,
                expected: revision_of(&save)?,
                changes: save.changes,
                request: None,
            });
        };
        let request = MoveRequest::new(name, input.note.unwrap_or_default());
        let step = site
            .stage_step(&subtype, id, Version::Live, &request)
            .await?;
        Ok(UnpublishPlan {
            item_type,
            id,
            expected: step.expected,
            changes: vec!["published".to_owned(), moved(&step)],
            request: Some(request),
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: UnpublishPlan) -> Result<ItemChange> {
        let item = (CONTENT, plan.item_type.as_str(), plan.id);
        let Some(request) = &plan.request else {
            let place = (CONTENT, plan.item_type.as_str());
            let made = site
                .publish_item(place, plan.id, false, Some(plan.expected))
                .await?;
            return finished(site, item, "unpublished", made).await;
        };
        let at = (plan.id, plan.expected);
        let saved = site.move_item(at, Version::Live, request).await?;
        answered(site, item, "unpublished", (plan.changes, Some(saved))).await
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for ContentUnpublish {
    fn preview(&self, plan: &UnpublishPlan) -> ItemChange {
        preview_change(&plan.changes, "unpublished", plan.id)
    }

    fn basis(&self, plan: &UnpublishPlan) -> Option<String> {
        Some(match &plan.request {
            None => format!("revision {}", plan.expected),
            Some(_) => format!("revision {}, {}", plan.expected, plan.changes.join(", ")),
        })
    }

    async fn describe(&self, site: &Reads<'_>, plan: &UnpublishPlan) -> Result<Description> {
        let by = plan
            .request
            .as_ref()
            .map(|request| (request.name.as_str(), request.note.as_str()));
        site.describe_unpublishing(plan.id, by).await
    }
}

// ---------------------------------------------------------------------------------------
// content.move_stage
// ---------------------------------------------------------------------------------------

const CONTENT_MOVE_STAGE_TOOL: Definition = Definition {
    name: "content.move_stage",
    summary: "Move the newest version of an item to another review stage by one of its stage set's moves, with the checks of the content form: the move's own permission, the note it needs, and the rule that somebody else approves. A move into a published stage publishes that version. Never takes a published item down (`content.unpublish` does).",
    idempotent: false,
    audit: Some(crate::stages::ITEM_MOVE.name()),
    cli: CliShape {
        positional: &["type", "id", "move"],
        ..CliShape::words(&["content", "move-stage"])
    },
    ..CONTENT_PUBLISH_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct MoveInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// The move's name, as the stage set defines it (e.g. `submit`).
    #[serde(rename = "move")]
    move_name: String,
    /// A note for the item's history (some moves need one).
    #[serde(default)]
    note: Option<String>,
}

/// A stage move planned.
pub(super) struct MovePlan {
    item_type: String,
    id: Uuid,
    step: Step,
    request: MoveRequest,
}

/// How a move is named among the changes of its item.
fn moved(step: &Step) -> String {
    format!("stage ({} → {})", step.from, step.to)
}

struct ContentMoveStage;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentMoveStage {
    type Input = MoveInput;
    type Output = ItemChange;
    type Plan = MovePlan;

    fn definition(&self) -> &'static Definition {
        &CONTENT_MOVE_STAGE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: MoveInput) -> Result<MovePlan> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let request = MoveRequest::new(input.move_name, input.note.unwrap_or_default());
        let step = site
            .stage_step(&subtype, id, Version::Latest, &request)
            .await?;
        Ok(MovePlan {
            item_type: subtype.name.to_string(),
            id,
            step,
            request,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: MovePlan) -> Result<ItemChange> {
        let at = (plan.id, plan.step.expected);
        let saved = site.move_item(at, Version::Latest, &plan.request).await?;
        let item = (CONTENT, plan.item_type.as_str(), plan.id);
        answered(site, item, "moved", (vec![moved(&plan.step)], Some(saved))).await
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for ContentMoveStage {
    fn preview(&self, plan: &MovePlan) -> ItemChange {
        preview_change(&[moved(&plan.step)], "moved", plan.id)
    }

    fn basis(&self, plan: &MovePlan) -> Option<String> {
        Some(format!("revision {}", plan.step.expected))
    }
}

// ---------------------------------------------------------------------------------------
// content.delete, term.delete
// ---------------------------------------------------------------------------------------

const CONTENT_DELETE_TOOL: Definition = Definition {
    name: "content.delete",
    summary: concat!(
        "Delete an item, its translations and its revisions (and what a `cascade` reference removes with it); recorded in the audit log.",
        needs_a_person!()
    ),
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Destructive,
    idempotent: false,
    audit: Some(actions::CONTENT_DELETE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "delete"])
    },
    not_on: &[],
};

const TERM_DELETE_TOOL: Definition = Definition {
    name: "term.delete",
    summary: concat!(
        "Delete a term and its revisions (the terms below it move to the top); recorded in the audit log.",
        needs_a_person!()
    ),
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["term", "delete"])
    },
    ..CONTENT_DELETE_TOOL
};

/// A deletion planned: the item, and everything that goes or changes with it.
pub(super) struct DeletePlan {
    item_type: String,
    id: Uuid,
    title: String,
    /// The whole set, each thing at the revision the plan read: the commit is held to it.
    effects: DeletionEffects,
}

/// `content.delete` or `term.delete`.
struct ItemDelete(&'static Definition);

fn deleted(plan: &DeletePlan, dry_run: bool) -> ItemChange {
    ItemChange {
        outcome: "deleted".to_owned(),
        dry_run,
        changes: vec![format!("{} ({})", plan.title, plan.item_type)],
        item: None,
        id: Some(plan.id.to_string()),
        revision: None,
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for ItemDelete {
    type Input = ItemInput;
    type Output = ItemChange;
    type Plan = DeletePlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: ItemInput) -> Result<DeletePlan> {
        let subtype = site
            .item_type(entity_type_of(self.0), &input.item_type)
            .await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let effects = site.removable_set(&subtype, id).await?;
        Ok(DeletePlan {
            item_type: subtype.name.to_string(),
            id,
            title: effects
                .removes
                .first()
                .map(|item| item.title.clone())
                .unwrap_or_default(),
            effects,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: DeletePlan) -> Result<ItemChange> {
        site.remove_item(
            (entity_type_of(self.0), &plan.item_type),
            plan.id,
            &DeletionHold::of(&plan.effects),
        )
        .await?;
        Ok(deleted(&plan, false))
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for ItemDelete {
    fn preview(&self, plan: &DeletePlan) -> ItemChange {
        deleted(plan, true)
    }

    fn basis(&self, plan: &DeletePlan) -> Option<String> {
        Some(crate::told::basis(&plan.effects))
    }

    async fn describe(&self, site: &Reads<'_>, plan: &DeletePlan) -> Result<Description> {
        site.describe_deletion(&plan.effects).await
    }
}

// ---------------------------------------------------------------------------------------
// content.revisions, content.revert
// ---------------------------------------------------------------------------------------

const CONTENT_REVISIONS_TOOL: Definition = Definition {
    name: "content.revisions",
    summary: "An item's revisions the caller may see, newest first, with who made each (for whoever may change the item).",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        rows: Some("revisions"),
        ..CliShape::words(&["content", "revisions"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RevisionRow {
    id: String,
    created_at: String,
    title: String,
    published: bool,
    /// The item shows it now.
    current: bool,
    /// It is the item's pending version (a type with review stages).
    pending: bool,
    log: String,
    /// The account that made it, if one did.
    author: Option<String>,
    /// The agent that made it, for its owner, the author.
    agent: Option<String>,
    /// What made it: `account`, `agent`, `operator`, `unattended`, `system`, `plugin`, …
    by: Option<String>,
    /// The front it came through: `cli`, `api`, `agent`, `admin`.
    front: Option<String>,
    /// The tool that made it.
    tool: Option<String>,
    /// The API token it was made with (shown to holders of `audit.view` only).
    token: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Revisions {
    revisions: Vec<RevisionRow>,
}

struct ContentRevisions;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentRevisions {
    type Input = ItemInput;
    type Output = Revisions;
    type Plan = Revisions;

    fn definition(&self) -> &'static Definition {
        &CONTENT_REVISIONS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ItemInput) -> Result<Revisions> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let (stored, mut revisions) = site.item_revisions(&subtype, id).await?;
        revisions.sort_by_key(|revision| std::cmp::Reverse((revision.seq, revision.id)));
        let authors: Vec<Uuid> = revisions.iter().filter_map(|r| r.author_id).collect();
        let names = site.usernames(&authors).await?;
        let agents: Vec<Uuid> = revisions
            .iter()
            .filter_map(|revision| revision.attribution.as_ref()?.agent)
            .collect();
        let agents = site.agent_names(&agents).await?;
        let tokens = site.holds(AUDIT_VIEW);
        let pending = stored.pending.as_ref().map(|pending| pending.revision_id);
        Ok(Revisions {
            revisions: revisions
                .into_iter()
                .map(|revision| {
                    let by = revision.attribution.clone();
                    RevisionRow {
                        id: revision.id.to_string(),
                        created_at: revision.created_at.to_rfc3339(),
                        title: revision.title,
                        published: revision.status,
                        current: revision.id == stored.revision_id,
                        pending: Some(revision.id) == pending,
                        log: revision.log,
                        author: revision.author_id.and_then(|id| names.get(&id).cloned()),
                        agent: by.as_ref().and_then(|by| agents.get(&by.agent?).cloned()),
                        by: by.as_ref().map(|by| by.kind.clone()),
                        front: by.as_ref().and_then(|by| by.front.clone()),
                        tool: by.as_ref().and_then(|by| by.tool.clone()),
                        token: by
                            .as_ref()
                            .and_then(|by| by.token)
                            .filter(|_| tokens)
                            .map(|token| token.to_string()),
                    }
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, revisions: Revisions) -> Result<Revisions> {
        Ok(revisions)
    }

    fn text(&self, output: &Revisions) -> Vec<String> {
        output
            .revisions
            .iter()
            .map(|row| {
                let mark = if row.current { " (current)" } else { "" };
                let agent = row
                    .agent
                    .as_ref()
                    .map(|agent| format!("{agent}, agent of "))
                    .unwrap_or_default();
                format!(
                    "{}  {}  {}{mark}  by {agent}{} via {}{}",
                    row.id,
                    row.created_at,
                    row.title,
                    row.author
                        .clone()
                        .or_else(|| row.by.clone())
                        .unwrap_or_else(|| "unknown".to_owned()),
                    row.front.clone().unwrap_or_else(|| "unknown".to_owned()),
                    row.tool
                        .as_ref()
                        .map(|tool| format!(" ({tool})"))
                        .unwrap_or_default(),
                )
            })
            .collect()
    }
}

const CONTENT_REVERT_TOOL: Definition = Definition {
    name: "content.revert",
    summary: "Save an earlier revision's title and values as an item's new revision (refused when that would publish or take the item down).",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: None,
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id", "revision"],
        ..CliShape::words(&["content", "revert"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RevertInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// The revision to restore.
    revision: String,
}

/// A revert planned.
pub(super) struct RevertPlan {
    item_type: String,
    id: Uuid,
    revision: Uuid,
    /// The item's revision the plan read (its latest version): a change made since is a
    /// conflict.
    expected: Uuid,
}

fn reverted(
    plan: &RevertPlan,
    dry_run: bool,
    (item, revision): (Option<Item>, Option<String>),
) -> ItemChange {
    ItemChange {
        outcome: "reverted".to_owned(),
        dry_run,
        changes: vec![format!("revision {}", plan.revision)],
        item,
        id: Some(plan.id.to_string()),
        revision,
    }
}

struct ContentRevert;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentRevert {
    type Input = RevertInput;
    type Output = ItemChange;
    type Plan = RevertPlan;

    fn definition(&self) -> &'static Definition {
        &CONTENT_REVERT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RevertInput) -> Result<RevertPlan> {
        let subtype = site.item_type(CONTENT, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let revision = Uuid::try_parse(input.revision.trim())
            .map_err(|_| Error::not_found(format!("revision {}", input.revision)))?;
        let stored = site.revertible(&subtype, id, revision).await?;
        Ok(RevertPlan {
            item_type: subtype.name.to_string(),
            id,
            revision,
            expected: stored.latest_revision_id(),
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: RevertPlan) -> Result<ItemChange> {
        let saved = site
            .revert_item(
                (CONTENT, &plan.item_type),
                plan.id,
                plan.revision,
                plan.expected,
            )
            .await?;
        let subtype = site.item_type(CONTENT, &plan.item_type).await?;
        let revision = saved.latest_revision_id().to_string();
        let item = shown(site, &subtype, saved).await?;
        Ok(reverted(&plan, false, (item, Some(revision))))
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

impl Preview<AppContext, Invoker> for ContentRevert {
    fn preview(&self, plan: &RevertPlan) -> ItemChange {
        reverted(plan, true, (None, None))
    }
}

// ---------------------------------------------------------------------------------------
// content.rekey, term.rekey
// ---------------------------------------------------------------------------------------

const CONTENT_REKEY_TOOL: Definition = Definition {
    name: "content.rekey",
    summary: concat!(
        "Change the stable key an item has: its former key is retired for ever (only the operator can release it), so whatever named the item by it names nothing.",
        needs_a_person!()
    ),
    permissions: &[ADMIN_ACCESS, crate::keys::SET_KEYS],
    authority: false,
    effect: Effect::Destructive,
    idempotent: true,
    audit: None,
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id", "key"],
        ..CliShape::words(&["content", "rekey"])
    },
    not_on: &[],
};

const TERM_REKEY_TOOL: Definition = Definition {
    name: "term.rekey",
    summary: concat!(
        "Change the stable key a term has: its former key is retired for ever (only the operator can release it).",
        needs_a_person!()
    ),
    cli: CliShape {
        positional: &["type", "id", "key"],
        ..CliShape::words(&["term", "rekey"])
    },
    ..CONTENT_REKEY_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RekeyInput {
    /// The content type (for a term: its term set).
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// Its new key: lower-case letters, digits and `_`, never one another item of the type has
    /// or had.
    key: String,
}

/// `content.rekey` or `term.rekey` (forty-third review AJ3): replacing a key is destructive —
/// the former key can never be used again —, so it is confirmed, needs a person and is not
/// offered to agents, unlike giving an item its first key.
struct ItemRekey(&'static Definition);

#[async_trait]
impl Tool<AppContext, Invoker> for ItemRekey {
    type Input = RekeyInput;
    type Output = ItemChange;
    type Plan = ChangePlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: RekeyInput) -> Result<ChangePlan> {
        let entity_type = entity_type_of(self.0);
        let subtype = site.item_type(entity_type, &input.item_type).await?;
        let id = site.item_id(&subtype, &input.id).await?;
        let save = site
            .changed_item(&subtype, id, None, None, Map::new())
            .await?;
        let expected = revision_of(&save)?;
        let key = site.key_for(&subtype, &input.key, Some(id)).await?;
        let held = site.key_of(id).await?;
        let changes = if held.as_deref() == Some(key.as_str()) {
            Vec::new()
        } else {
            vec!["key".to_owned()]
        };
        Ok(ChangePlan {
            changes,
            key: held,
            request: ItemChangeRequest {
                entity_type: entity_type.to_owned(),
                subtype: subtype.name.to_string(),
                id,
                expected,
                title: None,
                fields: Map::new(),
                set_key: Some(key.to_string()),
                replace_key: true,
            },
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ChangePlan) -> Result<ItemChange> {
        let entity_type = plan.request.entity_type.clone();
        let type_name = plan.request.subtype.clone();
        let id = plan.request.id;
        let made = site.change_item(plan.request).await?;
        finished(site, (&entity_type, &type_name, id), "rekeyed", made).await
    }

    fn text(&self, output: &ItemChange) -> Vec<String> {
        change_text(output)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for ItemRekey {
    fn preview(&self, plan: &ChangePlan) -> ItemChange {
        preview_change(&plan.changes, "rekeyed", plan.request.id)
    }

    /// The revision, the key that is retired and the new one.
    fn basis(&self, plan: &ChangePlan) -> Option<String> {
        Some(format!(
            "revision {}, key {:?}, new key {:?}",
            plan.request.expected, plan.key, plan.request.set_key
        ))
    }

    async fn describe(&self, site: &Reads<'_>, plan: &ChangePlan) -> Result<Description> {
        site.describe_rekeying(
            plan.request.id,
            plan.key.as_deref(),
            plan.request.set_key.as_deref().unwrap_or_default(),
        )
        .await
    }
}

// ---------------------------------------------------------------------------------------
// content.release_key
// ---------------------------------------------------------------------------------------

/// Why releasing a key is the command line's only.
const OPERATORS_ONLY: &str =
    "releasing a retired key is the site operator's decision, made on the command line";

const KEY_RELEASE_TOOL: Definition = Definition {
    name: "content.release_key",
    summary: concat!(
        "Release a retired stable key of a content type or a term set, so a later item may take it (the operator's only; recorded in the audit log). Whatever still names the key will name that item.",
        " Destructive: confirmed, never run for an API token, and not to be asked for through the approval inbox."
    ),
    permissions: &[crate::keys::SET_KEYS],
    authority: false,
    effect: Effect::Destructive,
    idempotent: false,
    audit: Some(actions::CONTENT_KEY_RELEASE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "key"],
        ..CliShape::words(&["content", "release-key"])
    },
    not_on: &[(Front::Api, OPERATORS_ONLY), (Front::Agent, OPERATORS_ONLY)],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReleaseInput {
    /// The content type, or with `term` the term set.
    #[serde(rename = "type")]
    item_type: String,
    /// The retired key.
    key: String,
    /// The type is a term set.
    #[serde(default)]
    term: bool,
}

/// A release planned: the type and the key.
pub(super) struct ReleasePlan {
    entity_type: &'static str,
    item_type: String,
    key: Identifier,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Released {
    #[serde(rename = "type")]
    item_type: String,
    key: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

/// `content.release_key` (forty-third review AJ3): the one way a retired key is used again.
struct KeyRelease;

fn released(plan: &ReleasePlan, dry_run: bool) -> Released {
    Released {
        item_type: plan.item_type.clone(),
        key: plan.key.to_string(),
        dry_run,
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for KeyRelease {
    type Input = ReleaseInput;
    type Output = Released;
    type Plan = ReleasePlan;

    fn definition(&self) -> &'static Definition {
        &KEY_RELEASE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ReleaseInput) -> Result<ReleasePlan> {
        if !site.by_operator() {
            return Err(Error::access_denied(OPERATORS_ONLY));
        }
        let entity_type = if input.term { TERM } else { CONTENT };
        let subtype = site.item_type(entity_type, &input.item_type).await?;
        let key = crate::keys::parse(&input.key, "key")?;
        if !site.key_retired(&subtype, key.as_str()).await? {
            return Err(Error::not_found(format!("retired key `{key}`")));
        }
        Ok(ReleasePlan {
            entity_type,
            item_type: subtype.name.to_string(),
            key,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ReleasePlan) -> Result<Released> {
        let subtype = site.item_type(plan.entity_type, &plan.item_type).await?;
        site.release_key(&subtype, &plan.key).await?;
        Ok(released(&plan, false))
    }

    fn text(&self, output: &Released) -> Vec<String> {
        let line = format!("key {} of {}", output.key, output.item_type);
        if output.dry_run {
            vec![format!(
                "Dry run: would release {line}; nothing was changed."
            )]
        } else {
            vec![format!("Released {line}: a later item may take it.")]
        }
    }
}

impl Preview<AppContext, Invoker> for KeyRelease {
    fn preview(&self, plan: &ReleasePlan) -> Released {
        released(plan, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cursor reads back as written, and anything else is refused (it can only move where a
    /// page starts).
    #[test]
    fn a_cursor_reads_back_and_nothing_else_does() {
        let at = DateTime::parse_from_rfc3339("2026-12-27T10:00:00.123456Z")
            .expect("time")
            .with_timezone(&Utc);
        let id = Uuid::now_v7();
        assert_eq!(
            cursor_from(&cursor_of(at, id)).expect("read back"),
            (at, id)
        );
        for bad in ["", "zz", &hex::encode("no bar"), &hex::encode("x|y")] {
            assert!(cursor_from(bad).is_err(), "{bad}");
        }
    }

    /// A value over the cap is replaced and named; one under it is kept.
    #[test]
    fn long_values_are_cut_and_named() {
        let presented = json!({
            "id": Uuid::nil(), "type": "article", "title": "t", "language": "en",
            "languages": ["en"], "published": false, "revision": Uuid::nil(),
            "created_at": "2026-12-27T10:00:00Z", "updated_at": "2026-12-27T10:00:00Z",
            "owner": null, "editable": true, "key": null,
            "fields": { "long": "x".repeat(3000), "short": "y" },
            "translation": null,
        });
        let item = Item::of(presented, LIST_CAP).expect("an item");
        assert_eq!(item.truncated, ["long"]);
        assert_eq!(item.fields["long"]["truncated"], true);
        assert_eq!(item.fields["short"], "y");
    }
}
