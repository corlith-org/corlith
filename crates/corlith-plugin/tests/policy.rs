//! Cross-crate contracts of the plugin policy that need no guest: every hook name the
//! entity crate can fire is classified (so a new hook can never silently become readable
//! by plugins), plugin key/value namespaces are collision-free and length-safe, and the
//! broker's key/value limits are never looser than the store's.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::MachineName;
use corlith_entity::{EntityHook, FieldHook, KvLimits, SubtypeHook};
use corlith_plugin::hook_policy::{Classification, Data, HookPolicy};
use corlith_plugin::manifest::{KV_NAMESPACE_PREFIX, MAX_ID_LEN, kv_namespace};
use corlith_plugin::{Capability, Limits};
use proptest::prelude::*;

fn name(text: &str) -> MachineName {
    MachineName::new(text).expect("machine name")
}

/// Every name the entity crate builds, with whether it names the entity type.
fn entity_crate_hooks(t: &MachineName, b: &MachineName, f: &MachineName) -> Vec<(String, bool)> {
    let mut names = Vec::new();
    for hook in EntityHook::ALL {
        let [broad, by_type, by_subtype] = hook.scoped(t, b);
        names.extend([(broad, false), (by_type, true), (by_subtype, true)]);
        if hook == EntityHook::NormalizeField {
            names.push((hook.for_field(t, b, f), true));
            names.push((hook.for_field_type(&name("text")), false));
        }
    }
    for hook in SubtypeHook::ALL {
        let [broad, by_type, by_subtype] = hook.scoped(t, b);
        names.extend([(broad, false), (by_type, true), (by_subtype, true)]);
    }
    for hook in FieldHook::ALL {
        let [broad, by_type, by_subtype] = hook.scoped(t, b);
        names.extend([(broad, false), (by_type, true), (by_subtype, true)]);
    }
    names.extend(
        [
            corlith_entity::HOOK_PRESAVE,
            corlith_entity::HOOK_SAVED,
            corlith_entity::HOOK_DELETED,
        ]
        .map(|hook| (hook.to_owned(), false)),
    );
    names
}

#[test]
fn every_hook_the_entity_crate_fires_is_classified() {
    let policy = HookPolicy::new();
    let plugin = name("spy");
    let (t, b, f) = (name("content"), name("article"), name("body"));
    let names = entity_crate_hooks(&t, &b, &f);
    assert!(names.len() > 60, "{}", names.len());
    for (hook, typed) in names {
        match policy.classify(&plugin, &hook) {
            Classification::Class(class) if typed => {
                assert_eq!(class.data, Data::Entity(t.clone()), "{hook}");
                assert_eq!(
                    class.read_capability(),
                    Some(Capability::EntityRead(t.clone())),
                    "{hook}"
                );
            }
            Classification::Refused(_) if !typed => {}
            other => panic!("{hook} (typed: {typed}) is {other:?}"),
        }
    }
    // A plugin whose id equals an entity type or a core namespace cannot claim those
    // hooks as its own.
    for id in ["entity", "subtype", "field", "field_type", "page"] {
        for (hook, _) in entity_crate_hooks(&t, &b, &f) {
            assert!(
                !matches!(
                    policy.classify(&name(id), &hook),
                    Classification::Class(ref class) if class.data == Data::Own
                ),
                "{id}: {hook}"
            );
        }
    }
}

#[test]
fn the_broker_is_never_looser_than_the_key_value_store() {
    let broker = Limits::default();
    let store = KvLimits::default();
    assert!(broker.max_kv_key_bytes <= store.max_key_bytes);
    assert!(broker.max_kv_key_bytes <= corlith_entity::MAX_KV_KEY_BYTES);
    // The broker measures values as stored (a JSON string), like the store.
    assert!(broker.max_kv_value_bytes <= store.max_value_bytes);
    assert!(broker.max_kv_list <= store.max_list);
}

fn plugin_id() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,63}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Every id a manifest accepts yields a valid namespace of at most 64 characters;
    /// longer ids are refused, never truncated.
    #[test]
    fn namespaces_are_length_safe(id in plugin_id()) {
        let id = name(&id);
        match kv_namespace(&id) {
            Ok(namespace) => {
                prop_assert!(id.as_str().len() <= MAX_ID_LEN);
                prop_assert!(namespace.as_str().len() <= MachineName::MAX_LEN);
                prop_assert_eq!(
                    namespace.as_str().strip_prefix(KV_NAMESPACE_PREFIX),
                    Some(id.as_str())
                );
            }
            Err(_) => prop_assert!(id.as_str().len() > MAX_ID_LEN),
        }
    }

    /// Distinct ids never share a namespace.
    #[test]
    fn namespaces_are_collision_free(ids in prop::collection::btree_set(plugin_id(), 1..40)) {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for id in ids {
            if let Ok(namespace) = kv_namespace(&name(&id))
                && let Some(other) = seen.insert(namespace.to_string(), id.clone())
            {
                prop_assert!(false, "{} and {} share {}", other, id, namespace);
            }
        }
    }
}

#[test]
fn the_longest_ids_still_have_a_namespace() {
    let longest = "a".repeat(MAX_ID_LEN);
    assert_eq!(
        kv_namespace(&name(&longest)).expect("fits").as_str().len(),
        MachineName::MAX_LEN
    );
    assert!(kv_namespace(&name(&format!("{longest}a"))).is_err());
    let ids: BTreeSet<String> = ["a", "a_b", "ab", "a_"].map(str::to_owned).into();
    let namespaces: BTreeSet<String> = ids
        .iter()
        .map(|id| kv_namespace(&name(id)).expect("ok").to_string())
        .collect();
    assert_eq!(ids.len(), namespaces.len());
}
