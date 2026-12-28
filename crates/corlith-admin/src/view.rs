//! View models: the docs/PAGES.md shapes, mapped from (and, for forms, to) the leaf
//! crates' types. Every mapping exists once, here.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use chrono::{DateTime, Utc};
use corlith_auth::User;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_entity::{Cardinality, Entity, FieldDefinition, Page, Subtype};
use corlith_kernel::AppContext;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// `Paginated<T>`.
#[derive(Debug, Clone, Serialize)]
pub struct Paginated<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub limit: u64,
    pub offset: u64,
}

impl<T> Paginated<T> {
    pub fn new(items: Vec<T>, total: u64, limit: u64, offset: u64) -> Self {
        Self {
            items,
            total,
            limit,
            offset,
        }
    }

    /// `items` replacing a query page's entities.
    pub fn from_page<U>(page: &Page<U>, items: Vec<T>) -> Self {
        Self::new(items, page.total, u64::from(page.limit), page.offset)
    }
}

/// `FieldDefinition`: cardinality `null` = unlimited, settings always an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldView {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub field_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default = "single")]
    pub cardinality: Option<u32>,
    #[serde(default)]
    pub settings: Value,
    /// Each language has its own value (else one value shared by every language).
    #[serde(default)]
    pub per_language: bool,
}

fn single() -> Option<u32> {
    Some(1)
}

/// `Subtype`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtypeView {
    #[serde(default)]
    pub entity_type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub fields: Vec<FieldView>,
}

impl From<&FieldDefinition> for FieldView {
    fn from(field: &FieldDefinition) -> Self {
        Self {
            name: field.name.to_string(),
            label: field.label.clone(),
            description: field.description.clone(),
            field_type: field.field_type.to_string(),
            required: field.required,
            cardinality: match field.cardinality {
                Cardinality::Limited(max) => Some(max.get()),
                Cardinality::Unlimited => None,
            },
            settings: match &field.settings {
                Value::Null => Value::Object(Map::new()),
                settings => settings.clone(),
            },
            per_language: field.per_language,
        }
    }
}

impl From<&Subtype> for SubtypeView {
    fn from(subtype: &Subtype) -> Self {
        Self {
            entity_type: subtype.entity_type.to_string(),
            name: subtype.name.to_string(),
            label: subtype.label.clone(),
            description: subtype.description.clone(),
            fields: subtype.fields.iter().map(FieldView::from).collect(),
        }
    }
}

pub fn subtype_views(subtypes: &[Subtype]) -> Vec<SubtypeView> {
    subtypes.iter().map(SubtypeView::from).collect()
}

impl SubtypeView {
    /// The subtype this form input describes, for `entity_type` and `name` (taken from the
    /// route, not the body). Field problems are keyed `fields.<index>.<prop>`.
    pub fn into_subtype(self, entity_type: Identifier, name: &str) -> Result<Subtype> {
        let mut errors = ValidationErrors::new();
        let name = Identifier::new(name.trim()).map_err(|_| {
            errors.add("name", msg!("admin-display-name-invalid"));
        });
        let mut fields = Vec::with_capacity(self.fields.len());
        for (index, field) in self.fields.into_iter().enumerate() {
            let key = |prop: &str| format!("fields.{index}.{prop}");
            let field_name = Identifier::new(field.name.trim());
            if field_name.is_err() {
                errors.add(key("name"), msg!("admin-view-field-name-invalid"));
            }
            let field_type = Identifier::new(field.field_type.trim());
            if field_type.is_err() {
                errors.add(key("field_type"), msg!("admin-view-field-type-unknown"));
            }
            let cardinality = match field.cardinality {
                None => Some(Cardinality::Unlimited),
                Some(count) => NonZeroU32::new(count).map(Cardinality::Limited),
            };
            if cardinality.is_none() {
                errors.add(key("cardinality"), msg!("admin-view-cardinality-invalid"));
            }
            let settings = match field.settings {
                Value::Null => Some(Value::Null),
                Value::Object(map) if map.is_empty() => Some(Value::Null),
                Value::Object(map) => Some(Value::Object(map)),
                _ => None,
            };
            if settings.is_none() {
                errors.add(key("settings"), msg!("admin-view-settings-not-object"));
            }
            if let (Ok(field_name), Ok(field_type), Some(cardinality), Some(settings)) =
                (field_name, field_type, cardinality, settings)
            {
                fields.push(
                    FieldDefinition::new(field_name, field.label, field_type)
                        .required(field.required)
                        .cardinality(cardinality)
                        .settings(settings)
                        .description(field.description)
                        .per_language(field.per_language),
                );
            }
        }
        match (name, errors.is_empty()) {
            (Ok(name), true) => {
                let mut subtype = Subtype::new(entity_type, name, self.label);
                subtype.description = self.description;
                subtype.fields = fields;
                Ok(subtype)
            }
            _ => Err(errors.into()),
        }
    }
}

/// Rewrite the keys of a validation error; other errors pass through. A message `map` leaves
/// as it is stays the message it was (and so is shown in the viewer's language).
pub fn rekey(error: Error, map: impl Fn(&str, &str) -> (String, String)) -> Error {
    match error {
        Error::Validation(errors) => {
            let mut rekeyed = ValidationErrors::new();
            for (field, messages) in errors.iter() {
                for message in messages {
                    let (field, rewritten) = map(field, message);
                    if *message == rewritten {
                        rekeyed.add(field, message.clone());
                    } else {
                        rekeyed.add(field, rewritten);
                    }
                }
            }
            Error::Validation(rekeyed)
        }
        other => other,
    }
}

/// Subtype store errors are keyed by field name (`fields.body.label`); the form keys
/// fields by position (`fields.0.label`, and a duplicate name as `fields.<i>.name`).
pub fn subtype_errors(error: Error, subtype: &Subtype) -> Error {
    rekey(error, |field, message| {
        let Some(rest) = field.strip_prefix("fields.") else {
            return (field.to_owned(), message.to_owned());
        };
        let (name, prop) = rest.split_once('.').unwrap_or((rest, "name"));
        match subtype.fields.iter().rposition(|f| f.name.as_str() == name) {
            Some(index) => (format!("fields.{index}.{prop}"), message.to_owned()),
            None => (field.to_owned(), message.to_owned()),
        }
    })
}

/// Entity validation reports a multi-value item as `fields.<name>` "item N: problem";
/// the form keys it `fields.<name>.<N-1>`.
pub fn entity_errors(error: Error) -> Error {
    rekey(error, |field, message| {
        if field.starts_with("fields.")
            && let Some(rest) = message.strip_prefix("item ")
            && let Some((number, problem)) = rest.split_once(": ")
            && let Ok(number) = number.parse::<usize>()
            && number > 0
        {
            return (format!("{field}.{}", number - 1), problem.to_owned());
        }
        (field.to_owned(), message.to_owned())
    })
}

/// `EntitySummary`.
#[derive(Debug, Clone, Serialize)]
pub struct EntitySummary {
    pub id: Uuid,
    pub entity_type: String,
    pub subtype: String,
    pub title: String,
    pub published: bool,
    /// Owner username (admin pages); on public pages the author's byline name or nothing
    /// (`corlith_kernel::cards::bylines`: never the username).
    pub owner: Option<String>,
    /// The author's public card page (public pages with bylines only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_url: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// `Entity`.
#[derive(Debug, Clone, Serialize)]
pub struct EntityView {
    #[serde(flatten)]
    pub summary: EntitySummary,
    pub revision_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub fields: Map<String, Value>,
    /// The language this version is written in (`und`: before languages existed).
    pub language: String,
}

/// Usernames of these users (absent ones are skipped).
pub async fn usernames(
    ctx: &AppContext,
    ids: impl IntoIterator<Item = Option<Uuid>>,
) -> Result<BTreeMap<Uuid, String>> {
    let ids: Vec<Uuid> = ids.into_iter().flatten().collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    Ok(ctx
        .users
        .summaries(&ids)
        .await?
        .into_iter()
        .map(|(id, summary)| (id, summary.username))
        .collect())
}

fn summary(entity: &Entity, owners: &BTreeMap<Uuid, String>) -> EntitySummary {
    EntitySummary {
        id: entity.id,
        entity_type: entity.entity_type.to_string(),
        subtype: entity.subtype.to_string(),
        title: entity.title.clone(),
        published: entity.status,
        owner: entity.owner_id.and_then(|id| owners.get(&id).cloned()),
        owner_url: None,
        updated_at: entity.updated_at,
    }
}

pub async fn entity_summaries(ctx: &AppContext, entities: &[Entity]) -> Result<Vec<EntitySummary>> {
    let owners = usernames(ctx, entities.iter().map(|e| e.owner_id)).await?;
    Ok(entities.iter().map(|e| summary(e, &owners)).collect())
}

pub async fn entity_views(ctx: &AppContext, entities: &[Entity]) -> Result<Vec<EntityView>> {
    let owners = usernames(ctx, entities.iter().map(|e| e.owner_id)).await?;
    Ok(entities
        .iter()
        .map(|entity| EntityView {
            summary: summary(entity, &owners),
            revision_id: entity.revision_id,
            created_at: entity.created_at,
            fields: entity.fields.clone(),
            language: entity.language.clone(),
        })
        .collect())
}

/// [`entity_views`] for public pages: the owner is named by its byline only (a public card's
/// display name and page, while the site shows bylines), never by its username.
pub async fn public_entity_views(ctx: &AppContext, entities: &[Entity]) -> Result<Vec<EntityView>> {
    let owners: Vec<Uuid> = entities.iter().filter_map(|e| e.owner_id).collect();
    let bylines = corlith_kernel::cards::bylines(ctx, &owners).await?;
    let names: BTreeMap<Uuid, String> = bylines
        .iter()
        .map(|(account, byline)| (*account, byline.name.clone()))
        .collect();
    Ok(entities
        .iter()
        .map(|entity| {
            let mut summary = summary(entity, &names);
            summary.owner_url = entity
                .owner_id
                .and_then(|owner| bylines.get(&owner))
                .map(|byline| byline.url.clone());
            EntityView {
                summary,
                revision_id: entity.revision_id,
                created_at: entity.created_at,
                fields: entity.fields.clone(),
                language: entity.language.clone(),
            }
        })
        .collect())
}

/// [`public_entity_views`] of one item.
pub async fn public_entity_view(ctx: &AppContext, entity: &Entity) -> Result<EntityView> {
    public_entity_views(ctx, std::slice::from_ref(entity))
        .await?
        .pop()
        .ok_or_else(|| Error::internal("entity view"))
}

pub async fn entity_view(ctx: &AppContext, entity: &Entity) -> Result<EntityView> {
    entity_views(ctx, std::slice::from_ref(entity))
        .await?
        .pop()
        .ok_or_else(|| Error::internal("entity view"))
}

/// A row of the people list (and, without `last_login_at`, the people form's `user`).
#[derive(Debug, Clone, Serialize)]
pub struct UserRow {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub status: corlith_auth::UserStatus,
    pub roles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<Option<DateTime<Utc>>>,
    /// The address of the account's card, if it has one (the people list only, whose readers
    /// hold `user.view` and so may open every card: `cards::reach_of`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<Option<String>>,
    /// Whether the account has an authenticator (the people form only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two_step_enrolled: Option<bool>,
    /// Whether a role of the account requires one (the people form only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two_step_required: Option<bool>,
    /// The roles plugins gave the account until a moment (the people form only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lent_roles: Option<Vec<corlith_auth::RoleLoan>>,
}

impl UserRow {
    pub fn new(user: &User, roles: Vec<String>, with_last_login: bool) -> Self {
        Self {
            id: user.id,
            username: user.username.clone(),
            email: user.email.clone(),
            status: user.status,
            roles,
            last_login_at: with_last_login.then_some(user.last_login_at),
            card: None,
            two_step_enrolled: None,
            two_step_required: None,
            lent_roles: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    #[test]
    fn subtype_round_trips_through_the_view() {
        let subtype = Subtype::new(name("content"), name("article"), "Article")
            .with_field(
                FieldDefinition::new(name("tags"), "Tags", name("text"))
                    .cardinality(Cardinality::Unlimited)
                    .settings(json!({ "max_length": 20 })),
            )
            .with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("long_text"),
            ));
        let view = SubtypeView::from(&subtype);
        let json = serde_json::to_value(&view).expect("json");
        assert_eq!(json["fields"][0]["cardinality"], Value::Null);
        assert_eq!(json["fields"][1]["cardinality"], json!(1));
        assert_eq!(json["fields"][1]["settings"], json!({}));
        assert_eq!(json["fields"][1]["description"], json!(""));
        let back = view
            .into_subtype(name("content"), "article")
            .expect("valid");
        assert_eq!(back, subtype);
    }

    #[test]
    fn invalid_input_is_keyed_by_index() {
        let view: SubtypeView = serde_json::from_value(json!({
            "label": "X",
            "fields": [
                { "name": "Bad", "label": "B", "field_type": "text" },
                { "name": "ok", "label": "O", "field_type": "Nope", "cardinality": 0, "settings": [] }
            ]
        }))
        .expect("de");
        let Error::Validation(errors) = view
            .into_subtype(name("content"), "Bad Name")
            .expect_err("invalid")
        else {
            panic!("validation expected")
        };
        for key in [
            "name",
            "fields.0.name",
            "fields.1.field_type",
            "fields.1.cardinality",
            "fields.1.settings",
        ] {
            assert_eq!(errors.get(key).len(), 1, "{key}");
        }
    }

    #[test]
    fn leaf_errors_are_rekeyed() {
        let subtype = Subtype::new(name("content"), name("a"), "A")
            .with_field(FieldDefinition::new(name("x"), "", name("text")))
            .with_field(FieldDefinition::new(name("x"), "X", name("text")));
        let mut errors = ValidationErrors::new();
        errors
            .add("fields.x.label", "is required")
            .add("fields.x", "duplicate field name")
            .add("label", "is required")
            .add("fields.gone", "?");
        let Error::Validation(rekeyed) = subtype_errors(errors.into(), &subtype) else {
            panic!("validation expected")
        };
        assert_eq!(rekeyed.get("fields.1.label"), ["is required"]);
        assert_eq!(rekeyed.get("fields.1.name"), ["duplicate field name"]);
        assert_eq!(rekeyed.get("label"), ["is required"]);
        assert_eq!(rekeyed.get("fields.gone"), ["?"]);

        let mut errors = ValidationErrors::new();
        errors
            .add("fields.tags", "item 2: must be a string")
            .add("fields.tags", "allows at most 2 values")
            .add("title", "item 1: x");
        let Error::Validation(rekeyed) = entity_errors(errors.into()) else {
            panic!("validation expected")
        };
        assert_eq!(rekeyed.get("fields.tags.1"), ["must be a string"]);
        assert_eq!(rekeyed.get("fields.tags"), ["allows at most 2 values"]);
        assert_eq!(rekeyed.get("title"), ["item 1: x"]);
        assert!(matches!(
            rekey(Error::not_found("x"), |a, b| (a.into(), b.into())),
            Error::NotFound(_)
        ));
    }
}
