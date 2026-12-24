//! **The content types as a writer needs them** (`content.describe`, `content.sample`,
//! ARCHITECTURE "Content tools"): for one principal, the types it may write in, the fields the
//! entry form offers it there, and of each field what a value looks like — a JSON schema of
//! exactly what a tool or the web API is given in `fields`, with an example where one can be made
//! without the site's content.
//!
//! It describes, and decides nothing: every save is checked as ever ([`crate::items`]).

use corlith_core::{Error, Identifier, Result};
use corlith_entity::{Cardinality, EntityQuery, FieldDefinition, FormattedText, Subtype};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::access::{Operation, Target};
use crate::context::AppContext;
use corlith_auth::Principal;

/// One type of content, as a principal may write in it.
#[derive(Debug, Clone, Serialize)]
pub struct DescribedType {
    pub entity_type: String,
    pub name: String,
    pub label: String,
    pub description: String,
    /// Whether the principal may create items of it.
    pub may_create: bool,
    /// Whether they move through review stages, and are published by a move.
    pub staged: bool,
    pub fields: Vec<DescribedField>,
}

/// One field the entry form offers.
#[derive(Debug, Clone, Serialize)]
pub struct DescribedField {
    pub name: String,
    pub label: String,
    pub field_type: String,
    /// What the form says about it.
    pub help: String,
    pub required: bool,
    /// Whether each translation has its own value.
    pub per_language: bool,
    /// The JSON schema of what `fields.<name>` is given.
    pub value: Value,
    /// A value of that shape (`null` when it takes something of the site's, such as a file).
    pub example: Value,
}

/// What `subtype` is for `principal`.
pub async fn describe(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
) -> Result<DescribedType> {
    let (entity_type, name) = (&subtype.entity_type, &subtype.name);
    let may_create = match ctx
        .entity_access
        .authorize(
            principal,
            Operation::Create,
            &Target::new_entity(entity_type, name),
        )
        .await
    {
        Ok(()) => true,
        Err(Error::AccessDenied(_) | Error::NotFound(_)) => false,
        Err(error) => return Err(error),
    };
    let formats = permitted_formats(ctx, principal).await?;
    let offer = ctx
        .display
        .offer(principal, subtype, None, corlith_display::DEFAULT_FORM)
        .await?;
    let mut fields = Vec::new();
    for offered in &offer.components {
        let component = &offered.component;
        let Some(field) = subtype.field(component.field.as_str()) else {
            continue;
        };
        fields.push(DescribedField {
            name: field.name.to_string(),
            label: component.label.clone(),
            field_type: field.field_type.to_string(),
            help: component.help.clone(),
            required: component.required,
            per_language: field.per_language,
            value: schema(field, &formats),
            example: made(field, &formats, 1).unwrap_or(Value::Null),
        });
    }
    Ok(DescribedType {
        entity_type: entity_type.to_string(),
        name: name.to_string(),
        label: subtype.label.clone(),
        description: subtype.description.clone(),
        may_create,
        staged: ctx
            .entity_access
            .staged_type(entity_type, name)
            .await?
            .is_some(),
        fields,
    })
}

/// The text formats `principal` may write in, by name.
async fn permitted_formats(ctx: &AppContext, principal: &Principal) -> Result<Vec<String>> {
    Ok(ctx
        .text
        .choices(principal)
        .await?
        .into_iter()
        .filter(|choice| choice.permitted)
        .map(|choice| choice.name)
        .collect())
}

fn setting<'a>(field: &'a FieldDefinition, name: &str) -> &'a Value {
    &field.settings[name]
}

/// The formats of `field` among those the writer may use.
fn formats_of(field: &FieldDefinition, permitted: &[String]) -> Vec<String> {
    let allowed: Vec<&str> = setting(field, "allowed_formats")
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    permitted
        .iter()
        .filter(|name| allowed.is_empty() || allowed.contains(&name.as_str()))
        .cloned()
        .collect()
}

/// The JSON schema of what `field` is given: one value, or a list for a field of several.
fn schema(field: &FieldDefinition, permitted: &[String]) -> Value {
    let one = value_schema(field, permitted);
    if !field.cardinality.is_multiple() {
        return one;
    }
    let mut many = json!({ "type": "array", "items": one });
    if let Cardinality::Limited(max) = field.cardinality {
        many["maxItems"] = json!(max.get());
    }
    many
}

fn value_schema(field: &FieldDefinition, permitted: &[String]) -> Value {
    let number = |kind: &str| {
        let mut schema = Map::from_iter([("type".to_owned(), json!(kind))]);
        for (setting_name, keyword) in [("min", "minimum"), ("max", "maximum")] {
            let bound = setting(field, setting_name);
            if !bound.is_null() {
                schema.insert(keyword.to_owned(), bound.clone());
            }
        }
        Value::Object(schema)
    };
    match field.field_type.as_str() {
        "text" => json!({
            "type": "string",
            "maxLength": setting(field, "max_length").as_u64().unwrap_or(255),
            "description": "One line of plain text.",
        }),
        "long_text" => json!({ "type": "string", "description": "Plain text of several lines." }),
        "integer" => number("integer"),
        "decimal" => number("number"),
        "boolean" => json!({ "type": "boolean" }),
        "datetime" => json!({
            "type": "string",
            "format": "date-time",
            "description": "A time with its offset (RFC 3339); it is kept in UTC.",
        }),
        "email" => json!({ "type": "string", "format": "email" }),
        "url" => json!({
            "type": "string",
            "format": "uri",
            "description": "A whole `http` or `https` address.",
        }),
        "list" => json!({ "type": "string", "enum": setting(field, "allowed_values") }),
        "entity_reference" => {
            let subtypes: Vec<&str> = setting(field, "target_subtypes")
                .as_array()
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            json!({
                "type": "string",
                "format": "uuid",
                "description": format!(
                    "The id of an existing item of kind `{}`, of {}.",
                    setting(field, "target_type").as_str().unwrap_or("content"),
                    if subtypes.is_empty() {
                        "any type".to_owned()
                    } else {
                        format!("type {}", subtypes.join(" or "))
                    }
                ),
            })
        }
        corlith_entity::FORMATTED_TEXT => json!({
            "type": "object",
            "properties": {
                "value": { "type": "string", "description": "The text, as its format reads it." },
                "format": { "type": "string", "enum": formats_of(field, permitted) },
            },
            "required": ["value", "format"],
            "additionalProperties": false,
        }),
        "image" => json!({
            "type": "object",
            "properties": {
                "file_id": {
                    "type": "string",
                    "format": "uuid",
                    "description": "The id of an image in the media library.",
                },
                "alt": {
                    "type": "string",
                    "description": "What the image shows, for who does not see it.",
                },
                "title": { "type": "string" },
            },
            "required": if setting(field, "alt_required") == &json!(false) {
                json!(["file_id"])
            } else {
                json!(["file_id", "alt"])
            },
            "additionalProperties": false,
        }),
        "file" => json!({
            "type": "object",
            "properties": {
                "file_id": {
                    "type": "string",
                    "format": "uuid",
                    "description": "The id of a file in the media library.",
                },
                "description": { "type": "string" },
            },
            "required": ["file_id"],
            "additionalProperties": false,
        }),
        corlith_composition::COMPOSITION => composition_schema(field),
        "json" => json!({ "description": "Any JSON value." }),
        _ => json!({
            "description": "A value of a field type a package adds: see the package's own description.",
        }),
    }
}

/// The parts a composition field offers, each by its members.
fn composition_schema(field: &FieldDefinition) -> Value {
    let runs =
        "a list of runs `{\"text\": …, \"marks\": […], \"link\": …}`, marks and link optional";
    let members = |kind: &str| match kind {
        "paragraph" => format!("`text`: {runs}"),
        "heading" => format!("`level`: a number; `text`: {runs}"),
        "list" => format!("`ordered`: true or false; `items`: a list of items, each {runs}"),
        "quote" => format!("`text`: {runs}"),
        "code" => "`text`: the code; `language`: its name, optional".to_owned(),
        "separator" => "nothing else".to_owned(),
        "image" => {
            format!("`file`: an image's id; `alt`: what it shows; `caption`: {runs}, optional")
        }
        "file" => "`file`: a file's id; `description`: optional".to_owned(),
        "embed" => "`entity_type`: `content` or `term`; `item`: the item's id".to_owned(),
        "table" => format!(
            "`header`: true or false; `rows`: a list of rows, each a list of cells, each {runs}"
        ),
        "columns" => "`columns`: a list of `{\"parts\": […]}`".to_owned(),
        "group" => "`label`: optional; `parts`: a list of parts".to_owned(),
        "piece" => "`plugin` and `name`: the piece; `settings`: an object, optional".to_owned(),
        _ => "see the part's own description".to_owned(),
    };
    let kinds: Vec<String> = corlith_composition::CompositionSettings::parse(&field.settings)
        .map(|settings| settings.kinds.into_keys().collect())
        .unwrap_or_default();
    let described: Map<String, Value> = kinds
        .iter()
        .map(|kind| (kind.clone(), json!(members(kind))))
        .collect();
    json!({
        "type": "object",
        "properties": {
            "parts": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": kinds },
                        "id": {
                            "type": "string",
                            "description": "Of your choice, once in the composition: lower-case letters and digits.",
                        },
                    },
                    "required": ["kind", "id"],
                },
                "x-members": described,
            },
        },
        "required": ["parts"],
        "additionalProperties": false,
    })
}

/// Sentences for made-up text.
const SENTENCES: [&str; 5] = [
    "This text was made for trying the site out.",
    "It says nothing, at about the length a real one has.",
    "Replace it, or delete the item, before anyone else reads it.",
    "A second paragraph shows how the page sets one below the other.",
    "Short lines and longer ones, which go on for a while before they end, both occur.",
];

fn sentence(number: usize) -> &'static str {
    SENTENCES
        .get(number % SENTENCES.len())
        .copied()
        .unwrap_or(SENTENCES[0])
}

fn clipped(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A made-up value of `field`, the `number`th, or `None` for a field whose value is something of
/// the site's (a file, an item), or of a type a package adds.
fn made(field: &FieldDefinition, permitted: &[String], number: usize) -> Option<Value> {
    let one = made_one(field, permitted, number)?;
    Some(if field.cardinality.is_multiple() {
        json!([one])
    } else {
        one
    })
}

fn made_one(field: &FieldDefinition, permitted: &[String], number: usize) -> Option<Value> {
    let count = i64::try_from(number).unwrap_or(1);
    Some(match field.field_type.as_str() {
        "text" => {
            let max = setting(field, "max_length").as_u64().unwrap_or(255);
            let max = usize::try_from(max).unwrap_or(255);
            json!(clipped(&format!("{} {number}", field.label), max))
        }
        "long_text" => json!(format!("{}\n{}", sentence(number), sentence(number + 1))),
        "integer" => {
            let min = setting(field, "min").as_i64();
            let max = setting(field, "max").as_i64();
            let low = min.unwrap_or_else(|| max.map_or(0, |max| max.min(0)));
            let value = low.saturating_add(count);
            json!(max.map_or(value, |max| value.min(max)))
        }
        "decimal" => {
            let min = setting(field, "min").as_f64();
            let max = setting(field, "max").as_f64();
            json!(min.or(max).unwrap_or(1.5))
        }
        "boolean" => json!(number % 2 == 1),
        "datetime" => json!(format!("2026-01-{:02}T09:00:00Z", number % 28 + 1)),
        "email" => json!(format!("person{number}@example.org")),
        "url" => json!(format!("https://example.org/{number}")),
        "list" => {
            let values = setting(field, "allowed_values").as_array()?;
            values.get(number % values.len().max(1))?.clone()
        }
        corlith_entity::FORMATTED_TEXT => serde_json::to_value(FormattedText {
            value: format!("{}\n\n{}", sentence(number), sentence(number + 3)),
            format: Identifier::new(formats_of(field, permitted).first()?).ok()?,
        })
        .ok()?,
        corlith_composition::COMPOSITION => {
            let kinds = corlith_composition::CompositionSettings::parse(&field.settings)
                .ok()?
                .kinds;
            if !kinds.contains_key("paragraph") {
                return None;
            }
            json!({ "parts": [
                { "kind": "paragraph", "id": "p1", "text": [{ "text": sentence(number) }] },
                { "kind": "paragraph", "id": "p2", "text": [{ "text": sentence(number + 3) }] },
            ] })
        }
        _ => return None,
    })
}

/// The values of the `number`th sample item of `subtype` for `principal`: of every field the
/// entry form offers it that a value can be made for, a reference naming an item it may view when
/// there is one. Refused, naming the field, when a required one can be given nothing.
pub async fn sample(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    number: usize,
) -> Result<Map<String, Value>> {
    let formats = permitted_formats(ctx, principal).await?;
    let offer = ctx
        .display
        .offer(principal, subtype, None, corlith_display::DEFAULT_FORM)
        .await?;
    let mut values = Map::new();
    for offered in &offer.components {
        let component = &offered.component;
        let Some(field) = subtype.field(component.field.as_str()) else {
            continue;
        };
        let value = match made(field, &formats, number) {
            Some(value) => Some(value),
            None => referred(ctx, principal, field, number).await?,
        };
        match value {
            Some(value) => {
                values.insert(field.name.to_string(), value);
            }
            None if component.required => {
                return Err(Error::invalid(
                    format!("fields.{}", field.name),
                    format!(
                        "it is required, and a value of type `{}` cannot be made up here: create what it names first",
                        field.field_type
                    ),
                ));
            }
            None => {}
        }
    }
    Ok(values)
}

/// An item `field` may refer to, among those `principal` may view (the `number`th, going round).
async fn referred(
    ctx: &AppContext,
    principal: &Principal,
    field: &FieldDefinition,
    number: usize,
) -> Result<Option<Value>> {
    if field.field_type.as_str() != "entity_reference" {
        return Ok(None);
    }
    let Some(target) = setting(field, "target_type").as_str() else {
        return Ok(None);
    };
    let subtypes = setting(field, "target_subtypes")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut query = EntityQuery::new(Identifier::new(target)?).limit(20);
    if let Some(first) = subtypes.first().and_then(Value::as_str) {
        query = query.subtype(Identifier::new(first)?);
    }
    let found = ctx.entity_access.query(principal, query).await?.items;
    let Some(item) = found.get(number % found.len().max(1)) else {
        return Ok(None);
    };
    let id = json!(item.id);
    Ok(Some(if field.cardinality.is_multiple() {
        json!([id])
    } else {
        id
    }))
}
