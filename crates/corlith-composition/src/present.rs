//! The `composition` presenter and the `composer` input.

use corlith_core::{Text, msg};
use corlith_display::registry::{Control, Input, Presented, Presenter, SettingsContext, parse};
use corlith_display::tree::{Node, Run, ShownPart};
use serde::Deserialize;
use serde_json::Value;

use crate::check::{InlineRules, check_link};
use crate::model::{Composition, Part};
use crate::{COMPOSITION, INPUT, PRESENTER};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresenterSettings {
    /// The image rendition images are shown in (one of the site's; none: the original).
    #[serde(default)]
    image_rendition: Option<String>,
}

/// Shows a composition as a [`Node::Composition`]: every part as its fixed kind, runs as text,
/// images and files as the page's media, embedded items as [`Node::Item`]s the server fills
/// (or removes, for an item the viewer may not view). A value that does not parse shows
/// nothing; a link that fails the checks is dropped (the text stays).
#[derive(Debug, Clone, Copy, Default)]
pub struct CompositionPresenter;

impl Presenter for CompositionPresenter {
    fn name(&self) -> &str {
        PRESENTER
    }
    fn label(&self) -> &str {
        "Composition"
    }
    fn field_types(&self) -> &[&str] {
        &[COMPOSITION]
    }
    fn validate_settings(&self, settings: &Value, context: &SettingsContext) -> Vec<Text> {
        match parse::<PresenterSettings>(settings) {
            Err(problem) => vec![problem],
            Ok(PresenterSettings {
                image_rendition: Some(rendition),
            }) if !context.image_renditions.contains(&rendition) => {
                vec![msg!("composition-no-image-rendition", rendition = rendition).into()]
            }
            Ok(_) => Vec::new(),
        }
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let settings: PresenterSettings = parse(settings).unwrap_or_default();
        Composition::from_value(value.value)
            .map(|composition| Node::Composition {
                parts: shown(&composition.parts, settings.image_rendition.as_deref()),
            })
            .into_iter()
            .collect()
    }
}

/// Runs as shown: links that pass the checks kept, others dropped.
fn runs(runs: &[Run]) -> Vec<Run> {
    let rules = InlineRules::all();
    runs.iter()
        .map(|run| Run {
            text: run.text.clone(),
            marks: run.marks.clone(),
            link: run
                .link
                .clone()
                .filter(|href| check_link(href, &rules).is_none()),
        })
        .collect()
}

fn shown(parts: &[Part], rendition: Option<&str>) -> Vec<ShownPart> {
    parts
        .iter()
        .map(|part| match part {
            Part::Paragraph { text, .. } => ShownPart::Paragraph { runs: runs(text) },
            Part::Heading { level, text, .. } => ShownPart::Heading {
                level: *level,
                runs: runs(text),
            },
            Part::List { ordered, items, .. } => ShownPart::List {
                ordered: *ordered,
                items: items.iter().map(|item| runs(item)).collect(),
            },
            Part::Quote { text, citation, .. } => ShownPart::Quote {
                runs: runs(text),
                citation: citation.clone(),
            },
            Part::Code { text, language, .. } => ShownPart::Code {
                text: text.clone(),
                language: language.as_ref().map(ToString::to_string),
            },
            Part::Separator { .. } => ShownPart::Separator,
            Part::Image {
                file, alt, caption, ..
            } => ShownPart::Media {
                node: Node::Image {
                    file: *file,
                    rendition: rendition.map(str::to_owned),
                    alt: alt.clone(),
                    title: None,
                },
                caption: runs(caption),
            },
            Part::File { file, .. } => ShownPart::Media {
                node: Node::File { file: *file },
                caption: Vec::new(),
            },
            Part::Embed {
                entity_type, item, ..
            } => ShownPart::Embed {
                node: Node::Item {
                    entity_type: entity_type.to_string(),
                    id: *item,
                    title: String::new(),
                    link: true,
                },
            },
            Part::Table { header, rows, .. } => ShownPart::Table {
                header: *header,
                rows: rows
                    .iter()
                    .map(|row| row.iter().map(|cell| runs(cell)).collect())
                    .collect(),
            },
            Part::Columns { columns, .. } => ShownPart::Columns {
                columns: columns
                    .iter()
                    .map(|column| shown(&column.parts, rendition))
                    .collect(),
            },
            Part::Piece { id, .. } => ShownPart::Piece { key: id.clone() },
            Part::Group { label, parts, .. } => ShownPart::Group {
                label: label.clone(),
                parts: shown(parts, rendition),
            },
        })
        .collect()
}

/// The composition editor: the frontend's [`Control::Composer`]. No settings: what it offers
/// comes from the field's settings (kinds, format).
#[derive(Debug, Clone, Copy, Default)]
pub struct ComposerInput;

impl Input for ComposerInput {
    fn name(&self) -> &str {
        INPUT
    }
    fn label(&self) -> &str {
        "Composer"
    }
    fn field_types(&self) -> &[&str] {
        &[COMPOSITION]
    }
    fn control(&self) -> Control {
        Control::Composer
    }
    fn validate_settings(&self, settings: &Value, _context: &SettingsContext) -> Vec<Text> {
        match settings {
            Value::Null => Vec::new(),
            Value::Object(map) if map.is_empty() => Vec::new(),
            _ => vec![msg!("composition-composer-no-settings").into()],
        }
    }
}

#[cfg(test)]
mod tests {
    use corlith_core::Identifier;
    use corlith_display::Registry;
    use corlith_entity::FieldDefinition;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn the_presenter_yields_parts_never_markup() {
        let registry = Registry::new();
        registry
            .register_presenter(std::sync::Arc::new(CompositionPresenter))
            .expect("registers");
        registry
            .register_input(std::sync::Arc::new(ComposerInput))
            .expect("registers");
        let field = FieldDefinition::new(
            Identifier::new("body").expect("name"),
            "Body",
            Identifier::new("composition").expect("name"),
        );
        assert_eq!(
            registry
                .default_presenter(&field)
                .map(|p| p.name().to_owned()),
            Some("composition".to_owned())
        );
        assert_eq!(
            registry.default_input(&field).map(|i| i.control()),
            Some(Control::Composer)
        );
        let (item, image) = (Uuid::now_v7(), Uuid::now_v7());
        let value = json!({ "parts": [
            { "kind": "paragraph", "id": "p", "text": [
                { "text": "<img src=x onerror=alert(1)>", "link": "/ok" }
            ] },
            { "kind": "columns", "id": "c", "columns": [
                { "parts": [{ "kind": "image", "id": "i", "file": image, "alt": "A" }] },
                { "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": item }] }
            ] }
        ] });
        let nodes = CompositionPresenter.present(
            Presented {
                id: Uuid::now_v7(),
                field: &field,
                value: &value,
                index: 0,
            },
            &json!({ "image_rendition": "large" }),
        );
        let [Node::Composition { parts }] = &nodes[..] else {
            panic!("one composition node: {nodes:?}")
        };
        assert_eq!(parts.len(), 2);
        let json = serde_json::to_string(&nodes).expect("json");
        // The text is carried as text, to be escaped by the frontend: no `markup` node, no
        // `safe_html`, nothing for an HTML sink.
        assert!(
            !json.contains("safe_html") && !json.contains("\"markup\""),
            "{json}"
        );
        assert!(json.contains("\"rendition\":\"large\""));
        let context = SettingsContext {
            image_renditions: ["large".to_owned()].into_iter().collect(),
        };
        assert!(
            CompositionPresenter
                .validate_settings(&json!({ "image_rendition": "large" }), &context)
                .is_empty()
        );
        assert!(
            !CompositionPresenter
                .validate_settings(&json!({ "image_rendition": "huge" }), &context)
                .is_empty()
        );
        assert!(
            !CompositionPresenter
                .validate_settings(&json!({ "template": "<b>" }), &context)
                .is_empty()
        );
        assert!(
            !ComposerInput
                .validate_settings(&json!({ "toolbar": "all" }), &context)
                .is_empty()
        );
        // A value that does not parse shows nothing.
        let nothing = CompositionPresenter.present(
            Presented {
                id: Uuid::now_v7(),
                field: &field,
                value: &json!({ "parts": [{ "kind": "raw", "html": "<b>" }] }),
                index: 0,
            },
            &Value::Null,
        );
        assert!(nothing.is_empty());
    }

    #[test]
    fn stored_links_that_fail_the_checks_are_dropped_when_shown() {
        // Stored before a check existed, or written around one: never rendered as a link.
        let value = json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": [
            { "text": "x", "link": "javascript:alert(1)" }
        ] }] });
        let field = FieldDefinition::new(
            Identifier::new("body").expect("name"),
            "Body",
            Identifier::new("composition").expect("name"),
        );
        let nodes = CompositionPresenter.present(
            Presented {
                id: Uuid::now_v7(),
                field: &field,
                value: &value,
                index: 0,
            },
            &Value::Null,
        );
        assert!(
            !serde_json::to_string(&nodes)
                .expect("json")
                .contains("javascript")
        );
    }
}
