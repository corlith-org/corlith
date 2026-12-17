//! Exploit tests for the fourteenth security review, paths side, on every backend. Each test
//! failed against the code the review read and passes with its fix.

use std::collections::BTreeMap;

use corlith_db::sea_query::Query;
use corlith_db::{Db, Timestamp};
use corlith_paths::SCHEMA;
use corlith_paths::schema::{ALIASES, NO_LANGUAGE};
use corlith_paths::store::{self, AliasRequest, PathStore};
use uuid::Uuid;

async fn store(db: Db) -> PathStore {
    db.migrate(SCHEMA).await.expect("paths schema");
    PathStore::new(db)
}

async fn assign(store: &PathStore, id: Uuid, language: &str, path: &str) -> String {
    let mut tx = store.db().begin_write().await.expect("tx");
    let change = store::assign_alias(
        &mut tx,
        &AliasRequest {
            entity_type: "content".into(),
            entity_id: id,
            language: language.into(),
            path: path.into(),
            manual: true,
            sources: Vec::new(),
            leave_redirect: true,
            displace: false,
            keep_redirects: 10,
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    change.current.path
}

/// Every (path → items) where one path names two items in slots that reach each other: the
/// site-wide slot and any language's (a language's own slot is unique by its key).
async fn crossing(store: &PathStore) -> BTreeMap<String, Vec<(String, Uuid)>> {
    let rows: Vec<(String, String, Uuid)> = store
        .db()
        .fetch_all(
            &Query::select()
                .columns(["path", "language", "entity_id"])
                .from(ALIASES)
                .to_owned(),
        )
        .await
        .expect("aliases");
    let mut by_path: BTreeMap<String, Vec<(String, Uuid)>> = BTreeMap::new();
    for (path, language, id) in rows {
        by_path.entry(path).or_default().push((language, id));
    }
    by_path.retain(|_, held| {
        held.iter()
            .any(|(slot, id)| slot == NO_LANGUAGE && held.iter().any(|(_, other)| other != id))
    });
    by_path
}

// -- E7 -------------------------------------------------------------------------------------

/// E7: the cross-slot uniqueness of D4 was check-then-insert against a key on
/// `(language, path)` only, so on Postgres and MySQL/MariaDB a site-wide write and a language
/// write of the same path for two items, at the same moment, could both commit.
#[corlith_db::test]
async fn e7_concurrent_writes_never_give_one_path_to_two_items(db: Db) {
    let store = store(db).await;
    let mut tasks = Vec::new();
    for round in 0..50 {
        let path = format!("/pricing-{round}");
        for language in [NO_LANGUAGE, "fr"] {
            let store = store.clone();
            let path = path.clone();
            tasks.push(tokio::spawn(async move {
                assign(&store, Uuid::now_v7(), language, &path).await
            }));
        }
    }
    for task in tasks {
        task.await.expect("joined");
    }
    let crossing = crossing(&store).await;
    assert!(
        crossing.is_empty(),
        "E7: concurrent writes gave {} paths to two items each, first {:?}",
        crossing.len(),
        crossing.iter().next()
    );
    assert!(store.collisions().await.expect("checked").is_empty());
}

// -- E8 -------------------------------------------------------------------------------------

/// E8: aliases written before the D4 fix may name one path for two items across slots;
/// nothing found or reported them (and a language's slot silently wins).
#[corlith_db::test]
async fn e8_collisions_stored_before_d4_are_reported(db: Db) {
    let store = store(db).await;
    let (x, y, z) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    assert_eq!(assign(&store, x, NO_LANGUAGE, "/pricing").await, "/pricing");
    assert_eq!(assign(&store, z, NO_LANGUAGE, "/fine").await, "/fine");
    assert_eq!(assign(&store, z, "fr", "/fine").await, "/fine");
    // As an older release wrote it: Y's French alias at X's site-wide path.
    let at = Timestamp::now();
    store
        .db()
        .execute(
            &Query::insert()
                .into_table(ALIASES)
                .columns([
                    "id",
                    "language",
                    "path",
                    "entity_type",
                    "entity_id",
                    "manual",
                    "created_at",
                    "updated_at",
                ])
                .values([
                    Uuid::now_v7().into(),
                    "fr".into(),
                    "/pricing".into(),
                    "content".into(),
                    y.into(),
                    true.into(),
                    at.into(),
                    at.into(),
                ])
                .expect("values")
                .to_owned(),
        )
        .await
        .expect("an old collision");
    let found = store.collisions().await.expect("checked");
    assert_eq!(found.len(), 1, "E8: {found:?}");
    let collision = &found[0];
    assert_eq!(collision.path, "/pricing");
    let mut items: Vec<Uuid> = collision
        .held
        .iter()
        .filter_map(|held| held.entity_id)
        .collect();
    items.sort_unstable();
    let mut expected = vec![x, y];
    expected.sort_unstable();
    assert_eq!(items, expected);
    // The same item in two slots is no collision; nothing is changed by looking.
    assert_eq!(
        store
            .alias_at("fr", "/pricing")
            .await
            .expect("lookup")
            .map(|alias| alias.entity_id),
        Some(y)
    );
}
