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
        language: NO_LANGUAGE.into(),
        path: path.into(),
        manual,
        sources: Vec::new(),
        leave_redirect: true,
        displace: false,
        keep_redirects: 10,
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
    save_in(store, None, NO_LANGUAGE, source, target).await
}

/// [`save`] in the slot `language` of a site whose language without a prefix is `unprefixed`.
async fn save_in(
    store: &PathStore,
    unprefixed: Option<&str>,
    language: &str,
    source: &str,
    target: StoredTarget,
) -> Result<store::Redirect, Error> {
    let mut tx = store.db().begin_write().await.expect("tx");
    let saved = store::save_redirect_in(
        &mut tx,
        unprefixed,
        &RedirectWrite {
            id: None,
            language: language.into(),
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
    // Nor is asking again for the one another item has: the number stays, and nothing redirects.
    let again = assign(&store, b, "/about", false).await;
    assert_eq!(again.current.path, "/about-2");
    let itself = store.redirect_at(NO_LANGUAGE, "/about-2").await;
    assert_eq!(itself.expect("read"), None);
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
    // Another item does not take a path the item's automatic redirect holds (twentieth review
    // L3): it gets the next free one, and the old address keeps leading to the item.
    let other = Uuid::now_v7();
    assert_eq!(
        assign(&store, other, "/new", false).await.current.path,
        "/new-2"
    );
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/new")
            .await
            .expect("read")
            .is_some()
    );
    // Only an alias that may displace it takes it (the redirect is deleted and reported).
    let mut tx = store.db().begin_write().await.expect("tx");
    let change = assign_alias(
        &mut tx,
        &AliasRequest {
            displace: true,
            ..request(other, "/new", true)
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    assert_eq!(change.current.path, "/new");
    let displaced: Vec<String> = change
        .displaced
        .into_iter()
        .map(|redirect| redirect.source)
        .collect();
    assert_eq!(displaced, ["/new"]);
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/new")
            .await
            .expect("read")
            .is_none()
    );
}

/// Twentieth review L4 and L1: the automatic redirects an item's moves leave are capped (the
/// newest kept), each keeps the sources of the alias it was, and an alias whose old path named
/// a title no longer public leaves none.
#[corlith_db::test]
async fn automatic_redirects_are_capped_and_keep_their_sources(db: Db) {
    let store = store(db).await;
    let item = Uuid::now_v7();
    let parent = Uuid::now_v7();
    let mut tx = store.db().begin_write().await.expect("tx");
    assign_alias(
        &mut tx,
        &AliasRequest {
            sources: vec![parent],
            keep_redirects: 2,
            ..request(item, "/parent/a", false)
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    for path in ["/b", "/c", "/d"] {
        let mut tx = store.db().begin_write().await.expect("tx");
        assign_alias(
            &mut tx,
            &AliasRequest {
                keep_redirects: 2,
                ..request(item, path, false)
            },
        )
        .await
        .expect("assigned");
        tx.commit().await.expect("commit");
    }
    let mut kept: Vec<String> = store
        .list_redirects("", 0, 50)
        .await
        .expect("listed")
        .items
        .into_iter()
        .map(|redirect| redirect.source)
        .collect();
    kept.sort();
    assert_eq!(kept, ["/b", "/c"]);
    // The first move's redirect named the parent; it is gone with the cap, so check a fresh one.
    let other = Uuid::now_v7();
    let mut tx = store.db().begin_write().await.expect("tx");
    assign_alias(
        &mut tx,
        &AliasRequest {
            sources: vec![parent],
            ..request(other, "/parent/x", false)
        },
    )
    .await
    .expect("assigned");
    assign_alias(&mut tx, &request(other, "/x", false))
        .await
        .expect("assigned");
    tx.commit().await.expect("commit");
    let left = store
        .redirect_at(NO_LANGUAGE, "/parent/x")
        .await
        .expect("read")
        .expect("left");
    assert_eq!(left.sources, [parent]);
    let mut tx = store.db().begin_write().await.expect("tx");
    assign_alias(
        &mut tx,
        &AliasRequest {
            leave_redirect: false,
            ..request(other, "/y", false)
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/x")
            .await
            .expect("read")
            .is_none()
    );
}

/// Twentieth review L5: a language's URL prefix is claimed with every path under it — no
/// alias (whatever its suffix) nor redirect is stored there, and the claim is refused over an
/// address already there.
#[corlith_db::test]
async fn a_claim_below_a_prefix_holds_every_path_under_it(db: Db) {
    use corlith_paths::store::{Claim, claim_paths};
    let store = store(db).await;
    let fr = Claim {
        path: "/fr".into(),
        parameter: false,
        feed: false,
        below: true,
    };
    let held = Uuid::now_v7();
    assign(&store, held, "/de/held", true).await;
    let mut tx = store.db().begin_write().await.expect("tx");
    claim_paths(&mut tx, "language.fr", Some(&fr))
        .await
        .expect("claimed");
    tx.commit().await.expect("commit");
    for path in ["/fr", "/fr/x", "/fr/x/y"] {
        let mut tx = store.db().begin_write().await.expect("tx");
        let refused = assign_alias(&mut tx, &request(Uuid::now_v7(), path, true)).await;
        assert!(matches!(refused, Err(Error::Validation(_))), "{path}");
    }
    assert!(save(&store, "/fr/old", path("/x")).await.is_err());
    assert_eq!(
        assign(&store, Uuid::now_v7(), "/fresh", false)
            .await
            .current
            .path,
        "/fresh"
    );
    let de = Claim {
        path: "/de".into(),
        ..fr
    };
    let mut tx = store.db().begin_write().await.expect("tx");
    assert!(
        claim_paths(&mut tx, "language.de", Some(&de))
            .await
            .is_err()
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
    let error = check_chain(&mut tx, None, NO_LANGUAGE, "/b", &path("/a"))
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

/// Exploit (seventy-eighth review, traced after it): a target is not spelled as a source is. A
/// visit to `/fr/news` is one to `/news` in French, so a site-wide redirect from `/news` to it
/// answers itself for ever; so does one from an address with a number to that very address.
#[corlith_db::test]
async fn a_loop_through_a_language_or_a_number_is_refused(db: Db) {
    use corlith_paths::store::{Claim, claim_paths};
    let store = store(db).await;
    let fr = Claim {
        path: "/fr".into(),
        parameter: false,
        feed: false,
        below: true,
    };
    let mut tx = store.db().begin_write().await.expect("tx");
    claim_paths(&mut tx, "language.fr", Some(&fr))
        .await
        .expect("claimed");
    tx.commit().await.expect("commit");

    for (source, target) in [
        ("/news", "/fr/news"),
        ("/news", "/FR/News/?x=1#top"),
        ("/caf\u{e9}", "/fr/caf%C3%A9/"),
        ("/blog?p=12", "/blog?p=12"),
        ("/blog?p=12", "/fr/blog?page_id=12&x=1"),
        ("/?p=12", "/fr?p=12"),
    ] {
        let error = save(&store, source, path(target)).await.expect_err(target);
        assert!(field_error(&error, "target").contains("loop"), "{error}");
    }
    // Through another one.
    save(&store, "/a", path("/fr/b"))
        .await
        .expect("a leads to b");
    let error = save(&store, "/b", path("/a")).await.expect_err("loop");
    assert!(field_error(&error, "target").contains("loop"), "{error}");
    // What only looks like one: another number, no number, a segment that begins like a prefix.
    for (source, target) in [
        ("/shop?p=1", "/shop?p=2"),
        ("/shop?p=3", "/shop"),
        ("/free", "/french/free"),
        ("/start", "/fr"),
    ] {
        save(&store, source, path(target)).await.expect(target);
    }
    // The redirects that lead to a new one count through a language too.
    for n in 1..MAX_HOPS {
        save(&store, &format!("/h{n}"), path(&format!("/fr/h{}", n + 1)))
            .await
            .expect("hop");
    }
    let end = format!("/h{MAX_HOPS}");
    save(&store, &end, path("/end"))
        .await
        .expect("the last hop");
    let error = save(&store, "/end", path("/x"))
        .await
        .expect_err("too long");
    assert!(field_error(&error, "target").contains("chain"), "{error}");
    // Through the language that has no prefix (BS17): a request for a path without one is in
    // it, whether the redirect that sends there is site-wide or another language's.
    for (number, first, second) in [(1, "en", NO_LANGUAGE), (2, NO_LANGUAGE, "en")] {
        let (a, b) = (format!("/round{number}"), format!("/back{number}"));
        save_in(&store, Some("en"), first, &a, path(&b))
            .await
            .expect("one way");
        let error = save_in(&store, Some("en"), second, &b, path(&a))
            .await
            .expect_err("loop");
        assert!(field_error(&error, "target").contains("loop"), "{error}");
    }
    // From a prefixed language to an unprefixed address, and back through the other.
    save_in(&store, Some("en"), "en", "/tour", path("/fr/tour"))
        .await
        .expect("to French");
    let error = save_in(&store, Some("en"), "fr", "/tour", path("/tour"))
        .await
        .expect_err("loop");
    assert!(field_error(&error, "target").contains("loop"), "{error}");
}

#[corlith_db::test]
async fn removing_forgetting_and_pruning(db: Db) {
    let store = store(db).await;
    let item = Uuid::now_v7();
    assign(&store, item, "/gone", false).await;
    let mut tx = store.db().begin_write().await.expect("tx");
    let (removed, evicted) = store::remove_alias(&mut tx, "content", item, NO_LANGUAGE, Some(10))
        .await
        .expect("removed");
    assert!(evicted.is_empty());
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
        store::prune_automatic(&mut tx, future, 10)
            .await
            .expect("pruned"),
        store::Pruned {
            deleted: 1,
            sources: vec!["/gone".to_owned()],
        }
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

/// Twenty-second review N2: an address's sources belong to its path text. A manual request
/// that keeps the path (an alias made manual where it is) keeps the sources the path names; a
/// generated request is the authority on them.
#[corlith_db::test]
async fn a_manual_alias_at_the_same_path_keeps_its_sources(db: Db) {
    let store = store(db).await;
    let item = Uuid::now_v7();
    let parent = Uuid::now_v7();
    let mut tx = store.db().begin_write().await.expect("tx");
    assign_alias(
        &mut tx,
        &AliasRequest {
            sources: vec![parent],
            ..request(item, "/falcon/specs", false)
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    let change = assign(&store, item, "/falcon/specs", true).await;
    assert!(change.current.manual);
    assert_eq!(change.current.sources, [parent]);
    let stored = store
        .alias_of("content", item, NO_LANGUAGE)
        .await
        .expect("read")
        .expect("alias");
    assert!(stored.manual);
    assert_eq!(stored.sources, [parent], "N2: the sources were erased");
    // A generated request at the same path decides them again.
    let change = assign(&store, item, "/falcon/specs", false).await;
    assert_eq!(change.current.sources, Vec::<Uuid>::new());
}

/// Twenty-second review N10: an alias that may displace other items' automatic redirects takes
/// the path in every slot a request reaches it from, not only its own.
#[corlith_db::test]
async fn displacing_removes_the_redirect_in_every_reaching_slot(db: Db) {
    let store = store(db).await;
    let moved = Uuid::now_v7();
    assign(&store, moved, "/x", false).await;
    assign(&store, moved, "/elsewhere", false).await;
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/x")
            .await
            .expect("read")
            .is_some()
    );
    let other = Uuid::now_v7();
    let mut tx = store.db().begin_write().await.expect("tx");
    let change = assign_alias(
        &mut tx,
        &AliasRequest {
            language: "fr".into(),
            displace: true,
            ..request(other, "/x", true)
        },
    )
    .await
    .expect("assigned");
    tx.commit().await.expect("commit");
    assert_eq!(change.current.path, "/x");
    assert!(
        store
            .redirect_at(NO_LANGUAGE, "/x")
            .await
            .expect("read")
            .is_none(),
        "N10: the site-wide redirect still answers where the French alias is"
    );
}

/// Twenty-second review N6: sources are never cut short nor skipped. More than the column
/// holds is refused, and a stored entry that is not an id counts as an item nobody may name.
#[corlith_db::test]
async fn sources_fail_closed(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let store = store(db).await;
    let item = Uuid::now_v7();
    let many: Vec<Uuid> = (0..=corlith_paths::schema::MAX_SOURCES)
        .map(|_| Uuid::now_v7())
        .collect();
    let mut tx = store.db().begin_write().await.expect("tx");
    let refused = assign_alias(
        &mut tx,
        &AliasRequest {
            sources: many,
            ..request(item, "/deep", false)
        },
    )
    .await;
    assert!(refused.is_err(), "N6: sources were cut short");
    drop(tx);
    assign(&store, item, "/plain", false).await;
    store
        .db()
        .execute(
            &Query::update()
                .table("path_aliases")
                .value("sources", "not-an-id")
                .and_where(Expr::col("entity_id").eq(item))
                .to_owned(),
        )
        .await
        .expect("written behind the store's back");
    let stored = store
        .alias_of("content", item, NO_LANGUAGE)
        .await
        .expect("read")
        .expect("alias");
    assert!(
        !stored.sources.is_empty(),
        "N6: an unparsable source was skipped"
    );
}

/// Twenty-second review N5: addresses stored before sources existed are not taken to name
/// nobody. A term's generated alias and automatic redirect from then are marked unknown (so
/// they answer like an unknown path until regenerated); manual aliases, manually managed
/// redirects and other types' addresses name nobody, as before.
#[corlith_db::test]
async fn addresses_from_before_sources_are_unknown(db: Db) {
    use corlith_db::Timestamp;
    use corlith_db::sea_query::Query;
    db.migrate(&SCHEMA[..3])
        .await
        .expect("the schema before sources");
    let at = Timestamp::now();
    let alias = |entity_type: &str, id: Uuid, path: &str, manual: bool| {
        Query::insert()
            .into_table("path_aliases")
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
                NO_LANGUAGE.into(),
                path.into(),
                entity_type.into(),
                id.into(),
                manual.into(),
                at.into(),
                at.into(),
            ])
            .expect("values")
            .to_owned()
    };
    let redirect = |entity_type: &str, id: Uuid, source: &str, automatic: bool| {
        Query::insert()
            .into_table("path_redirects")
            .columns([
                "id",
                "language",
                "source",
                "target_kind",
                "target",
                "entity_type",
                "entity_id",
                "status",
                "automatic",
                "hits",
                "created_at",
                "updated_at",
            ])
            .values([
                Uuid::now_v7().into(),
                NO_LANGUAGE.into(),
                source.into(),
                "item".into(),
                id.to_string().into(),
                entity_type.into(),
                id.into(),
                301_i32.into(),
                automatic.into(),
                0_i64.into(),
                at.into(),
                at.into(),
            ])
            .expect("values")
            .to_owned()
    };
    let (term, manual_term, item) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    for statement in [
        alias("term", term, "/falcon/specs", false),
        alias("term", manual_term, "/chosen", true),
        alias("content", item, "/about", false),
    ] {
        db.execute(&statement).await.expect("an old alias");
    }
    for statement in [
        redirect("term", term, "/falcon/old-specs", true),
        redirect("term", term, "/kept-by-hand", false),
        redirect("content", item, "/old-about", true),
    ] {
        db.execute(&statement).await.expect("an old redirect");
    }
    let store = store(db).await;
    let sources = |found: Option<store::Alias>| found.expect("alias").sources;
    assert!(
        !sources(
            store
                .alias_of("term", term, NO_LANGUAGE)
                .await
                .expect("read")
        )
        .is_empty(),
        "N5: a term's generated alias from before sources names nobody"
    );
    assert!(
        sources(
            store
                .alias_of("term", manual_term, NO_LANGUAGE)
                .await
                .expect("read")
        )
        .is_empty()
    );
    assert!(
        sources(
            store
                .alias_of("content", item, NO_LANGUAGE)
                .await
                .expect("read")
        )
        .is_empty()
    );
    let redirect_sources = |source: &'static str| {
        let store = store.clone();
        async move {
            store
                .redirect_at(NO_LANGUAGE, source)
                .await
                .expect("read")
                .expect("redirect")
                .sources
        }
    };
    assert!(
        !redirect_sources("/falcon/old-specs").await.is_empty(),
        "N5: a term's automatic redirect from before sources names nobody"
    );
    assert!(redirect_sources("/kept-by-hand").await.is_empty());
    assert!(redirect_sources("/old-about").await.is_empty());
}

/// Two chains may not be joined into one longer than allowed: what already leads to the new
/// redirect's source counts, and so does what it leads on to.
#[corlith_db::test]
async fn joining_two_chains_is_refused_when_they_are_too_long_together(db: Db) {
    let store = store(db).await;
    // /a0 → /a1 → /a2 → /café (the address is stored encoded, sources are not).
    save(&store, "/a0", path("/a1")).await.expect("hop");
    save(&store, "/a1", path("/a2")).await.expect("hop");
    save(&store, "/a2", path("/caf%C3%A9?x=1"))
        .await
        .expect("hop");
    // A shorter way in as well: the longest counts.
    save(&store, "/other", path("/a2")).await.expect("branch");
    // /b1 → … as many hops as are left over.
    let onward = MAX_HOPS - 3;
    for n in 1..onward {
        save(&store, &format!("/b{n}"), path(&format!("/b{}", n + 1)))
            .await
            .expect("hop");
    }
    let joined = save(&store, "/caf\u{e9}", path("/b1")).await;
    assert!(joined.is_ok(), "exactly {MAX_HOPS} hops: {joined:?}");
    let error = save(&store, &format!("/b{onward}"), path("/end"))
        .await
        .expect_err("one too many");
    let message = field_error(&error, "target");
    assert!(message.contains("/a0"), "{message}");
}

/// A path promised to another item is passed over as a taken one is, and no longer than it is
/// promised; what an item has already stays its own.
#[corlith_db::test]
async fn a_promised_path_is_taken(db: Db) {
    let store = store(db).await;
    let id = Uuid::now_v7();
    let assigned = async |path: &str, promised: &[&str]| {
        let mut tx = store.db().begin_write().await.expect("tx");
        let promised: Vec<String> = promised.iter().map(|path| (*path).to_owned()).collect();
        let change = store::assign_alias_unless(&mut tx, &request(id, path, false), &|path| {
            promised.iter().any(|one| one == path)
        })
        .await
        .expect("assigned");
        tx.commit().await.expect("commit");
        change.current.path
    };
    assert_eq!(assigned("/a", &["/a", "/a-2"]).await, "/a-3");
    assert_eq!(assigned("/a", &[]).await, "/a");
    assert_eq!(assigned("/a", &["/a"]).await, "/a");
}
