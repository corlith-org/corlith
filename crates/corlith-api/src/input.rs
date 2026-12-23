//! Request bodies of the item operations. Every member is named: anything else — an
//! `owner`, `owner_id`, `status`, `revision`, `revision_id`, `created_at`, `id` or `type` —
//! is refused by [`crate::body::decode`], so no request can set what the content form does
//! not let an editor set. The owner is always the creating caller; revisions, their author and
//! message and the times are the service's.

use corlith_entity::Subtype;
use serde::Deserialize;
use serde_json::{Map, Value};

/// `POST /api/v1/types/{type}/items`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewItem {
    pub title: String,
    #[serde(default)]
    pub published: bool,
    #[serde(default)]
    pub fields: Map<String, Value>,
    /// A move to make as the item is created (a content type with review stages).
    #[serde(default, rename = "move")]
    pub stage_move: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// `PATCH /api/v1/types/{type}/items/{id}`: what to change.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemChanges {
    pub title: Option<String>,
    pub published: Option<bool>,
    /// Fields to change; `null` empties one.
    pub fields: Option<Map<String, Value>>,
    /// A move to make with the change (a content type with review stages).
    #[serde(default, rename = "move")]
    pub stage_move: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// `POST /api/v1/types/{type}/items/{id}/moves`: the move to make.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBody {
    #[serde(rename = "move")]
    pub stage_move: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// `PUT /api/v1/types/{type}/items/{id}/translations/{language}`: a translation's title,
/// published state and per-language values. Creating one needs `title`; changing one changes
/// the members given (a field set to null is emptied; a field not named keeps its value).
/// A shared field is refused (it is the item's, in every language), so is a field the caller's
/// entry form does not offer.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationBody {
    pub title: Option<String>,
    pub published: Option<bool>,
    /// Per-language fields to set; `null` empties one.
    pub fields: Option<Map<String, Value>>,
    /// The language it is translated from, when it is added: the item's own (the default) or
    /// one the item has a translation in.
    pub source_language: Option<String>,
    /// Keep the translation marked outdated after this change (it is current again
    /// otherwise).
    #[serde(default)]
    pub keep_outdated: bool,
    /// A move to make with a change (a content type with review stages).
    #[serde(default, rename = "move")]
    pub stage_move: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Refuse field names `subtype` does not have (as validation problems keyed
/// `fields.<name>`): the content web API and the content tools both ask this.
pub fn known_fields(subtype: &Subtype, fields: &Map<String, Value>) -> corlith_core::Result<()> {
    let mut problems = corlith_core::ValidationErrors::new();
    for name in fields.keys() {
        if !subtype
            .fields
            .iter()
            .any(|field| field.name.as_str() == name)
        {
            problems.add(
                format!("fields.{name}"),
                corlith_core::msg!("api-not-a-field"),
            );
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(corlith_core::Error::Validation(problems))
    }
}

/// `stored` with `changes` applied: given fields replace the stored ones, `null` removes.
pub fn merge(stored: &Map<String, Value>, changes: Map<String, Value>) -> Map<String, Value> {
    let mut merged = stored.clone();
    for (name, value) in changes {
        if value.is_null() {
            merged.remove(&name);
        } else {
            merged.insert(name, value);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use corlith_core::Identifier;
    use corlith_entity::FieldDefinition;
    use serde_json::json;

    use super::*;
    use crate::Code;
    use crate::body::decode;
    use crate::error::ApiError;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    #[test]
    fn protected_members_are_refused() {
        for member in [
            "owner",
            "owner_id",
            "status",
            "revision",
            "revision_id",
            "created_at",
            "updated_at",
            "id",
            "type",
            "subtype",
            "language",
            "log",
        ] {
            let body = json!({ "title": "x", member: "y" }).to_string();
            assert_eq!(
                decode::<NewItem>(body.as_bytes()).expect_err(member).code,
                Code::InvalidBody,
                "{member}"
            );
            let body = json!({ member: "y" }).to_string();
            assert_eq!(
                decode::<ItemChanges>(body.as_bytes())
                    .expect_err(member)
                    .code,
                Code::InvalidBody,
                "{member}"
            );
        }
        let ok: NewItem = decode(br#"{"title": "x", "fields": {"a": 1}}"#).expect("valid");
        assert!(!ok.published);
        // A translation body names no owner, language, original or revision either.
        for member in [
            "owner",
            "language",
            "translation_of",
            "original",
            "revision",
            "status",
            "id",
        ] {
            let body = json!({ "title": "x", member: "y" }).to_string();
            assert_eq!(
                decode::<TranslationBody>(body.as_bytes())
                    .expect_err(member)
                    .code,
                Code::InvalidBody,
                "{member}"
            );
        }
        let body: TranslationBody =
            decode(br#"{"title": "x", "source_language": "de", "keep_outdated": true}"#)
                .expect("valid");
        assert!(body.keep_outdated && body.fields.is_none());
    }

    #[test]
    fn fields_are_checked_and_merged() {
        let subtype = Subtype::new(name("content"), name("article"), "Article")
            .with_field(FieldDefinition::new(name("a"), "A", name("text")))
            .with_field(FieldDefinition::new(name("b"), "B", name("text")));
        let mut fields = Map::new();
        fields.insert("a".into(), json!("1"));
        assert!(known_fields(&subtype, &fields).is_ok());
        fields.insert("zzz".into(), json!("1"));
        let error = known_fields(&subtype, &fields).expect_err("unknown");
        let api = ApiError::from(error);
        assert_eq!(api.code, Code::ValidationFailed);
        assert!(api.fields.expect("fields").contains_key("fields.zzz"));
        let mut stored = Map::new();
        stored.insert("a".into(), json!("old"));
        stored.insert("b".into(), json!("keep"));
        let mut changes = Map::new();
        changes.insert("a".into(), Value::Null);
        changes.insert("c".into(), json!("new"));
        let merged = merge(&stored, changes);
        assert_eq!(Value::Object(merged), json!({ "b": "keep", "c": "new" }));
    }
}
