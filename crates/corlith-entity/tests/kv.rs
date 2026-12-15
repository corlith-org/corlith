mod common;

use common::{migrate, name};
use corlith_core::Error;
use corlith_db::Db;
use corlith_entity::{KvLimits, KvStore, KvUsage};
use serde_json::json;

async fn store(db: Db) -> KvStore {
    migrate(&db).await;
    KvStore::new(db)
}

#[corlith_db::test]
async fn basic_operations(db: Db) {
    let kv = store(db).await.namespace(name("counter"));
    assert_eq!(kv.name().as_str(), "counter");
    assert_eq!(kv.get("hits").await.expect("get"), None);
    kv.set("hits", &json!(1)).await.expect("set");
    kv.set("hits", &json!({ "n": 2 })).await.expect("overwrite");
    assert_eq!(kv.get("hits").await.expect("get"), Some(json!({ "n": 2 })));
    kv.set("hits.daily", &json!([])).await.expect("set");
    kv.set("misses", &json!(null)).await.expect("set null");
    assert_eq!(kv.get("misses").await.expect("get"), Some(json!(null)));
    assert_eq!(kv.keys("hits").await.expect("keys"), ["hits", "hits.daily"]);
    assert_eq!(kv.keys("").await.expect("keys").len(), 3);
    assert!(kv.delete("hits").await.expect("delete"));
    assert!(!kv.delete("hits").await.expect("delete again"));
    assert_eq!(kv.clear().await.expect("clear"), 2);
    assert!(kv.keys("").await.expect("keys").is_empty());
}

#[corlith_db::test]
async fn namespaces_are_isolated(db: Db) {
    let store = store(db).await;
    // Names chosen so one is a prefix of the other and LIKE-style wildcards would leak.
    let a = store.namespace(name("plugin"));
    let b = store.namespace(name("plugin_x"));
    let c = store.namespace(name("pluginx"));
    a.set("secret", &json!("a")).await.expect("set");
    b.set("secret", &json!("b")).await.expect("set");
    b.set("only_b", &json!(true)).await.expect("set");
    c.set("%", &json!("percent")).await.expect("set");
    c.set("_", &json!("underscore")).await.expect("set");

    assert_eq!(a.get("secret").await.expect("get"), Some(json!("a")));
    assert_eq!(b.get("secret").await.expect("get"), Some(json!("b")));
    assert_eq!(a.get("only_b").await.expect("get"), None);
    assert_eq!(a.keys("").await.expect("keys"), ["secret"]);
    assert!(
        !a.delete("only_b").await.expect("delete"),
        "cannot delete across namespaces"
    );
    assert_eq!(b.get("only_b").await.expect("get"), Some(json!(true)));

    // Prefixes are literal.
    assert_eq!(c.keys("%").await.expect("keys"), ["%"]);
    assert_eq!(c.keys("_").await.expect("keys"), ["_"]);
    assert!(a.keys("%").await.expect("keys").is_empty());

    assert_eq!(a.clear().await.expect("clear"), 1);
    assert_eq!(
        b.keys("").await.expect("keys").len(),
        2,
        "other namespaces untouched"
    );
    assert_eq!(
        store
            .delete_namespace(&name("plugin_x"))
            .await
            .expect("drop"),
        2
    );
    assert_eq!(c.keys("").await.expect("keys").len(), 2);
    assert_eq!(
        store.delete_namespace(&name("nobody")).await.expect("drop"),
        0
    );
}

#[corlith_db::test]
async fn limits_are_enforced(db: Db) {
    migrate(&db).await;
    assert_eq!(KvStore::new(db.clone()).limits(), KvLimits::default());
    let limits = KvLimits {
        max_key_bytes: 8,
        max_value_bytes: 16,
        max_list: 2,
        ..KvLimits::default()
    };
    let store = KvStore::with_limits(db, limits);
    assert_eq!(store.limits(), limits);
    let kv = store.namespace(name("tiny"));

    let key_error = |result: corlith_core::Result<()>| matches!(result, Err(Error::Validation(errors)) if !errors.get("key").is_empty());
    assert!(key_error(kv.set("", &json!(1)).await));
    assert!(key_error(kv.set("123456789", &json!(1)).await));
    assert!(
        key_error(kv.set("ééééé", &json!(1)).await),
        "limit counts bytes"
    );
    assert!(key_error(kv.set("a\nb", &json!(1)).await));
    // MySQL and MariaDB ignore trailing spaces in comparisons, so they are refused everywhere.
    assert!(key_error(kv.set("a ", &json!(1)).await));
    kv.set(" a", &json!(1))
        .await
        .expect("a leading space is fine");
    assert!(kv.delete(" a").await.expect("deleted"));
    assert!(key_error(kv.get("").await.map(|_| ())));
    assert!(key_error(kv.delete("123456789").await.map(|_| ())));
    kv.set("12345678", &json!(1)).await.expect("key at limit");

    // `"0123456789abcd"` is exactly 16 bytes of JSON.
    kv.set("v", &json!("0123456789abcd"))
        .await
        .expect("value at limit");
    assert!(matches!(
        kv.set("v", &json!("0123456789abcde")).await,
        Err(Error::Validation(errors)) if errors.get("value")[0].contains("17 bytes")
    ));

    kv.set("w", &json!(0)).await.expect("set");
    assert_eq!(
        kv.keys("").await.expect("keys"),
        ["12345678", "v"],
        "list is capped"
    );
}

#[corlith_db::test]
async fn namespace_quotas_cap_keys_and_bytes_and_deleting_frees_them(db: Db) {
    migrate(&db).await;
    let limits = KvLimits {
        max_keys: 3,
        max_namespace_bytes: 40,
        ..KvLimits::default()
    };
    let store = KvStore::with_limits(db, limits);
    let kv = store.namespace(name("quota"));
    let full = |result: corlith_core::Result<()>| {
        matches!(result, Err(Error::Validation(errors))
            if errors.iter().any(|(_, messages)| messages.iter().any(|m| m.contains("quota") || m.contains("full"))))
    };

    // Keys: "a" + `1` is 2 bytes; three keys fit, a fourth does not.
    for key in ["a", "b", "c"] {
        kv.set(key, &json!(1)).await.expect("within quota");
    }
    assert_eq!(
        kv.usage().await.expect("usage"),
        KvUsage { keys: 3, bytes: 6 }
    );
    assert!(full(kv.set("d", &json!(1)).await));
    assert_eq!(kv.get("d").await.expect("get"), None, "nothing written");
    // Overwriting an existing key adds no key.
    kv.set("a", &json!(2)).await.expect("overwrite");
    // Deleting frees a key.
    assert!(kv.delete("c").await.expect("deleted"));
    kv.set("d", &json!(1)).await.expect("freed");

    // Bytes: 40 at most, counting key plus JSON value.
    assert!(full(kv.set("b", &json!("x".repeat(40))).await));
    kv.set("b", &json!("x".repeat(32)))
        .await
        .expect("fits exactly");
    assert_eq!(kv.usage().await.expect("usage").bytes, 2 + 35 + 2);
    assert!(
        full(kv.set("a", &json!(222)).await),
        "growing past the quota"
    );
    kv.set("b", &json!("")).await.expect("shrinking is fine");

    // Other namespaces have their own quota; clearing frees everything.
    store
        .namespace(name("other"))
        .set("a", &json!(1))
        .await
        .expect("separate quota");
    assert_eq!(kv.clear().await.expect("clear"), 3);
    assert_eq!(kv.usage().await.expect("usage"), KvUsage::default());
    kv.set("z", &json!(1)).await.expect("usable again");
}

#[corlith_db::test]
async fn namespace_quotas_hold_under_concurrent_writers(db: Db) {
    migrate(&db).await;
    let limits = KvLimits {
        max_keys: 5,
        ..KvLimits::default()
    };
    let store = KvStore::with_limits(db, limits);
    let mut tasks = Vec::new();
    for index in 0..16 {
        let kv = store.namespace(name("busy"));
        tasks.push(tokio::spawn(async move {
            kv.set(&format!("k{index}"), &json!(index)).await
        }));
    }
    let mut written = 0;
    for task in tasks {
        match task.await.expect("task") {
            Ok(()) => written += 1,
            Err(Error::Validation(_)) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(written, 5);
    let kv = store.namespace(name("busy"));
    assert_eq!(kv.keys("").await.expect("keys").len(), 5);
    assert_eq!(kv.usage().await.expect("usage").keys, 5);
}
