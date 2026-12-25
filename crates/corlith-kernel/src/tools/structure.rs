//! The structure tools (ARCHITECTURE "Tools", "The site-owner assistant"): a content type made, a
//! field added to one, and listings read and made — what the administration's Structure and
//! Listings pages do, through the same functions and the same permissions
//! (`structure.administer`, `listings.administer`), which ask for no step-up there and ask for
//! none here.
//!
//! Each only adds: changing or removing a field, a type or a listing stays on those pages. A
//! field is added to the type as the plan read it — a type changed meanwhile is a conflict, so no
//! change of anyone is lost.

use std::num::NonZeroU32;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{Cardinality, FieldDefinition, Subtype};
use corlith_listing::Listing;
use corlith_tools::{CliShape, Definition, Effect, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::defs::{Nothing, said};
use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;

/// Who administers content types.
const STRUCTURE_ADMINISTER: &str = "structure.administer";
/// Who administers listings.
const LISTINGS_ADMINISTER: &str = crate::listings::LISTINGS_ADMINISTER;

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with_preview(TypeCreate)?
        .with_preview(TypeAddField)?
        .with(ListingList)?
        .with_preview(ListingCreate)
}

// ---------------------------------------------------------------------------------------
// type.create, type.add_field
// ---------------------------------------------------------------------------------------

const TYPE_CREATE_TOOL: Definition = Definition {
    name: "type.create",
    summary: "Make a content type with its fields, ready for items. Refused when the name is in use.",
    permissions: &[STRUCTURE_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::SUBTYPE_CREATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["name", "label"],
        renamed: &[("new_fields", "field")],
        ..CliShape::words(&["type", "create"])
    },
    not_on: &[],
};

const TYPE_ADD_FIELD_TOOL: Definition = Definition {
    name: "type.add_field",
    summary: "Add one field to a content type, after the ones it has. Items keep their values; the new field is empty in each.",
    audit: Some(actions::SUBTYPE_UPDATE.name()),
    cli: CliShape {
        positional: &["type"],
        ..CliShape::words(&["type", "add-field"])
    },
    ..TYPE_CREATE_TOOL
};

/// A field to make.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NewField {
    /// Its key: lower-case letters, digits and `_`, beginning with a letter.
    name: String,
    /// What the form calls it.
    label: String,
    /// `text` (one line), `long_text`, `formatted_text`, `integer`, `decimal`, `boolean`,
    /// `datetime`, `email`, `url`, `list` (one of `settings.allowed_values`), `entity_reference`
    /// (another item or a term) or `json`, or a type a plugin adds.
    field_type: String,
    /// Whether an item cannot be saved without it.
    #[serde(default)]
    required: bool,
    /// The most values it holds: 1 unless given, 0 for any number.
    #[serde(default = "one")]
    values: u32,
    /// Help shown beside it in the form.
    #[serde(default)]
    help: String,
    /// Whether each translation has its own value.
    #[serde(default)]
    per_language: bool,
    /// Settings of its field type, e.g. `{"max_length": 100}` (`text`), `{"allowed_values": ["a"]}`
    /// (`list`), `{"target_type": "content", "target_subtypes": ["page"]}` or
    /// `{"target_type": "term", "target_subtypes": ["tags"]}` (`entity_reference`).
    #[serde(default)]
    settings: serde_json::Map<String, Value>,
}

fn one() -> u32 {
    1
}

impl NewField {
    fn definition(self) -> Result<FieldDefinition> {
        let name = key_of("name", &self.name)?;
        let field_type = key_of("field_type", &self.field_type)?;
        Ok(FieldDefinition::new(name, self.label.trim(), field_type)
            .required(self.required)
            .cardinality(
                NonZeroU32::new(self.values).map_or(Cardinality::Unlimited, Cardinality::Limited),
            )
            .settings(if self.settings.is_empty() {
                Value::Null
            } else {
                Value::Object(self.settings)
            })
            .description(self.help)
            .per_language(self.per_language))
    }
}

/// `text` as a key, or what is wrong with input `field`.
fn key_of(field: &'static str, text: &str) -> Result<Identifier> {
    Identifier::new(text.trim()).map_err(|error| Error::invalid(field, error.to_string()))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct TypeInput {
    /// Its key, e.g. `event`: lower-case letters, digits and `_`, beginning with a
    /// letter. It cannot be changed here later.
    name: String,
    /// What people call it, e.g. `Event`.
    label: String,
    #[serde(default)]
    description: String,
    /// Its fields, in the order of the form. Every item has a title beside them: give none here.
    #[serde(default)]
    new_fields: Vec<NewField>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FieldInput {
    /// The content type, by its key.
    #[serde(rename = "type")]
    type_name: String,
    /// The field.
    field: NewField,
}

/// What was done to a content type, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct TypeChanged {
    /// `created` or `field_added`.
    outcome: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    #[serde(rename = "type")]
    name: String,
    label: String,
    /// The type's fields after it, each with its field type.
    fields: Vec<FieldLine>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct FieldLine {
    name: String,
    label: String,
    field_type: String,
    required: bool,
}

fn changed(subtype: &Subtype, outcome: &str, dry_run: bool) -> TypeChanged {
    TypeChanged {
        outcome: outcome.to_owned(),
        dry_run,
        name: subtype.name.to_string(),
        label: subtype.label.clone(),
        fields: subtype
            .fields
            .iter()
            .map(|field| FieldLine {
                name: field.name.to_string(),
                label: field.label.clone(),
                field_type: field.field_type.to_string(),
                required: field.required,
            })
            .collect(),
    }
}

fn type_text(output: &TypeChanged) -> Vec<String> {
    let what = if output.outcome == "created" {
        "made"
    } else {
        "given a field"
    };
    let mut lines = vec![format!(
        "Content type {} ({}) {what}",
        output.name, output.label
    )];
    lines.extend(output.fields.iter().map(|field| {
        format!(
            "  {} ({}): {}{}",
            field.name,
            field.field_type,
            field.label,
            if field.required { ", required" } else { "" }
        )
    }));
    said(lines, output.dry_run)
}

struct TypeCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for TypeCreate {
    type Input = TypeInput;
    type Output = TypeChanged;
    type Plan = Subtype;

    fn definition(&self) -> &'static Definition {
        &TYPE_CREATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: TypeInput) -> Result<Subtype> {
        let name = key_of("name", &input.name)?;
        let mut subtype = Subtype::new(Identifier::new(crate::CONTENT)?, name, input.label.trim());
        subtype.description = input.description;
        subtype.fields = input
            .new_fields
            .into_iter()
            .map(NewField::definition)
            .collect::<Result<_>>()?;
        site.new_type_fits(&subtype).await?;
        Ok(subtype)
    }

    async fn commit(&self, site: &Writes<'_>, subtype: Subtype) -> Result<TypeChanged> {
        let stored = site.create_type(subtype).await?;
        Ok(changed(&stored, "created", false))
    }

    fn text(&self, output: &TypeChanged) -> Vec<String> {
        type_text(output)
    }
}

impl Preview<AppContext, Invoker> for TypeCreate {
    fn preview(&self, subtype: &Subtype) -> TypeChanged {
        changed(subtype, "created", true)
    }
}

/// A field to add: the type as the plan read it, and as it would be.
pub(super) struct FieldPlan {
    base: Subtype,
    after: Subtype,
}

struct TypeAddField;

#[async_trait]
impl Tool<AppContext, Invoker> for TypeAddField {
    type Input = FieldInput;
    type Output = TypeChanged;
    type Plan = FieldPlan;

    fn definition(&self) -> &'static Definition {
        &TYPE_ADD_FIELD_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: FieldInput) -> Result<FieldPlan> {
        let base = site.stored_type(crate::CONTENT, &input.type_name).await?;
        let mut after = base.clone();
        after.fields.push(input.field.definition()?);
        site.changed_type_fits(&base, &after)?;
        Ok(FieldPlan { base, after })
    }

    async fn commit(&self, site: &Writes<'_>, plan: FieldPlan) -> Result<TypeChanged> {
        let stored = site.change_type(&plan.base, plan.after).await?;
        Ok(changed(&stored, "field_added", false))
    }

    fn text(&self, output: &TypeChanged) -> Vec<String> {
        type_text(output)
    }
}

impl Preview<AppContext, Invoker> for TypeAddField {
    fn preview(&self, plan: &FieldPlan) -> TypeChanged {
        changed(&plan.after, "field_added", true)
    }

    fn footing(&self, plan: &FieldPlan) -> String {
        format!("type {}", super::digest(&json!(plan.base).to_string()))
    }
}

// ---------------------------------------------------------------------------------------
// listing.list
// ---------------------------------------------------------------------------------------

const LISTING_LIST_TOOL: Definition = Definition {
    name: "listing.list",
    summary: "Every listing: what it lists and the address of its page, if it has one.",
    permissions: &[LISTINGS_ADMINISTER],
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    cli: CliShape {
        rows: Some("listings"),
        ..CliShape::words(&["listing", "list"])
    },
    ..TYPE_CREATE_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ListingRow {
    name: String,
    label: String,
    /// `content` or `term`.
    kind: String,
    /// The content types or term sets it lists.
    types: Vec<String>,
    /// The address of its page.
    path: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ListingRows {
    listings: Vec<ListingRow>,
}

struct ListingList;

#[async_trait]
impl Tool<AppContext, Invoker> for ListingList {
    type Input = Nothing;
    type Output = ListingRows;
    type Plan = ListingRows;

    fn definition(&self) -> &'static Definition {
        &LISTING_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<ListingRows> {
        Ok(ListingRows {
            listings: site
                .listings()
                .await?
                .into_iter()
                .map(|listing| ListingRow {
                    name: listing.name.to_string(),
                    label: listing.label,
                    kind: listing.entity_type.to_string(),
                    types: listing.subtypes.iter().map(ToString::to_string).collect(),
                    path: listing.page.map(|page| page.path),
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, rows: ListingRows) -> Result<ListingRows> {
        Ok(rows)
    }

    fn text(&self, output: &ListingRows) -> Vec<String> {
        if output.listings.is_empty() {
            return vec!["No listings.".to_owned()];
        }
        output
            .listings
            .iter()
            .map(|row| {
                format!(
                    "{} ({}): {} {}",
                    row.name,
                    row.label,
                    row.types.join(", "),
                    row.path.as_deref().unwrap_or("[no page]")
                )
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// listing.create
// ---------------------------------------------------------------------------------------

const LISTING_CREATE_TOOL: Definition = Definition {
    name: "listing.create",
    summary: "Make a listing of content items: which types, under which conditions, in which order, and the page that shows it. Each reader sees only the items they may view. Refused when the name or the address is in use.",
    permissions: &[LISTINGS_ADMINISTER],
    audit: Some(actions::LISTING_UPDATE.name()),
    cli: CliShape {
        positional: &["name", "label"],
        renamed: &[
            ("types", "type"),
            ("conditions", "condition"),
            ("show_fields", "show-field"),
        ],
        ..CliShape::words(&["listing", "create"])
    },
    ..TYPE_CREATE_TOOL
};

/// A condition every item of the listing fulfils.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Condition {
    /// `field`, or a property of the item: `title`, `published`, `created`, `updated`,
    /// `language`.
    on: String,
    /// The field's key, when `on` is `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// `eq`, `ne`, `in`, `contains`, `gt`, `gte`, `lt`, `lte`, `is_null`, `is_not_null`,
    /// `within_days` (a date in the last so many days) or `upcoming` (a date field from now on,
    /// without a value).
    op: String,
    /// What it is compared with, of the field's own type (a date: RFC 3339).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    value: Value,
}

/// What the items are ordered by.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Order {
    /// `field`, `created`, `updated` or `title`.
    by: String,
    /// The field's key, when `by` is `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// Largest, or latest, first.
    #[serde(default)]
    descending: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListingInput {
    /// Its key, e.g. `coming_events`.
    name: String,
    /// What the administration calls it.
    label: String,
    #[serde(default)]
    description: String,
    /// The content types it lists, by key.
    types: Vec<String>,
    /// What every listed item fulfils (none: every item).
    #[serde(default)]
    conditions: Vec<Condition>,
    /// Earlier ones first (none: newest first).
    #[serde(default)]
    sort: Vec<Order>,
    /// Items on one page (10 unless given).
    #[serde(default)]
    page_size: Option<u32>,
    /// Show these fields beside the title in a table; none: each item in its summary.
    #[serde(default)]
    show_fields: Vec<String>,
    /// The address of its page, e.g. `/events` (none: it has no page).
    #[serde(default)]
    path: Option<String>,
    /// The title of its page (the label unless given).
    #[serde(default)]
    title: Option<String>,
    /// Shown when nothing is listed.
    #[serde(default)]
    empty_text: String,
}

impl ListingInput {
    /// The listing it describes, by way of the stored form, whose own checks say what is wrong
    /// with a condition or an order.
    fn listing(self) -> Result<Listing> {
        let conditions: Vec<Value> = self
            .conditions
            .iter()
            .map(|condition| {
                let mut stored = json!(condition);
                stored["kind"] = json!("condition");
                stored
            })
            .collect();
        let mut document = json!({
            "name": self.name.trim(),
            "label": self.label.trim(),
            "description": self.description,
            "entity_type": crate::CONTENT,
            "subtypes": self.types,
            "criteria": { "match": "all", "items": conditions },
            "sort": self.sort,
            "empty_text": self.empty_text,
        });
        if let Some(size) = self.page_size {
            document["page_size"] = json!(size);
        }
        if !self.show_fields.is_empty() {
            document["show"] = json!({ "style": "fields", "fields": self.show_fields });
        }
        match (self.path, self.title) {
            (Some(path), title) => {
                let title = title.unwrap_or_else(|| self.label.trim().to_owned());
                document["page"] = json!({ "path": path.trim(), "title": title });
            }
            (None, Some(_)) => {
                return Err(Error::invalid(
                    "title",
                    "only a listing with a `path` has one",
                ));
            }
            (None, None) => {}
        }
        serde_json::from_value(document).map_err(|error| {
            Error::invalid(
                "listing",
                corlith_core::msg!("tools-bad-input", detail = error.to_string()),
            )
        })
    }
}

/// What was made, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ListingMade {
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    name: String,
    label: String,
    types: Vec<String>,
    /// The address of its page.
    path: Option<String>,
}

fn made(listing: &Listing, dry_run: bool) -> ListingMade {
    ListingMade {
        dry_run,
        name: listing.name.to_string(),
        label: listing.label.clone(),
        types: listing.subtypes.iter().map(ToString::to_string).collect(),
        path: listing.page.as_ref().map(|page| page.path.clone()),
    }
}

struct ListingCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for ListingCreate {
    type Input = ListingInput;
    type Output = ListingMade;
    type Plan = Listing;

    fn definition(&self) -> &'static Definition {
        &LISTING_CREATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ListingInput) -> Result<Listing> {
        let listing = input.listing()?;
        site.new_listing_fits(&listing).await?;
        Ok(listing)
    }

    async fn commit(&self, site: &Writes<'_>, listing: Listing) -> Result<ListingMade> {
        let stored = site.create_listing(listing).await?;
        Ok(made(&stored, false))
    }

    fn text(&self, output: &ListingMade) -> Vec<String> {
        said(
            vec![format!(
                "Listing {} ({}) of {} made{}",
                output.name,
                output.label,
                output.types.join(", "),
                output
                    .path
                    .as_ref()
                    .map(|path| format!(", shown at {path}"))
                    .unwrap_or_default()
            )],
            output.dry_run,
        )
    }
}

impl Preview<AppContext, Invoker> for ListingCreate {
    fn preview(&self, listing: &Listing) -> ListingMade {
        made(listing, true)
    }
}
