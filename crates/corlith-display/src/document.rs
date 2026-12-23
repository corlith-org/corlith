//! Presentation and entry form documents: configuration, stored as
//! `presentation.<entity type>.<subtype>.<name>` and `entry_form.<entity type>.<subtype>.<name>`.
//!
//! A document lists `components` (shown, in this order) and `hidden` fields. A field of the
//! subtype that is in neither — one added after the document was saved — is shown after the
//! listed ones with its type's default presenter or input, so a new field is never silently
//! missing. Checks come in two kinds: those of the document alone ([`Presentation::problems`],
//! [`EntryForm::problems`], run by the configuration schema on every import), and those
//! against the subtype (`*_against`, run when saving, on import and at start).

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Identifier, Text, ValidationErrors, msg};
use corlith_entity::{FieldDefinition, Subtype};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::registry::{Registry, SettingsContext};

/// Prefix of presentation documents.
pub const PRESENTATION_PREFIX: &str = "presentation.";
/// Prefix of entry form documents.
pub const ENTRY_FORM_PREFIX: &str = "entry_form.";
/// Longest label of a document, a section or a component.
pub const MAX_LABEL_CHARS: usize = 128;
/// Longest help text of a form component.
pub const MAX_HELP_CHARS: usize = 500;
/// Most components (fields) and sections of one document.
pub const MAX_COMPONENTS: usize = 200;
pub const MAX_SECTIONS: usize = 20;

/// Where a field's label goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelPlacement {
    /// On a line of its own, before the values.
    #[default]
    Top,
    /// On the same line as the values.
    Beside,
    /// Not shown.
    None,
    /// Read out by screen readers only.
    ScreenReader,
}

/// A labelled group of components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub name: Identifier,
    pub label: String,
}

/// One field of a presentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub field: Identifier,
    pub presenter: Identifier,
    /// The presenter's settings (an object; `{}` for its defaults).
    #[serde(default = "empty_object")]
    pub settings: Value,
    #[serde(default)]
    pub label: LabelPlacement,
    /// The section it is shown in (none: at the top level).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Identifier>,
}

/// A named way of showing items of one subtype.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    pub entity_type: Identifier,
    pub subtype: Identifier,
    pub name: Identifier,
    pub label: String,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub hidden: Vec<Identifier>,
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Whether the item's own page says its type, author and date under the title.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub byline: bool,
}

/// One field of an entry form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormComponent {
    pub field: Identifier,
    pub input: Identifier,
    #[serde(default = "empty_object")]
    pub settings: Value,
    /// Required in this form even if the field definition allows no value (it can only
    /// tighten: a field the definition requires is required whatever this says).
    #[serde(default)]
    pub required: bool,
    /// Help text shown with the input (plain text), replacing the field's description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Identifier>,
}

/// A named way of editing items of one subtype.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryForm {
    pub entity_type: Identifier,
    pub subtype: Identifier,
    pub name: Identifier,
    pub label: String,
    #[serde(default)]
    pub components: Vec<FormComponent>,
    #[serde(default)]
    pub hidden: Vec<Identifier>,
    #[serde(default)]
    pub sections: Vec<Section>,
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // Serde asks for a reference.
fn is_yes(value: &bool) -> bool {
    *value
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

/// `<prefix><entity type>.<subtype>.<name>`.
fn document(prefix: &str, entity_type: &str, subtype: &str, name: &str) -> String {
    format!("{prefix}{entity_type}.{subtype}.{name}")
}

/// `(entity type, subtype, name)` of a document name with `prefix`.
pub fn parse_name(prefix: &str, document: &str) -> Option<(Identifier, Identifier, Identifier)> {
    let rest = document.strip_prefix(prefix)?;
    let mut parts = rest.split('.');
    let (entity_type, subtype, name) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    Some((
        Identifier::new(entity_type).ok()?,
        Identifier::new(subtype).ok()?,
        Identifier::new(name).ok()?,
    ))
}

/// The checks shared by both document kinds: label, sections, unique fields.
fn common_problems(
    errors: &mut ValidationErrors,
    label: &str,
    sections: &[Section],
    fields: &[&Identifier],
    hidden: &[Identifier],
) {
    match crate::text::clean(label, MAX_LABEL_CHARS) {
        Ok(cleaned) if cleaned.is_empty() => {
            errors.add("label", msg!("display-required"));
        }
        Ok(_) => {}
        Err(problem) => {
            errors.add("label", problem);
        }
    }
    if sections.len() > MAX_SECTIONS {
        errors.add(
            "sections",
            msg!("display-sections-too-many", max = MAX_SECTIONS),
        );
    }
    let mut names = BTreeSet::new();
    for section in sections {
        let key = format!("sections.{}", section.name);
        if !names.insert(&section.name) {
            errors.add(key.clone(), msg!("display-section-twice"));
        }
        match crate::text::clean(&section.label, MAX_LABEL_CHARS) {
            Ok(cleaned) if cleaned.is_empty() => {
                errors.add(format!("{key}.label"), msg!("display-required"));
            }
            Ok(_) => {}
            Err(problem) => {
                errors.add(format!("{key}.label"), problem);
            }
        }
    }
    if fields.len() > MAX_COMPONENTS {
        errors.add(
            "components",
            msg!("display-fields-too-many", max = MAX_COMPONENTS),
        );
    }
    let mut seen = BTreeSet::new();
    for field in fields.iter().copied().chain(hidden) {
        if !seen.insert(field) {
            errors.add(format!("components.{field}"), msg!("display-field-twice"));
        }
    }
}

fn section_problem(
    errors: &mut ValidationErrors,
    field: &Identifier,
    section: Option<&Identifier>,
    sections: &[Section],
) {
    if let Some(section) = section
        && !sections.iter().any(|known| &known.name == section)
    {
        errors.add(
            format!("components.{field}.section"),
            msg!("display-no-section", section = section.as_str()),
        );
    }
}

fn settings_problems(errors: &mut ValidationErrors, field: &Identifier, found: Vec<Text>) {
    for problem in found {
        errors.add(format!("components.{field}.settings"), problem);
    }
}

impl Presentation {
    /// The document name: `presentation.<entity type>.<subtype>.<name>`.
    pub fn document(entity_type: &str, subtype: &str, name: &str) -> String {
        document(PRESENTATION_PREFIX, entity_type, subtype, name)
    }

    /// This presentation's document name.
    pub fn document_name(&self) -> String {
        Self::document(
            self.entity_type.as_str(),
            self.subtype.as_str(),
            self.name.as_str(),
        )
    }

    /// Problems of the document on its own: every presenter exists and its settings are
    /// valid, fields and sections are listed once, labels are plain text.
    pub fn problems(&self, registry: &Registry, context: &SettingsContext) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let fields: Vec<&Identifier> = self.components.iter().map(|c| &c.field).collect();
        common_problems(
            &mut errors,
            &self.label,
            &self.sections,
            &fields,
            &self.hidden,
        );
        for component in &self.components {
            let key = format!("components.{}", component.field);
            section_problem(
                &mut errors,
                &component.field,
                component.section.as_ref(),
                &self.sections,
            );
            match registry.presenter(component.presenter.as_str()) {
                None => {
                    errors.add(
                        format!("{key}.presenter"),
                        msg!(
                            "display-no-presenter",
                            presenter = component.presenter.as_str()
                        ),
                    );
                }
                Some(presenter) => settings_problems(
                    &mut errors,
                    &component.field,
                    presenter.validate_settings(&component.settings, context),
                ),
            }
        }
        errors
    }

    /// [`problems`](Self::problems) plus those against `subtype`: every listed field is a
    /// field of it, and each presenter can show its field's type.
    pub fn problems_against(
        &self,
        subtype: &Subtype,
        registry: &Registry,
        context: &SettingsContext,
    ) -> ValidationErrors {
        let mut errors = self.problems(registry, context);
        if subtype.entity_type != self.entity_type || subtype.name != self.subtype {
            errors.add("subtype", msg!("display-other-content-type"));
            return errors;
        }
        for field in self.hidden.iter() {
            if subtype.field(field.as_str()).is_none() {
                errors.add(format!("hidden.{field}"), msg!("display-not-a-field"));
            }
        }
        for component in &self.components {
            let key = format!("components.{}", component.field);
            let Some(definition) = subtype.field(component.field.as_str()) else {
                errors.add(key, msg!("display-not-a-field"));
                continue;
            };
            if let Some(presenter) = registry.presenter(component.presenter.as_str())
                && !presenter.applies_to(definition)
            {
                errors.add(
                    format!("{key}.presenter"),
                    msg!(
                        "display-presenter-cannot-show",
                        presenter = component.presenter.as_str(),
                        field_type = definition.field_type.as_str()
                    ),
                );
            }
        }
        errors
    }

    /// What is shown of `subtype`: the listed components whose field still exists with a
    /// type the presenter shows, then every field neither listed nor hidden with its type's
    /// default presenter (fields with no presenter at all are left out).
    pub fn effective(&self, subtype: &Subtype, registry: &Registry) -> Vec<Component> {
        let mut out: Vec<Component> = self
            .components
            .iter()
            .filter(|component| {
                subtype
                    .field(component.field.as_str())
                    .zip(registry.presenter(component.presenter.as_str()))
                    .is_some_and(|(definition, presenter)| presenter.applies_to(definition))
            })
            .cloned()
            .collect();
        let listed: BTreeSet<&Identifier> = self
            .components
            .iter()
            .map(|c| &c.field)
            .chain(&self.hidden)
            .collect();
        for field in &subtype.fields {
            if listed.contains(&field.name) {
                continue;
            }
            if let Some(presenter) = registry.default_presenter(field) {
                out.push(Component {
                    field: field.name.clone(),
                    presenter: Identifier::new(presenter.name())
                        .unwrap_or_else(|_| field.field_type.clone()),
                    settings: empty_object(),
                    label: LabelPlacement::Top,
                    section: None,
                });
            }
        }
        out
    }

    /// The built-in presentations of `subtype` when none is stored: `full` shows every field
    /// with its default presenter; `summary` shows the first formatted or long text as a
    /// teaser and the first image, without labels; any other name is `full`'s choice.
    pub fn default_for(subtype: &Subtype, name: &Identifier, registry: &Registry) -> Self {
        let mut presentation = Self {
            entity_type: subtype.entity_type.clone(),
            subtype: subtype.name.clone(),
            name: name.clone(),
            label: default_label(name.as_str()),
            components: Vec::new(),
            hidden: Vec::new(),
            sections: Vec::new(),
            byline: true,
        };
        if name.as_str() != crate::SUMMARY {
            return presentation;
        }
        let first = |types: &[&str]| {
            subtype
                .fields
                .iter()
                .find(|field| types.contains(&field.field_type.as_str()))
        };
        let teaser = first(&["formatted_text"])
            .map(|field| (field, "formatted_summary"))
            .or_else(|| first(&["long_text"]).map(|field| (field, "plain")));
        if let Some((field, presenter)) = teaser
            && registry.presenter(presenter).is_some()
        {
            let settings = if presenter == "plain" {
                serde_json::json!({ "max_chars": crate::registry::DEFAULT_SUMMARY_CHARS })
            } else {
                empty_object()
            };
            presentation.components.push(Component {
                field: field.name.clone(),
                presenter: Identifier::new(presenter).unwrap_or_else(|_| field.name.clone()),
                settings,
                label: LabelPlacement::None,
                section: None,
            });
        }
        if let Some(image) = first(&["image"])
            && registry.presenter("image").is_some()
            && let Ok(presenter) = Identifier::new("image")
        {
            presentation.components.push(Component {
                field: image.name.clone(),
                presenter,
                settings: empty_object(),
                label: LabelPlacement::None,
                section: None,
            });
        }
        let shown: BTreeSet<&Identifier> =
            presentation.components.iter().map(|c| &c.field).collect();
        presentation.hidden = subtype
            .fields
            .iter()
            .map(|field| field.name.clone())
            .filter(|field| !shown.contains(field))
            .collect();
        presentation
    }
}

fn default_label(name: &str) -> String {
    match name {
        crate::FULL => "Full page".to_owned(),
        crate::SUMMARY => "Summary".to_owned(),
        crate::DEFAULT_FORM => "Default".to_owned(),
        other => {
            let mut label = other.replace('_', " ");
            if let Some(first) = label.get(..1) {
                label = format!("{}{}", first.to_uppercase(), label.get(1..).unwrap_or(""));
            }
            label
        }
    }
}

/// One component of an entry form as it applies to a request: the field's definition
/// joined with the form's choices, requiredness already tightened.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectiveComponent {
    pub field: Identifier,
    pub input: Identifier,
    pub settings: Value,
    /// Required by the definition or by the form.
    pub required: bool,
    pub label: String,
    /// Help text: the form's, else the field's description.
    pub help: String,
    pub section: Option<Identifier>,
}

impl EntryForm {
    /// The document name: `entry_form.<entity type>.<subtype>.<name>`.
    pub fn document(entity_type: &str, subtype: &str, name: &str) -> String {
        document(ENTRY_FORM_PREFIX, entity_type, subtype, name)
    }

    /// This form's document name.
    pub fn document_name(&self) -> String {
        Self::document(
            self.entity_type.as_str(),
            self.subtype.as_str(),
            self.name.as_str(),
        )
    }

    /// Problems of the document on its own (as [`Presentation::problems`]).
    pub fn problems(&self, registry: &Registry, context: &SettingsContext) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let fields: Vec<&Identifier> = self.components.iter().map(|c| &c.field).collect();
        common_problems(
            &mut errors,
            &self.label,
            &self.sections,
            &fields,
            &self.hidden,
        );
        for component in &self.components {
            let key = format!("components.{}", component.field);
            section_problem(
                &mut errors,
                &component.field,
                component.section.as_ref(),
                &self.sections,
            );
            if let Err(problem) = crate::text::clean(&component.help, MAX_HELP_CHARS) {
                errors.add(format!("{key}.help"), problem);
            }
            match registry.input(component.input.as_str()) {
                None => {
                    errors.add(
                        format!("{key}.input"),
                        msg!("display-no-input", input = component.input.as_str()),
                    );
                }
                Some(input) => settings_problems(
                    &mut errors,
                    &component.field,
                    input.validate_settings(&component.settings, context),
                ),
            }
        }
        errors
    }

    /// [`problems`](Self::problems) plus those against `subtype`: fields exist, inputs can
    /// edit their types, and no field the definition requires is hidden (a form can only
    /// make validation stricter, never let a required value be left out).
    pub fn problems_against(
        &self,
        subtype: &Subtype,
        registry: &Registry,
        context: &SettingsContext,
    ) -> ValidationErrors {
        let mut errors = self.problems(registry, context);
        if subtype.entity_type != self.entity_type || subtype.name != self.subtype {
            errors.add("subtype", msg!("display-other-content-type"));
            return errors;
        }
        for field in &self.hidden {
            match subtype.field(field.as_str()) {
                None => {
                    errors.add(format!("hidden.{field}"), msg!("display-not-a-field"));
                }
                Some(definition) if definition.required => {
                    errors.add(
                        format!("hidden.{field}"),
                        msg!("display-required-cannot-hide"),
                    );
                }
                Some(_) => {}
            }
        }
        for component in &self.components {
            let key = format!("components.{}", component.field);
            let Some(definition) = subtype.field(component.field.as_str()) else {
                errors.add(key, msg!("display-not-a-field"));
                continue;
            };
            if let Some(input) = registry.input(component.input.as_str())
                && !input.applies_to(definition)
            {
                errors.add(
                    format!("{key}.input"),
                    msg!(
                        "display-input-cannot-edit",
                        input = component.input.as_str(),
                        field_type = definition.field_type.as_str()
                    ),
                );
            }
        }
        errors
    }

    /// The built-in form of `subtype`: every field with its type's default input.
    pub fn default_for(subtype: &Subtype, name: &Identifier) -> Self {
        Self {
            entity_type: subtype.entity_type.clone(),
            subtype: subtype.name.clone(),
            name: name.clone(),
            label: default_label(name.as_str()),
            components: Vec::new(),
            hidden: Vec::new(),
            sections: Vec::new(),
        }
    }

    /// What the form offers for `subtype` now. A listed component whose field is gone, or
    /// whose input can no longer edit it, falls back to the field's default input; fields
    /// neither listed nor hidden follow with their default input; a hidden field the
    /// definition now requires is offered anyway (never hidden: the save needs it).
    /// Fields no input can edit are left out (their stored values are kept on save).
    pub fn effective(&self, subtype: &Subtype, registry: &Registry) -> Vec<EffectiveComponent> {
        let defaults = |definition: &FieldDefinition| {
            registry
                .default_input(definition)
                .and_then(|input| Identifier::new(input.name()).ok())
                .map(|input| EffectiveComponent {
                    field: definition.name.clone(),
                    input,
                    settings: empty_object(),
                    required: definition.required,
                    label: definition.label.clone(),
                    help: definition.description.clone(),
                    section: None,
                })
        };
        let mut out = Vec::new();
        let mut placed: BTreeSet<Identifier> = BTreeSet::new();
        for component in &self.components {
            let Some(definition) = subtype.field(component.field.as_str()) else {
                continue;
            };
            if !placed.insert(definition.name.clone()) {
                continue;
            }
            let fits = registry
                .input(component.input.as_str())
                .is_some_and(|input| input.applies_to(definition));
            let effective = if fits {
                Some(EffectiveComponent {
                    field: definition.name.clone(),
                    input: component.input.clone(),
                    settings: component.settings.clone(),
                    required: definition.required || component.required,
                    label: definition.label.clone(),
                    help: if component.help.trim().is_empty() {
                        definition.description.clone()
                    } else {
                        component.help.clone()
                    },
                    section: component.section.clone(),
                })
            } else {
                defaults(definition).map(|mut fallback| {
                    fallback.required = definition.required || component.required;
                    fallback
                })
            };
            out.extend(effective);
        }
        let hidden: BTreeSet<&Identifier> = self.hidden.iter().collect();
        for definition in &subtype.fields {
            if placed.contains(&definition.name)
                || (hidden.contains(&definition.name) && !definition.required)
            {
                continue;
            }
            out.extend(defaults(definition));
        }
        out
    }
}

/// The section labels of a document, by name.
pub fn section_labels(sections: &[Section]) -> BTreeMap<String, String> {
    sections
        .iter()
        .map(|section| (section.name.to_string(), section.label.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use corlith_entity::Cardinality;
    use serde_json::json;

    use super::*;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("name")
    }

    pub(crate) fn subtype() -> Subtype {
        Subtype::new(name("content"), name("article"), "Article")
            .with_field(
                FieldDefinition::new(name("body"), "Body", name("formatted_text")).required(true),
            )
            .with_field(FieldDefinition::new(
                name("subtitle"),
                "Subtitle",
                name("text"),
            ))
            .with_field(
                FieldDefinition::new(name("tags"), "Tags", name("entity_reference"))
                    .cardinality(Cardinality::Unlimited)
                    .settings(json!({ "target_type": "term" })),
            )
            .with_field(FieldDefinition::new(name("hero"), "Hero", name("image")))
    }

    fn registry() -> Registry {
        Registry::new()
    }

    fn context() -> SettingsContext {
        SettingsContext::default()
    }

    #[test]
    fn document_names_round_trip() {
        assert_eq!(
            Presentation::document("content", "article", "full"),
            "presentation.content.article.full"
        );
        assert_eq!(
            parse_name(PRESENTATION_PREFIX, "presentation.content.article.full"),
            Some((name("content"), name("article"), name("full")))
        );
        for bad in [
            "presentation.content.article",
            "presentation.content.article.full.x",
            "presentation.Content.article.full",
            "entry_form.content.article.default",
        ] {
            assert_eq!(parse_name(PRESENTATION_PREFIX, bad), None, "{bad}");
        }
        assert_eq!(
            EntryForm::document("term", "tags", "default"),
            "entry_form.term.tags.default"
        );
    }

    #[test]
    fn presentations_are_checked_alone_and_against_the_subtype() {
        let doc: Presentation = serde_json::from_value(json!({
            "entity_type": "content", "subtype": "article", "name": "full", "label": "Full",
            "components": [
                { "field": "body", "presenter": "formatted" },
                { "field": "subtitle", "presenter": "plain", "settings": { "max_chars": 20 }, "label": "beside", "section": "meta" }
            ],
            "hidden": ["tags"],
            "sections": [{ "name": "meta", "label": "About" }]
        }))
        .expect("parses");
        assert!(doc.problems(&registry(), &context()).is_empty());
        assert!(
            doc.problems_against(&subtype(), &registry(), &context())
                .is_empty()
        );
        // Unknown keys anywhere are refused by the parser.
        for bad in [
            json!({ "entity_type": "content", "subtype": "article", "name": "full", "label": "F", "template": "<b>{{x}}</b>" }),
            json!({ "entity_type": "content", "subtype": "article", "name": "full", "label": "F",
                    "components": [{ "field": "body", "presenter": "formatted", "html": "<i>" }] }),
            json!({ "entity_type": "content", "subtype": "article", "name": "full", "label": "F",
                    "components": [{ "field": "body", "presenter": "formatted", "label": "around" }] }),
        ] {
            assert!(
                serde_json::from_value::<Presentation>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let mut wrong = doc.clone();
        wrong.components[0].presenter = name("nope");
        wrong.components[1].settings = json!({ "template": "<b>" });
        wrong.components[1].section = Some(name("ghost"));
        wrong.hidden.push(name("body"));
        wrong.label = "a\u{202E}b".into();
        let errors = wrong.problems(&registry(), &context());
        for key in [
            "components.body.presenter",
            "components.subtitle.settings",
            "components.subtitle.section",
            "components.body",
            "label",
        ] {
            assert!(!errors.get(key).is_empty(), "{key}: {errors}");
        }
        let mut mismatched = doc.clone();
        mismatched.components[0].presenter = name("yes_no");
        mismatched.components.push(Component {
            field: name("gone"),
            presenter: name("plain"),
            settings: json!({}),
            label: LabelPlacement::Top,
            section: None,
        });
        let errors = mismatched.problems_against(&subtype(), &registry(), &context());
        assert!(
            !errors.get("components.body.presenter").is_empty(),
            "{errors}"
        );
        assert!(!errors.get("components.gone").is_empty(), "{errors}");
    }

    #[test]
    fn unlisted_fields_follow_with_their_defaults() {
        let doc = Presentation {
            entity_type: name("content"),
            subtype: name("article"),
            name: name("full"),
            label: "Full".into(),
            components: vec![Component {
                field: name("subtitle"),
                presenter: name("plain"),
                settings: json!({}),
                label: LabelPlacement::None,
                section: None,
            }],
            hidden: vec![name("tags")],
            sections: Vec::new(),
            byline: true,
        };
        // Said only where it is off, so documents from before it stay as they are.
        let mut kept = serde_json::to_value(&doc).expect("json");
        assert!(kept.get("byline").is_none(), "{kept}");
        kept["byline"] = json!(false);
        let off: Presentation = serde_json::from_value(kept.clone()).expect("reads");
        assert!(!off.byline);
        assert_eq!(serde_json::to_value(&off).expect("json"), kept);
        let shown: Vec<String> = doc
            .effective(&subtype(), &registry())
            .iter()
            .map(|c| format!("{}:{}", c.field, c.presenter))
            .collect();
        assert_eq!(shown, ["subtitle:plain", "body:formatted", "hero:image"]);
        let summary = Presentation::default_for(&subtype(), &name("summary"), &registry());
        let shown: Vec<String> = summary
            .effective(&subtype(), &registry())
            .iter()
            .map(|c| format!("{}:{}", c.field, c.presenter))
            .collect();
        assert_eq!(shown, ["body:formatted_summary", "hero:image"]);
        assert_eq!(
            Presentation::default_for(&subtype(), &name("full"), &registry()).label,
            "Full page"
        );
        assert_eq!(default_label("card_view"), "Card view");
    }

    #[test]
    fn forms_never_hide_or_loosen_a_required_field() {
        let doc: EntryForm = serde_json::from_value(json!({
            "entity_type": "content", "subtype": "article", "name": "quick", "label": "Quick",
            "components": [{ "field": "subtitle", "input": "text_line", "required": true, "help": "A short line" }],
            "hidden": ["body", "tags"]
        }))
        .expect("parses");
        let errors = doc.problems_against(&subtype(), &registry(), &context());
        assert_eq!(
            errors.get("hidden.body"),
            ["is required and cannot be hidden from a form"]
        );
        // Even when a stored form hides it (the definition became required later), the
        // effective form offers it, required.
        let effective = doc.effective(&subtype(), &registry());
        let fields: Vec<(&str, bool)> = effective
            .iter()
            .map(|c| (c.field.as_str(), c.required))
            .collect();
        assert_eq!(
            fields,
            [("subtitle", true), ("body", true), ("hero", false)]
        );
        assert_eq!(effective[0].help, "A short line");
        let mut wrong_input = doc.clone();
        wrong_input.components[0].input = name("checkbox");
        let effective = wrong_input.effective(&subtype(), &registry());
        assert_eq!(effective[0].input.as_str(), "text_line");
        assert!(
            effective[0].required,
            "the form's tightening survives a fallback"
        );
        let errors = wrong_input.problems_against(&subtype(), &registry(), &context());
        assert!(!errors.get("components.subtitle.input").is_empty());
        let mut bad_help = doc;
        bad_help.components[0].help = "x\u{0007}".into();
        assert!(
            !bad_help
                .problems(&registry(), &context())
                .get("components.subtitle.help")
                .is_empty()
        );
    }
}
