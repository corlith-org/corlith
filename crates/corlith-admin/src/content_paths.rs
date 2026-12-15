//! What the content form adds for aliases, page metadata and menus (docs/PAGES.md, "Paths,
//! menus and page metadata"): the props of `Admin/Content/Form`, and the checks and writes of
//! its `path`, `meta` and `menu` keys around the item's own save.

use corlith_core::{MachineName, Result};
use corlith_entity::Entity;
use corlith_kernel::paths::{self, FormPaths, MENUS_ADMINISTER};
use corlith_kernel::{AppContext, CONTENT, Input, Principal};
use corlith_paths::NO_LANGUAGE;
use serde_json::{Value, json};
use uuid::Uuid;

/// The props `path`, `meta`, `menus` and `menu_link` of the form for an item of
/// `entity_type` and `bundle` (`id` when editing). Other entity types get `null`s.
pub async fn props(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    bundle: &str,
    id: Option<Uuid>,
) -> Result<Vec<(&'static str, Value)>> {
    if entity_type != CONTENT {
        return Ok(["path", "meta", "menus", "menu_link"]
            .into_iter()
            .map(|key| (key, Value::Null))
            .collect());
    }
    // A translation's alias is its item's in the translation's language.
    let stored = match id {
        Some(id) => Some(ctx.entities.get_raw(id).await?),
        None => None,
    };
    let alias = match &stored {
        Some(entity) if entity.is_translation() => {
            ctx.paths
                .store()
                .alias_of(CONTENT, entity.item_id(), &entity.langcode)
                .await?
        }
        Some(entity) => {
            ctx.paths
                .store()
                .alias_of(CONTENT, entity.id, NO_LANGUAGE)
                .await?
        }
        None => None,
    };
    // Page metadata and menu places belong to the item: a translation's form has only its alias.
    if stored.as_ref().is_some_and(Entity::is_translation) {
        return Ok(translation_props(alias.as_ref()));
    }
    let pattern = ctx
        .paths
        .patterns(CONTENT, bundle)
        .await?
        .map(|patterns| patterns.alias.as_str().to_owned())
        .unwrap_or_default();
    let meta = match id {
        Some(id) => ctx.paths.item_meta(id).await?,
        None => corlith_paths::ItemMeta::default(),
    };
    let (menus, menu_link) = if principal.can(MENUS_ADMINISTER) {
        let menus: Vec<Value> = ctx
            .paths
            .menus()
            .await?
            .iter()
            .map(|menu| {
                json!({
                    "name": menu.name,
                    "label": menu.label,
                    "links": menu
                        .flatten()
                        .into_iter()
                        .map(|(depth, _, link)| json!({
                            "id": link.id,
                            "title": link.title,
                            "depth": depth,
                        }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        let link = match id {
            Some(id) => paths::item_link(ctx, id).await?,
            None => None,
        };
        (json!(menus), json!(link))
    } else {
        (Value::Null, Value::Null)
    };
    Ok(vec![
        (
            "path",
            json!({
                "alias": alias.as_ref().map(|alias| alias.path.clone()).unwrap_or_default(),
                "manual": alias.as_ref().is_some_and(|alias| alias.manual),
                "pattern": pattern,
            }),
        ),
        ("meta", json!(meta)),
        ("menus", menus),
        ("menu_link", menu_link),
    ])
}

/// The props of a translation's form: its alias (`alias`: the one it has) only.
pub fn translation_props(alias: Option<&corlith_paths::Alias>) -> Vec<(&'static str, Value)> {
    vec![
        (
            "path",
            json!({
                "alias": alias.map(|alias| alias.path.clone()).unwrap_or_default(),
                "manual": alias.is_some_and(|alias| alias.manual),
                "pattern": "",
            }),
        ),
        ("meta", Value::Null),
        ("menus", Value::Null),
        ("menu_link", Value::Null),
    ]
}

/// Check the form's `path`, `meta` and `menu` before the item is saved (`kind` is the entity
/// type in the path).
pub async fn check(
    ctx: &AppContext,
    principal: &Principal,
    kind: &str,
    input: &Input,
) -> Result<FormPaths> {
    match MachineName::new(kind) {
        Ok(entity_type) => paths::parse_form(ctx, principal, &entity_type, input).await,
        Err(_) => Ok(FormPaths::default()),
    }
}

/// Write them for the saved `entity`; a flash suffix naming the alias it has now.
pub async fn apply(
    ctx: &AppContext,
    principal: &Principal,
    entity: &Entity,
    form: FormPaths,
) -> Result<String> {
    Ok(
        match paths::apply_form(ctx, principal, entity, form).await? {
            Some(alias) => format!(" Its address is {}.", corlith_paths::encode(&alias)),
            None => String::new(),
        },
    )
}
