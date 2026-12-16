//! Tag invalidation driven by entity and subtype hooks.
//!
//! The kernel registers [`hook_handlers`] on its `HookBus` (or calls [`register`]). The
//! handlers subscribe to after-commit notifications only, so they never run inside a
//! write transaction and only ever invalidate for committed changes:
//!
//! | Hook | Tags invalidated |
//! |---|---|
//! | `entity.saved`, `entity.deleted` | `entity:<type>:<id>`, `entity_list:<type>`, `entity_list:<type>:<subtype>` |
//! | `subtype.created` / `updated` / `deleted` | `entity_list:<type>`, `entity_list:<type>:<subtype>`, `config:subtype.<type>.<subtype>` |
//! | `subtype.renamed` | the above for both the old and the new name |
//!
//! Field definition changes arrive as subtype updates, so `field.*` needs no handler.
//! Configuration writes that bypass subtypes call [`invalidate_config`].
//!
//! A failed invalidation is not lost: [`Cache::invalidate_tags`] keeps it pending and
//! retries it before every later read, and until it lands every read of that cache misses,
//! so the process never serves an entry it should have removed. Pending state lives in the
//! process; a change whose invalidation must survive a crash right after commit (an access
//! revocation, an unpublish) records it inside its own transaction with
//! [`Cache::invalidate_in`] as well.

use std::sync::Arc;

use corlith_core::hooks::{HookHandler, handler_fn};
use corlith_core::{HookBus, MachineName, Result};
use corlith_entity::Subtype;
use corlith_entity::hooks::{EntityHook, SubtypeHook};
use serde_json::Value;
use uuid::Uuid;

use crate::cache::Cache;
use crate::tag::Tag;

/// The provider name the handlers register under.
pub const PROVIDER: &str = crate::PROVIDER;

/// The tags a hook payload invalidates; empty for hooks this module does not handle or
/// payloads it cannot read.
pub fn tags_for(hook: &str, payload: &Value) -> Vec<Tag> {
    let mut tags = Vec::new();
    if hook == EntityHook::Saved.name() || hook == EntityHook::Deleted.name() {
        let (Some(entity_type), Some(subtype), Some(id)) = (
            machine(&payload["entity_type"]),
            machine(&payload["subtype"]),
            payload["id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok()),
        ) else {
            return tags;
        };
        tags.push(Tag::entity(&entity_type, id));
        tags.push(Tag::entity_list(&entity_type));
        tags.push(Tag::subtype_list(&entity_type, &subtype));
    } else if SubtypeHook::ALL.iter().any(|event| event.name() == hook) {
        for side in ["subtype", "original"] {
            let subject = &payload[side];
            let (Some(entity_type), Some(subtype)) =
                (machine(&subject["entity_type"]), machine(&subject["name"]))
            else {
                continue;
            };
            tags.push(Tag::entity_list(&entity_type));
            tags.push(Tag::subtype_list(&entity_type, &subtype));
            if let Ok(tag) = Tag::config(&Subtype::config_name(&entity_type, &subtype)) {
                tags.push(tag);
            }
        }
    }
    tags.sort();
    tags.dedup();
    tags
}

fn machine(value: &Value) -> Option<MachineName> {
    value.as_str().and_then(|text| MachineName::new(text).ok())
}

/// The hooks handled here, with their handlers. Register each under [`PROVIDER`] with
/// the default priority.
pub fn hook_handlers(cache: &Cache) -> Vec<(&'static str, Arc<dyn HookHandler>)> {
    let hooks = [
        EntityHook::Saved.name(),
        EntityHook::Deleted.name(),
        SubtypeHook::Created.name(),
        SubtypeHook::Updated.name(),
        SubtypeHook::Deleted.name(),
        SubtypeHook::Renamed.name(),
    ];
    hooks
        .into_iter()
        .map(|hook| {
            let cache = cache.clone();
            let handler = handler_fn(move |payload: Value| {
                let cache = cache.clone();
                async move {
                    let tags = tags_for(hook, &payload);
                    cache.invalidate_tags(&tags).await?;
                    Ok(Value::Null)
                }
            });
            (hook, handler)
        })
        .collect()
}

/// Register [`hook_handlers`] on `bus`.
pub fn register(bus: &HookBus, cache: &Cache) {
    for (hook, handler) in hook_handlers(cache) {
        bus.register(hook, PROVIDER, HookBus::DEFAULT_PRIORITY, handler);
    }
}

/// Invalidate `config:<name>`, for configuration written outside the subtype store.
pub async fn invalidate_config(cache: &Cache, name: &str) -> Result<()> {
    cache.invalidate_tags(&[Tag::config(name)?]).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cache::SetOptions;
    use crate::clock::ManualClock;
    use crate::memory::{MemoryBackend, MemoryLimits};

    const ID: &str = "0190f2a0-0000-7000-8000-000000000001";

    fn strings(tags: Vec<Tag>) -> Vec<String> {
        tags.into_iter().map(String::from).collect()
    }

    #[test]
    fn entity_events_map_to_entity_and_list_tags() {
        let payload =
            json!({"id": ID, "entity_type": "content", "subtype": "article", "title": "x"});
        let expected = [
            format!("entity:content:{ID}"),
            "entity_list:content".to_owned(),
            "entity_list:content:article".to_owned(),
        ];
        for hook in ["entity.saved", "entity.deleted"] {
            assert_eq!(strings(tags_for(hook, &payload)), expected, "{hook}");
        }
        // Unknown hooks and malformed payloads invalidate nothing.
        assert!(tags_for("entity.presave", &payload).is_empty());
        assert!(
            tags_for(
                "entity.saved",
                &json!({"id": "nope", "entity_type": "content", "subtype": "a"})
            )
            .is_empty()
        );
        assert!(
            tags_for(
                "entity.saved",
                &json!({"id": ID, "entity_type": "Bad", "subtype": "a"})
            )
            .is_empty()
        );
    }

    #[test]
    fn subtype_events_cover_both_names() {
        let renamed = json!({
            "subtype": {"entity_type": "content", "name": "post"},
            "original": {"entity_type": "content", "name": "article"},
        });
        assert_eq!(
            strings(tags_for("subtype.renamed", &renamed)),
            [
                "config:subtype.content.article",
                "config:subtype.content.post",
                "entity_list:content",
                "entity_list:content:article",
                "entity_list:content:post",
            ]
        );
        let deleted = json!({"subtype": {"entity_type": "term", "name": "tags"}, "original": null});
        assert_eq!(tags_for("subtype.deleted", &deleted).len(), 3);
        assert!(tags_for("subtype.updated", &json!({})).is_empty());
    }

    #[tokio::test]
    async fn registered_handlers_invalidate_on_dispatch() {
        let clock = ManualClock::fixed();
        let cache = Cache::new(
            Arc::new(MemoryBackend::new(MemoryLimits::default(), clock.clone())),
            clock,
        );
        let bin = cache.bin(MachineName::new("render").expect("valid"));
        let list = Tag::entity_list(&MachineName::new("content").expect("valid"));
        assert!(
            bin.put(
                "front",
                b"x".to_vec(),
                &SetOptions::tags([list]),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        let bus = HookBus::new();
        register(&bus, &cache);
        assert_eq!(bus.providers("entity.saved"), [PROVIDER]);
        assert_eq!(hook_handlers(&cache).len(), 6);
        let outcomes = bus
            .dispatch(
                "entity.saved",
                &json!({"id": ID, "entity_type": "content", "subtype": "page"}),
            )
            .await;
        assert!(outcomes.iter().all(|outcome| outcome.result.is_ok()));
        assert_eq!(bin.get("front").await.expect("get"), None);

        let config = Tag::config("site.name").expect("valid");
        assert!(
            bin.put(
                "cfg",
                b"x".to_vec(),
                &SetOptions::tags([config]),
                &bin.take_snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        invalidate_config(&cache, "site.name")
            .await
            .expect("invalidated");
        assert_eq!(bin.get("cfg").await.expect("get"), None);
        assert!(invalidate_config(&cache, "has space").await.is_err());
    }
}
