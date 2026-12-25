//! What plugins say about a page in its `<head>` (`page.head`, `page:head`): merged into the
//! `meta` of the page's layout, which the frontend draws.
//!
//! The first plugin to say something is heard (in the order of the hook bus). A plugin can keep a
//! page out of search results and never put one in. Structured data is written by the host, with
//! every character that could end its element escaped.

use std::time::Duration;

use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Result};
use corlith_plugin::hook_policy::{HEADS, PAGE_HEAD};
use corlith_plugin::services::{Head, json_ld_text};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::paths::LayoutPage;

const TTL: Duration = Duration::from_secs(3600);

/// Ask the plugins about the page `payload` describes.
async fn ask(ctx: &AppContext, payload: Value) -> Result<Vec<Head>> {
    let mut answered = ctx.hooks.filter_checked(PAGE_HEAD, payload).await?;
    let heads = answered.get_mut(HEADS).map(Value::take);
    // Each was checked by the hook policy as it was collected.
    Ok(heads
        .and_then(|heads| serde_json::from_value(heads).ok())
        .unwrap_or_default())
}

fn first<T>(heads: &[Head], pick: impl Fn(&Head) -> Option<T>) -> Option<T> {
    heads.iter().find_map(pick)
}

fn text(value: &Option<String>) -> Option<String> {
    value.clone().filter(|text| !text.trim().is_empty())
}

/// Write `heads` into `layout`. `absolute` makes a path of this site an address.
fn merge(layout: &mut Map<String, Value>, heads: &[Head], absolute: impl Fn(&str) -> String) {
    let graph = |pick: fn(&corlith_plugin::services::OpenGraph) -> &Option<String>| {
        first(heads, |head| {
            head.open_graph.as_ref().and_then(|graph| text(pick(graph)))
        })
    };
    let title = first(heads, |head| text(&head.title));
    let description = first(heads, |head| text(&head.description));
    let canonical = first(heads, |head| text(&head.canonical)).map(|path| absolute(&path));
    if let Some(canonical) = &canonical {
        layout.insert("canonical_url".into(), json!(canonical));
    }
    let Some(Value::Object(meta)) = layout.get_mut("meta") else {
        return;
    };
    if heads.iter().any(|head| head.noindex) {
        meta.insert("noindex".into(), json!(true));
    }
    if heads.iter().any(|head| head.nofollow) {
        meta.insert("nofollow".into(), json!(true));
    }
    let robots: std::collections::BTreeSet<_> =
        heads.iter().flat_map(|head| &head.robots).collect();
    if !robots.is_empty() {
        meta.insert("robots".into(), json!(robots));
    }
    if let Some(card) = first(heads, |head| head.social_card.clone()) {
        let mut shown = json!({
            "card": if card.large { "summary_large_image" } else { "summary" },
        });
        if let Some(image) = text(&card.image) {
            shown["image"] = absolute(&image).into();
        }
        if let Some(creator) = text(&card.creator) {
            shown["creator"] = creator.into();
        }
        meta.insert("social_card".into(), shown);
    }
    for (name, path) in [
        ("previous", first(heads, |head| text(&head.previous))),
        ("next", first(heads, |head| text(&head.next))),
    ] {
        if let Some(path) = path {
            meta.insert(name.into(), absolute(&path).into());
        }
    }
    if let Some(Value::Object(og)) = meta.get_mut("og") {
        for (key, value) in [
            ("title", graph(|graph| &graph.title).or(title.clone())),
            (
                "description",
                graph(|graph| &graph.description).or(description.clone()),
            ),
            ("type", graph(|graph| &graph.kind)),
            (
                "image",
                graph(|graph| &graph.image).map(|path| absolute(&path)),
            ),
            ("url", canonical),
        ] {
            if let Some(value) = value {
                og.insert(key.into(), json!(value));
            }
        }
    }
    for (key, value) in [("title", title), ("description", description)] {
        if let Some(value) = value {
            meta.insert(key.into(), json!(value));
        }
    }
    let mut verification: Vec<Value> = Vec::new();
    for (service, token) in heads.iter().flat_map(|head| &head.verification) {
        let tag = json!({ "name": service.meta_name(), "content": token });
        if !verification.contains(&tag) {
            verification.push(tag);
        }
    }
    if !verification.is_empty() {
        meta.insert("verification".into(), Value::Array(verification));
    }
    let structured: Vec<String> = heads
        .iter()
        .flat_map(|head| &head.json_ld)
        .map(json_ld_text)
        .collect();
    if !structured.is_empty() {
        meta.insert("json_ld".into(), json!(structured));
    }
}

/// Add what the plugins say to the `layout` of `page` at `path`. Never fails the page.
pub(crate) async fn describe(
    ctx: &AppContext,
    principal: &Principal,
    page: LayoutPage<'_>,
    path: &str,
    layout: &mut Map<String, Value>,
) {
    if ctx.hooks.idle([PAGE_HEAD]).unwrap_or(true) {
        return;
    }
    let heads = match heads(ctx, principal, page, path, layout).await {
        Ok(heads) => heads,
        Err(error) => {
            tracing::warn!(%error, "plugins could not describe the page");
            return;
        }
    };
    if !heads.is_empty() {
        merge(layout, &heads, |path| ctx.paths.absolute(path));
    }
}

async fn heads(
    ctx: &AppContext,
    principal: &Principal,
    page: LayoutPage<'_>,
    path: &str,
    layout: &Map<String, Value>,
) -> Result<Vec<Head>> {
    let meta = layout.get("meta").cloned().unwrap_or_default();
    let (kind, entity) = match page {
        LayoutPage::Home => ("home", None),
        LayoutPage::Entity { entity, .. } => ("item", Some(entity)),
        LayoutPage::Page { .. } => ("page", None),
        LayoutPage::Listing { .. } => ("listing", None),
        LayoutPage::Search { .. } => ("search", None),
    };
    let mut payload = json!({
        "kind": kind,
        "path": path,
        "title": meta.get("title"),
        "description": meta.get("description"),
        "language": crate::language::translation::now(ctx).await?.0,
    });
    if let Some(entity) = entity {
        let entity_type = entity.get("entity_type").and_then(Value::as_str);
        payload["entity_type"] = json!(entity_type.unwrap_or(crate::CONTENT));
        for key in ["id", "subtype"] {
            payload[key] = entity.get(key).cloned().unwrap_or_default();
        }
    }
    // Pages without end (a search's words are in its title) are not kept.
    let kept = matches!(kind, "home" | "item") && ctx.pages.bypass_reason(principal).is_none();
    if !kept {
        return ask(ctx, payload).await;
    }
    let mut tags = vec![crate::pages::authority_tag()?];
    for provider in ctx.hooks.providers(PAGE_HEAD) {
        tags.push(Tag::new(provider)?);
    }
    let epoch = crate::plugins::decision_epoch(&ctx.db).await?;
    let digest = hex::encode(Sha256::digest(payload.to_string()));
    let compute = || async {
        Ok::<_, Error>(Computed {
            value: Some(ask(ctx, payload.clone()).await?),
            ttl: Some(TTL),
            tags,
        })
    };
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(&format!("head:e{epoch}:{digest}"), compute)
        .await?;
    Ok(cached.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(value: Value) -> Head {
        serde_json::from_value(value).expect("a head")
    }

    #[test]
    fn the_first_word_counts_and_nothing_puts_a_page_back_into_search() {
        let Value::Object(mut layout) = json!({
            "canonical_url": "https://example.org/a",
            "meta": {
                "title": "A", "description": "", "noindex": true,
                "og": { "title": "A", "description": "", "type": "article", "url": "https://example.org/a" },
            },
        }) else {
            panic!("an object");
        };
        let heads = [
            head(
                json!({ "title": "First", "nofollow": true, "verification": { "google": "abc" },
                    "robots": ["noarchive"], "next": "/c",
                    "social_card": { "large": true, "image": "/files/2", "creator": "@ada" } }),
            ),
            head(json!({
                "title": "Second", "description": "Said", "canonical": "/b",
                "open_graph": { "image": "/files/1" },
                "verification": { "google": "abc" },
                "json_ld": [{ "@context": "https://schema.org", "name": "</script><b>" }],
            })),
        ];
        merge(&mut layout, &heads, |path| {
            format!("https://example.org{path}")
        });
        let layout = Value::Object(layout);
        assert_eq!(layout["canonical_url"], "https://example.org/b");
        let meta = &layout["meta"];
        assert_eq!(meta["title"], "First");
        assert_eq!(meta["description"], "Said");
        assert_eq!(meta["noindex"], true, "a plugin cannot take it away");
        assert_eq!(meta["nofollow"], true);
        assert_eq!(meta["robots"], json!(["noarchive"]));
        assert_eq!(meta["next"], "https://example.org/c");
        assert_eq!(
            meta["social_card"],
            json!({
                "card": "summary_large_image",
                "image": "https://example.org/files/2",
                "creator": "@ada",
            })
        );
        assert_eq!(meta["og"]["title"], "First");
        assert_eq!(meta["og"]["image"], "https://example.org/files/1");
        assert_eq!(meta["og"]["type"], "article");
        assert_eq!(
            meta["verification"],
            json!([{ "name": "google-site-verification", "content": "abc" }])
        );
        let data = meta["json_ld"][0].as_str().expect("text");
        assert!(!data.contains('<'), "{data}");
        assert_eq!(
            serde_json::from_str::<Value>(data).expect("still JSON")["name"],
            "</script><b>"
        );
    }
}
