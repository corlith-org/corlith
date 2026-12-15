//! `Admin/Display/*`: the presentations and entry forms of a content type. Every change goes
//! through the kernel's display module (the authority gate, `structure.administer`).

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, MachineName};
use corlith_display::document::Section;
use corlith_display::{Component, EntryForm, FormComponent, Presentation, Registry};
use corlith_entity::Bundle;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::display::{self, Kind};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permissions::STRUCTURE_ADMINISTER;
use crate::support::{admin, bundle, done, entity_type, parse_name};
use crate::view::BundleView;

fn base(entity_type: &MachineName, bundle: &MachineName) -> String {
    format!("/admin/structure/{entity_type}/{bundle}")
}

/// The bundle named in the path, for a principal administering structure.
async fn load_bundle(
    ctx: &AppContext,
    principal: &Principal,
    kind: &str,
    name: &str,
) -> Result<Bundle, HttpError> {
    admin(principal, STRUCTURE_ADMINISTER)?;
    let entity_type = entity_type(ctx, kind)?;
    Ok(bundle(ctx, &entity_type, name).await?)
}

/// `Admin/Display/Index`: the presentations and entry forms of a content type.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name)): Path<(String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let list = |names: Vec<(String, bool)>| -> Vec<Value> {
        names
            .into_iter()
            .map(|(name, customised)| json!({ "name": name, "customised": customised }))
            .collect()
    };
    let presentations = list(ctx.display.names(Kind::Presentation, &bundle).await?);
    let entry_forms = list(ctx.display.names(Kind::EntryForm, &bundle).await?);
    inertia
        .render(
            "Admin/Display/Index",
            Props::new()
                .value("bundle", BundleView::from(&bundle))
                .value("presentations", presentations)
                .value("entry_forms", entry_forms)
                .value("max_documents", display::MAX_DOCUMENTS_PER_BUNDLE),
        )
        .await
}

/// The choices for each field of `bundle`: field name â†’ `[{name, label, control?}]`.
fn choices(bundle: &Bundle, registry: &Registry, presenters: bool) -> Value {
    let mut out = serde_json::Map::new();
    for field in &bundle.fields {
        let names = if presenters {
            registry.presenters_for(field)
        } else {
            registry.inputs_for(field)
        };
        let list: Vec<Value> = names
            .iter()
            .map(|name| {
                if presenters {
                    let label = registry
                        .presenter(name)
                        .map(|p| p.label().to_owned())
                        .unwrap_or_default();
                    json!({ "name": name, "label": label })
                } else {
                    let input = registry.input(name);
                    json!({
                        "name": name,
                        "label": input.as_ref().map(|i| i.label().to_owned()).unwrap_or_default(),
                        "control": input.map(|i| i.control()),
                    })
                }
            })
            .collect();
        out.insert(field.name.to_string(), Value::Array(list));
    }
    Value::Object(out)
}

/// Whether document `name` of `kind` is stored for `bundle`.
async fn customised(
    ctx: &AppContext,
    kind: Kind,
    bundle: &Bundle,
    name: &str,
) -> Result<bool, HttpError> {
    Ok(ctx
        .display
        .names(kind, bundle)
        .await?
        .into_iter()
        .any(|(found, stored)| found == name && stored))
}

/// `Admin/Display/Presentation`: one presentation with every field placed (the stored
/// components, then fields added since with their defaults; the rest hidden).
pub async fn presentation(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name, presentation)): Path<(String, String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let registry = ctx.display.registry();
    let doc = ctx.display.presentation(&bundle, &presentation).await?;
    let components = doc.effective(&bundle, registry);
    let shown: Vec<&MachineName> = components.iter().map(|c| &c.field).collect();
    let hidden: Vec<&MachineName> = bundle
        .fields
        .iter()
        .map(|field| &field.name)
        .filter(|field| !shown.contains(field))
        .collect();
    let styles: Vec<&String> = ctx.display.settings_context().image_styles.iter().collect();
    inertia
        .render(
            "Admin/Display/Presentation",
            Props::new()
                .value("bundle", BundleView::from(&bundle))
                .value(
                    "document",
                    json!({
                        "name": doc.name,
                        "label": doc.label,
                        "components": components,
                        "hidden": hidden,
                        "sections": doc.sections,
                    }),
                )
                .value(
                    "customised",
                    customised(&ctx, Kind::Presentation, &bundle, &presentation).await?,
                )
                .value(
                    "built_in",
                    [corlith_display::FULL, corlith_display::SUMMARY]
                        .contains(&presentation.as_str()),
                )
                .value("presenters", choices(&bundle, registry, true))
                .value("image_styles", styles),
        )
        .await
}

/// `Admin/Display/EntryForm`: one entry form with every field placed.
pub async fn entry_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name, form)): Path<(String, String, String)>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let registry = ctx.display.registry();
    let doc = ctx.display.entry_form(&bundle, &form).await?;
    let components: Vec<Value> = doc
        .effective(&bundle, registry)
        .into_iter()
        .map(|component| {
            let stored = doc.components.iter().find(|c| c.field == component.field);
            json!({
                "field": component.field,
                "input": component.input,
                "settings": component.settings,
                // What the form itself adds (the definition's own requiredness is fixed).
                "required": stored.is_some_and(|c| c.required),
                "help": stored.map(|c| c.help.clone()).unwrap_or_default(),
                "section": component.section,
            })
        })
        .collect();
    let shown: Vec<String> = components
        .iter()
        .filter_map(|c| c["field"].as_str().map(str::to_owned))
        .collect();
    let hidden: Vec<String> = bundle
        .fields
        .iter()
        .map(|field| field.name.to_string())
        .filter(|field| !shown.contains(field))
        .collect();
    inertia
        .render(
            "Admin/Display/EntryForm",
            Props::new()
                .value("bundle", BundleView::from(&bundle))
                .value(
                    "document",
                    json!({
                        "name": doc.name,
                        "label": doc.label,
                        "components": components,
                        "hidden": hidden,
                        "sections": doc.sections,
                    }),
                )
                .value(
                    "customised",
                    customised(&ctx, Kind::EntryForm, &bundle, &form).await?,
                )
                .value("built_in", form == corlith_display::DEFAULT_FORM)
                .value("inputs", choices(&bundle, registry, false)),
        )
        .await
}

/// `{ label, components, hidden, sections }` of a presentation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresentationInput {
    #[serde(default)]
    label: String,
    #[serde(default)]
    components: Vec<Component>,
    #[serde(default)]
    hidden: Vec<MachineName>,
    #[serde(default)]
    sections: Vec<Section>,
}

/// `{ label, components, hidden, sections }` of an entry form.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryFormInput {
    #[serde(default)]
    label: String,
    #[serde(default)]
    components: Vec<FormComponent>,
    #[serde(default)]
    hidden: Vec<MachineName>,
    #[serde(default)]
    sections: Vec<Section>,
}

/// A new document's name from the path: a machine name (errors keyed `name`).
fn document_name(name: &str) -> Result<MachineName, HttpError> {
    MachineName::new(name.trim()).map_err(|_| {
        Error::invalid(
            "name",
            "must start with a lowercase letter and contain only lowercase letters, digits and \
             underscores",
        )
        .into()
    })
}

/// Save (or create) a presentation. Validation errors are keyed as the document's
/// (`label`, `components.<field>.settings`, â€¦).
pub async fn save_presentation(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name, presentation)): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let input: PresentationInput = input.parse()?;
    let doc = Presentation {
        entity_type: bundle.entity_type.clone(),
        bundle: bundle.name.clone(),
        name: document_name(&presentation)?,
        label: input.label.trim().to_owned(),
        components: input
            .components
            .into_iter()
            .map(|mut component| {
                if component.settings.is_null() {
                    component.settings = json!({});
                }
                component
            })
            .collect(),
        hidden: input.hidden,
        sections: input.sections,
    };
    let saved = display::save_presentation(&ctx, &principal.actor(), doc).await?;
    done(
        &inertia,
        &session,
        format!("Saved the presentation \u{201c}{}\u{201d}.", saved.label),
        &format!(
            "{}/presentations/{}",
            base(&bundle.entity_type, &bundle.name),
            saved.name
        ),
    )
    .await
}

/// Save (or create) an entry form (errors keyed as the document's).
pub async fn save_entry_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((kind, name, form)): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let input: EntryFormInput = input.parse()?;
    let doc = EntryForm {
        entity_type: bundle.entity_type.clone(),
        bundle: bundle.name.clone(),
        name: document_name(&form)?,
        label: input.label.trim().to_owned(),
        components: input
            .components
            .into_iter()
            .map(|mut component| {
                if component.settings.is_null() {
                    component.settings = json!({});
                }
                component
            })
            .collect(),
        hidden: input.hidden,
        sections: input.sections,
    };
    let saved = display::save_entry_form(&ctx, &principal.actor(), doc).await?;
    done(
        &inertia,
        &session,
        format!("Saved the entry form \u{201c}{}\u{201d}.", saved.label),
        &format!(
            "{}/entry-forms/{}",
            base(&bundle.entity_type, &bundle.name),
            saved.name
        ),
    )
    .await
}

async fn reset(
    ctx: AppContext,
    principal: Principal,
    (kind, name, document): (String, String, String),
    which: Kind,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let bundle = load_bundle(&ctx, &principal, &kind, &name).await?;
    let document = parse_name(&document)?;
    display::reset_document(&ctx, &principal.actor(), which, &bundle, document.as_str()).await?;
    let what = match which {
        Kind::Presentation => "presentation",
        Kind::EntryForm => "entry form",
    };
    done(
        &inertia,
        &session,
        format!("Reset the {what} \u{201c}{document}\u{201d}."),
        &format!("{}/display", base(&bundle.entity_type, &bundle.name)),
    )
    .await
}

/// Reset a built-in presentation to its default, or delete a custom one.
pub async fn reset_presentation(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(path): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    reset(ctx, principal, path, Kind::Presentation, inertia, session).await
}

/// Reset the default entry form, or delete a custom one.
pub async fn reset_entry_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(path): Path<(String, String, String)>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    reset(ctx, principal, path, Kind::EntryForm, inertia, session).await
}

#[cfg(test)]
mod tests {
    use corlith_display::LabelPlacement;

    use super::*;

    #[test]
    fn inputs_refuse_unknown_keys() {
        assert!(
            serde_json::from_value::<PresentationInput>(json!({ "label": "x", "template": "<b>" }))
                .is_err()
        );
        let parsed: PresentationInput = serde_json::from_value(json!({
            "label": "Card",
            "components": [{ "field": "body", "presenter": "formatted", "label": "none" }]
        }))
        .expect("parses");
        assert_eq!(parsed.components[0].label, LabelPlacement::None);
        assert!(document_name("Bad Name").is_err());
        assert!(document_name("card").is_ok());
    }
}
