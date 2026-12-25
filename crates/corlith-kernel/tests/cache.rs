//! The application's cache: tag invalidation on the hook bus, invalidation inside the
//! transaction of every authority change, the cached site settings, the cache health report
//! and when pages are rendered without the cache.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use corlith_auth::NewUser;
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{EntityData, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::pages::{Computed, Tag, authority_tag};
use corlith_kernel::{AppBuilder, AppContext, SiteConfig};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Package};
use serde_json::json;

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// A cached value: its number counts how often it was computed, so an unchanged number means
/// the cache answered.
async fn read(ctx: &AppContext, calls: &Arc<AtomicU64>, tags: &[Tag]) -> u64 {
    let tags = tags.to_vec();
    ctx.cache
        .bin(name("probe"))
        .get_or_compute_json::<u64, _, _>("value", || async {
            let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(Computed::value(n, tags))
        })
        .await
        .expect("reads")
        .expect("a value")
}

async fn app(db: Db) -> corlith_kernel::App {
    AppBuilder::testing(db).build().await.expect("builds")
}

#[corlith_db::test]
async fn site_settings_are_cached_until_the_document_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let default = ctx.settings.app.name.clone();
    assert_eq!(ctx.site().await.expect("site").name, default);
    // A write the cache is not told about (the configuration store used directly): the
    // cached answer stands. This is what proves the next two assertions mean something.
    ctx.config
        .set(
            "system.site",
            &json!({ "name": "Behind the cache", "front_page_subtype": "" }),
        )
        .await
        .expect("a direct write");
    assert_eq!(ctx.site().await.expect("site").name, default);
    // Saving through the context invalidates it, in the same transaction.
    ctx.save_site(SiteConfig {
        slogan: String::new(),
        name: "Saved".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    assert_eq!(ctx.site().await.expect("site").name, "Saved");
    // So does any change through the authority gate: what depends on configuration an
    // import can carry is re-read.
    ctx.config
        .set(
            "system.site",
            &json!({ "name": "Imported", "front_page_subtype": "" }),
        )
        .await
        .expect("a direct write");
    assert_eq!(ctx.site().await.expect("site").name, "Saved");
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "authenticated",
        "admin.access",
        false,
    )
    .await
    .expect("granted");
    assert_eq!(ctx.site().await.expect("site").name, "Imported");
}

#[corlith_db::test]
async fn saved_site_settings_reach_another_instance(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let build = |db: Db| {
        let dir = dir.path().to_owned();
        async move {
            AppBuilder::testing(db)
                .plugins_dir(dir)
                .build()
                .await
                .expect("builds")
        }
    };
    let one = build(db.clone()).await;
    let two = build(db).await;
    let default = one.context().settings.app.name.clone();
    assert_eq!(two.context().site().await.expect("site").name, default);
    one.context()
        .save_site(SiteConfig {
            slogan: String::new(),
            name: "From one".into(),
            front_page_subtype: String::new(),
            visitor_account_links: true,
            icon: None,
            home_page: String::new(),
        })
        .await
        .expect("saved");
    assert_eq!(two.context().site().await.expect("site").name, "From one");
    // The validation is the same, and nothing is stored (or invalidated) when it fails.
    let refused = one
        .context()
        .save_site(SiteConfig {
            slogan: String::new(),
            name: String::new(),
            front_page_subtype: String::new(),
            visitor_account_links: true,
            icon: None,
            home_page: String::new(),
        })
        .await
        .expect_err("refused");
    assert!(matches!(refused, corlith_core::Error::Validation(_)));
    assert_eq!(two.context().site().await.expect("site").name, "From one");
}

async fn authority_version(ctx: &AppContext) -> Option<i64> {
    ctx.db
        .fetch_optional::<(i64,)>(
            &Query::select()
                .column("version")
                .from("cache_tags")
                .and_where(Expr::col("tag").eq("kernel:authority"))
                .to_owned(),
        )
        .await
        .expect("reads")
        .map(|(version,)| version)
}

#[corlith_db::test]
async fn an_authority_change_invalidates_in_its_transaction_and_a_refused_one_does_not(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let build = |db: Db| {
        let dir = dir.path().to_owned();
        async move {
            AppBuilder::testing(db)
                .plugins_dir(dir)
                .build()
                .await
                .expect("builds")
        }
    };
    let one = build(db.clone()).await;
    let two = build(db).await;
    let calls = Arc::new(AtomicU64::new(0));
    let tags = [authority_tag().expect("tag")];
    // Both instances cache the value (each in its own memory tier).
    let first = read(one.context(), &calls, &tags).await;
    assert_eq!(read(one.context(), &calls, &tags).await, first, "cached");
    let second = read(two.context(), &calls, &tags).await;
    assert_eq!(read(two.context(), &calls, &tags).await, second, "cached");

    // A change the gate refuses is rolled back whole: nothing is invalidated.
    let before = authority_version(one.context()).await;
    governance::delete_role(
        one.context(),
        &Actor::testing_operator(),
        "authenticated",
        &[],
    )
    .await
    .expect_err("a built-in role cannot be deleted");
    assert_eq!(authority_version(one.context()).await, before);
    assert_eq!(
        read(one.context(), &calls, &tags).await,
        first,
        "still cached"
    );
    assert_eq!(
        read(two.context(), &calls, &tags).await,
        second,
        "still cached"
    );

    // A change that commits carries its invalidation: both instances recompute.
    governance::grant(
        one.context(),
        &Actor::testing_operator(),
        "authenticated",
        "admin.access",
        false,
    )
    .await
    .expect("granted");
    assert!(authority_version(one.context()).await > before);
    let after_one = read(one.context(), &calls, &tags).await;
    let after_two = read(two.context(), &calls, &tags).await;
    assert!(
        after_one > Ord::max(second, first),
        "recomputed on the instance that changed"
    );
    assert!(after_two > second, "recomputed on the other: {after_two}");
    assert_eq!(
        read(two.context(), &calls, &tags).await,
        after_two,
        "cached again"
    );
}

#[corlith_db::test]
async fn entity_and_subtype_changes_invalidate_by_their_tags(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let calls = Arc::new(AtomicU64::new(0));
    let list = [Tag::entity_list(&name("content"))];
    let first = read(ctx, &calls, &list).await;
    assert_eq!(read(ctx, &calls, &list).await, first, "cached");
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new("New").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    let second = read(ctx, &calls, &list).await;
    assert!(
        second > first,
        "an entity save invalidates the type's listings"
    );
    assert_eq!(read(ctx, &calls, &list).await, second, "cached again");

    // A subtype change: its configuration document's tag (by the hook handler, which runs
    // on a task of its own because subtype events fire inside the authority gate).
    let subtype_tag = [Tag::config("subtype.content.news").expect("tag")];
    let before = read(ctx, &calls, &subtype_tag).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("news"), "News"),
        )
        .await
        .expect("created");
    let mut recomputed = false;
    for _ in 0..100 {
        if read(ctx, &calls, &subtype_tag).await > before {
            recomputed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        recomputed,
        "a subtype change invalidates its document's tag"
    );
}

#[corlith_db::test]
async fn the_invalidation_handlers_are_the_cache_crates_on_the_hook_bus(db: Db) {
    let app = app(db).await;
    let hooks = &app.context().hooks;
    for hook in [
        "entity.saved",
        "entity.deleted",
        "subtype.created",
        "subtype.updated",
        "subtype.deleted",
        "subtype.renamed",
    ] {
        assert!(
            hooks
                .providers(hook)
                .iter()
                .any(|provider| provider == "cache"),
            "{hook}: {:?}",
            hooks.providers(hook)
        );
    }
}

#[corlith_db::test]
async fn clearing_the_cache_drops_every_entry(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let calls = Arc::new(AtomicU64::new(0));
    let first = read(ctx, &calls, &[]).await;
    assert_eq!(read(ctx, &calls, &[]).await, first);
    corlith_kernel::pages::clear_all(&ctx.cache)
        .await
        .expect("cleared");
    assert!(read(ctx, &calls, &[]).await > first);
}

#[corlith_db::test]
async fn failed_invalidations_are_reported_by_the_health_check(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let mut client = TestClient::new(app.router());
    let healthy = client.get("/healthz").await;
    assert_eq!(healthy.text(), "ok");
    assert_eq!(ctx.cache.pending_invalidations(), 0);
    // The invalidation cannot be recorded: the cache's state row is gone.
    db.execute(&Query::delete().from_table("cache_state").to_owned())
        .await
        .expect("deleted");
    ctx.cache
        .invalidate_tags(&[authority_tag().expect("tag")])
        .await
        .expect_err("cannot be recorded");
    assert_eq!(ctx.cache.pending_invalidations(), 1);
    let report = client.get("/healthz").await;
    assert_eq!(
        report.status,
        axum::http::StatusCode::OK,
        "the database is fine"
    );
    assert!(
        report.text().contains("cache: 1 pending invalidation(s)"),
        "{}",
        report.text()
    );
}

fn hello() -> Vec<u8> {
    let manifest = std::fs::read(examples_dir().join("hello/plugin.toml")).expect("manifest");
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest, component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

#[corlith_db::test]
async fn pages_skip_the_cache_when_anything_beyond_the_data_decides_what_is_seen(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| settings.plugins.allow_unsigned = true)
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    assert_eq!(ctx.pages.bypass_reason(&anonymous), None);

    // Signed in: always rendered for the visitor.
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("vera", "vera@example.com", "correct horse battery staple"),
        )
        .await
        .expect("user");
    let signed_in = ctx.access.principal_for(Some(user.id)).await.expect("vera");
    assert!(
        ctx.pages
            .bypass_reason(&signed_in)
            .expect("a reason")
            .contains("signed in")
    );

    // A hook of someone else on what visitors see.
    ctx.hooks.register(
        "entity.content.restrict_query",
        "someone_else",
        0,
        corlith_core::handler_fn(|payload| async move { Ok(payload) }),
    );
    assert!(
        ctx.pages
            .bypass_reason(&anonymous)
            .expect("a reason")
            .contains("someone_else")
    );
    ctx.hooks.remove_provider("someone_else");
    assert_eq!(ctx.pages.bypass_reason(&anonymous), None);

    // That a plugin is installed is none.
    governance::plugins::install(ctx, &Actor::testing_operator(), &hello())
        .await
        .expect("installed");
    assert_eq!(
        ctx.pages.bypass_reason(&anonymous),
        None,
        "only what a plugin subscribes to is a reason (corlith-admin's plugin_public tests)"
    );
    let _ = Capability::Log;
}

/// With a long sync interval (another instance's memory tier may lag by that much), the
/// instance that made the change still forgets at once: the invalidation is applied to its
/// own memory tier right after the commit.
#[corlith_db::test]
async fn the_instance_that_changes_something_forgets_it_at_once(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| settings.cache.sync_interval_ms = 600_000)
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let default = ctx.settings.app.name.clone();
    assert_eq!(ctx.site().await.expect("site").name, default);
    // Through the context.
    ctx.save_site(SiteConfig {
        slogan: String::new(),
        name: "Saved".into(),
        front_page_subtype: String::new(),
        visitor_account_links: true,
        icon: None,
        home_page: String::new(),
    })
    .await
    .expect("saved");
    assert_eq!(ctx.site().await.expect("site").name, "Saved");
    // Through the authority gate (as a configuration import ends).
    ctx.config
        .set(
            "system.site",
            &json!({ "name": "Imported", "front_page_subtype": "" }),
        )
        .await
        .expect("a direct write");
    governance::grant(
        ctx,
        &Actor::testing_operator(),
        "authenticated",
        "admin.access",
        false,
    )
    .await
    .expect("granted");
    assert_eq!(ctx.site().await.expect("site").name, "Imported");
}
