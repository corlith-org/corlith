//! Exploit tests for the fifteenth security review, paths side, on every backend.

use corlith_db::sea_query::Query;
use corlith_db::{Db, Timestamp};
use corlith_paths::SCHEMA;
use corlith_paths::schema::{ALIASES, NO_LANGUAGE};
use corlith_paths::store::PathStore;
use uuid::Uuid;

/// F19: `collisions` grouped paths by their count of rows, so one item's own aliases at one
/// path in two slots (no collision) filled the query's limit and a real collision past it got
/// an all-clear. Now only paths of two items or more are read.
#[corlith_db::test]
async fn f19_an_items_own_aliases_do_not_hide_a_real_collision(db: Db) {
    db.migrate(SCHEMA).await.expect("paths schema");
    let store = PathStore::new(db);
    let at = Timestamp::now();
    let mut rows = Vec::new();
    // More self-pairs than the query's limit (500 × 4), before the real one alphabetically.
    for n in 0..2_100 {
        let id = Uuid::now_v7();
        for langcode in [NO_LANGUAGE, "fr"] {
            rows.push((format!("/a{n:05}"), langcode, id));
        }
    }
    rows.push(("/zz".to_owned(), NO_LANGUAGE, Uuid::now_v7()));
    rows.push(("/zz".to_owned(), "fr", Uuid::now_v7()));
    for chunk in rows.chunks(500) {
        let mut insert = Query::insert();
        insert.into_table(ALIASES).columns([
            "id",
            "langcode",
            "path",
            "entity_type",
            "entity_id",
            "manual",
            "created_at",
            "updated_at",
        ]);
        for (path, langcode, id) in chunk {
            insert
                .values([
                    Uuid::now_v7().into(),
                    (*langcode).into(),
                    path.as_str().into(),
                    "content".into(),
                    (*id).into(),
                    true.into(),
                    at.into(),
                    at.into(),
                ])
                .expect("values");
        }
        store.db().execute(&insert).await.expect("aliases");
    }
    let found = store.collisions().await.expect("checked");
    assert_eq!(
        found.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
        ["/zz"],
        "F19: a real collision past the limit got an all-clear"
    );
}
