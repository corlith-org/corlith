//! The storage rules on every database backend (`TEST_DATABASE_URL`): one alias per item,
//! suffixes on collision, redirects left behind, no redirect on an alias, loop and chain
//! refusal, pruning, metadata and batched hit counts.

use corlith_core::Error;
use corlith_db::Db;
use corlith_paths::config::ItemMeta;
use corlith_paths::redirect::MAX_HOPS;
use corlith_paths::schema::NO_LANGUAGE;
use corlith_paths::store::{
    self, AliasRequest, PathStore, RedirectWrite, StoredTarget, assign_alias, check_chain,
};
use corlith_paths::{SCHEMA, Status};
use uuid::Uuid;

async fn store(db: Db) -> PathStore {
    db.migrate(SCHEMA).await.expect("paths schema");
    PathStore::new(db)
}

fn request(id: Uuid, path: &str, manual: bool) -> AliasRequest {
    AliasRequest {
        entity_type: "content".into(),
        entity_id: id,
        langcode: NO_LANGUAGE.into(),
        path: path.into(),
        manual,
    }
}

async fn assign(store: &PathStore, id: Uuid, path: &str, manual: bool) -> store::AliasChange {
    let mut tx = store.db().begin_write().await.expect("tx");
    let change = assign_alias(&mut tx, &request(id, path, manual))
        .await
        .expect("assigned");
    tx.commit().await.expect("commit");
    change
}

fn path(path: &str) -> StoredTarget {
    StoredTarget::Path { path: path.into() }
}

async fn save(
    store: &PathStore,
    source: &str,
    target: StoredTarget,
) -> Result<store::Redirect, Error> {
    let mut tx = store.db().begin_write().await.expect("tx");
    let saved = store::save_redirect(
        &mut tx,
        &RedirectWrite {
            id: None,
            langcode: NO_LANGUAGE.into(),
            source: source.into(),
            target,
            status: Status::Moved,
        },
    )
    .await;
    match &saved {
        Ok(_) => tx.commit().await.expect("commit"),
        Err(_) => tx.rollback().await.expect("rollback"),
    }
    saved
}

fn field_error(error: &Error, field: &str) -> String {
    match error {
        Error::Validation(errors) => errors.get(field).join(" "),
        other => panic!("not a validation error: {other}"),
    }
}

#[corlith_db::test]
async fn aliases_are_unique_with_suffixes(db: Db) {
    let store = store(db).await;
    let (a, b, c) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    assert_eq!(
        assign(&store, a, "/about", false).await.current.path,
        "/about"
    );
    assert_eq!(
        assign(&store, b, "/about", false).await.current.path,
        "/about-2"
    );
    assert_eq!(
        assign(&store, c, "/about", true).await.current.path,
        "/about-3"
    );
    // Re-assigning the same path to the holder is no change (no suffix, no redirect).
    let same = assign(&store, a, "/about", true).await;
    assert_eq!(same.current.path, "/about");
    assert!(!same.moved() && same.current.manual);
    assert_eq!(
        store
            .alias_at(NO_LANGUAGE, "/about")
            .await
            .expect("read")
            .map(|x| x.entity_id),
        Some(a)
    );
    let of = store
        .aliases_of("content", &[a, b, c, Uuid::now_v7()], NO_LANGUAGE)
        .await
        .expect("read");
    assert_eq!(of.len(), 3);
    assert_eq!(of[&c], "/about-3");
    let listed = store.list_aliases("about-", 0, 50).await.expect("list");
    assert_eq!(listed.total, 2);
    assert_eq!(listed.items[0].path, "/about-2");
}

#[corlith_db::test]
async fn a_changed_alias_redirects_to_the_item(db: Db) {
    let store = store(db).await;
    let item = Uuid::now_v7();
    assign(&store, item, "/old", false).await;
    let change = assign(&store, item, "/new", false).await;
    assert!(change.moved());
    let redirect = store
        .redirect_at(NO_LANGUAGE, "/old")
        .await
        .expect("read")
        .expect("left behind");
    assert!(redirect.automatic);
    assert_eq!(redirect.status, Status::Moved);
    assert_eq!(
        redirect.target,
        StoredTarget::Item {
            entity_type: "content".into(),
            id: item
        }
    );
    // Changing again: both old paths point at the item, never at each other (no chain).
    assign(&store, item, "/newer", false).await;
    for old in ["/old", "/new"] {
        let redirect = store
            .redirect_at(NO_LANGUAGE, old)
            .await
            .expect("read")
            .expect("kept");
        assert!(matches!(redirect.target, StoredTarget::Item { id, .. } if id == item));
    }
    // Going back to an old path makes it a page again (its redirect is gone).
    assign(&store, item, "/old", false).await;
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/old")
            .await
            .expect("read")
            .is_none()
    );
    // Another item may take a path an automatic redirect held.
    let other = Uuid::now_v7();
    assert_eq!(
        assign(&store, other, "/new", false).await.current.path,
        "/new"
    );
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/new")
            .await
            .expect("read")
            .is_none()
    );
}

#[corlith_db::test]
async fn manual_redirects_keep_their_paths(db: Db) {
    let store = store(db).await;
    save(&store, "/promo", path("/sale")).await.expect("saved");
    // An alias does not take a manually managed redirect's path.
    let item = Uuid::now_v7();
    assert_eq!(
        assign(&store, item, "/promo", false).await.current.path,
        "/promo-2"
    );
    // And a redirect cannot take an alias's path.
    let error = save(&store, "/promo-2", path("/x"))
        .await
        .expect_err("refused");
    assert!(field_error(&error, "source").contains("address of a page"));
    let error = save(&store, "/promo", path("/y")).await.expect_err("taken");
    assert!(field_error(&error, "source").contains("already redirects"));
}

#[corlith_db::test]
async fn loops_and_long_chains_are_refused(db: Db) {
    let store = store(db).await;
    let error = save(&store, "/a", path("/a")).await.expect_err("self loop");
    assert!(field_error(&error, "target").contains("loop"));
    save(&store, "/a", path("/b")).await.expect("a → b");
    save(&store, "/b", path("/c?x=1")).await.expect("b → c");
    let error = save(&store, "/c", path("/a")).await.expect_err("loop");
    assert!(field_error(&error, "target").contains("loop"), "{error}");
    // A chain: /h0 → /h1 → … is refused once it would be longer than allowed.
    for n in 1..MAX_HOPS {
        save(&store, &format!("/h{n}"), path(&format!("/h{}", n + 1)))
            .await
            .expect("hop");
    }
    save(&store, "/h0", path("/h1"))
        .await
        .expect("still within the bound");
    let error = save(&store, "/start", path("/h0"))
        .await
        .expect_err("too long");
    assert!(field_error(&error, "target").contains("chain"), "{error}");
    // Editing a redirect onto a loop is refused too.
    let mut tx = store.db().begin_write().await.expect("tx");
    let error = check_chain(&mut tx, NO_LANGUAGE, "/b", &path("/a"))
        .await
        .expect_err("loop");
    assert!(field_error(&error, "target").contains("loop"));
    tx.rollback().await.expect("rollback");
    // External and item targets end a chain.
    save(
        &store,
        "/out",
        StoredTarget::Url {
            url: "https://example.org/".into(),
        },
    )
    .await
    .expect("external");
}

#[corlith_db::test]
async fn removing_forgetting_and_pruning(db: Db) {
    let store = store(db).await;
    let item = Uuid::now_v7();
    assign(&store, item, "/gone", false).await;
    let mut tx = store.db().begin_write().await.expect("tx");
    let removed = store::remove_alias(&mut tx, "content", item, NO_LANGUAGE, true)
        .await
        .expect("removed");
    tx.commit().await.expect("commit");
    assert_eq!(removed.map(|a| a.path).as_deref(), Some("/gone"));
    assert!(
        store
            .alias_of("content", item, NO_LANGUAGE)
            .await
            .expect("read")
            .is_none()
    );
    let redirect = store
        .redirect_at(NO_LANGUAGE, "/gone")
        .await
        .expect("read")
        .expect("kept");
    assert!(redirect.automatic);

    // Hits are added in batches.
    let at = chrono::Utc::now();
    store
        .record_hits(&[(redirect.id, 3, at)])
        .await
        .expect("hits");
    store
        .record_hits(&[(redirect.id, 2, at)])
        .await
        .expect("hits");
    let counted = store
        .redirect(redirect.id)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(counted.hits, 5);
    assert!(counted.last_used_at.is_some());

    // Pruning removes automatic redirects unused since the cutoff, never manual ones.
    save(&store, "/manual", path("/elsewhere"))
        .await
        .expect("manual");
    let mut tx = store.db().begin_write().await.expect("tx");
    let future = at + chrono::TimeDelta::days(1);
    assert_eq!(
        store::prune_automatic(&mut tx, future)
            .await
            .expect("pruned"),
        1
    );
    tx.commit().await.expect("commit");
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/gone")
            .await
            .expect("read")
            .is_none()
    );
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/manual")
            .await
            .expect("read")
            .is_some()
    );

    // Forgetting an item removes its alias, the redirects to it and its metadata.
    assign(&store, item, "/back", false).await;
    assign(&store, item, "/again", false).await;
    let mut tx = store.db().begin_write().await.expect("tx");
    store::set_metadata(
        &mut tx,
        "content",
        item,
        &ItemMeta {
            title: "T".into(),
            description: "D".into(),
            noindex: true,
        },
    )
    .await
    .expect("metadata");
    tx.commit().await.expect("commit");
    assert_eq!(
        store.metadata(item).await.expect("read").map(|m| m.noindex),
        Some(true)
    );
    assert!(
        store
            .noindexed(&[item])
            .await
            .expect("read")
            .contains(&item)
    );
    let mut tx = store.db().begin_write().await.expect("tx");
    store::forget_item(&mut tx, "content", item)
        .await
        .expect("forgotten");
    tx.commit().await.expect("commit");
    assert!(
        store
            .alias_of("content", item, NO_LANGUAGE)
            .await
            .expect("read")
            .is_none()
    );
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/back")
            .await
            .expect("read")
            .is_none()
    );
    assert!(store.metadata(item).await.expect("read").is_none());
}

#[corlith_db::test]
async fn redirects_are_listed_and_deleted(db: Db) {
    let store = store(db).await;
    let saved = save(
        &store,
        "/x",
        StoredTarget::Url {
            url: "https://example.org/x".into(),
        },
    )
    .await
    .expect("saved");
    save(&store, "/y", path("/z")).await.expect("saved");
    let listed = store
        .list_redirects("example.org", 0, 10)
        .await
        .expect("list");
    assert_eq!(listed.total, 1);
    assert_eq!(listed.items[0].id, saved.id);
    assert_eq!(
        store.list_redirects("", 0, 10).await.expect("list").total,
        2
    );
    let mut tx = store.db().begin_write().await.expect("tx");
    let deleted = store::delete_redirect(&mut tx, saved.id)
        .await
        .expect("deleted");
    tx.commit().await.expect("commit");
    assert_eq!(deleted.map(|r| r.source).as_deref(), Some("/x"));
    assert!(store.redirect(saved.id).await.expect("read").is_none());
}
