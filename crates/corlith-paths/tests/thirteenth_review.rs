//! Exploit tests for the thirteenth security review, paths side, on every backend. Each test
//! failed against the code the review read and passes with its fix.

use corlith_core::Error;
use corlith_db::Db;
use corlith_paths::schema::NO_LANGUAGE;
use corlith_paths::store::{self, AliasRequest, PathStore, RedirectWrite, StoredTarget};
use corlith_paths::{SCHEMA, Status};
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

async fn redirect(store: &PathStore, language: &str, source: &str) -> Result<(), Error> {
    let mut tx = store.db().begin_write().await.expect("tx");
    let saved = store::save_redirect(
        &mut tx,
        &RedirectWrite {
            id: None,
            language: language.into(),
            source: source.into(),
            target: StoredTarget::Path {
                path: "/elsewhere".into(),
            },
            status: Status::Moved,
        },
    )
    .await;
    match &saved {
        Ok(_) => tx.commit().await.expect("commit"),
        Err(_) => tx.rollback().await.expect("rollback"),
    }
    saved.map(drop)
}

/// D4: a translation's alias in a language could take a path another item holds site-wide
/// (every link to that item in the language goes there, and language aliases are resolved
/// first), and a site-wide alias could take a path another item holds in a language.
#[corlith_db::test]
async fn d4_a_translation_alias_cannot_take_another_items_address(db: Db) {
    let store = store(db).await;
    let (x, y) = (Uuid::now_v7(), Uuid::now_v7());
    assert_eq!(assign(&store, x, NO_LANGUAGE, "/pricing").await, "/pricing");
    // Y's French translation asks for X's address: it gets another one.
    let taken = assign(&store, y, "fr", "/pricing").await;
    assert_ne!(
        taken, "/pricing",
        "D4: a French alias took another item's address"
    );
    let hit = store
        .alias_at("fr", "/pricing")
        .await
        .expect("lookup")
        .map(|alias| alias.entity_id);
    assert_ne!(hit, Some(y));
    // The same item may use its own site-wide path in a language.
    assert_eq!(assign(&store, x, "fr", "/pricing").await, "/pricing");
    // The reverse: a site-wide alias may not take a path another item holds in a language.
    assert_eq!(assign(&store, y, "de", "/angebot").await, "/angebot");
    assert_ne!(
        assign(&store, x, NO_LANGUAGE, "/angebot").await,
        "/angebot",
        "D4: a site-wide alias took a path another item holds in German"
    );
    // A manual redirect site-wide blocks a language alias at its path too (aliases are
    // resolved before redirects, so the alias would silently replace it).
    redirect(&store, NO_LANGUAGE, "/old-offer")
        .await
        .expect("redirect");
    assert_ne!(assign(&store, y, "fr", "/old-offer").await, "/old-offer");
    // And a redirect is refused at a path that is a page in a language reached from it.
    let z = Uuid::now_v7();
    assert_eq!(assign(&store, z, NO_LANGUAGE, "/terms").await, "/terms");
    let refused = redirect(&store, "fr", "/terms").await;
    assert!(refused.is_err(), "{refused:?}");
    let refused = redirect(&store, NO_LANGUAGE, "/angebot").await;
    assert!(refused.is_err(), "{refused:?}");
}
