//! What the `present` and `prepare_form` hooks may change, checked strictly.
//!
//! Both hooks are *alter* hooks: their handlers get a description of what is about to be
//! shown (or offered) and reply with it changed. Whatever a handler replies, only this much
//! is taken back:
//!
//! * **Present** ([`PresentPayload`] → [`apply_present`]): the `items` may be reordered
//!   (a section's fields among themselves) or left out (hidden), and each may get a plain
//!   text `label`, a `label_position`, a `note` and an `emphasis` from a fixed set. An item
//!   key that was not offered — a field the viewer may not see, one the presentation hides,
//!   one that does not exist — refuses the whole reply, and so does any other property (a
//!   `values` list, a `class`, markup in any form). Values are never taken from a reply.
//! * **Prepare form** ([`FormPayload`] → [`apply_form`]): components may be reordered,
//!   left out (only those not required), and get a plain text `label`, `help` or
//!   `placeholder`; `required` may only be turned on. Leaving out a required component,
//!   turning `required` off, an unknown key or any other property refuses the reply.
//!
//! A refused reply is an error for the caller to fail closed on (see the kernel's
//! `display` module: no fields are shown; the form is not offered and not saved).

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{EffectiveComponent, LabelPlacement, MAX_HELP_CHARS, MAX_LABEL_CHARS};
use crate::tree::{Emphasis, FieldItem, Item, MAX_NOTE_CHARS, SectionItem};

fn refused(why: impl std::fmt::Display) -> Error {
    Error::plugin(format!("the reply was refused: {why}"))
}

fn clean(what: &str, text: &str, max: usize) -> Result<String> {
    crate::text::clean(text, max).map_err(|problem| refused(format!("{what} {problem}")))
}

// ---------------------------------------------------------------------------------------
// present
// ---------------------------------------------------------------------------------------

/// One item as a `present` handler sees it (and may send back changed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentItem {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_position: Option<LabelPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub emphasis: Emphasis,
    /// A section's fields (absent for a field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<PresentItem>>,
}

/// The `items` of a `present` payload, describing `tree` (values are not included: the
/// payload's `entity` carries the fields the viewer may see).
pub fn present_items(items: &[Item]) -> Vec<PresentItem> {
    let field = |field: &FieldItem| PresentItem {
        key: field.key.clone(),
        label: field.label.clone(),
        label_position: Some(field.label_position),
        note: field.note.clone(),
        emphasis: field.emphasis,
        items: None,
    };
    items
        .iter()
        .map(|item| match item {
            Item::Field(f) => field(f),
            Item::Section(section) => PresentItem {
                key: section.key.clone(),
                label: section.label.clone(),
                label_position: None,
                note: section.note.clone(),
                emphasis: section.emphasis,
                items: Some(section.items.iter().map(field).collect()),
            },
        })
        .collect()
}

/// The part of a `present` reply that counts.
#[derive(Debug, Deserialize)]
struct PresentReply {
    items: Vec<PresentItem>,
}

/// `items` as a `present` reply changed them (see the module documentation). `reply` is
/// the whole reply; only its `items` are read.
pub fn apply_present(items: &[Item], reply: &Value) -> Result<Vec<Item>> {
    let list = reply
        .get("items")
        .ok_or_else(|| refused("it has no `items`"))?;
    let parsed: PresentReply = serde_json::from_value(serde_json::json!({ "items": list }))
        .map_err(|error| refused(format!("`items` is not a list of items: {error}")))?;
    let mut offered: BTreeMap<&str, &Item> = items.iter().map(|item| (item.key(), item)).collect();
    let mut out = Vec::new();
    for replied in parsed.items {
        let Some(original) = offered.remove(replied.key.as_str()) else {
            return Err(refused(format!(
                "`{}` was not offered (or is listed twice)",
                replied.key
            )));
        };
        out.push(apply_item(original, replied)?);
    }
    Ok(out)
}

fn annotate(replied: &PresentItem) -> Result<(String, Option<String>)> {
    let label = clean("a label", &replied.label, MAX_LABEL_CHARS)?;
    let note = replied
        .note
        .as_deref()
        .map(|note| clean("a note", note, MAX_NOTE_CHARS))
        .transpose()?
        .filter(|note| !note.is_empty());
    Ok((label, note))
}

fn apply_item(original: &Item, replied: PresentItem) -> Result<Item> {
    let (label, note) = annotate(&replied)?;
    match original {
        Item::Field(field) => {
            if replied.items.is_some() {
                return Err(refused(format!(
                    "`{}` is a field, not a section",
                    field.key
                )));
            }
            Ok(Item::Field(apply_field(field, &replied, label, note)))
        }
        Item::Section(section) => {
            if replied.label_position.is_some() {
                return Err(refused(format!(
                    "`{}` is a section: no label position",
                    section.key
                )));
            }
            let Some(children) = replied.items else {
                return Err(refused(format!(
                    "`{}` is a section: list its items",
                    section.key
                )));
            };
            let mut offered: BTreeMap<&str, &FieldItem> = section
                .items
                .iter()
                .map(|field| (field.key.as_str(), field))
                .collect();
            let mut fields = Vec::new();
            for child in children {
                let Some(field) = offered.remove(child.key.as_str()) else {
                    return Err(refused(format!(
                        "`{}` was not offered in `{}` (or is listed twice)",
                        child.key, section.key
                    )));
                };
                if child.items.is_some() {
                    return Err(refused("sections do not nest"));
                }
                let (label, note) = annotate(&child)?;
                fields.push(apply_field(field, &child, label, note));
            }
            Ok(Item::Section(SectionItem {
                key: section.key.clone(),
                label,
                items: fields,
                note,
                emphasis: replied.emphasis,
            }))
        }
    }
}

fn apply_field(
    field: &FieldItem,
    replied: &PresentItem,
    label: String,
    note: Option<String>,
) -> FieldItem {
    FieldItem {
        key: field.key.clone(),
        field: field.field.clone(),
        label,
        label_position: replied.label_position.unwrap_or(field.label_position),
        multiple: field.multiple,
        // Values are never taken from a reply.
        values: field.values.clone(),
        note,
        emphasis: replied.emphasis,
    }
}

// ---------------------------------------------------------------------------------------
// prepare_form
// ---------------------------------------------------------------------------------------

/// One component as a `prepare_form` handler sees it (and may send back changed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormItem {
    /// `field:<name>`.
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub placeholder: String,
    pub required: bool,
    /// The input (shown to handlers; a reply may not change it).
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// What a form offers after the hooks: the components in order, with their texts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FormOffer {
    pub components: Vec<OfferedComponent>,
}

/// One offered component.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OfferedComponent {
    #[serde(flatten)]
    pub component: EffectiveComponent,
    /// Placeholder text a hook set (plain text; empty: none).
    pub placeholder: String,
}

impl FormOffer {
    /// The components as offered before any hook.
    pub fn new(components: Vec<EffectiveComponent>) -> Self {
        Self {
            components: components
                .into_iter()
                .map(|component| OfferedComponent {
                    component,
                    placeholder: String::new(),
                })
                .collect(),
        }
    }

    /// The `components` of a `prepare_form` payload.
    pub fn items(&self) -> Vec<FormItem> {
        self.components
            .iter()
            .map(|offered| FormItem {
                key: format!("field:{}", offered.component.field),
                label: offered.component.label.clone(),
                help: offered.component.help.clone(),
                placeholder: offered.placeholder.clone(),
                required: offered.component.required,
                input: offered.component.input.to_string(),
                section: offered.component.section.as_ref().map(ToString::to_string),
            })
            .collect()
    }

    /// The fields offered.
    pub fn fields(&self) -> BTreeSet<String> {
        self.components
            .iter()
            .map(|offered| offered.component.field.to_string())
            .collect()
    }

    /// Whether `field` must have a value in this form.
    pub fn requires(&self, field: &str) -> bool {
        self.components
            .iter()
            .any(|offered| offered.component.field.as_str() == field && offered.component.required)
    }
}

#[derive(Debug, Deserialize)]
struct FormReply {
    components: Vec<FormItem>,
}

/// `offer` as a `prepare_form` reply changed it (see the module documentation).
pub fn apply_form(offer: &FormOffer, reply: &Value) -> Result<FormOffer> {
    let list = reply
        .get("components")
        .ok_or_else(|| refused("it has no `components`"))?;
    let parsed: FormReply = serde_json::from_value(serde_json::json!({ "components": list }))
        .map_err(|error| refused(format!("`components` is not a list of components: {error}")))?;
    let mut offered: BTreeMap<String, &OfferedComponent> = offer
        .components
        .iter()
        .map(|offered| (format!("field:{}", offered.component.field), offered))
        .collect();
    let mut out = Vec::new();
    for replied in parsed.components {
        let Some(original) = offered.remove(&replied.key) else {
            return Err(refused(format!(
                "`{}` was not offered (or is listed twice)",
                replied.key
            )));
        };
        let component = &original.component;
        if replied.input != component.input.as_str() {
            return Err(refused(format!(
                "the input of `{}` may not change",
                replied.key
            )));
        }
        if replied.section.as_deref() != component.section.as_ref().map(|s| s.as_str()) {
            return Err(refused(format!(
                "the section of `{}` may not change",
                replied.key
            )));
        }
        if component.required && !replied.required {
            return Err(refused(format!(
                "`{}` is required and cannot be made optional",
                replied.key
            )));
        }
        let mut changed = component.clone();
        changed.label = clean("a label", &replied.label, MAX_LABEL_CHARS)?;
        if changed.label.is_empty() {
            return Err(refused(format!("`{}` needs a label", replied.key)));
        }
        changed.help = clean("help text", &replied.help, MAX_HELP_CHARS)?;
        changed.required = component.required || replied.required;
        out.push(OfferedComponent {
            component: changed,
            placeholder: clean("a placeholder", &replied.placeholder, MAX_LABEL_CHARS)?,
        });
    }
    if let Some((key, _)) = offered
        .iter()
        .find(|(_, left_out)| left_out.component.required)
    {
        return Err(refused(format!(
            "`{key}` is required and cannot be left out"
        )));
    }
    Ok(FormOffer { components: out })
}

#[cfg(test)]
mod tests {
    use corlith_core::MachineName;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::tree::{Node, RenderTree};

    fn name(text: &str) -> MachineName {
        MachineName::new(text).expect("name")
    }

    fn field(name: &str, text: &str) -> FieldItem {
        FieldItem {
            key: format!("field:{name}"),
            field: name.into(),
            label: name.to_uppercase(),
            label_position: LabelPlacement::Top,
            multiple: false,
            values: vec![Node::Text {
                text: text.into(),
                multiline: false,
            }],
            note: None,
            emphasis: Emphasis::Normal,
        }
    }

    fn tree() -> Vec<Item> {
        vec![
            Item::Field(field("title_line", "Hello")),
            Item::Section(SectionItem {
                key: "section:meta".into(),
                label: "About".into(),
                items: vec![field("a", "1"), field("b", "2")],
                note: None,
                emphasis: Emphasis::Normal,
            }),
        ]
    }

    #[test]
    fn present_replies_reorder_hide_and_annotate() {
        let items = tree();
        let mut payload = json!({ "items": present_items(&items), "entity_type": "content" });
        // Reorder, hide `a`, annotate.
        let described = payload["items"].as_array().cloned().expect("items");
        let mut section = described[1].clone();
        section["items"] =
            json!([{ "key": "field:b", "label": "B!", "note": "Checked", "emphasis": "strong" }]);
        payload["items"] = json!([section, described[0]]);
        let applied = apply_present(&items, &payload).expect("accepted");
        let applied_tree = RenderTree {
            entity_type: "content".into(),
            subtype: "article".into(),
            id: Uuid::nil(),
            presentation: "full".into(),
            items: applied,
        };
        assert_eq!(applied_tree.field_names(), ["b", "title_line"]);
        let Item::Section(meta) = &applied_tree.items[0] else {
            panic!("a section first")
        };
        assert_eq!(meta.items[0].note.as_deref(), Some("Checked"));
        assert_eq!(meta.items[0].emphasis, Emphasis::Strong);
        // Values are the original ones whatever the reply says (it cannot say).
        assert_eq!(
            meta.items[0].values,
            [Node::Text {
                text: "2".into(),
                multiline: false
            }]
        );
    }

    #[test]
    fn present_replies_cannot_inject_reveal_or_reshape() {
        let items = tree();
        let base = present_items(&items);
        let item = |value: Value| json!({ "items": [value] });
        for (why, reply) in [
            ("no items", json!({})),
            ("not a list", json!({ "items": "x" })),
            (
                "unknown key: a field not offered",
                item(json!({ "key": "field:secret", "label": "S" })),
            ),
            (
                "a value list",
                item(
                    json!({ "key": "field:title_line", "label": "T", "values": [{ "kind": "text", "text": "x" }] }),
                ),
            ),
            (
                "markup",
                item(
                    json!({ "key": "field:title_line", "label": "T", "html": "<script>alert(1)</script>" }),
                ),
            ),
            (
                "a class",
                item(json!({ "key": "field:title_line", "label": "T", "class": "evil" })),
            ),
            (
                "a hidden character",
                item(json!({ "key": "field:title_line", "label": "T\u{202E}" })),
            ),
            (
                "an overlong note",
                item(
                    json!({ "key": "field:title_line", "label": "T", "note": "n".repeat(MAX_NOTE_CHARS + 1) }),
                ),
            ),
            (
                "an unknown emphasis",
                item(json!({ "key": "field:title_line", "label": "T", "emphasis": "blink" })),
            ),
            ("twice", json!({ "items": [base[0], base[0]] })),
            (
                "a field moved into a section",
                item(
                    json!({ "key": "section:meta", "label": "M", "items": [{ "key": "field:title_line", "label": "T" }] }),
                ),
            ),
            (
                "a section without its items",
                item(json!({ "key": "section:meta", "label": "M" })),
            ),
            (
                "a field with items",
                item(json!({ "key": "field:title_line", "label": "T", "items": [] })),
            ),
        ] {
            assert!(apply_present(&items, &reply).is_err(), "{why}: {reply}");
        }
        // Markup in a label is only ever text: accepted, and shown escaped by the frontend.
        let reply = item(json!({ "key": "field:title_line", "label": "<b>T</b>" }));
        let applied = apply_present(&items, &reply).expect("text");
        assert_eq!(applied[0].fields()[0].label, "<b>T</b>");
        // Hiding everything is allowed.
        assert!(
            apply_present(&items, &json!({ "items": [] }))
                .expect("empty")
                .is_empty()
        );
    }

    fn offer() -> FormOffer {
        let component = |field: &str, required: bool| EffectiveComponent {
            field: name(field),
            input: name("text_line"),
            settings: json!({}),
            required,
            label: field.to_uppercase(),
            help: String::new(),
            section: None,
        };
        FormOffer::new(vec![component("body", true), component("note", false)])
    }

    #[test]
    fn form_replies_only_tighten() {
        let offer = offer();
        let items = offer.items();
        let reply = json!({ "components": [
            { "key": "field:note", "label": "Remarks", "help": "Optional", "placeholder": "…", "required": true, "input": "text_line" },
            items[0],
        ]});
        let applied = apply_form(&offer, &reply).expect("accepted");
        assert_eq!(
            applied
                .components
                .iter()
                .map(|c| c.component.field.as_str())
                .collect::<Vec<_>>(),
            ["note", "body"]
        );
        assert!(applied.requires("note") && applied.requires("body"));
        assert_eq!(applied.components[0].placeholder, "…");
        // Hiding an optional component is allowed.
        assert!(apply_form(&offer, &json!({ "components": [items[0]] })).is_ok());
        let mut optional_body = items[0].clone();
        optional_body.required = false;
        let mut other_input = items[1].clone();
        other_input.input = "json".into();
        let mut sectioned = items[1].clone();
        sectioned.section = Some("x".into());
        for (why, reply) in [
            (
                "a required field left out",
                json!({ "components": [items[1]] }),
            ),
            (
                "required turned off",
                json!({ "components": [optional_body, items[1]] }),
            ),
            (
                "an unknown field",
                json!({ "components": [items[0], { "key": "field:secret", "label": "S", "required": false, "input": "text_line" }] }),
            ),
            (
                "another input",
                json!({ "components": [items[0], other_input] }),
            ),
            (
                "another section",
                json!({ "components": [items[0], sectioned] }),
            ),
            (
                "validation removed",
                json!({ "components": [items[0], { "key": "field:note", "label": "N", "required": false, "input": "text_line", "validate": false }] }),
            ),
            (
                "markup in an attribute",
                json!({ "components": [items[0], { "key": "field:note", "label": "N", "required": false, "input": "text_line", "attributes": { "onclick": "x" } }] }),
            ),
            (
                "an empty label",
                json!({ "components": [items[0], { "key": "field:note", "label": " ", "required": false, "input": "text_line" }] }),
            ),
            ("twice", json!({ "components": [items[0], items[0]] })),
            ("no components", json!({})),
        ] {
            assert!(apply_form(&offer, &reply).is_err(), "{why}: {reply}");
        }
        assert_eq!(offer.fields().len(), 2);
    }
}
