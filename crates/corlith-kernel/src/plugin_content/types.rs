//! The content types a package's manifest brings (`[[content_types]]`).
//!
//! They are made when the package is enabled, or a version that adds one is approved, through
//! the authority gate and as whoever enabled it, who needs the permissions to change the
//! structure by hand. A type of that name the site has already is left exactly as it is; one
//! this package made gains the fields a new version adds and loses or changes nothing. When
//! the package goes, its types and their items stay as the site's own: a person deletes them,
//! like any other type.

use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_display::Presentation;
use corlith_entity::{Cardinality, FORMATTED_TEXT, FieldDefinition, Subtype};
use corlith_plugin::content::{ContentField, ContentType, FieldKind};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::governance::{Actor, GovernanceLock, STRUCTURE_ADMINISTER};
use crate::paths::PATHS_ADMINISTER;

pub(crate) const TYPES: &str = "plugin_content_types";

/// Which types each package made.
pub(crate) const TABLE: Table = Table::new(TYPES)
    .columns(&[
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("name", Type::Text { max: Some(64) }),
    ])
    .primary_key(&["plugin", "name"]);

fn content() -> Result<Identifier> {
    Identifier::new(crate::CONTENT)
}

fn field(declared: &ContentField) -> Result<FieldDefinition> {
    let field_type = match declared.kind {
        FieldKind::Text => "text",
        FieldKind::LongText => "long_text",
        FieldKind::FormattedText => FORMATTED_TEXT,
        FieldKind::Integer => "integer",
        FieldKind::Decimal => "decimal",
        FieldKind::Boolean => "boolean",
        FieldKind::Datetime => "datetime",
        FieldKind::Email => "email",
        FieldKind::Url => "url",
        FieldKind::List => "list",
        FieldKind::EntityReference => "entity_reference",
        FieldKind::File => "file",
    };
    let settings = match (declared.kind, &declared.target) {
        (FieldKind::List, _) => json!({ "allowed_values": declared.options }),
        // Deleting what an item refers to is not held up by a package's field.
        (FieldKind::EntityReference, Some(target)) if !declared.required => {
            json!({ "target_type": target, "on_delete": "set_null" })
        }
        (FieldKind::EntityReference, Some(target)) => json!({ "target_type": target }),
        _ => Value::Null,
    };
    let mut field = FieldDefinition::new(
        Identifier::new(declared.name.as_str())?,
        declared.label.as_str(),
        Identifier::new(field_type)?,
    )
    .required(declared.required)
    .per_language(declared.per_language)
    .description(declared.description.as_str())
    .settings(settings);
    if declared.many {
        field = field.cardinality(Cardinality::Unlimited);
    }
    Ok(field)
}

fn subtype(declared: &ContentType) -> Result<Subtype> {
    let name = Identifier::new(declared.name.as_str())?;
    let mut subtype = Subtype::new(content()?, name, declared.label.as_str());
    subtype.description = declared.description.clone();
    subtype.fields = declared.fields.iter().map(field).collect::<Result<_>>()?;
    Ok(subtype)
}

async fn declared(
    ctx: &AppContext,
    plugin: &Identifier,
    candidate: bool,
) -> Result<Vec<ContentType>> {
    let manager = ctx.plugins.manager();
    if candidate {
        return match manager.candidate_manifest(plugin).await {
            Ok(manifest) => Ok(manifest.content_types),
            Err(Error::NotFound(_) | Error::Conflict(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        };
    }
    let installed = manager.list().await?;
    let found = installed.into_iter().find(|found| found.id == *plugin);
    Ok(found.map_or_else(Vec::new, |found| found.manifest.content_types))
}

/// What the site would make of `kinds`: those it has none of.
async fn missing(ctx: &AppContext, kinds: Vec<ContentType>) -> Result<Vec<ContentType>> {
    let mut missing = Vec::new();
    for kind in kinds {
        let name = Identifier::new(kind.name.as_str())?;
        match ctx.subtypes.get(&content()?, &name).await {
            Ok(_) => {}
            Err(Error::NotFound(_)) => missing.push(kind),
            Err(error) => return Err(error),
        }
    }
    Ok(missing)
}

/// Refuse, before `plugin` (or the version waiting for approval) is let run, an actor who may
/// not make its types, and types this site cannot have.
pub(crate) async fn check(
    ctx: &AppContext,
    lock: &GovernanceLock,
    actor: &Actor,
    plugin: &Identifier,
    candidate: bool,
) -> Result<()> {
    let kinds = missing(ctx, declared(ctx, plugin, candidate).await?).await?;
    if kinds.is_empty() {
        return Ok(());
    }
    Box::pin(lock.require(actor, STRUCTURE_ADMINISTER)).await?;
    for kind in &kinds {
        subtype(kind)?;
        for field in &kind.fields {
            let Some(target) = &field.target else {
                continue;
            };
            if corlith_core::is_closed_entity_type(target) || ctx.entity_types.get(target).is_none()
            {
                return Err(Error::plugin(format!(
                    "the content type `{}` refers to `{target}`, which this site does not have",
                    kind.name
                )));
            }
        }
        if let Some(address) = &kind.address {
            Box::pin(lock.require(actor, PATHS_ADMINISTER)).await?;
            corlith_paths::Pattern::parse(address)
                .map_err(|error| Error::invalid("address", error.message()))?;
        }
    }
    Ok(())
}

async fn made_by(ctx: &AppContext, plugin: &Identifier, name: &str) -> Result<bool> {
    let row: Option<(String,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("name")
                .from(TYPES)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("name").eq(name))
                .to_owned(),
        )
        .await?;
    Ok(row.is_some())
}

/// Make the types of the running `plugin` that are missing, as `actor`, whom [`check`] let
/// pass. Doing it again changes nothing.
pub(crate) async fn make(ctx: &AppContext, actor: &Actor, plugin: &Identifier) -> Result<()> {
    for kind in declared(ctx, plugin, false).await? {
        let wanted = subtype(&kind)?;
        match ctx.subtypes.get(&wanted.entity_type, &wanted.name).await {
            Err(Error::NotFound(_)) => create(ctx, actor, plugin, &kind, wanted).await?,
            Err(error) => return Err(error),
            Ok(mut held) if made_by(ctx, plugin, &kind.name).await? => {
                let known = held.fields.len();
                for field in wanted.fields {
                    if held.field(field.name.as_str()).is_none() {
                        held.fields.push(field);
                    }
                }
                if held.fields.len() > known {
                    ctx.entity_access.update_subtype(actor, held).await?;
                }
            }
            Ok(_) => {
                tracing::info!(%plugin, name = %kind.name, "the site has this content type; the package's is not made");
            }
        }
    }
    Ok(())
}

async fn create(
    ctx: &AppContext,
    actor: &Actor,
    plugin: &Identifier,
    kind: &ContentType,
    wanted: Subtype,
) -> Result<()> {
    let made = ctx.entity_access.create_subtype(actor, wanted).await?;
    ctx.db
        .execute(
            &Query::insert()
                .into_table(TYPES)
                .columns(["plugin", "name"])
                .values([plugin.as_str().into(), kind.name.as_str().into()])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    for (name, shown) in [
        (corlith_display::FULL, &kind.full),
        (corlith_display::SUMMARY, &kind.summary),
    ] {
        if !shown.is_empty() {
            let presentation = presentation(ctx, &made, name, shown).await?;
            crate::display::save_presentation(ctx, actor, presentation).await?;
        }
    }
    if let Some(address) = &kind.address {
        let (entity_type, name) = (made.entity_type.as_str(), made.name.as_str());
        crate::paths::save_pattern(ctx, actor, entity_type, name, address, "", "").await?;
    }
    Ok(())
}

/// The built-in presentation with only `shown`, in that order.
async fn presentation(
    ctx: &AppContext,
    subtype: &Subtype,
    name: &str,
    shown: &[String],
) -> Result<Presentation> {
    let mut presentation = ctx.display.presentation(subtype, name).await?;
    let components = presentation.effective(subtype, ctx.display.registry());
    let place = |field: &Identifier| shown.iter().position(|name| field.as_str() == name);
    presentation.hidden = subtype
        .fields
        .iter()
        .map(|field| field.name.clone())
        .filter(|field| place(field).is_none())
        .collect();
    presentation.components = components
        .into_iter()
        .filter(|component| place(&component.field).is_some())
        .collect();
    presentation
        .components
        .sort_by_key(|component| place(&component.field));
    Ok(presentation)
}
