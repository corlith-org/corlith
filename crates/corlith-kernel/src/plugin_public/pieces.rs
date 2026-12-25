//! Pieces: what plugins show in the zones of a theme and inside content.
//!
//! A piece is a [`UiDocument`] a plugin answers its own hook `<id>.piece` with. (A plugin of an
//! interface before 0.3 answers a list of links, `{"items": […]}`.) The hook hears what was
//! placed (`name`, `settings`) and the page with the item or term it shows. Only one that is never
//! kept may ask who is looking.
//!
//! What a piece declared `cache = "page"` answers is kept, tagged with the plugin: a change of its
//! settings, records or stored values ([`changed`]) forgets it. One declared `cache = "none"` is
//! asked for on every response, and no browser or proxy may reuse a page that shows it
//! ([`super::Reuse`]).

use std::collections::BTreeMap;
use std::time::Duration;

use corlith_auth::Principal;
use corlith_cache::{Cache, Computed, Tag};
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_plugin::ui::{UiDocument, parse_document};
use corlith_plugin::{Capability, Manifest, Piece, PieceCache};
use corlith_theme::placements::{PageContext, PluginItem, check_plugin_reply};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::plugin_packages::{self, Viewer};
use crate::plugin_visitors;
use crate::themes::placements::piece_hook;

/// How long a piece is kept at most.
const TTL: Duration = Duration::from_secs(3600);
/// Most pieces drawn inside the content of one page.
pub(crate) const MAX_IN_CONTENT: usize = 20;

/// A piece as placed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Placed {
    pub plugin: Identifier,
    pub name: Identifier,
    #[serde(default)]
    pub settings: Map<String, Value>,
}

/// What a plugin answered, checked.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Answer {
    Document(UiDocument),
    Items(Vec<PluginItem>),
}

/// The tag of everything kept of `plugin`.
pub(crate) fn tag(plugin: &Identifier) -> Result<Tag> {
    Tag::new(corlith_plugin::manifest::provider_for(plugin))
}

/// Forget what is kept of `plugin`: its records, stored values or settings changed.
pub async fn changed(cache: &Cache, plugin: &Identifier) {
    let forgotten = match tag(plugin) {
        Ok(tag) => cache.invalidate_tags(&[tag]).await,
        Err(error) => Err(error),
    };
    if let Err(error) = forgotten {
        tracing::warn!(%error, %plugin, "a plugin's kept pieces could not be forgotten yet; it is retried");
    }
}

/// Whether nothing `package` draws of content may be kept now.
///
/// What closes content is a write (it moves the epoch, and drops the authority tag), or an access
/// hook, which may go by its own records or the clock: no write tells of that. So while there is
/// such a hook, what a package draws is kept only if it cannot know what visitors may see: it may
/// not ask the host, nor another package that may.
pub(crate) fn may_close_unseen(ctx: &AppContext, package: &Manifest) -> bool {
    let asks = |capability: &Capability| {
        matches!(
            capability,
            Capability::ContentVisible | Capability::PackageCall(_)
        )
    };
    let told = !package.filters.is_empty() || package.capabilities.iter().any(asks);
    told && ctx.pages.outside_decision().is_some()
}

/// `given` with the defaults of what was left out.
fn settled(piece: &Piece, given: &Map<String, Value>) -> Map<String, Value> {
    piece
        .settings
        .iter()
        .filter_map(|(key, field)| {
            let given = given
                .get(key.as_str())
                .filter(|value| !value.is_null() && field.accepts(value));
            let value = given.or(field.default.as_ref())?;
            Some((key.to_string(), value.clone()))
        })
        .collect()
}

/// Why `placed` cannot be placed: errors keyed `plugin` or `settings.<key>`.
pub async fn problems(ctx: &AppContext, placed: &Placed) -> Result<ValidationErrors> {
    let mut errors = ValidationErrors::new();
    let in_use = super::addresses::current(ctx).await?;
    let hook = piece_hook(&placed.plugin);
    let Some(pieces) = in_use.pieces.get(&placed.plugin) else {
        // One that is not running now may be placed (it shows nothing until it runs), if it has
        // pieces at all.
        let installed = ctx.plugins.list().await?;
        let has = installed.iter().any(|plugin| {
            plugin.id == placed.plugin
                && plugin.manifest.hooks.iter().any(|known| known.name == hook)
        });
        if !has {
            errors.add(
                "plugin",
                msg!(
                    "kernel-themes-not-a-piece-plugin",
                    plugin = placed.plugin.as_str(),
                    hook = hook.as_str()
                ),
            );
        }
        return Ok(errors);
    };
    if pieces.is_empty() {
        return Ok(errors);
    }
    let Some(piece) = pieces
        .iter()
        .find(|piece| piece.name == placed.name.as_str())
    else {
        errors.add(
            "plugin",
            msg!(
                "kernel-plugin-piece-unknown",
                plugin = placed.plugin.as_str(),
                name = placed.name.as_str()
            ),
        );
        return Ok(errors);
    };
    let known: BTreeMap<&str, _> = piece
        .settings
        .iter()
        .map(|(key, field)| (key.as_str(), field))
        .collect();
    for (key, value) in placed.settings.iter().filter(|(_, value)| !value.is_null()) {
        if !known
            .get(key.as_str())
            .is_some_and(|field| field.accepts(value))
        {
            errors.add(
                format!("settings.{key}"),
                msg!("kernel-plugin-piece-setting"),
            );
        }
    }
    for (key, field) in known {
        let missing = placed
            .settings
            .get(key)
            .is_none_or(|value| value.is_null() || value.as_str() == Some(""));
        if field.required && field.default.is_none() && missing {
            errors.add(
                format!("settings.{key}"),
                msg!("kernel-plugin-form-required"),
            );
        }
    }
    Ok(errors)
}

/// The pieces that can be placed, for an editor to choose from.
pub async fn choices(ctx: &AppContext) -> Result<Value> {
    let in_use = super::addresses::current(ctx).await?;
    let mut out = Vec::new();
    for (plugin, pieces) in &in_use.pieces {
        let name = ctx
            .plugins
            .manager()
            .running_manifest(plugin)
            .map_or_else(|| plugin.to_string(), |manifest| manifest.name);
        for piece in pieces {
            out.push(json!({
                "plugin": plugin,
                "plugin_name": name,
                "name": piece.name,
                "title": piece.title,
                "description": piece.description,
                "settings": piece.settings,
            }));
        }
        if pieces.is_empty() {
            out.push(json!({
                "plugin": plugin, "plugin_name": name, "name": null,
                "title": name, "description": "", "settings": {},
            }));
        }
    }
    Ok(Value::Array(out))
}

/// `visitor`: for a piece that is never kept, who it is drawn for.
async fn ask(
    ctx: &AppContext,
    placed: &Placed,
    payload: Value,
    visitor: Option<&Principal>,
) -> Result<Answer> {
    let plugin = &placed.plugin;
    let reply = match (visitor, payload) {
        (Some(principal), Value::Object(input)) => {
            let scope = plugin_visitors::scope(principal.user_id(), false);
            let manager = ctx.plugins.manager();
            let piece = placed.name.as_str();
            manager
                .draw_piece(plugin, piece, input, scope, &principal.roles)
                .await?
        }
        (_, payload) => {
            let hook = piece_hook(plugin);
            ctx.plugins.call_hook(plugin, &hook, payload).await?
        }
    };
    if reply.get("items").is_some() {
        return check_plugin_reply(&reply)
            .map(Answer::Items)
            .ok_or_else(|| Error::plugin("the piece is not a list of links"));
    }
    let bytes = serde_json::to_vec(&reply).map_err(Error::internal)?;
    let document = parse_document(&bytes, &corlith_plugin::manifest::mount_for(plugin))?;
    Ok(Answer::Document(document))
}

/// Put what other packages show in the `piece` nodes of `ready`, which is `document` of the
/// package `owner` made ready to be drawn: each gets the `plugin` and its `document`, prepared as
/// one of that package. One that shows nothing keeps only its type.
pub async fn place(
    ctx: &AppContext,
    owner: &Identifier,
    principal: &Principal,
    page: &PageContext<'_>,
    document: &UiDocument,
    ready: &mut Value,
) -> Result<()> {
    let viewer = Viewer {
        page: about(page),
        scope: plugin_visitors::scope(principal.user_id(), false),
        roles: principal.roles.clone(),
    };
    let slots = plugin_packages::slots(ctx, owner, document, &viewer).await?;
    if !slots.cacheable() {
        super::Reuse::forbid();
    }
    let mut waiting: Vec<&mut Value> = ready.get_mut("body").into_iter().collect();
    while let Some(value) = waiting.pop() {
        match value {
            Value::Object(node) if node.get("type").and_then(Value::as_str) == Some("piece") => {
                let text = |key: &str| node.get(key).and_then(Value::as_str).unwrap_or_default();
                let settings: BTreeMap<String, Value> = node
                    .get("settings")
                    .and_then(Value::as_object)
                    .map(|given| given.clone().into_iter().collect())
                    .unwrap_or_default();
                let slot = slots.at(text("package"), text("piece"), &settings);
                node.retain(|key, _| key == "type");
                if let Some(slot) = slot {
                    let shown = super::documents::prepare(
                        ctx,
                        &slot.package,
                        principal.user_id(),
                        &slot.document,
                        super::documents::Shown::ToVisitors,
                    )
                    .await;
                    match shown {
                        Ok(shown) => {
                            node.insert("plugin".into(), json!(slot.package));
                            node.insert("document".into(), shown);
                        }
                        Err(error) => {
                            tracing::warn!(%error, %owner, package = %slot.package, "a piece inside a document is left out");
                        }
                    }
                }
            }
            Value::Object(map) => waiting.extend(map.values_mut()),
            Value::Array(items) => waiting.extend(items),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    Ok(())
}

/// What a piece hears of the page.
fn about(page: &PageContext<'_>) -> Value {
    let mut about =
        json!({ "kind": page.kind.name(), "path": page.path, "language": page.language });
    if let Some(shows) = page.shows {
        let key = if shows.entity_type == crate::terms::TERM {
            "term"
        } else {
            "item"
        };
        about[key] = json!({
            "type": shows.entity_type, "id": shows.id, "subtype": shows.subtype,
        });
    }
    about
}

/// What `placed` shows on `page`: `items` or `document`, and the `plugin`. `None` when there is
/// nothing to show: the plugin does not run, or what it answered was refused (logged).
pub async fn draw(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    placed: &Placed,
) -> Option<Map<String, Value>> {
    match drawn(ctx, principal, page, placed).await {
        Ok(drawn) => drawn,
        Err(error) => {
            tracing::warn!(%error, plugin = %placed.plugin, piece = %placed.name, "a plugin's piece is left out");
            None
        }
    }
}

/// [`draw`] for what is placed as `id`, with `counted` when the plugin is told what visitors do
/// with it.
async fn draw_at(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    placed: &Placed,
    id: &str,
) -> Option<Map<String, Value>> {
    let mut drawn = draw(ctx, principal, page, placed).await?;
    let (plugin, name) = (&placed.plugin, &placed.name);
    let counted = crate::plugin_events::counted_piece(ctx, principal, plugin, name, id).await;
    drawn.extend(counted.map(|counted| ("counted".to_owned(), counted)));
    Some(drawn)
}

async fn drawn(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    placed: &Placed,
) -> Result<Option<Map<String, Value>>> {
    let in_use = super::addresses::current(ctx).await?;
    let Some(pieces) = in_use.pieces.get(&placed.plugin) else {
        return Ok(None);
    };
    let declared = pieces
        .iter()
        .find(|piece| piece.name == placed.name.as_str());
    if declared.is_none() && !pieces.is_empty() {
        return Ok(None);
    }
    let settings = declared.map(|piece| settled(piece, &placed.settings));
    let mut payload = json!({
        "name": placed.name,
        "page": about(page),
    });
    if let Some(settings) = settings {
        payload["settings"] = Value::Object(settings);
    }
    // Of the page, like its item: one kept for others is found by all it was told.
    if declared.is_some_and(|piece| piece.outline) {
        payload["page"]["outline"] = json!(page.shows.map_or(&[][..], |shows| shows.outline));
    }
    let kept = declared.is_some_and(|piece| piece.cache == PieceCache::Page);
    let manifest = ctx.plugins.manager().running_manifest(&placed.plugin);
    let unseen = manifest.is_none_or(|package| may_close_unseen(ctx, &package));
    let answer = if kept && !unseen && principal.user_id().is_none() {
        let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
        let digest = hex::encode(Sha256::digest(payload.to_string()));
        let key = format!("piece:e{epoch}:{}:{digest}", placed.plugin);
        let compute = || async {
            Ok(Computed {
                value: Some(ask(ctx, placed, payload.clone(), None).await?),
                ttl: Some(TTL),
                tags: vec![tag(&placed.plugin)?, crate::pages::authority_tag()?],
            })
        };
        let cached = ctx
            .pages
            .kernel_bin()
            .get_or_compute_json(&key, compute)
            .await?;
        match cached {
            Some(answer) => answer,
            None => ask(ctx, placed, payload, None).await?,
        }
    } else {
        if !kept || unseen {
            super::Reuse::forbid();
        }
        // One a plugin of an older interface shows is told of nobody.
        let visitor = (!kept && declared.is_some()).then_some(principal);
        ask(ctx, placed, payload, visitor).await?
    };
    let (key, shown) = match answer {
        Answer::Items(items) => (
            "items",
            serde_json::to_value(items).map_err(Error::internal)?,
        ),
        // Next to a password field, nobody's forms but the site's.
        Answer::Document(_) if page.kind == corlith_theme::PageKind::Account => return Ok(None),
        Answer::Document(document) => {
            let mut ready = super::documents::prepare(
                ctx,
                &placed.plugin,
                principal.user_id(),
                &document,
                super::documents::Shown::ToVisitors,
            )
            .await?;
            place(ctx, &placed.plugin, principal, page, &document, &mut ready).await?;
            ("document", ready)
        }
    };
    Ok(Some(Map::from_iter([
        (key.to_owned(), shown),
        ("plugin".to_owned(), json!(placed.plugin)),
    ])))
}

/// Fill in the pieces of plugins in `zones` (each as placed, `kind` `plugin`), after the cache of
/// the zones. One with nothing to show is left out.
pub async fn fill(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    zones: &mut Value,
) {
    let lists = zones.as_object_mut().into_iter().flat_map(Map::values_mut);
    for pieces in lists.filter_map(Value::as_array_mut) {
        for piece in pieces.iter_mut() {
            if piece.get("kind").and_then(Value::as_str) != Some("plugin") {
                continue;
            }
            let shown = match serde_json::from_value::<Placed>(piece.clone()) {
                Ok(placed) => {
                    let id = piece.get("id").and_then(Value::as_str).unwrap_or_default();
                    draw_at(ctx, principal, page, &placed, id).await
                }
                Err(_) => None,
            };
            match (shown, piece.as_object_mut()) {
                (Some(shown), Some(piece)) => {
                    piece.remove("name");
                    piece.remove("settings");
                    piece.extend(shown);
                }
                _ => *piece = Value::Null,
            }
        }
        pieces.retain(|piece| !piece.is_null());
    }
}

/// The pieces placed inside `fields`, by the id of the part that holds each.
fn placed_in(fields: &Value) -> Vec<(String, Placed)> {
    let mut found = Vec::new();
    let mut waiting = vec![fields];
    while let Some(value) = waiting.pop() {
        match value {
            // A designed one brings what its pieces show itself (`crate::design::pieces`).
            Value::Object(map) if map.contains_key("design") && map.contains_key("parts") => {}
            Value::Object(map) => {
                let id = map.get("id").and_then(Value::as_str);
                if map.get("kind").and_then(Value::as_str) == Some("piece")
                    && let Some(id) = id
                    && let Ok(placed) = serde_json::from_value(value.clone())
                {
                    found.push((id.to_owned(), placed));
                } else {
                    waiting.extend(map.values());
                }
            }
            Value::Array(items) => waiting.extend(items),
            _ => {}
        }
        if found.len() >= MAX_IN_CONTENT {
            break;
        }
    }
    found
}

/// What the pieces inside the content of `entity` (an item page's props) show, by part id.
pub async fn in_content(
    ctx: &AppContext,
    principal: &Principal,
    page: &PageContext<'_>,
    entity: &Value,
) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(fields) = entity.get("fields") else {
        return out;
    };
    if !ctx.plugins.any_installed() {
        return out;
    }
    for (id, placed) in placed_in(fields) {
        if let Some(shown) = draw_at(ctx, principal, page, &placed, &id).await {
            out.insert(id, Value::Object(shown));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_get_their_defaults_and_lose_what_does_not_fit() {
        let piece: Piece = serde_json::from_value(json!({
            "name": "form", "title": "Form", "cache": "page",
            "settings": {
                "title": { "type": "string", "title": "Title", "default": "Write to us" },
                "count": { "type": "integer", "title": "Count" },
            },
        }))
        .expect("a piece");
        let given = |value: Value| value.as_object().cloned().expect("an object");
        assert_eq!(
            Value::Object(settled(&piece, &given(json!({ "count": "x", "other": 1 })))),
            json!({ "title": "Write to us" })
        );
        assert_eq!(
            Value::Object(settled(
                &piece,
                &given(json!({ "count": 2, "title": "Hi" }))
            )),
            json!({ "title": "Hi", "count": 2 })
        );
    }

    #[test]
    fn pieces_are_found_at_any_depth_of_a_composition() {
        let fields = json!({ "body": { "parts": [
            { "kind": "paragraph", "id": "a", "text": [] },
            { "kind": "group", "id": "g", "parts": [
                { "kind": "piece", "id": "b", "plugin": "shop", "name": "basket" },
                { "kind": "piece", "id": "c", "plugin": "Not An Id", "name": "x" },
            ]},
        ]}});
        let mut designed = fields.clone();
        designed["body"]["design"] = json!({ "version": 1 });
        assert!(placed_in(&designed).is_empty());
        let found = placed_in(&fields);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "b");
        assert_eq!(found[0].1.plugin.as_str(), "shop");
    }
}
