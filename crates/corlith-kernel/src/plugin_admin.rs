//! Parts of the administration that packages draw or fill (interface 0.3): panels beside the
//! content form, cards on the dashboard, columns and actions in the content list.
//!
//! The plugin crate makes the calls and holds the answers to their types; here is what a caller
//! owes them. Which parts there are is read from the running packages and their grants. Each
//! part is asked for by itself after its page is shown, so a slow or broken package leaves the
//! page as it is. Whoever asks:
//!
//! * a panel gets the draft of an item the person may edit (or a new one they may create), and
//!   of it only the fields they may see;
//! * a card goes to whoever holds its permission, is drawn for nobody in particular and kept
//!   for as long as its manifest says;
//! * a column hears only of items the person may view, an action only of ones they may edit.

use std::collections::BTreeMap;
use std::time::Duration;

use corlith_auth::Principal;
use corlith_cache::Computed;
use corlith_core::{Error, Identifier, Result};
use corlith_entity::Entity;
use corlith_plugin::admin::{
    CardInput, ColumnAnswer, ColumnInput, ListActionAnswer, ListActionInput, PanelAnswer,
    PanelInput,
};
pub use corlith_plugin::admin_features::{Card, ListAction, ListColumn, Panel};
use corlith_plugin::{Capability, InstalledPlugin, PluginStatus, RequestScope, UiDocument};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::items::ADMIN_ACCESS;

/// Largest draft a panel is given, serialized.
const MAX_DRAFT_BYTES: usize = 512 * 1024;

/// One part of a package, as the page that shows it names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub plugin: Identifier,
    pub plugin_name: String,
    pub name: String,
    pub title: String,
    /// List actions: what is asked first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// List actions: also for several items at once.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bulk: bool,
}

impl Part {
    fn new(plugin: &InstalledPlugin, name: &str, title: &str) -> Self {
        Self {
            plugin: plugin.id.clone(),
            plugin_name: plugin.manifest.name.clone(),
            name: name.to_owned(),
            title: title.to_owned(),
            confirm: None,
            bulk: false,
        }
    }
}

async fn running(ctx: &AppContext) -> Result<Vec<InstalledPlugin>> {
    let mut installed = ctx.plugins.manager().list().await?;
    installed.retain(|plugin| plugin.active && plugin.status == PluginStatus::Enabled);
    installed.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(installed)
}

fn reads(plugin: &InstalledPlugin, entity_type: &Identifier) -> bool {
    let read = Capability::EntityRead(entity_type.clone());
    plugin.granted.contains(&read)
}

/// The panels beside the form of an item of `subtype`.
pub async fn panels(
    ctx: &AppContext,
    entity_type: &Identifier,
    subtype: &Identifier,
) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    for plugin in running(ctx).await? {
        if !reads(&plugin, entity_type) {
            continue;
        }
        for panel in &plugin.manifest.panels {
            let of_type = panel.subtypes.is_empty()
                || panel.subtypes.iter().any(|name| name == subtype.as_str());
            if panel.entity_type == *entity_type && of_type {
                parts.push(Part::new(&plugin, &panel.name, &panel.title));
            }
        }
    }
    Ok(parts)
}

/// The cards `principal` may see.
pub async fn cards(ctx: &AppContext, principal: &Principal) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    for plugin in running(ctx).await? {
        for card in &plugin.manifest.cards {
            if principal.can(&card.permission) {
                parts.push(Part::new(&plugin, &card.name, &card.title));
            }
        }
    }
    Ok(parts)
}

/// The columns and the actions of the content list of `entity_type`.
pub async fn list_parts(
    ctx: &AppContext,
    entity_type: &Identifier,
) -> Result<(Vec<Part>, Vec<Part>)> {
    let (mut columns, mut actions) = (Vec::new(), Vec::new());
    for plugin in running(ctx).await? {
        if !reads(&plugin, entity_type) {
            continue;
        }
        for column in &plugin.manifest.list_columns {
            if column.entity_type == *entity_type {
                columns.push(Part::new(&plugin, &column.name, &column.title));
            }
        }
        for action in &plugin.manifest.list_actions {
            if action.entity_type == *entity_type {
                actions.push(Part {
                    confirm: action.confirm.clone(),
                    bulk: action.bulk,
                    ..Part::new(&plugin, &action.name, &action.title)
                });
            }
        }
    }
    Ok((columns, actions))
}

fn scope(principal: &Principal, changes: bool) -> Result<RequestScope> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    Ok(RequestScope {
        account: Some(account.to_string()),
        admin: true,
        changes,
        handle: None,
    })
}

/// What stands in the form, as its page sends it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Draft {
    pub entity_type: String,
    pub subtype: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    /// The language of a new item or translation; a saved one has its own.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub fields: BTreeMap<String, Value>,
}

/// Panel `name` of `plugin` for the draft `principal` has open.
pub async fn draw_panel(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
    draft: Draft,
) -> Result<PanelAnswer> {
    principal.require(ADMIN_ACCESS)?;
    let entity_type = Identifier::new(draft.entity_type.as_str())?;
    let access = &ctx.entity_access;
    // What the person may see is decided on the item as stored, or on an unsaved one of theirs.
    let (subtype, decided_on) = match draft.id {
        Some(id) => {
            let stored = access.load(principal, id, Operation::Update).await?;
            if stored.entity_type != entity_type {
                return Err(Error::not_found("page"));
            }
            let stored = ctx.entities.get_raw(id).await?;
            (
                ctx.subtypes.get(&entity_type, &stored.subtype).await?,
                stored,
            )
        }
        None => {
            let name = Identifier::new(draft.subtype.as_str())?;
            let subtype = ctx.subtypes.get(&entity_type, &name).await?;
            let target = Target::new_entity(&entity_type, &name);
            access
                .authorize(principal, Operation::Create, &target)
                .await?;
            let unsaved = Entity {
                language: match draft.language {
                    Some(language) => language,
                    None => ctx.languages.settings().await?.default,
                },
                ..crate::display::unsaved_item(&subtype, principal)
            };
            (subtype, unsaved)
        }
    };
    let visible = ctx
        .display
        .visible_fields(principal, &decided_on, &subtype)
        .await?;
    let mut fields = draft.fields;
    fields.retain(|field, _| visible.contains(field));
    let input = PanelInput {
        panel: name.to_owned(),
        entity_type: entity_type.to_string(),
        subtype: subtype.name.to_string(),
        id: draft.id.map(|id| id.to_string()),
        language: decided_on.language,
        title: draft.title,
        fields,
    };
    let size = serde_json::to_vec(&input).map_err(Error::internal)?.len();
    if size > MAX_DRAFT_BYTES {
        return Err(Error::invalid("fields", "the item is too long for a panel"));
    }
    let scope = scope(principal, false)?;
    ctx.plugins
        .manager()
        .draw_panel(plugin, &input, scope)
        .await
}

/// Card `name` of `plugin` in `language`, drawn at most once in its `cache_minutes` for
/// everyone who may see it. A new version, or a change of the package's settings, draws it anew;
/// with `content:visible` any change of content or terms does, and it is not kept at all while an
/// access hook decides what is shown.
pub async fn draw_card(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
    language: &str,
) -> Result<UiDocument> {
    principal.require(ADMIN_ACCESS)?;
    let found = running(ctx).await?.into_iter().find(|p| p.id == *plugin);
    let missing = || Error::not_found("page");
    let found = found.ok_or_else(missing)?;
    let card = found.manifest.cards.iter().find(|card| card.name == name);
    // One they may not see is one that is not there.
    let card = card
        .filter(|card| principal.can(&card.permission))
        .ok_or_else(missing)?;
    let input = CardInput {
        card: name.to_owned(),
        language: language.to_owned(),
    };
    let keep = Duration::from_secs(u64::from(card.cache_minutes) * 60);
    let manager = ctx.plugins.manager();
    let draw = || manager.draw_card(plugin, &input);
    if crate::plugin_public::pieces::may_close_unseen(ctx, &found.manifest) {
        return draw().await;
    }
    let key = format!("plugin_card:{plugin}:{}:{name}:{language}", found.version);
    let prefix = crate::host::config_prefix(plugin);
    let settings = found.manifest.config.keys();
    // What a visitor may see is shown no longer than they may see it.
    let mut shown = Vec::new();
    if found.granted.contains(&Capability::ContentVisible) {
        for name in [crate::CONTENT, crate::terms::TERM] {
            shown.push(corlith_cache::Tag::entity_list(&Identifier::new(name)?));
        }
    }
    let tags = settings
        .map(|setting| corlith_cache::Tag::config(&format!("{prefix}.{setting}")))
        .chain([crate::pages::authority_tag()])
        .chain(shown.into_iter().map(Ok))
        .collect::<Result<Vec<_>, _>>()?;
    let kept = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(&key, || async {
            Ok(Computed {
                value: Some(draw().await?),
                ttl: Some(keep),
                tags,
            })
        })
        .await?;
    match kept {
        Some(document) => Ok(document),
        None => draw().await,
    }
}

/// `ids`, each an item of `entity_type` on which `principal` may do `operation`.
async fn allowed(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    ids: &[Uuid],
    operation: Operation,
) -> Result<Vec<String>> {
    if ids.len() > corlith_plugin::content::MAX_ITEMS {
        return Err(Error::invalid("ids", "too many items at a time"));
    }
    let items = ctx.entities.get_many_raw(ids).await?;
    let mut allowed = Vec::new();
    for item in items {
        let target = Target::entity(&item);
        if item.entity_type == *entity_type
            && ctx
                .entity_access
                .allows(principal, operation, &target)
                .await?
        {
            allowed.push(item.id.to_string());
        }
    }
    Ok(allowed)
}

/// The cells of column `name` for `ids`, items of one page of the list; none for an item
/// `principal` may not view.
pub async fn list_column(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
    entity_type: &Identifier,
    ids: &[Uuid],
    language: &str,
) -> Result<ColumnAnswer> {
    principal.require(ADMIN_ACCESS)?;
    let ids = allowed(ctx, principal, entity_type, ids, Operation::View).await?;
    if ids.is_empty() {
        return Ok(ColumnAnswer::default());
    }
    let input = ColumnInput {
        column: name.to_owned(),
        entity_type: entity_type.to_string(),
        ids,
        language: language.to_owned(),
    };
    let scope = scope(principal, false)?;
    ctx.plugins
        .manager()
        .list_column(plugin, &input, scope)
        .await
}

/// Do action `name` with `ids`, for `principal`, whose request's CSRF token was checked. One
/// item they may not edit refuses it all, before the package hears of any.
pub async fn list_action(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
    entity_type: &Identifier,
    ids: &[Uuid],
) -> Result<ListActionAnswer> {
    principal.require(ADMIN_ACCESS)?;
    let may = allowed(ctx, principal, entity_type, ids, Operation::Update).await?;
    if may.len() != ids.len() {
        return Err(Error::access_denied("they may not edit each of the items"));
    }
    let input = ListActionInput {
        action: name.to_owned(),
        entity_type: entity_type.to_string(),
        ids: may,
    };
    let scope = scope(principal, true)?;
    ctx.plugins
        .manager()
        .list_action(plugin, &input, scope)
        .await
}
