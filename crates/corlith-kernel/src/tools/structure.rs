//! The structure tools (ARCHITECTURE "Tools", "The site-owner assistant"): a content type or a term
//! set made; a field of a content type added, changed and removed; listings read, made, changed and
//! deleted — what the administration's Structure, Terms and Listings pages do, through the same
//! functions and the same permissions (`structure.administer`, `listings.administer`), which ask
//! for no step-up there and ask for none here.
//!
//! A change is made to the type or the listing as the plan read it: one changed meanwhile is a
//! conflict, so no change of anyone is lost. Removing a field takes its value out of every item, and
//! the dry run says of how many; it and deleting a listing are destructive, so they are confirmed,
//! and may be a step of a drafted plan only where the person confirms that step.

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
        .with_preview(TypeChangeField)?
        .with_preview(TypeRemoveField)?
        .with_preview(TermSetCreate)?
        .with(ListingList)?
        .with_preview(ListingCreate)?
        .with_preview(ListingUpdate)?
        .with_preview(ListingDelete)
}

// ---------------------------------------------------------------------------------------
// type.create, type.add_field, type.change_field, type.remove_field, term.create_set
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

const TYPE_CHANGE_FIELD_TOOL: Definition = Definition {
    name: "type.change_field",
    summary: "Change how a field of a content type is presented to who fills it in: its label, its help and whether it is required. Its key, its field type and every value stay. An item without a value of a field that becomes required can be saved again only with one.",
    idempotent: true,
    audit: Some(actions::SUBTYPE_UPDATE.name()),
    cli: CliShape {
        positional: &["type", "field"],
        ..CliShape::words(&["type", "change-field"])
    },
    ..TYPE_CREATE_TOOL
};

const TYPE_REMOVE_FIELD_TOOL: Definition = Definition {
    name: "type.remove_field",
    summary: "Remove a field from a content type, and with it its value from every item: the dry run says from how many. Earlier versions of the items keep theirs. Destructive: confirmed, never run for an API token and not offered to agents.",
    effect: Effect::Destructive,
    audit: Some(actions::SUBTYPE_UPDATE.name()),
    cli: CliShape {
        positional: &["type", "field"],
        ..CliShape::words(&["type", "remove-field"])
    },
    ..TYPE_CREATE_TOOL
};

const TERM_CREATE_SET_TOOL: Definition = Definition {
    name: "term.create_set",
    summary: "Make a term set, whose terms can be put below one another and in an order. Refused when the name is in use.",
    cli: CliShape {
        positional: &["name", "label"],
        ..CliShape::words(&["term", "create-set"])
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FieldChangeInput {
    /// The content type, by its key.
    #[serde(rename = "type")]
    type_name: String,
    /// The field, by its key.
    field: String,
    /// What the form calls it from now on (as it is unless given).
    #[serde(default)]
    label: Option<String>,
    /// Help shown beside it in the form (as it is unless given; empty: none).
    #[serde(default)]
    help_text: Option<String>,
    /// An item cannot be saved without it from now on.
    #[serde(default)]
    required: bool,
    /// An item can be saved without it from now on.
    #[serde(default)]
    optional: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FieldRemovalInput {
    /// The content type, by its key.
    #[serde(rename = "type")]
    type_name: String,
    /// The field, by its key.
    field: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct TermSetInput {
    /// Its key, e.g. `topics`: lower-case letters, digits and `_`, beginning with a letter. It
    /// cannot be changed here later.
    name: String,
    /// What people call it, e.g. `Topics`.
    label: String,
    #[serde(default)]
    description: String,
}

/// What was done to a content type or a term set, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct TypeChanged {
    /// `created`, `field_added` or `field_changed`.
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
    /// Help shown beside it in the form.
    #[serde(skip_serializing_if = "String::is_empty")]
    help: String,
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
                help: field.description.clone(),
            })
            .collect(),
    }
}

fn type_text(kind: &str, output: &TypeChanged) -> Vec<String> {
    let what = match output.outcome.as_str() {
        "created" => "made",
        "field_added" => "given a field",
        _ => "given a changed field",
    };
    let mut lines = vec![format!("{kind} {} ({}) {what}", output.name, output.label)];
    lines.extend(output.fields.iter().map(|field| {
        format!(
            "  {} ({}): {}{}{}",
            field.name,
            field.field_type,
            field.label,
            if field.required { ", required" } else { "" },
            if field.help.is_empty() {
                String::new()
            } else {
                format!(" [{}]", field.help)
            }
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
        type_text("Content type", output)
    }
}

impl Preview<AppContext, Invoker> for TypeCreate {
    fn preview(&self, subtype: &Subtype) -> TypeChanged {
        changed(subtype, "created", true)
    }
}

/// A change of a field: the type as the plan read it, and as it would be.
pub(super) struct FieldPlan {
    base: Subtype,
    after: Subtype,
}

impl FieldPlan {
    /// What the change stands on: the whole type.
    fn stands_on(&self) -> String {
        format!("type {}", super::digest(&json!(self.base).to_string()))
    }
}

/// The place of field `field` in `subtype`.
fn place_of(subtype: &Subtype, field: &str) -> Result<usize> {
    let field = field.trim();
    subtype
        .fields
        .iter()
        .position(|one| one.name.as_str() == field)
        .ok_or_else(|| Error::not_found(format!("field `{field}`")))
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
        type_text("Content type", output)
    }
}

impl Preview<AppContext, Invoker> for TypeAddField {
    fn preview(&self, plan: &FieldPlan) -> TypeChanged {
        changed(&plan.after, "field_added", true)
    }

    fn footing(&self, plan: &FieldPlan) -> String {
        plan.stands_on()
    }
}

struct TypeChangeField;

#[async_trait]
impl Tool<AppContext, Invoker> for TypeChangeField {
    type Input = FieldChangeInput;
    type Output = TypeChanged;
    type Plan = FieldPlan;

    fn definition(&self) -> &'static Definition {
        &TYPE_CHANGE_FIELD_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: FieldChangeInput) -> Result<FieldPlan> {
        if input.required && input.optional {
            return Err(Error::invalid(
                "optional",
                "not both `required` and `optional`",
            ));
        }
        if input.label.is_none() && input.help_text.is_none() && !input.required && !input.optional
        {
            return Err(Error::invalid(
                "field",
                "say what to change: `label`, `help_text`, `required` or `optional`",
            ));
        }
        let base = site.stored_type(crate::CONTENT, &input.type_name).await?;
        let place = place_of(&base, &input.field)?;
        let mut after = base.clone();
        let field = &mut after.fields[place];
        if let Some(label) = input.label {
            label.trim().clone_into(&mut field.label);
        }
        if let Some(help) = input.help_text {
            field.description = help;
        }
        if input.required || input.optional {
            field.required = input.required;
        }
        site.changed_type_fits(&base, &after)?;
        Ok(FieldPlan { base, after })
    }

    async fn commit(&self, site: &Writes<'_>, plan: FieldPlan) -> Result<TypeChanged> {
        let stored = site.change_type(&plan.base, plan.after).await?;
        Ok(changed(&stored, "field_changed", false))
    }

    fn text(&self, output: &TypeChanged) -> Vec<String> {
        type_text("Content type", output)
    }
}

impl Preview<AppContext, Invoker> for TypeChangeField {
    fn preview(&self, plan: &FieldPlan) -> TypeChanged {
        changed(&plan.after, "field_changed", true)
    }

    fn footing(&self, plan: &FieldPlan) -> String {
        plan.stands_on()
    }
}

/// What the removal of a field did, or — in a dry run — would do.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct FieldRemoved {
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    #[serde(rename = "type")]
    type_name: String,
    field: String,
    /// What the form called it.
    label: String,
    /// How many items lose their value of it: published ones and drafts, each translation counted
    /// by itself, those that the caller may not see among them.
    items: u64,
    /// How many listings use the field and show nothing until they are changed.
    listings: usize,
    /// What it means for plugins that are not running.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// A field to remove, and what goes with it.
pub(super) struct RemovalPlan {
    types: FieldPlan,
    removed: FieldRemoved,
}

struct TypeRemoveField;

#[async_trait]
impl Tool<AppContext, Invoker> for TypeRemoveField {
    type Input = FieldRemovalInput;
    type Output = FieldRemoved;
    type Plan = RemovalPlan;

    fn definition(&self) -> &'static Definition {
        &TYPE_REMOVE_FIELD_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: FieldRemovalInput) -> Result<RemovalPlan> {
        let base = site.stored_type(crate::CONTENT, &input.type_name).await?;
        let mut after = base.clone();
        let field = after.fields.remove(place_of(&base, &input.field)?);
        site.changed_type_fits(&base, &after)?;
        let removed = FieldRemoved {
            dry_run: true,
            type_name: base.name.to_string(),
            warnings: site.field_can_go(&base, &field.name).await?,
            items: site.values_held(&base, &field.name).await?,
            listings: site.listings_broken_by(&after).await?,
            field: field.name.to_string(),
            label: field.label,
        };
        Ok(RemovalPlan {
            types: FieldPlan { base, after },
            removed,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: RemovalPlan) -> Result<FieldRemoved> {
        site.change_type(&plan.types.base, plan.types.after).await?;
        Ok(FieldRemoved {
            dry_run: false,
            ..plan.removed
        })
    }

    fn text(&self, output: &FieldRemoved) -> Vec<String> {
        let mut lines = vec![
            format!(
                "Field {} ({}) of content type {} removed",
                output.field, output.label, output.type_name
            ),
            format!(
                "Items that lose their value of it: {} (each translation counted)",
                output.items
            ),
        ];
        if output.listings > 0 {
            lines.push(format!(
                "Listings that use it and show nothing until they are changed: {}",
                output.listings
            ));
        }
        lines.extend(output.warnings.iter().cloned());
        said(lines, output.dry_run)
    }
}

impl Preview<AppContext, Invoker> for TypeRemoveField {
    fn preview(&self, plan: &RemovalPlan) -> FieldRemoved {
        plan.removed.clone()
    }

    fn footing(&self, plan: &RemovalPlan) -> String {
        plan.types.stands_on()
    }

    fn destroys_as_a_step(&self) -> bool {
        true
    }
}

struct TermSetCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for TermSetCreate {
    type Input = TermSetInput;
    type Output = TypeChanged;
    type Plan = Subtype;

    fn definition(&self) -> &'static Definition {
        &TERM_CREATE_SET_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: TermSetInput) -> Result<Subtype> {
        let name = key_of("name", &input.name)?;
        let set = crate::terms::new_set(name, &input.label, &input.description)?;
        site.new_type_fits(&set).await?;
        Ok(set)
    }

    async fn commit(&self, site: &Writes<'_>, set: Subtype) -> Result<TypeChanged> {
        let stored = site.create_type(set).await?;
        Ok(changed(&stored, "created", false))
    }

    fn text(&self, output: &TypeChanged) -> Vec<String> {
        type_text("Term set", output)
    }
}

impl Preview<AppContext, Invoker> for TermSetCreate {
    fn preview(&self, set: &Subtype) -> TypeChanged {
        changed(set, "created", true)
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
// listing.create, listing.update, listing.delete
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

const LISTING_UPDATE_TOOL: Definition = Definition {
    name: "listing.update",
    summary: "Change a listing: what is given replaces what it has, and everything else stays, the filters it offers visitors and its feed among it. Refused when the address is in use.",
    idempotent: true,
    cli: CliShape {
        positional: &["name"],
        ..CliShape::words(&["listing", "update"])
    },
    ..LISTING_CREATE_TOOL
};

const LISTING_DELETE_TOOL: Definition = Definition {
    name: "listing.delete",
    summary: "Delete a listing with its page and its feed; what it lists stays. Where a page of the site shows it, nothing is shown in its place. Destructive: confirmed, never run for an API token and not offered to agents.",
    effect: Effect::Destructive,
    audit: Some(actions::LISTING_DELETE.name()),
    cli: CliShape {
        positional: &["name"],
        ..CliShape::words(&["listing", "delete"])
    },
    ..LISTING_CREATE_TOOL
};

/// A condition every item of the listing fulfils.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Condition {
    /// The key of a reference field, for a condition on an item it names (one the reader may
    /// view) instead of on the listed item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    through: Option<String>,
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
    /// The key of a reference field, to order by the first item it names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    through: Option<String>,
    /// `field`, `created`, `updated` or `title`.
    by: String,
    /// The field's key, when `by` is `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// Largest, or latest, first.
    #[serde(default)]
    descending: bool,
}

/// A figure said of each group.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Total {
    /// `count` (how many items), `sum`, `average`, `minimum` or `maximum`.
    of: String,
    /// The key of the field it is of, for every figure but `count`: a number, or for `minimum`
    /// and `maximum` also a date, in a field with one value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
}

/// Groups shown instead of the single items, each leading to its items where visitors may choose
/// by the same field. Only items the reader may view are counted.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Groups {
    /// The key of the field whose value the items of a group share: a short text, a number or a
    /// yes-or-no with one value, or a reference to content or terms.
    field: String,
    /// `table` or `list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<String>,
    /// How many items a group has, unless given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    totals: Vec<Total>,
    /// `name` (unless given) or `count`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<String>,
    /// The last name, or the largest group, first.
    #[serde(default)]
    descending: bool,
    /// The most groups shown (50 unless given).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limit: Option<u32>,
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
    /// `author.bio`: of the items `author` names; `author.`: their title.
    #[serde(default)]
    show_fields: Vec<String>,
    /// Show groups of the items first.
    #[serde(default)]
    groups: Option<Groups>,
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListingChangeInput {
    /// The listing, by its key.
    name: String,
    /// What the administration calls it.
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    description: Option<String>,
    /// The content types it lists, by key: these and no others.
    #[serde(default)]
    types: Option<Vec<String>>,
    /// What every listed item fulfils: these conditions in place of the ones it has.
    #[serde(default)]
    conditions: Option<Vec<Condition>>,
    /// Earlier ones first, in place of the order it has.
    #[serde(default)]
    sort: Option<Vec<Order>>,
    /// Items on one page.
    #[serde(default)]
    page_size: Option<u32>,
    /// Show these fields beside the title in a table; an empty list: each item in its summary.
    /// `author.bio`: of the items `author` names; `author.`: their title.
    #[serde(default)]
    show_fields: Option<Vec<String>>,
    /// Show groups of the items first, in place of the groups it has.
    #[serde(default)]
    groups: Option<Groups>,
    /// Show the single items, not groups of them.
    #[serde(default)]
    no_groups: bool,
    /// The address of its page, which it gets if it has none.
    #[serde(default)]
    path: Option<String>,
    /// The title of its page.
    #[serde(default)]
    title: Option<String>,
    /// Take its page away.
    #[serde(default)]
    no_page: bool,
    /// Shown when nothing is listed.
    #[serde(default)]
    empty_text: Option<String>,
}

/// The stored form of `conditions`, all of which hold.
fn criteria(conditions: &[Condition]) -> Value {
    let items: Vec<Value> = conditions
        .iter()
        .map(|condition| {
            let mut stored = json!(condition);
            stored["kind"] = json!("condition");
            stored
        })
        .collect();
    json!({ "match": "all", "items": items })
}

/// How results are shown: `fields` in a table, or without any in the default way. `author.bio` is
/// a field of the items that reference field `author` names, and `author.` their title.
fn show(fields: &[String]) -> Value {
    if fields.is_empty() {
        json!(corlith_listing::Show::default())
    } else {
        let fields: Vec<Value> = fields
            .iter()
            .map(|field| match field.split_once('.') {
                Some((through, "")) => json!({ "through": through }),
                Some((through, field)) => json!({ "through": through, "field": field }),
                None => json!(field),
            })
            .collect();
        json!({ "style": "fields", "fields": fields })
    }
}

/// The listing that the stored form `document` is, whose own checks say what is wrong with a
/// condition or an order.
fn listing_of(document: Value) -> Result<Listing> {
    serde_json::from_value(document).map_err(|error| {
        Error::invalid(
            "listing",
            corlith_core::msg!("tools-bad-input", detail = error.to_string()),
        )
    })
}

impl ListingChangeInput {
    /// `base` with what is given in place of what it has.
    fn changed(self, base: &Listing) -> Result<Listing> {
        let mut document = json!(base);
        if self.no_page && (self.path.is_some() || self.title.is_some()) {
            return Err(Error::invalid(
                "no_page",
                "not together with a `path` or a `title`",
            ));
        }
        if self.no_groups && self.groups.is_some() {
            return Err(Error::invalid("no_groups", "not together with `groups`"));
        }
        for (member, value) in [
            ("label", self.label.map(|label| json!(label.trim()))),
            ("description", self.description.map(|text| json!(text))),
            ("subtypes", self.types.map(|types| json!(types))),
            ("criteria", self.conditions.as_deref().map(criteria)),
            ("sort", self.sort.map(|sort| json!(sort))),
            ("page_size", self.page_size.map(|size| json!(size))),
            ("show", self.show_fields.as_deref().map(show)),
            ("groups", self.groups.map(|groups| json!(groups))),
            ("empty_text", self.empty_text.map(|text| json!(text))),
        ] {
            if let Some(value) = value {
                document[member] = value;
            }
        }
        if self.no_groups {
            document["groups"] = Value::Null;
        }
        if self.no_page {
            document["page"] = Value::Null;
        }
        if let Some(path) = &self.path {
            if document["page"].is_null() {
                document["page"] = json!({ "title": document["label"] });
            }
            document["page"]["path"] = json!(path.trim());
        }
        if let Some(title) = self.title {
            if document["page"].is_null() {
                return Err(Error::invalid(
                    "title",
                    "only a listing with a `path` has one",
                ));
            }
            document["page"]["title"] = json!(title);
        }
        listing_of(document)
    }
}

impl ListingInput {
    /// The listing it describes, by way of the stored form.
    fn listing(self) -> Result<Listing> {
        let mut document = json!({
            "name": self.name.trim(),
            "label": self.label.trim(),
            "description": self.description,
            "entity_type": crate::CONTENT,
            "subtypes": self.types,
            "criteria": criteria(&self.conditions),
            "sort": self.sort,
            "empty_text": self.empty_text,
        });
        if let Some(size) = self.page_size {
            document["page_size"] = json!(size);
        }
        document["show"] = show(&self.show_fields);
        if let Some(groups) = &self.groups {
            document["groups"] = json!(groups);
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
        listing_of(document)
    }
}

/// What was made, changed or deleted, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ListingMade {
    /// `created`, `updated` or `deleted`.
    outcome: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    name: String,
    label: String,
    types: Vec<String>,
    /// The address of its page.
    path: Option<String>,
}

fn made(listing: &Listing, outcome: &str, dry_run: bool) -> ListingMade {
    ListingMade {
        outcome: outcome.to_owned(),
        dry_run,
        name: listing.name.to_string(),
        label: listing.label.clone(),
        types: listing.subtypes.iter().map(ToString::to_string).collect(),
        path: listing.page.as_ref().map(|page| page.path.clone()),
    }
}

fn listing_text(output: &ListingMade) -> Vec<String> {
    let (what, shown) = match output.outcome.as_str() {
        "created" => ("made", "shown at"),
        "updated" => ("changed", "shown at"),
        _ => ("deleted", "with its page at"),
    };
    said(
        vec![format!(
            "Listing {} ({}) of {} {what}{}",
            output.name,
            output.label,
            output.types.join(", "),
            output
                .path
                .as_ref()
                .map(|path| format!(", {shown} {path}"))
                .unwrap_or_default()
        )],
        output.dry_run,
    )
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
        Ok(made(&stored, "created", false))
    }

    fn text(&self, output: &ListingMade) -> Vec<String> {
        listing_text(output)
    }
}

impl Preview<AppContext, Invoker> for ListingCreate {
    fn preview(&self, listing: &Listing) -> ListingMade {
        made(listing, "created", true)
    }
}

/// What a change of `listing` stands on: the whole of it.
fn listing_stands_on(listing: &Listing) -> String {
    format!("listing {}", super::digest(&json!(listing).to_string()))
}

/// A listing to change: as the plan read it, and as it would be.
pub(super) struct ListingPlan {
    base: Listing,
    after: Listing,
}

struct ListingUpdate;

#[async_trait]
impl Tool<AppContext, Invoker> for ListingUpdate {
    type Input = ListingChangeInput;
    type Output = ListingMade;
    type Plan = ListingPlan;

    fn definition(&self) -> &'static Definition {
        &LISTING_UPDATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ListingChangeInput) -> Result<ListingPlan> {
        let base = site.listing(&input.name).await?;
        let after = input.changed(&base)?;
        site.changed_listing_fits(&after).await?;
        Ok(ListingPlan { base, after })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ListingPlan) -> Result<ListingMade> {
        let stored = site.change_listing(&plan.base, plan.after).await?;
        Ok(made(&stored, "updated", false))
    }

    fn text(&self, output: &ListingMade) -> Vec<String> {
        listing_text(output)
    }
}

impl Preview<AppContext, Invoker> for ListingUpdate {
    fn preview(&self, plan: &ListingPlan) -> ListingMade {
        made(&plan.after, "updated", true)
    }

    fn footing(&self, plan: &ListingPlan) -> String {
        listing_stands_on(&plan.base)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListingName {
    /// The listing, by its key.
    name: String,
}

struct ListingDelete;

#[async_trait]
impl Tool<AppContext, Invoker> for ListingDelete {
    type Input = ListingName;
    type Output = ListingMade;
    type Plan = Listing;

    fn definition(&self) -> &'static Definition {
        &LISTING_DELETE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ListingName) -> Result<Listing> {
        site.listing(&input.name).await
    }

    async fn commit(&self, site: &Writes<'_>, base: Listing) -> Result<ListingMade> {
        site.delete_listing(&base).await?;
        Ok(made(&base, "deleted", false))
    }

    fn text(&self, output: &ListingMade) -> Vec<String> {
        listing_text(output)
    }
}

impl Preview<AppContext, Invoker> for ListingDelete {
    fn preview(&self, base: &Listing) -> ListingMade {
        made(base, "deleted", true)
    }

    fn footing(&self, base: &Listing) -> String {
        listing_stands_on(base)
    }

    fn destroys_as_a_step(&self) -> bool {
        true
    }
}
