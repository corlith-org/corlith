//! What the API's resources look like. Every mapping exists once, here; the OpenAPI
//! document's schemas (`crate::openapi`) describe exactly these shapes.
//!
//! **Items.** `{"id", "type", "revision", "editable", "title", "published", "owner",
//! "created_at", "updated_at", "fields"}` — `owner` is the owner's username (as public pages
//! show it), `editable` whether the caller may change the item. Only the content type's
//! fields are shown. A formatted-text value is `{"format", "rendered"}` where `rendered` is
//! the sanitised markup as `{"safe_html": "…"}` (the same value the public pages place, never
//! a bare string), plus `"value"` — the author's source — **only** when the caller may edit
//! the item. Writes take formatted text as `{"value", "format"}`.

use chrono::{DateTime, Utc};
use corlith_entity::{Cardinality, Entity, FieldDefinition, Revision, Subtype};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::query::Selection;

/// How to show one item to one caller.
#[derive(Debug, Clone, Copy)]
pub struct ItemView<'a> {
    pub subtype: &'a Subtype,
    /// The owner's username, if the item has an owner who still exists.
    pub owner: Option<&'a str>,
    /// Whether the caller may update the item (and so sees formatted-text sources).
    pub editable: bool,
    /// The item's formatted text, rendered: field name → list of `{"safe_html"}`, in value
    /// order (the kernel's `TextService::rendered_fields`).
    pub rendered: &'a Map<String, Value>,
    pub select: Option<&'a Selection>,
}

fn is_formatted(field: &FieldDefinition) -> bool {
    field.field_type.as_str() == corlith_entity::FORMATTED_TEXT
}

/// One formatted-text value as the caller sees it.
fn formatted(value: &Value, rendered: Option<&Value>, editable: bool) -> Value {
    let mut out = Map::new();
    out.insert(
        "format".to_owned(),
        value.get("format").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "rendered".to_owned(),
        rendered.cloned().unwrap_or(Value::Null),
    );
    if editable {
        out.insert(
            "value".to_owned(),
            value.get("value").cloned().unwrap_or(Value::Null),
        );
    }
    Value::Object(out)
}

/// `fields` of `subtype` as the caller sees them (formatted text per the module rules; any
/// key that is not one of the subtype's fields left out).
pub fn fields(
    subtype: &Subtype,
    stored: &Map<String, Value>,
    rendered: &Map<String, Value>,
    editable: bool,
    select: Option<&Selection>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for field in &subtype.fields {
        let name = field.name.as_str();
        if select.is_some_and(|select| !select.keeps_field(name)) {
            continue;
        }
        let Some(value) = stored.get(name) else {
            continue;
        };
        let shown = if is_formatted(field) {
            let rendered = rendered.get(name).and_then(Value::as_array);
            let at = |index: usize| rendered.and_then(|items| items.get(index));
            match value {
                Value::Array(items) => Value::Array(
                    items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| formatted(item, at(index), editable))
                        .collect(),
                ),
                Value::Null => Value::Null,
                single => formatted(single, at(0), editable),
            }
        } else {
            value.clone()
        };
        out.insert(name.to_owned(), shown);
    }
    out
}

/// An item as the caller sees it.
pub fn item(entity: &Entity, view: &ItemView<'_>) -> Value {
    let keep = |property: &str| {
        view.select
            .is_none_or(|select| select.keeps_property(property))
    };
    let mut out = Map::new();
    out.insert("id".to_owned(), json!(entity.id));
    out.insert("type".to_owned(), json!(entity.subtype));
    out.insert("revision".to_owned(), json!(entity.revision_id));
    out.insert("editable".to_owned(), json!(view.editable));
    if keep("title") {
        out.insert("title".to_owned(), json!(entity.title));
    }
    if keep("published") {
        out.insert("published".to_owned(), json!(entity.status));
    }
    if keep("owner") {
        out.insert("owner".to_owned(), json!(view.owner));
    }
    if keep("created_at") {
        out.insert("created_at".to_owned(), json!(entity.created_at));
    }
    if keep("updated_at") {
        out.insert("updated_at".to_owned(), json!(entity.updated_at));
    }
    let wants_fields = view.select.is_none_or(|select| !select.fields.is_empty());
    if wants_fields {
        out.insert(
            "fields".to_owned(),
            Value::Object(fields(
                view.subtype,
                &entity.fields,
                view.rendered,
                view.editable,
                view.select,
            )),
        );
    }
    Value::Object(out)
}

/// One field definition of a content type.
pub fn field_definition(field: &FieldDefinition) -> Value {
    json!({
        "name": field.name,
        "label": field.label,
        "description": field.description,
        "type": field.field_type,
        "required": field.required,
        "cardinality": match field.cardinality {
            Cardinality::Limited(max) => json!(max.get()),
            Cardinality::Unlimited => Value::Null,
        },
        "settings": match &field.settings {
            Value::Null => Value::Object(Map::new()),
            settings => settings.clone(),
        },
    })
}

/// A content type with its fields.
pub fn content_type(subtype: &Subtype) -> Value {
    json!({
        "name": subtype.name,
        "label": subtype.label,
        "description": subtype.description,
        "fields": subtype.fields.iter().map(field_definition).collect::<Vec<_>>(),
    })
}

/// One revision in an item's history.
pub fn revision_summary(revision: &Revision, author: Option<&str>, current: bool) -> Value {
    json!({
        "id": revision.id,
        "title": revision.title,
        "published": revision.status,
        "author": author,
        "message": revision.log,
        "created_at": revision.created_at,
        "current": current,
        "stage": revision.stage,
        "pending": false,
    })
}

/// One revision with its values (only callers who may edit the item read revisions, so
/// formatted text carries its source).
pub fn revision(
    revision: &Revision,
    subtype: &Subtype,
    author: Option<&str>,
    current: bool,
    rendered: &Map<String, Value>,
) -> Value {
    let mut out = revision_summary(revision, author, current);
    out["fields"] = Value::Object(fields(subtype, &revision.fields, rendered, true, None));
    out
}

/// A user account as those who may list accounts see it (and as everyone sees their own).
/// `email` is `None` (`null`) for a caller who may not see it: only the account itself and
/// those who administer accounts do.
pub fn user(
    id: Uuid,
    username: &str,
    email: Option<&str>,
    status: &str,
    roles: &[String],
) -> Value {
    json!({
        "id": id,
        "username": username,
        "email": email,
        "status": status,
        "roles": roles,
    })
}

/// An API token's record (never its secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRecord {
    pub id: Uuid,
    /// The public part that identifies the token in lists and logs (`crlt_<12 hex>`).
    pub prefix: String,
    pub name: String,
    pub owner_id: Uuid,
    pub owner: Option<String>,
    /// `None`: everything the owner may do; otherwise only these permissions (and only
    /// while the owner holds them).
    pub scopes: Option<Vec<String>>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    /// The agent it was made for (none: the account's own).
    pub agent: Option<Uuid>,
}

impl TokenRecord {
    /// `active`, `expired` or `revoked` at `now`.
    pub fn state(&self, now: DateTime<Utc>) -> &'static str {
        if self.revoked_at.is_some() {
            "revoked"
        } else if self.expires_at <= now {
            "expired"
        } else {
            "active"
        }
    }

    pub fn to_json(&self, now: DateTime<Utc>) -> Value {
        json!({
            "id": self.id,
            "prefix": self.prefix,
            "name": self.name,
            "owner": { "id": self.owner_id, "username": self.owner },
            "scopes": self.scopes,
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "last_used_at": self.last_used_at,
            "revoked_at": self.revoked_at,
            "agent": self.agent,
            "state": self.state(now),
        })
    }
}

/// A page of a list: `{"items", "total", "next_cursor"}`.
pub fn page(items: Vec<Value>, total: u64, next_cursor: Option<String>) -> Value {
    json!({ "items": items, "total": total, "next_cursor": next_cursor })
}

#[cfg(test)]
mod tests {
    use corlith_core::Identifier;

    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    fn subtype() -> Subtype {
        Subtype::new(name("content"), name("article"), "Article")
            .with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("formatted_text"),
            ))
            .with_field(
                FieldDefinition::new(name("notes"), "Notes", name("formatted_text"))
                    .cardinality(Cardinality::Unlimited),
            )
            .with_field(FieldDefinition::new(
                name("rating"),
                "Rating",
                name("integer"),
            ))
    }

    fn entity() -> Entity {
        let mut fields = Map::new();
        fields.insert(
            "body".into(),
            json!({ "value": "<p>hi</p><!-- draft note -->", "format": "basic" }),
        );
        fields.insert(
            "notes".into(),
            json!([{ "value": "one", "format": "plain" }, { "value": "two", "format": "plain" }]),
        );
        fields.insert("rating".into(), json!(4));
        fields.insert("stale".into(), json!("left over from a removed field"));
        Entity {
            id: Uuid::now_v7(),
            entity_type: name("content"),
            subtype: name("article"),
            title: "Hello".into(),
            status: true,
            owner_id: None,
            language: "und".into(),
            fields,
            revision_id: Uuid::now_v7(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            translation_of: None,
            stage: None,
            pending: None,
        }
    }

    fn rendered() -> Map<String, Value> {
        let mut rendered = Map::new();
        rendered.insert("body".into(), json!([{ "safe_html": "<p>hi</p>" }]));
        rendered.insert(
            "notes".into(),
            json!([{ "safe_html": "one" }, { "safe_html": "two" }]),
        );
        rendered
    }

    #[test]
    fn formatted_source_only_for_editors() {
        let subtype = subtype();
        let rendered = rendered();
        let entity = entity();
        let reader = item(
            &entity,
            &ItemView {
                subtype: &subtype,
                owner: Some("alice"),
                editable: false,
                rendered: &rendered,
                select: None,
            },
        );
        assert!(!reader.to_string().contains("draft note"), "{reader}");
        assert_eq!(
            reader["fields"]["body"],
            json!({ "format": "basic", "rendered": { "safe_html": "<p>hi</p>" } })
        );
        assert_eq!(reader["fields"]["notes"][1]["rendered"]["safe_html"], "two");
        assert!(reader["fields"].get("stale").is_none());
        assert_eq!(reader["owner"], "alice");
        let editor = item(
            &entity,
            &ItemView {
                subtype: &subtype,
                owner: None,
                editable: true,
                rendered: &rendered,
                select: None,
            },
        );
        assert_eq!(
            editor["fields"]["body"]["value"],
            "<p>hi</p><!-- draft note -->"
        );
        assert_eq!(editor["editable"], true);
    }

    #[test]
    fn select_keeps_what_it_names_and_the_identity() {
        let subtype = subtype();
        let rendered = rendered();
        let entity = entity();
        let select = Selection {
            properties: ["title".to_owned()].into(),
            fields: ["rating".to_owned()].into(),
        };
        let shown = item(
            &entity,
            &ItemView {
                subtype: &subtype,
                owner: None,
                editable: false,
                rendered: &rendered,
                select: Some(&select),
            },
        );
        let keys: Vec<&String> = shown.as_object().expect("object").keys().collect();
        assert_eq!(
            keys,
            ["editable", "fields", "id", "revision", "title", "type"]
        );
        assert_eq!(shown["fields"], json!({ "rating": 4 }));
        let none = Selection {
            properties: ["published".to_owned()].into(),
            fields: Default::default(),
        };
        let shown = item(
            &entity,
            &ItemView {
                subtype: &subtype,
                owner: None,
                editable: false,
                rendered: &rendered,
                select: Some(&none),
            },
        );
        assert!(shown.get("fields").is_none());
    }

    #[test]
    fn types_tokens_and_pages() {
        let shown = content_type(&subtype());
        assert_eq!(shown["fields"][1]["cardinality"], Value::Null);
        assert_eq!(shown["fields"][0]["settings"], json!({}));
        let now = Utc::now();
        let mut token = TokenRecord {
            id: Uuid::now_v7(),
            prefix: "crlt_0123456789ab".into(),
            name: "CI".into(),
            owner_id: Uuid::now_v7(),
            owner: Some("alice".into()),
            scopes: None,
            created_at: now,
            expires_at: now + chrono::TimeDelta::days(1),
            last_used_at: None,
            revoked_at: None,
            agent: None,
        };
        assert_eq!(token.state(now), "active");
        assert_eq!(token.to_json(now)["owner"]["username"], "alice");
        token.expires_at = now;
        assert_eq!(token.state(now), "expired");
        token.revoked_at = Some(now);
        assert_eq!(token.state(now), "revoked");
        assert_eq!(
            page(vec![], 0, None),
            json!({ "items": [], "total": 0, "next_cursor": null })
        );
    }
}
