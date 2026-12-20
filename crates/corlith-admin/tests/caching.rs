//! The public site's page cache, end to end through HTTP: a revocation never leaves a stale
//! page (an unpublished entity, a revoked `view_published`, on one instance and on two), a
//! signed-in visitor never gets what was cached for an anonymous one and the reverse, the
//! headers come from the page's cache metadata, and the admin is never cached.

mod common;

use axum::http::StatusCode;
use common::*;
use corlith_db::Db;
use corlith_entity::{Entity, RevisionMeta};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};
use serde_json::json;

fn titles(page: &corlith_http::inertia::Page) -> Vec<String> {
    page.props["items"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect()
}

/// `(hits, misses, bypassed)` of the page cache of `ctx`.
fn stats(ctx: &AppContext) -> (u64, u64, u64) {
    let stats = ctx.pages.stats();
    (stats.hits, stats.misses, stats.bypassed)
}

async fn unpublish(ctx: &AppContext, entity: &Entity) {
    ctx.entities
        .edit(
            entity.id,
            entity.revision_id,
            RevisionMeta::default(),
            |data| {
                data.status = false;
                Ok(())
            },
        )
        .await
        .expect("unpublished");
}

/// An editor who may see unpublished content (and edit nothing).
async fn viewer(ctx: &AppContext) {
    role(ctx, "viewer", &["admin.access", "content.view_unpublished"]).await;
    user(ctx, "vera", &["viewer"]).await;
}

async fn revoke_anonymous_views(ctx: &AppContext) {
    governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        [("anonymous".to_owned(), Vec::new())].into(),
        false,
        &[],
    )
    .await
    .expect("revoked through the gate");
}

#[corlith_db::test]
async fn an_anonymous_page_is_cached_and_served_again(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    article(ctx, "Hello", true, None).await;
    let mut visitor = visitor(&app).await;
    let first = page(&mut visitor, "/", "Site/Home").await;
    assert_eq!(titles(&first), ["Hello"]);
    assert_eq!(stats(ctx), (0, 1, 0), "rendered and cached");
    let second = page(&mut visitor, "/", "Site/Home").await;
    assert_eq!(titles(&second), ["Hello"]);
    assert_eq!(stats(ctx), (1, 1, 0), "served from the cache");
    // The cache holds only the page's props: the visitor's own shared props are built per
    // response.
    assert_eq!(second.props["auth"]["user"], serde_json::Value::Null);
    // The proof the second answer did come from the cache: a change the cache is not told
    // about (the database written directly) is not seen.
    set_title_behind_the_cache(ctx, "Hello", "Changed behind the cache").await;
    let third = page(&mut visitor, "/", "Site/Home").await;
    assert_eq!(titles(&third), ["Hello"]);
}

/// Rewrite an entity's title without telling the cache (and without the change counter).
async fn set_title_behind_the_cache(ctx: &AppContext, from: &str, to: &str) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    // `ctx.db` is the application's guarded handle; entities are not guarded tables.
    ctx.db
        .execute(
            &Query::update()
                .table("entities")
                .value("title", to)
                .and_where(Expr::col("title").eq(from))
                .to_owned(),
        )
        .await
        .expect("a direct write");
}

#[corlith_db::test]
async fn an_unpublished_entity_is_never_served_to_an_anonymous_visitor_from_the_cache(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let entity = article(ctx, "Soon gone", true, None).await;
    let path = format!("/content/{}", entity.id);
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, &path, "Site/Entity").await;
    page(&mut anonymous, &path, "Site/Entity").await;
    page(&mut anonymous, "/", "Site/Home").await;
    let before = stats(ctx);
    assert!(
        before.0 >= 1,
        "the entity page was served from the cache: {before:?}"
    );

    unpublish(ctx, &entity).await;

    let response = anonymous.inertia_get(&path).await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{}",
        response.text()
    );
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(titles(&home).is_empty(), "{:?}", titles(&home));
    assert_eq!(home.props["items"]["total"], json!(0));
}

#[corlith_db::test]
async fn a_revoked_view_permission_is_never_served_from_the_cache(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let entity = article(ctx, "Public", true, None).await;
    let path = format!("/content/{}", entity.id);
    let mut anonymous = visitor(&app).await;
    for _ in 0..2 {
        page(&mut anonymous, "/", "Site/Home").await;
        page(&mut anonymous, &path, "Site/Entity").await;
    }
    assert!(stats(ctx).0 >= 2, "warmed: {:?}", stats(ctx));

    revoke_anonymous_views(ctx).await;

    assert_eq!(
        anonymous.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND
    );
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(titles(&home).is_empty(), "{:?}", titles(&home));
}

/// The same, with two instances of the application on one database: each has its own
/// memory tier, so a revocation made through one reaches the other only through the
/// database.
#[corlith_db::test]
async fn a_revocation_on_one_instance_is_never_served_from_the_cache_of_another(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let build = |db: Db| {
        let dir = dir.path().to_owned();
        async move { app_with(db, move |builder| builder.plugins_dir(dir)).await }
    };
    let one = build(db.clone()).await;
    let two = build(db).await;
    let entity = article(one.context(), "Public", true, None).await;
    let path = format!("/content/{}", entity.id);
    let mut on_one = visitor(&one).await;
    let mut on_two = visitor(&two).await;
    for client in [&mut on_one, &mut on_two] {
        for _ in 0..2 {
            page(client, "/", "Site/Home").await;
            page(client, &path, "Site/Entity").await;
        }
    }
    assert!(
        stats(two.context()).0 >= 2,
        "warmed: {:?}",
        stats(two.context())
    );

    // Unpublishing through instance one.
    unpublish(one.context(), &entity).await;
    assert_eq!(
        on_two.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(titles(&page(&mut on_two, "/", "Site/Home").await).is_empty());

    // Revoking `view_published` through instance two, with a second article.
    let another = article(two.context(), "Another", true, None).await;
    let another_path = format!("/content/{}", another.id);
    for client in [&mut on_one, &mut on_two] {
        for _ in 0..2 {
            page(client, &another_path, "Site/Entity").await;
        }
    }
    revoke_anonymous_views(two.context()).await;
    assert_eq!(
        on_one.inertia_get(&another_path).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(titles(&page(&mut on_one, "/", "Site/Home").await).is_empty());
}

#[corlith_db::test]
async fn a_signed_in_editor_never_gets_a_page_cached_for_an_anonymous_visitor_and_the_reverse(
    db: Db,
) {
    let app = app(db).await;
    let ctx = app.context();
    viewer(ctx).await;
    article(ctx, "Published", true, None).await;
    let draft = article(ctx, "Draft", false, None).await;
    let mut anonymous = visitor(&app).await;
    let mut editor = login(&app, "vera").await;

    // The anonymous page is cached (served twice)...
    let first = page(&mut anonymous, "/", "Site/Home").await;
    let second = page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(titles(&first), ["Published"]);
    assert_eq!(titles(&second), ["Published"]);
    let hits = stats(ctx).0;
    assert!(hits >= 1);

    // ...and the editor is rendered fresh: never the cached page.
    let bypassed = stats(ctx).2;
    let seen = page(&mut editor, "/", "Site/Home").await;
    assert_eq!(titles(&seen), ["Published"]);
    assert_eq!(stats(ctx).2, bypassed + 1, "rendered without the cache");
    assert_eq!(stats(ctx).0, hits, "no hit served to the editor");
    assert_eq!(seen.props["auth"]["user"]["username"], json!("vera"));
    // The draft (which only the editor may view) is the editor's alone, whichever of them came
    // first.
    let draft_path = format!("/content/{}", draft.id);
    page(&mut editor, &draft_path, "Site/Entity").await;
    assert_eq!(
        anonymous.inertia_get(&draft_path).await.status,
        StatusCode::NOT_FOUND
    );

    // The editor's page did not enter the cache for anyone else.
    let again = page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(titles(&again), ["Published"]);
    assert_eq!(again.props["auth"]["user"], serde_json::Value::Null);
    assert_eq!(
        stats(ctx).0,
        hits + 1,
        "the anonymous page is still the cached one"
    );
}

#[corlith_db::test]
async fn a_signed_in_visitor_is_not_given_an_entity_cached_for_an_anonymous_one(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    viewer(ctx).await;
    let entity = article(ctx, "Draft", false, None).await;
    let path = format!("/content/{}", entity.id);
    let mut anonymous = visitor(&app).await;
    let mut editor = login(&app, "vera").await;
    // The editor sees the draft; anonymous visitors never do, whatever was rendered before.
    page(&mut editor, &path, "Site/Entity").await;
    assert_eq!(
        anonymous.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND
    );
    // Publish: now anonymous visitors get it (and it is cached), the editor still gets
    // their own rendering.
    ctx.entities
        .edit(
            entity.id,
            entity.revision_id,
            RevisionMeta::default(),
            |data| {
                data.status = true;
                Ok(())
            },
        )
        .await
        .expect("published");
    page(&mut anonymous, &path, "Site/Entity").await;
    page(&mut anonymous, &path, "Site/Entity").await;
    let before = stats(ctx);
    page(&mut editor, &path, "Site/Entity").await;
    assert_eq!(stats(ctx).0, before.0, "never a hit for the editor");
}

#[corlith_db::test]
async fn only_what_the_page_reads_makes_a_cache_entry(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    // Eleven articles: a second page of the front page exists (ten per page).
    for n in 0..11 {
        article(ctx, &format!("Hello {n}"), true, None).await;
    }
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, "/", "Site/Home").await;
    // Unknown parameters are not part of the key: they cannot fill the cache.
    page(&mut anonymous, "/?utm=1", "Site/Home").await;
    page(&mut anonymous, "/?utm=2&x=y", "Site/Home").await;
    assert_eq!(stats(ctx), (2, 1, 0));
    // The offset is: another page of the listing is another entry.
    page(&mut anonymous, "/?offset=10", "Site/Home").await;
    assert_eq!(stats(ctx), (2, 2, 0));
    // An offset beyond the last page is the last page (fifth review V8): the same entry, never a
    // new one, and a real page offset that is not a page start is moved to its start.
    page(&mut anonymous, "/?offset=1000", "Site/Home").await;
    page(&mut anonymous, "/?offset=13", "Site/Home").await;
    assert_eq!(stats(ctx), (4, 2, 0));
    // Every spelling of an entity id is one entry.
    let entity = article(ctx, "One", true, None).await;
    let lower = format!("/content/{}", entity.id);
    let upper = format!("/content/{}", entity.id.to_string().to_uppercase());
    page(&mut anonymous, &lower, "Site/Entity").await;
    page(&mut anonymous, &upper, "Site/Entity").await;
    assert_eq!(stats(ctx).0, 5, "{:?}", stats(ctx));
}

#[corlith_db::test]
async fn headers_come_from_the_cache_metadata_and_are_never_public(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.cache.page_ttl_secs = 300;
            settings.cache.page_http_max_age_secs = 60;
        })
    })
    .await;
    let ctx = app.context();
    viewer(ctx).await;
    let entity = article(ctx, "Hello", true, None).await;
    let mut anonymous = visitor(&app).await;
    let mut editor = login(&app, "vera").await;
    for path in ["/".to_owned(), format!("/content/{}", entity.id)] {
        // A miss, then a hit: the same headers on both.
        for _ in 0..2 {
            let response = anonymous.inertia_get(&path).await;
            assert_eq!(response.status, StatusCode::OK);
            assert_eq!(
                response.header("cache-control"),
                Some("private, max-age=60"),
                "{path}"
            );
            let vary = response.header_all("vary").join(", ").to_ascii_lowercase();
            assert!(vary.contains("cookie"), "{path}: {vary}");
            assert!(vary.contains("x-inertia"), "{path}: {vary}");
        }
        // Signed in: private as well, and the same `Vary`.
        let response = editor.inertia_get(&path).await;
        let control = response.header("cache-control").expect("cache-control");
        assert!(control.starts_with("private"), "{path}: {control}");
        assert!(!control.contains("public"), "{path}: {control}");
    }
}

#[corlith_db::test]
async fn by_default_no_http_cache_may_reuse_a_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    article(ctx, "Hello", true, None).await;
    let mut anonymous = visitor(&app).await;
    for _ in 0..2 {
        let response = anonymous.inertia_get("/").await;
        assert_eq!(response.header("cache-control"), Some("no-store"));
        assert!(
            response
                .header_all("vary")
                .join(",")
                .to_ascii_lowercase()
                .contains("cookie")
        );
    }
}

#[corlith_db::test]
async fn admin_pages_are_never_cached(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    article(ctx, "Hello", true, None).await;
    let mut client = login(&app, "root").await;
    let before = stats(ctx);
    for path in ["/admin", "/admin/content/content", "/admin/structure"] {
        for _ in 0..2 {
            let response = client.inertia_get(path).await;
            assert_eq!(response.status, StatusCode::OK, "{path}");
            assert_eq!(
                response.header("cache-control"),
                Some("private, no-cache"),
                "{path}"
            );
        }
    }
    assert_eq!(stats(ctx), before, "the admin never touches the page cache");
}

#[corlith_db::test]
async fn pages_are_rendered_without_the_cache_when_it_is_off_or_plugins_decide_what_is_seen(
    db: Db,
) {
    // Caching switched off.
    let off = app_with(db.clone(), |builder| {
        builder.settings(|settings| settings.cache.pages = false)
    })
    .await;
    article(off.context(), "Hello", true, None).await;
    let mut client = visitor(&off).await;
    page(&mut client, "/", "Site/Home").await;
    page(&mut client, "/", "Site/Home").await;
    assert_eq!(stats(off.context()), (0, 0, 2));
    drop(off);

    // A module's hook that shapes what a visitor sees: not cached either.
    let app = app(db).await;
    let ctx = app.context();
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, "/", "Site/Home").await;
    page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(stats(ctx).0, 1);
    ctx.hooks.register(
        "entity.content.load",
        "someone_else",
        0,
        corlith_core::handler_fn(|payload| async move { Ok(payload) }),
    );
    let bypassed = stats(ctx).2;
    page(&mut anonymous, "/", "Site/Home").await;
    assert_eq!(stats(ctx).2, bypassed + 1);
    assert_eq!(
        stats(ctx).0,
        1,
        "no hit while someone else shapes what is seen"
    );
}

/// The crash the in-transaction recording exists for: the process dies after a change
/// commits and before the after-commit invalidation (here: the cache's hook handlers are
/// gone). The very next request must still not get the old page, whether the change was an
/// entity save (which moved the shared change counter in its transaction) or an authority
/// change (which tagged `kernel:authority` in its transaction).
#[corlith_db::test]
async fn a_lost_after_commit_invalidation_never_leaves_a_stale_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.hooks.remove_provider("cache");
    assert!(
        !ctx.hooks
            .providers("entity.saved")
            .iter()
            .any(|provider| provider == "cache")
    );
    let entity = article(ctx, "Public", true, None).await;
    let other = article(ctx, "Other", true, None).await;
    let path = format!("/content/{}", entity.id);
    let other_path = format!("/content/{}", other.id);
    let mut anonymous = visitor(&app).await;
    for _ in 0..2 {
        page(&mut anonymous, &path, "Site/Entity").await;
        page(&mut anonymous, &other_path, "Site/Entity").await;
    }
    assert!(stats(ctx).0 >= 2, "warmed: {:?}", stats(ctx));

    unpublish(ctx, &entity).await;
    assert_eq!(
        anonymous.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND,
        "an unpublish whose invalidation was lost"
    );
    // The other page is still served (the counter moved, so it is simply rendered again).
    page(&mut anonymous, &other_path, "Site/Entity").await;

    revoke_anonymous_views(ctx).await;
    assert_eq!(
        anonymous.inertia_get(&other_path).await.status,
        StatusCode::NOT_FOUND,
        "a revocation"
    );
}

/// Twenty-ninth review V7: the public documents the same for every visitor — `robots.txt`, the
/// sitemaps and a listing's feed — follow the pages' HTTP policy instead of a fixed five minutes
/// for every shared cache: by default (`cache.page_http_max_age_secs = 0`) no cache may serve
/// one again without asking (`no-cache`), and asking costs a `304` when nothing changed (an
/// `ETag`); with a longer setting, that long and no longer. An item unpublished by mistake is
/// gone from them at the next request.
#[corlith_db::test]
async fn public_documents_follow_the_pages_http_policy(db: Db) {
    for (max_age, expected) in [(0, "no-cache"), (60, "public, max-age=60")] {
        let app = app_with(db.clone(), move |builder| {
            builder.settings(move |settings| settings.cache.page_http_max_age_secs = max_age)
        })
        .await;
        let ctx = app.context();
        let listing: corlith_listing::Listing = serde_json::from_value(json!({
            "name": format!("news{max_age}"), "label": "News", "entity_type": "content",
            "subtypes": ["article"], "page_size": 10, "sort": [{ "by": "title" }],
            "page": { "path": format!("/news{max_age}"), "title": "News", "feed": "atom" },
        }))
        .expect("a listing");
        corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
            .await
            .expect("listing");
        article(ctx, &format!("Mapped {max_age}"), true, None).await;
        let mut anonymous = visitor(&app).await;
        for path in [
            "/robots.txt".to_owned(),
            "/sitemap.xml".to_owned(),
            "/sitemap/1.xml".to_owned(),
            format!("/news{max_age}/feed"),
        ] {
            let response = anonymous.get(&path).await;
            assert_eq!(
                response.status,
                StatusCode::OK,
                "{path}: {}",
                response.text()
            );
            assert_eq!(
                response.header("cache-control"),
                Some(expected),
                "V7: {path} is shared outside the pages' policy"
            );
            let tag = response.header("etag").expect("an etag").to_owned();
            let request = axum::http::Request::get(&path)
                .header("if-none-match", &tag)
                .body(axum::body::Body::empty())
                .expect("request");
            let again = anonymous.send(request).await;
            assert_eq!(again.status, StatusCode::NOT_MODIFIED, "{path}");
            assert_eq!(again.header("cache-control"), Some(expected), "{path}");
            assert!(again.text().is_empty(), "{path}");
        }
        // A change: the tag no longer matches, and the new document is sent.
        let before = anonymous.get("/sitemap/1.xml").await;
        article(ctx, &format!("Fresh {max_age}"), true, None).await;
        let request = axum::http::Request::get("/sitemap/1.xml")
            .header("if-none-match", before.header("etag").expect("etag"))
            .body(axum::body::Body::empty())
            .expect("request");
        let after = anonymous.send(request).await;
        assert_eq!(after.status, StatusCode::OK);
        assert_ne!(after.text(), before.text());
    }
}

/// Thirtieth review W5: a sitemap page and a listing's feed whose language the `Accept-Language`
/// header chose (or would have chosen, had it named one) vary by that header, so a shared cache
/// keeps one per language; one whose language the address chose does not need to.
#[corlith_db::test]
async fn public_documents_vary_by_the_language_header_when_it_chooses(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.cache.page_http_max_age_secs = 60)
    })
    .await;
    let ctx = app.context();
    let mut settings = ctx.languages.settings().await.expect("languages");
    settings.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    let listing: corlith_listing::Listing = serde_json::from_value(json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["article"],
        "page": { "path": "/news", "title": "News", "feed": "atom" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    article(ctx, "Mapped", true, None).await;
    let mut anonymous = visitor(&app).await;
    let vary = |response: &corlith_http::testing::TestResponse| {
        response.header_all("vary").join(", ").to_ascii_lowercase()
    };
    for accept_language in [false, true] {
        settings.resolution.accept_language = accept_language;
        corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings.clone())
            .await
            .expect("languages");
        for path in ["/sitemap/1.xml", "/news/feed"] {
            for header in [None, Some("fr")] {
                let mut request = axum::http::Request::get(path);
                if let Some(header) = header {
                    request = request.header("accept-language", header);
                }
                let response = anonymous
                    .send(request.body(axum::body::Body::empty()).expect("request"))
                    .await;
                assert_eq!(response.status, StatusCode::OK, "{path}");
                assert_eq!(
                    vary(&response).contains("accept-language"),
                    accept_language,
                    "W5: {path} with {header:?} (the header may choose: {accept_language}): {}",
                    vary(&response)
                );
            }
        }
        // The address chose: the header cannot change the answer.
        for path in ["/fr/sitemap/1.xml", "/fr/news/feed"] {
            let response = anonymous.get(path).await;
            assert_eq!(response.status, StatusCode::OK, "{path}");
            assert!(!vary(&response).contains("accept-language"), "{path}");
        }
    }
}

/// Twenty-ninth review V6, found by the cache harness: the search index's own job changes what
/// a search page shows after the write that queued it, and moves no change counter; a search
/// page cached in between — the item saved, not indexed yet — must not be served once the job
/// has indexed it.
#[corlith_db::test]
async fn a_search_page_follows_the_index_job(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let item = article(ctx, "Zebra crossing", true, None).await;
    let mut anonymous = visitor(&app).await;
    let found = |page: corlith_http::inertia::Page| page.props["found"]["total"].clone();
    // Not indexed yet (no worker runs the job): nothing found, and that is cached.
    for _ in 0..2 {
        let shown = page(&mut anonymous, "/search?q=zebra", "Site/Search").await;
        assert_eq!(found(shown), json!(0));
    }
    let (hits, _, _) = stats(ctx);
    assert!(hits >= 1, "the search page is cached");
    // The job runs.
    corlith_kernel::search::index_item(ctx, item.id)
        .await
        .expect("indexed");
    let shown = page(&mut anonymous, "/search?q=zebra", "Site/Search").await;
    assert_eq!(
        found(shown),
        json!(1),
        "a search page cached before the item was indexed is still served"
    );
}
