//! The `composition` presenter and the `composer` input.

use corlith_core::{Text, msg};
use corlith_display::registry::{Control, Input, Presented, Presenter, SettingsContext, parse};
use corlith_display::settings::{Setting, SettingKind};
use corlith_display::tree::{self, Node, ShownPart};
use serde::Deserialize;
use serde_json::Value;

use crate::check::{InlineRules, check_link};
use crate::design::Design;
use crate::model::{Composition, Mark, Part, Run};
use crate::plain;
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
///
/// A designed composition is shown as when its design is off: its new kinds in their plain form
/// ([`crate::plain`]). It does not know the viewer, so it keeps everything back that conditions
/// may keep from someone: a part with conditions that are still there is left out (whoever
/// decides them removes them from the parts that stay), and a translation that follows a design
/// shows nothing until that design, and its conditions with it, is put in
/// ([`Composition::follow`]).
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
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![Setting::new(
            "image_rendition",
            msg!("display-setting-rendition"),
            msg!("display-setting-rendition-help"),
            SettingKind::ImageRendition,
        )])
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
        let Some(mut composition) = Composition::from_value(value.value) else {
            return Vec::new();
        };
        let designed = composition.design.is_some();
        match composition.design.take() {
            // A newer Corlith's is never drawn in part.
            Some(Design::Followed(_) | Design::Newer(_)) => return Vec::new(),
            Some(design) => composition.retain(&|part, _| !design.has_conditions(part.id())),
            None => {}
        }
        let plain = if designed {
            plain::parts(&composition.parts)
        } else {
            plain::ordinary(&composition.parts)
        };
        vec![Node::Composition {
            styles: None,
            parts: shown(&plain, settings.image_rendition.as_deref()),
        }]
    }
}

/// Runs as shown: links that pass the checks kept, others dropped.
fn runs(runs: &[Run]) -> Vec<tree::Run> {
    let rules = InlineRules::all();
    runs.iter()
        .map(|run| tree::Run {
            text: run.text.clone(),
            marks: run
                .marks
                .iter()
                .filter_map(|mark| shown_mark(*mark))
                .collect(),
            link: run
                .link
                .clone()
                .filter(|href| check_link(href, &rules).is_none()),
        })
        .collect()
}

/// The marks the render tree has.
fn shown_mark(mark: Mark) -> Option<tree::Mark> {
    match mark {
        Mark::Strong => Some(tree::Mark::Strong),
        Mark::Emphasis => Some(tree::Mark::Emphasis),
        Mark::Code => Some(tree::Mark::Code),
        Mark::Underline | Mark::Strike | Mark::Raised | Mark::Lowered => None,
    }
}

/// `parts` in the render tree. Only the twelve kinds of every field are left in a plain form.
fn shown(parts: &[Part], rendition: Option<&str>) -> Vec<ShownPart> {
    parts
        .iter()
        .filter_map(|part| {
            Some(match part {
                Part::Paragraph { text, .. } => ShownPart::Paragraph { runs: runs(text) },
                Part::Heading { level, text, .. } => ShownPart::Heading {
                    level: *level,
                    runs: runs(text),
                    anchor: None,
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
                Part::Separator { .. } => ShownPart::Separator {},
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
                _ => return None,
            })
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
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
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
        let [Node::Composition { parts, .. }] = &nodes[..] else {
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
