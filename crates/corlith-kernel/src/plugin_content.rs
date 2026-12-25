//! Content as interface 0.3 gives it to packages (`corlith:plugin/content`), and the content
//! types their manifests bring (`[[content_types]]`).
//!
//! [`ContentService`] says what the broker has checked before a call arrives. What is decided
//! here:
//!
//! * **In whose name** ([`Acting`]). A package's own calls are decided by its grant
//!   ([`package`]). With `as_visitor` the *person* decides ([`person`]): the account is resolved
//!   anew for each call, and every read and write goes the way the web API's and the content
//!   form's go — entity access, the entry form's offer, field access, formats, files, stages.
//!   The broker has checked the package's grant on the type before, so what happens is the
//!   narrower of the two. Nothing here keeps the person: there is no handle to pass on, and a
//!   hook, a job or a schedule has none to begin with.
//! * **Who wrote it**: a person's revision has them as its author and names the package
//!   ([`crate::revisions::through`]).
//! * **Which rows** ([`query`]), the package's own lists ([`order`]), dates ([`dates`]), links to
//!   an item's latest version ([`preview`]) and declared content types ([`types`]).
//!
//! `page-snapshot` is not offered: it answers `unavailable`.

pub mod dates;
pub(crate) mod order;
pub(crate) mod package;
pub(crate) mod person;
pub mod preview;
pub(crate) mod query;
pub mod types;

use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_db::schema::{Column, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, FORMATTED_TEXT, Subtype};
use corlith_plugin::content::{
    FormattedValue, ItemPage, ItemQuery, ItemRef, ItemSave, Order, PreviewLink, SiteInfo,
    Translation,
};
use corlith_plugin::services::{MediaItem, NewMedia, ServiceError};
use corlith_plugin::{Acting, AskedItem, ContentService, RequestScope, ServiceResult};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::host::Site;
use crate::paths::{AliasFound, alias_for_visit};
use crate::plugin_services::PLUGIN_SERVICES_MODULE;

pub(crate) const CHOICES: &str = "plugin_content_choices";

/// What an administrator chose for a package's content: the format of the text it writes.
const CHOICES_TABLE: Table = Table::new(CHOICES)
    .columns(&[
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("text_format", Type::Text { max: Some(64) }),
    ])
    .primary_key(&["plugin"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0010_content",
    &[
        Step::CreateTable(CHOICES_TABLE),
        Step::CreateTable(types::TABLE),
        Step::CreateTable(order::TABLE),
        Step::CreateTable(dates::TABLE),
        Step::CreateTable(preview::TABLE),
        Step::CreateIndex(preview::BY_PLUGIN),
    ],
);

/// The service behind `corlith:plugin/content`.
pub(crate) fn service(site: Site) -> Arc<dyn ContentService> {
    Arc::new(Content { site })
}

struct Content {
    site: Site,
}

/// An id that names nothing is one that is not there.
fn item_id(id: &str) -> Option<Uuid> {
    Uuid::parse_str(id).ok()
}

pub(crate) fn no_item() -> ServiceError {
    ServiceError::not_found("no such item")
}

fn open(entity_type: &Identifier) -> ServiceResult<()> {
    if corlith_core::is_closed_entity_type(entity_type.as_str()) {
        return Err(ServiceError::denied(format!(
            "`{entity_type}` entities are not available to plugins"
        )));
    }
    Ok(())
}

pub(crate) fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(Error::internal)
}

/// Item `id` of `entity_type` as stored, or `None`.
pub(crate) async fn stored(
    ctx: &AppContext,
    entity_type: &Identifier,
    id: &str,
) -> Result<Option<Entity>> {
    let Some(id) = item_id(id) else {
        return Ok(None);
    };
    match ctx.entities.get_raw(id).await {
        Ok(entity) if entity.entity_type == *entity_type => Ok(Some(entity)),
        Ok(_) | Err(Error::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) type Texts = std::collections::BTreeMap<String, Vec<FormattedValue>>;

/// The texts of a call by field: one, or a list of them.
pub(crate) fn texts_of(
    single: std::collections::BTreeMap<String, FormattedValue>,
    mut lists: Texts,
) -> Texts {
    lists.extend(single.into_iter().map(|(name, text)| (name, vec![text])));
    lists
}

/// What a call writes into the fields of an item of `subtype`, by the kind of each field: a
/// formatted text or a composition is refused among the plain values, wherever its format is
/// hidden, and so is anything else under `texts` and `compositions`. `format` gives the format
/// of each text.
pub(crate) fn written_fields(
    subtype: &Subtype,
    fields: std::collections::BTreeMap<String, Value>,
    texts: Texts,
    compositions: std::collections::BTreeMap<String, Value>,
    format: impl Fn(&str, Option<&str>) -> ServiceResult<String>,
) -> ServiceResult<Map<String, Value>> {
    let kind = |name: &str| subtype.field(name).map(|field| field.field_type.as_str());
    let mut out = Map::new();
    for (name, value) in fields {
        match kind(&name) {
            Some(FORMATTED_TEXT) if value != Value::Null => {
                return Err(ServiceError::invalid(format!(
                    "formatted text of `{name}` goes into `texts`"
                )));
            }
            Some(corlith_composition::COMPOSITION) if value != Value::Null => {
                return Err(ServiceError::invalid(format!(
                    "`{name}` is a composition, which a person writes"
                )));
            }
            _ => out.insert(name, value),
        };
    }
    for (name, texts) in texts {
        let Some(field) = subtype
            .field(&name)
            .filter(|field| field.field_type.as_str() == FORMATTED_TEXT)
        else {
            return Err(ServiceError::invalid(format!(
                "`{name}` is no field of formatted text"
            )));
        };
        let mut values = Vec::with_capacity(texts.len());
        for text in texts {
            let format = format(&name, text.format.as_deref())?;
            values.push(serde_json::json!({ "value": text.text, "format": format }));
        }
        let value = if field.cardinality.is_multiple() {
            Value::Array(values)
        } else {
            match (values.pop(), values.is_empty()) {
                (Some(value), true) => value,
                _ => {
                    return Err(ServiceError::invalid(format!("`{name}` holds one text")));
                }
            }
        };
        out.insert(name, value);
    }
    for (name, value) in compositions {
        if kind(&name) != Some(corlith_composition::COMPOSITION) {
            return Err(ServiceError::invalid(format!("`{name}` is no composition")));
        }
        out.insert(name, value);
    }
    Ok(out)
}

/// The format of `plugin`'s own text: the one an administrator chose for it, else `basic` as
/// long as that keeps nothing beyond basic HTML.
pub(crate) async fn format_of(ctx: &AppContext, plugin: &Identifier) -> ServiceResult<String> {
    let chosen: Option<(String,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("text_format")
                .from(CHOICES)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    if let Some((name,)) = chosen {
        return match ctx.text.format(&name).await {
            Ok(_) => Ok(name),
            Err(Error::NotFound(_)) => Err(ServiceError::unavailable(
                "the text format chosen for the package is gone",
            )),
            Err(error) => Err(error.into()),
        };
    }
    match ctx.text.format(DEFAULT_FORMAT).await {
        Ok(format) if format.format().policy.within_basic() => Ok(DEFAULT_FORMAT.to_owned()),
        Ok(_) | Err(Error::NotFound(_)) => Err(ServiceError::unavailable(
            "no text format is chosen for the package",
        )),
        Err(error) => Err(error.into()),
    }
}

/// What a package writes in as long as nobody chose.
const DEFAULT_FORMAT: &str = "basic";

/// The format an administrator chose for `plugin`, if one did.
pub async fn chosen_format(ctx: &AppContext, plugin: &Identifier) -> Result<Option<String>> {
    let chosen: Option<(String,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("text_format")
                .from(CHOICES)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    Ok(chosen.map(|(name,)| name))
}

/// Store the choice; [`crate::governance::plugins::save_text_format`] decides who may.
pub(crate) async fn store_format(db: &Db, plugin: &Identifier, format: Option<&str>) -> Result<()> {
    match format {
        Some(format) => {
            db.execute(
                &Query::insert()
                    .into_table(CHOICES)
                    .columns(["plugin", "text_format"])
                    .values([plugin.as_str().into(), format.into()])
                    .map_err(Error::internal)?
                    .on_conflict(corlith_db::upsert(&["plugin"], &["text_format"]))
                    .to_owned(),
            )
            .await?;
        }
        None => {
            delete_of(db, CHOICES, plugin).await?;
        }
    }
    Ok(())
}

async fn delete_of(db: &Db, table: &'static str, plugin: &Identifier) -> Result<u64> {
    db.execute(
        &Query::delete()
            .from_table(table)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .to_owned(),
    )
    .await
}

/// Forget what is kept for `plugin`: its lists, links, dates still to come and choices. The
/// content types it brought and their items stay, as the site's own.
pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    let mut gone = 0;
    for table in [
        CHOICES,
        types::TYPES,
        order::POSITIONS,
        dates::DATES,
        preview::PREVIEWS,
    ] {
        gone += delete_of(db, table, plugin).await?;
    }
    Ok(gone)
}

#[async_trait]
impl ContentService for Content {
    async fn site_info(&self, _plugin: &Identifier) -> ServiceResult<SiteInfo> {
        let ctx = self.site.context()?;
        let settings = ctx.languages.settings().await?;
        let others = settings
            .languages
            .iter()
            .filter(|language| language.enabled && language.code != settings.default)
            .map(|language| language.code.clone());
        let mut languages = vec![settings.default.clone()];
        languages.extend(others);
        Ok(SiteInfo {
            name: ctx.site_shown().await?.name,
            address: ctx.paths.origin().trim_end_matches('/').to_owned(),
            languages,
            time_zone: crate::editorial::settings(&ctx).await?.time_zone,
            date_format: String::new(),
            currency: None,
        })
    }

    async fn get(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<Option<Value>> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        match acting {
            Acting::Package => package::get(&ctx, entity_type, id).await,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                let person = person::Person::of(&ctx, plugin, acting, false).await?;
                person.get(entity_type, id).await
            }
        }
    }

    async fn locate(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        path: &str,
    ) -> ServiceResult<Option<String>> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        let Some(path) = corlith_paths::canonical::canonicalise(path) else {
            return Ok(None);
        };
        // The address inside the site (`/content/<id>`), then an alias: of the site's own
        // language first.
        let internal = ctx.paths.routed().iter().find_map(|routed| {
            let nil = Uuid::nil();
            let internal = routed.internal_path(nil);
            let base = internal.strip_suffix(&nil.to_string())?;
            Uuid::parse_str(path.strip_prefix(base)?).ok()
        });
        let id = match internal {
            Some(id) => id,
            None => {
                let own = ctx.languages.settings().await?.default;
                let hit = match acting {
                    Acting::Package => match ctx.paths.alias_in_slot(&path, &own).await? {
                        Some(hit) => Some(hit),
                        None => ctx.paths.alias_at(&path).await?,
                    },
                    // As the site's pages: the address of a version they may not see is unknown.
                    Acting::Person { .. } | Acting::Visitor { .. } => {
                        let person = person::Person::of(&ctx, plugin, acting, false).await?;
                        match alias_for_visit(&ctx, &person.principal, &path, &own).await? {
                            AliasFound::Item(hit) => Some(hit),
                            AliasFound::Hidden | AliasFound::Nothing => None,
                        }
                    }
                };
                match hit {
                    Some(hit) => hit.entity_id,
                    None => return Ok(None),
                }
            }
        };
        let found = stored(&ctx, entity_type, &id.to_string()).await?;
        Ok(found.map(|item| item.item_id().to_string()))
    }

    async fn query(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        query: ItemQuery,
    ) -> ServiceResult<ItemPage> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        let person = match acting {
            Acting::Package => None,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                Some(person::Person::of(&ctx, plugin, acting, false).await?)
            }
        };
        query::run(&ctx, plugin, person.as_ref(), entity_type, query).await
    }

    async fn save(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        item: ItemSave,
    ) -> ServiceResult<Value> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        match acting {
            Acting::Package => package::save(&ctx, plugin, entity_type, item).await,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                let person = person::Person::of(&ctx, plugin, acting, true).await?;
                person.save(entity_type, item).await
            }
        }
    }

    async fn delete(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<()> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        match acting {
            Acting::Package => package::delete(&ctx, plugin, entity_type, id).await,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                let person = person::Person::of(&ctx, plugin, acting, true).await?;
                person.delete(entity_type, id).await
            }
        }
    }

    async fn translate(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        id: &str,
        translation: Translation,
    ) -> ServiceResult<Value> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        match acting {
            Acting::Package => package::translate(&ctx, plugin, entity_type, id, translation).await,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                let person = person::Person::of(&ctx, plugin, acting, true).await?;
                person.translate(entity_type, id, translation).await
            }
        }
    }

    async fn set_order(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        entity_type: &Identifier,
        order: Order,
    ) -> ServiceResult<()> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        let person = match acting {
            Acting::Package => None,
            Acting::Person { .. } | Acting::Visitor { .. } => {
                Some(person::Person::of(&ctx, plugin, acting, true).await?)
            }
        };
        order::set(&ctx, plugin, person.as_ref(), entity_type, order).await
    }

    async fn preview_link(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
        until: &str,
    ) -> ServiceResult<PreviewLink> {
        let ctx = self.site.context()?;
        open(entity_type)?;
        preview::make(&ctx, plugin, entity_type, id, until).await
    }

    async fn withdraw_preview(&self, plugin: &Identifier, link: &str) -> ServiceResult<bool> {
        preview::withdraw(&self.site.context()?, plugin, link).await
    }

    async fn can_view(
        &self,
        _plugin: &Identifier,
        scope: &RequestScope,
        items: Vec<ItemRef>,
    ) -> ServiceResult<Vec<bool>> {
        let ctx = self.site.context()?;
        // An account that is blocked or gone is answered as a visitor who is not signed in.
        let account = scope.account.as_deref().and_then(item_id);
        let visitor = ctx.access.principal_for(account).await?;
        let mut answers = Vec::with_capacity(items.len());
        for item in items {
            answers.push(sees(&ctx, &visitor, &item).await?);
        }
        Ok(answers)
    }

    async fn account_sees(
        &self,
        plugin: &Identifier,
        account: &str,
        items: Vec<AskedItem>,
        latest: bool,
    ) -> ServiceResult<Vec<bool>> {
        let ctx = self.site.context()?;
        let named = item_id(account);
        let acting = Acting::Visitor {
            account: Some(account.to_owned()),
        };
        let mut person = person::Person::of(&ctx, plugin, &acting, false).await?;
        // Blocked or gone: nobody, not an anonymous visitor.
        if named.is_none() || person.principal.user_id() != named {
            return Ok(vec![false; items.len()]);
        }
        // What a package reads with `content:visible` in a job is what anyone may see: it is told of
        // nothing else, not even that it is there (review 51, BB13).
        let anyone = Acting::Visitor { account: None };
        let mut anyone = person::Person::of(&ctx, plugin, &anyone, false).await?;
        anyone.published = true;
        let mut answers = Vec::with_capacity(items.len());
        for AskedItem { item, published } in items {
            person.published = published;
            let readable = !published || anyone.sees_named(&item, false).await?;
            answers.push(readable && person.sees_named(&item, latest).await?);
        }
        Ok(answers)
    }

    async fn save_media(
        &self,
        plugin: &Identifier,
        acting: &Acting,
        file: NewMedia,
        bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        let ctx = self.site.context()?;
        let person = person::Person::of(&ctx, plugin, acting, true).await?;
        person.save_media(file, bytes).await
    }
}

async fn sees(ctx: &AppContext, visitor: &corlith_auth::Principal, item: &ItemRef) -> Result<bool> {
    let Ok(entity_type) = Identifier::new(item.entity_type.as_str()) else {
        return Ok(false);
    };
    if corlith_core::is_closed_entity_type(entity_type.as_str()) {
        return Ok(false);
    }
    match stored(ctx, &entity_type, &item.id).await? {
        Some(entity) => {
            ctx.entity_access
                .allows(visitor, Operation::View, &Target::entity(&entity))
                .await
        }
        None => Ok(false),
    }
}
