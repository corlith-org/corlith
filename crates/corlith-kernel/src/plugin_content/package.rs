//! A package's content calls in its own name: its grant on the type is its access.
//!
//! What the site decides for everyone still holds: the save guard and the stages (a change of
//! a live item of a staged type waits for review), the languages, and the format of a package's
//! text, which is the one an administrator chose for it.

use std::collections::BTreeMap;

use corlith_core::{Error, Identifier};
use corlith_entity::{Entity, EntityData, NewEntity, RevisionMeta, Subtype};
use corlith_plugin::ServiceResult;
use corlith_plugin::content::{ItemSave, Translation};
use corlith_plugin::services::ServiceError;
use serde_json::{Map, Value};

use super::person::{known_language, no_stages, published_already};
use super::{Texts, dates, format_of, item_id, json, no_item, stored, texts_of, written_fields};
use crate::context::AppContext;
use crate::governance::Actor;
use crate::language::translation;

fn meta(plugin: &Identifier) -> RevisionMeta {
    RevisionMeta::new(None, format!("Saved by plugin {plugin}"))
        .by(Actor::plugin(plugin.clone()).attribution())
}

pub(crate) async fn get(
    ctx: &AppContext,
    entity_type: &Identifier,
    id: &str,
) -> ServiceResult<Option<Value>> {
    match stored(ctx, entity_type, id).await? {
        Some(raw) => match ctx.entities.get(raw.id).await {
            Ok(entity) => Ok(Some(json(entity)?)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error.into()),
        },
        None => Ok(None),
    }
}

/// `given` in the package's own format, checked against the fields of `subtype`.
async fn fields_of(
    ctx: &AppContext,
    plugin: &Identifier,
    subtype: &Subtype,
    fields: BTreeMap<String, Value>,
    texts: Texts,
) -> ServiceResult<(Map<String, Value>, Option<String>)> {
    let format = if texts.is_empty() {
        None
    } else {
        Some(format_of(ctx, plugin).await?)
    };
    let given = written_fields(subtype, fields, texts, BTreeMap::new(), |_, _| {
        format
            .clone()
            .ok_or_else(|| ServiceError::unavailable("no text format"))
    })?;
    corlith_api::input::known_fields(subtype, &given)?;
    crate::items::capped(&given)?;
    Ok((given, format))
}

/// Run `save` as the package: its text held to `format`, what it displaces recorded as its.
async fn writing<F: Future>(plugin: &Identifier, format: Option<&str>, save: F) -> F::Output {
    let held = Box::pin(crate::text::as_package(format, save));
    crate::paths::as_plugin(plugin, held).await
}

pub(crate) async fn save(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    item: ItemSave,
) -> ServiceResult<Value> {
    let planned = dates::Planned::of(ctx, &item).await?;
    let saved = match item.id.clone() {
        None => create(ctx, plugin, entity_type, item, &planned).await?,
        Some(id) => change(ctx, plugin, entity_type, &id, item, &planned).await?,
    };
    if let Some(created) = planned.created {
        dates::set_created(ctx, &saved, created).await?;
    }
    for (action, at) in planned.schedules() {
        dates::schedule(ctx, plugin, &saved, action, at).await?;
    }
    match get(ctx, entity_type, &saved.id.to_string()).await? {
        Some(item) => Ok(item),
        None => Ok(json(saved)?),
    }
}

/// A package holds no move of a stage set: it may name only the stage a version is in anyway.
fn stands_in(now: Option<&str>, asked: Option<&String>) -> ServiceResult<()> {
    match asked {
        Some(asked) if Some(asked.as_str()) != now => Err(ServiceError::denied(
            "a person moves an item to another stage",
        )),
        _ => Ok(()),
    }
}

async fn create(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    item: ItemSave,
    planned: &dates::Planned,
) -> ServiceResult<Entity> {
    let name = Identifier::new(item.subtype.as_deref().unwrap_or_default())
        .map_err(|_| ServiceError::invalid("the subtype is not a name"))?;
    let subtype = ctx.subtypes.get(entity_type, &name).await?;
    let set = ctx.entity_access.staged_type(entity_type, &name).await?;
    if set.is_none() && item.stage.is_some() {
        return Err(no_stages());
    }
    let start = set.as_ref().map(|set| set.start.as_str());
    stands_in(start, item.stage.as_ref())?;
    if set.is_some() && planned.schedules().next().is_some() {
        return Err(dates::staged());
    }
    let language = match &item.language {
        Some(code) => known_language(ctx, code).await?,
        None => ctx.languages.settings().await?.default,
    };
    let texts = texts_of(item.texts, item.text_lists);
    let (fields, format) = fields_of(ctx, plugin, &subtype, item.fields, texts).await?;
    let data = EntityData {
        title: item.title.unwrap_or_default(),
        status: item.status.unwrap_or(false),
        owner_id: None,
        language,
        fields: corlith_api::input::merge(&Map::new(), fields),
    };
    let new = NewEntity::new(entity_type.clone(), name, data);
    let create = ctx.entities.create(new, meta(plugin));
    Ok(writing(plugin, format.as_deref(), create).await?)
}

async fn change(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    id: &str,
    item: ItemSave,
    planned: &dates::Planned,
) -> ServiceResult<Entity> {
    let raw = stored(ctx, entity_type, id).await?.ok_or_else(no_item)?;
    if raw.is_translation() {
        // `translations:publish` is asked for there.
        return Err(ServiceError::invalid("a translation is written as one"));
    }
    let set = ctx.entity_access.stage_set_of(&raw).await?;
    let base = ctx.entities.latest(&raw).await?;
    if let Some(revision) = &item.revision
        && item_id(revision) != Some(base.revision_id)
    {
        return Err(crate::items::stale_revision().into());
    }
    match &set {
        None if item.stage.is_some() => return Err(no_stages()),
        None => {}
        Some(set) => {
            let now = match &raw.pending {
                Some(pending) => set.pending_stage(&pending.stage),
                None => set.effective(raw.stage.as_deref(), raw.status),
            };
            stands_in(now.map(|stage| stage.name.as_str()), item.stage.as_ref())?;
            if item.status.is_some_and(|status| status != raw.status) {
                return Err(Error::invalid("status", crate::stages::needs_a_move()).into());
            }
            if planned.schedules().next().is_some() {
                return Err(dates::staged());
            }
        }
    }
    if item.title.is_none()
        && item.status.is_none()
        && item.language.is_none()
        && item.fields.is_empty()
        && item.texts.is_empty()
        && item.text_lists.is_empty()
    {
        return Ok(raw);
    }
    let subtype = ctx.subtypes.get(&raw.entity_type, &raw.subtype).await?;
    let texts = texts_of(item.texts, item.text_lists);
    let (given, format) = fields_of(ctx, plugin, &subtype, item.fields, texts).await?;
    let mut data = base.data();
    data.fields = corlith_api::input::merge(&base.fields, given);
    data.status = item.status.unwrap_or(raw.status);
    if let Some(title) = item.title {
        data.title = title;
    }
    if let Some(code) = &item.language {
        data.language = known_language(ctx, code).await?;
    }
    let saved = replace(ctx, plugin, &raw, &base, data, format.as_deref()).await?;
    dates::rebase(&ctx.db, plugin, raw.id, raw.revision_id, saved.revision_id).await?;
    Ok(saved)
}

/// `data` in place of `base`, the latest version of `raw`: as a pending version when the item
/// is live and its type has stages.
async fn replace(
    ctx: &AppContext,
    plugin: &Identifier,
    raw: &Entity,
    base: &Entity,
    data: EntityData,
    format: Option<&str>,
) -> ServiceResult<Entity> {
    let save = async {
        let access = &ctx.entity_access;
        let held = access
            .save_unattended(raw, base.revision_id, data.clone(), meta(plugin))
            .await?;
        match held {
            Some(pending) => Ok(pending),
            None => {
                ctx.entities
                    .update(raw.id, base.revision_id, data, meta(plugin))
                    .await
            }
        }
    };
    Ok(writing(plugin, format, save).await?)
}

/// As `entity-delete`: every item it removes is of a type the package may write.
pub(crate) async fn delete(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    id: &str,
) -> ServiceResult<()> {
    let raw = stored(ctx, entity_type, id).await?.ok_or_else(no_item)?;
    let context = crate::access::plugin_context(plugin);
    let delete = ctx.entities.delete_with_context(raw.id, context);
    let delete = crate::paths::as_plugin(plugin, delete);
    crate::revisions::recording(&Actor::plugin(plugin.clone()), delete).await?;
    Ok(())
}

pub(crate) async fn translate(
    ctx: &AppContext,
    plugin: &Identifier,
    entity_type: &Identifier,
    id: &str,
    wanted: Translation,
) -> ServiceResult<Value> {
    let original = stored(ctx, entity_type, id)
        .await?
        .filter(|raw| !raw.is_translation())
        .ok_or_else(no_item)?;
    let code = known_language(ctx, &wanted.language).await?;
    let settings = ctx.languages.settings().await?;
    let written_in = translation::original_language(&original, &settings);
    if code == written_in {
        return Err(ServiceError::invalid(
            "the item is written in that language",
        ));
    }
    let subtype = ctx
        .subtypes
        .get(&original.entity_type, &original.subtype)
        .await?;
    let texts = texts_of(wanted.texts, wanted.text_lists);
    let (given, format) = fields_of(ctx, plugin, &subtype, wanted.fields, texts).await?;
    let set = ctx.entity_access.stage_set_of(&original).await?;
    if set.is_some() && wanted.publish {
        return Err(Error::invalid("publish", crate::stages::needs_a_move()).into());
    }
    let saved = match translation::translation_in(ctx, &original, &code).await? {
        None => {
            let data = EntityData {
                title: wanted.title,
                status: wanted.publish,
                owner_id: original.owner_id,
                language: code,
                fields: corlith_api::input::merge(&Map::new(), given),
            };
            let new = NewEntity::new(original.entity_type.clone(), original.subtype.clone(), data)
                .translating(original.id);
            let create = ctx.entities.create(new, meta(plugin));
            writing(plugin, format.as_deref(), create).await?
        }
        Some(raw) => {
            if raw.status && !wanted.publish && set.is_none() {
                return Err(published_already());
            }
            let base = ctx.entities.latest(&raw).await?;
            let mut data = base.data();
            data.title = wanted.title;
            data.status = if set.is_some() {
                raw.status
            } else {
                wanted.publish
            };
            data.fields = corlith_api::input::merge(&base.fields, given);
            replace(ctx, plugin, &raw, &base, data, format.as_deref()).await?
        }
    };
    translation::record(&ctx.db, &saved, &written_in, original.revision_id, false).await?;
    Ok(json(saved)?)
}
