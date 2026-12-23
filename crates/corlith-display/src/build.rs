//! Building a render tree from a presentation and an item's values.

use std::collections::BTreeMap;

use corlith_entity::Subtype;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::document::{Presentation, section_labels};
use crate::registry::{Presented, Registry};
use crate::tree::{Emphasis, FieldItem, Item, RenderTree, SectionItem};

/// The render tree of item `id` of `subtype` in `presentation`, from its `fields`.
///
/// Only fields `visible` admits are presented: a field the viewer may not see is never in
/// the tree (nor in anything built from it). Values that are empty, or that their
/// presenter cannot show, yield nothing; fields and sections left without values are left
/// out. Components in a section are grouped where the section's first component is.
/// Reference titles are still empty here: the caller fills them for the items the viewer
/// may see, and removes the others ([`RenderTree::prune_empty`] afterwards).
pub fn build(
    presentation: &Presentation,
    subtype: &Subtype,
    registry: &Registry,
    id: Uuid,
    fields: &Map<String, Value>,
    visible: &dyn Fn(&str) -> bool,
) -> RenderTree {
    let labels = section_labels(&presentation.sections);
    let mut items: Vec<Item> = Vec::new();
    let mut sections: BTreeMap<String, usize> = BTreeMap::new();
    for component in presentation.effective(subtype, registry) {
        let name = component.field.as_str();
        if !visible(name) {
            continue;
        }
        let (Some(definition), Some(presenter)) = (
            subtype.field(name),
            registry.presenter(component.presenter.as_str()),
        ) else {
            continue;
        };
        let multiple = definition.cardinality.is_multiple();
        let values: Vec<&Value> = match fields.get(name) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) if multiple => list.iter().collect(),
            Some(value) => vec![value],
        };
        let nodes = values
            .into_iter()
            .enumerate()
            .flat_map(|(index, value)| {
                presenter.present(
                    Presented {
                        id,
                        field: definition,
                        value,
                        index,
                    },
                    &component.settings,
                )
            })
            .collect();
        let field = FieldItem {
            key: format!("field:{name}"),
            field: name.to_owned(),
            label: definition.label.clone(),
            label_position: component.label,
            multiple,
            values: nodes,
            note: None,
            emphasis: Emphasis::Normal,
        };
        match component
            .section
            .as_ref()
            .and_then(|section| labels.get(section.as_str()).map(|label| (section, label)))
        {
            Some((section, label)) => {
                let at = *sections.entry(section.to_string()).or_insert_with(|| {
                    items.push(Item::Section(SectionItem {
                        key: format!("section:{section}"),
                        label: label.clone(),
                        items: Vec::new(),
                        note: None,
                        emphasis: Emphasis::Normal,
                    }));
                    items.len() - 1
                });
                if let Some(Item::Section(group)) = items.get_mut(at) {
                    group.items.push(field);
                }
            }
            None => items.push(Item::Field(field)),
        }
    }
    let mut tree = RenderTree {
        entity_type: subtype.entity_type.to_string(),
        subtype: subtype.name.to_string(),
        id,
        presentation: presentation.name.to_string(),
        items,
    };
    tree.prune_empty();
    tree
}

#[cfg(test)]
mod tests {
    use corlith_core::Identifier;
    use corlith_entity::{Cardinality, FieldDefinition};
    use serde_json::json;

    use super::*;
    use crate::document::{Component, LabelPlacement, Section};
    use crate::tree::Node;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("name")
    }

    fn subtype() -> Subtype {
        Subtype::new(name("content"), name("article"), "Article")
            .with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("formatted_text"),
            ))
            .with_field(FieldDefinition::new(name("secret"), "Secret", name("text")))
            .with_field(
                FieldDefinition::new(name("tags"), "Tags", name("text"))
                    .cardinality(Cardinality::Unlimited),
            )
            .with_field(FieldDefinition::new(
                name("rating"),
                "Rating",
                name("integer"),
            ))
    }

    #[test]
    fn trees_follow_the_presentation_and_leave_out_what_may_not_be_seen() {
        let presentation = Presentation {
            entity_type: name("content"),
            subtype: name("article"),
            name: name("full"),
            label: "Full".into(),
            components: vec![
                Component {
                    field: name("rating"),
                    presenter: name("number"),
                    settings: json!({ "suffix": " stars" }),
                    label: LabelPlacement::Beside,
                    section: Some(name("meta")),
                },
                Component {
                    field: name("body"),
                    presenter: name("formatted"),
                    settings: json!({}),
                    label: LabelPlacement::None,
                    section: None,
                },
                Component {
                    field: name("tags"),
                    presenter: name("plain"),
                    settings: json!({}),
                    label: LabelPlacement::Top,
                    section: Some(name("meta")),
                },
            ],
            hidden: Vec::new(),
            sections: vec![Section {
                name: name("meta"),
                label: "About".into(),
            }],
            byline: true,
        };
        let id = Uuid::now_v7();
        let fields = json!({
            "body": { "value": "<p>Hi</p>", "format": "basic" },
            "secret": "only for editors",
            "tags": ["a", "b"],
            "rating": 4,
        });
        let Value::Object(fields) = fields else {
            panic!("object")
        };
        let tree = build(
            &presentation,
            &subtype(),
            &Registry::new(),
            id,
            &fields,
            &|field| field != "secret",
        );
        assert_eq!(tree.field_names(), ["rating", "tags", "body"]);
        let Item::Section(meta) = &tree.items[0] else {
            panic!("the section first")
        };
        assert_eq!(meta.label, "About");
        assert_eq!(
            meta.items[0].values,
            [Node::Text {
                text: "4 stars".into(),
                multiline: false
            }]
        );
        assert!(meta.items[1].multiple);
        assert_eq!(meta.items[1].values.len(), 2);
        // `secret` (not visible) was not listed and so would follow with its default: it is
        // still absent, as is anything about it.
        let json = serde_json::to_string(&tree).expect("json");
        assert!(!json.contains("secret") && !json.contains("only for editors"));
        assert!(!json.contains("<p>"), "{json}");
        // With nothing visible, nothing at all.
        let empty = build(
            &presentation,
            &subtype(),
            &Registry::new(),
            id,
            &fields,
            &|_| false,
        );
        assert!(empty.items.is_empty());
    }
}
