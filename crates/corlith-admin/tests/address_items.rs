//! Addresses: what the content form and saves write is audited, the Paths page shows addresses
//! naming two items and handles translations', and breadcrumbs by address follow the language.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::sea_query::Query;
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{Actor, AuditEntry, AuditQuery, audit_log};
use corlith_kernel::language::{self, Direction, Language, translation};
use corlith_kernel::paths::{self, PATHS_ADMINISTER};
use corlith_kernel::{App, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

/// The records of `action`, oldest first, once everything waiting is carried into the log.
async fn records(ctx: &AppContext, action: &str) -> Vec<AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let mut entries = audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 500,
            ..Default::default()
        },
    )
    .await
    .expect("audit")
    .entries;
    entries.sort_by_key(|entry| entry.seq);
    entries
}

async fn pattern(ctx: &AppContext, alias: &str) {
    paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        alias,
        "",
        "",
    )
    .await
    .expect("pattern");
}

async fn french(ctx: &AppContext) {
    let mut settings = ctx.languages.settings().await.expect("languages");
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
}

async fn principal(ctx: &AppContext, username: &str) -> corlith_auth::Principal {
    let user = ctx
        .users
        .find_by_username(username)
        .await
        .expect("read")
        .expect("user");
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

fn version(title: &str, published: bool) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    }
}

async fn form_create(client: &mut TestClient, title: &str, path: Value) {
    let answered = send(
        client,
        Method::POST,
        "/admin/content/content/new/article",
        json!({ "title": title, "published": true, "fields": { "body": "Body" }, "path": path }),
        "/admin/content/content/new/article",
    )
    .await;
    assert_eq!(answered.status.as_u16(), 302, "{}", answered.text());
}

async fn form_edit(client: &mut TestClient, ctx: &AppContext, id: Uuid, title: &str, more: Value) {
    let entity = ctx.entities.get_raw(id).await.expect("stored");
    let mut body = json!({
        "title": title, "published": entity.status, "fields": entity.fields,
        "revision_id": entity.revision_id,
    });
    if let (Value::Object(body), Value::Object(more)) = (&mut body, more) {
        body.extend(more);
    }
    let answered = send(
        client,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        body,
        &format!("/admin/content/content/{id}/edit"),
    )
    .await;
    assert_eq!(answered.status.as_u16(), 303, "{}", answered.text());
}

async fn item_of(ctx: &AppContext, path: &str) -> Uuid {
    ctx.paths
        .alias_at(path)
        .await
        .expect("read")
        .unwrap_or_else(|| panic!("{path} is an address"))
        .entity_id
}

/// Every address and page-metadata change made by the content form or a save is one record, in
/// the name of whoever made it; a save that changes no address is none.
#[corlith_db::test]
async fn what_the_form_and_saves_write_to_addresses_is_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let by_root = admin(ctx).await.id.to_string();
    let mut root = login(&app, "root").await;
    pattern(ctx, "posts/{title}").await;

    // A new item's generated address: one record, the person's.
    form_create(&mut root, "First", json!({ "manual": false, "alias": "" })).await;
    let id = item_of(ctx, "/posts/first").await;
    let made = records(ctx, "paths.alias.update").await;
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].target, id.to_string());
    assert_eq!(made[0].target_kind, "alias");
    assert_eq!(made[0].actor_kind, "user");
    assert_eq!(made[0].actor_id.as_deref(), Some(by_root.as_str()));
    assert_eq!(made[0].summary["before"], Value::Null);
    assert_eq!(made[0].summary["after"], json!("/posts/first"));
    assert_eq!(made[0].summary["displaced"], json!([]));

    // A save that changes no address, sent with and without the path: nothing.
    form_edit(&mut root, ctx, id, "First", json!({})).await;
    let same = json!({ "path": { "manual": false, "alias": "" }, "meta":
        { "title": "", "description": "", "noindex": false } });
    form_edit(&mut root, ctx, id, "First", same).await;
    assert_eq!(records(ctx, "paths.alias.update").await.len(), 1);

    // Typing the address it already has makes it the author's: recorded, though the path stays
    // (eighty-fourth review BZ6).
    let kept = json!({ "path": { "manual": true, "alias": "/posts/first" } });
    form_edit(&mut root, ctx, id, "First", kept).await;
    let made = records(ctx, "paths.alias.update").await;
    assert_eq!(made.len(), 2, "{made:?}");
    assert_eq!(made[1].summary["after"], json!("/posts/first"));
    assert_eq!(made[1].summary["manual"], json!(true));

    // A typed address and page metadata: one record each.
    let typed = json!({ "path": { "manual": true, "alias": "/mine" }, "meta":
        { "title": "Shown", "description": "", "noindex": true } });
    form_edit(&mut root, ctx, id, "First", typed.clone()).await;
    let made = records(ctx, "paths.alias.update").await;
    assert_eq!(made.len(), 4, "{made:?}");
    let address = &made[2];
    assert_eq!(address.summary["before"], json!("/posts/first"));
    assert_eq!(address.summary["after"], json!("/mine"));
    assert_eq!(address.actor_id.as_deref(), Some(by_root.as_str()));
    let meta = &made[3];
    // Which parts of the metadata, not the texts (eighty-fourth review BZ2).
    assert_eq!(meta.summary["metadata"], json!(["title", "noindex"]));
    assert_eq!(meta.summary["noindex"], json!(true));
    assert!(!meta.summary.to_string().contains("Shown"), "{meta:?}");
    assert_eq!(meta.actor_id.as_deref(), Some(by_root.as_str()));
    form_edit(&mut root, ctx, id, "First", typed).await;
    assert_eq!(records(ctx, "paths.alias.update").await.len(), 4);

    // Giving up the address: a deletion.
    assert!(records(ctx, "paths.alias.delete").await.is_empty());
    let none = json!({ "path": { "manual": true, "alias": "" } });
    form_edit(&mut root, ctx, id, "First", none).await;
    let gone = records(ctx, "paths.alias.delete").await;
    assert_eq!(gone.len(), 1, "{gone:?}");
    assert_eq!(gone[0].summary["path"], json!("/mine"));
    assert_eq!(gone[0].actor_id.as_deref(), Some(by_root.as_str()));

    // A save no request carries is the system's.
    let second = article(ctx, "Second", true, None).await;
    let made = records(ctx, "paths.alias.update").await;
    let last = made.last().expect("recorded");
    assert_eq!(last.target, second.id.to_string());
    assert_eq!(last.actor_kind, "system");

    // Deleting an item deletes its address.
    ctx.entities.delete(second.id).await.expect("deleted");
    let gone = records(ctx, "paths.alias.delete").await;
    assert_eq!(gone.len(), 2, "{gone:?}");
    assert_eq!(gone[1].summary["path"], json!("/posts/second"));
}

async fn site_with_jobs(db: Db) -> App {
    app_with(db, |builder| {
        builder.jobs_workers(true).worker_config(|config| {
            config.poll_interval = Duration::from_millis(50);
        })
    })
    .await
}

async fn regenerated(ctx: &AppContext) -> Value {
    paths::enqueue_regenerate(ctx, &Actor::testing_operator(), "content", "article")
        .await
        .expect("queued");
    for _ in 0..1200 {
        let status = paths::regenerate_status(ctx)
            .await
            .expect("status")
            .unwrap_or_default();
        if status["state"] == json!("done") {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the regeneration did not end");
}

/// A regeneration brings translations' addresses in line with their items', and is one record
/// with counts, however many addresses it changes.
#[corlith_db::test]
async fn a_regeneration_handles_translations_and_is_one_record(db: Db) {
    let app = site_with_jobs(db).await;
    let ctx = app.context();
    admin(ctx).await;
    french(ctx).await;
    pattern(ctx, "posts/{title}").await;
    let root = principal(ctx, "root").await;
    let mut originals = Vec::new();
    for (title, french_title) in [("Apple", "Pomme"), ("Pear", "Poire")] {
        let item = article(ctx, title, true, None).await;
        translation::add(ctx, &root, item.id, "fr", None, version(french_title, true))
            .await
            .expect("translated");
        originals.push(item.id);
    }
    let in_french = |id| async move {
        ctx.paths
            .alias_of_in("content", id, "fr")
            .await
            .expect("read")
    };
    assert_eq!(
        in_french(originals[0]).await.as_deref(),
        Some("/posts/pomme")
    );
    pattern(ctx, "news/{title}").await;
    let before = records(ctx, "paths.alias.update").await.len();

    let status = regenerated(ctx).await;
    assert_eq!(status["changed"], json!(4), "{status}");
    assert_eq!(status["done"], json!(2), "{status}");
    assert_eq!(status["total"], json!(2), "{status}");
    assert_eq!(
        in_french(originals[0]).await.as_deref(),
        Some("/news/pomme")
    );
    assert_eq!(
        in_french(originals[1]).await.as_deref(),
        Some("/news/poire")
    );
    assert_eq!(records(ctx, "paths.alias.update").await.len(), before);
    let runs = records(ctx, "paths.alias.regenerate").await;
    // One when it was queued, one for the run.
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[1].actor_kind, "system");
    assert_eq!(runs[1].summary["changed"], json!(4));
    assert_eq!(runs[1].summary["done"], json!(2));

    // A run that changes nothing is only asked for.
    regenerated(ctx).await;
    assert_eq!(records(ctx, "paths.alias.regenerate").await.len(), 3);
}

/// An alias as a release before the rule wrote it: a second item at a path.
async fn stored_alias(db: &Db, language: &str, path: &str, id: Uuid) {
    let at = Timestamp::now();
    db.execute(
        &Query::insert()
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
                language.into(),
                path.into(),
                "content".into(),
                id.into(),
                true.into(),
                at.into(),
                at.into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("stored");
}

async fn paths_page(client: &mut TestClient, query: &str) -> Value {
    let response = client.inertia_get(&format!("/admin/paths{query}")).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    Value::Object(response.page().props)
}

fn row<'a>(props: &'a Value, path: &str, language: &str) -> &'a Value {
    props["aliases"]["items"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["path"] == json!(path) && row["language"]["code"] == json!(language))
        .unwrap_or_else(|| panic!("{path} in {language}: {}", props["aliases"]))
}

/// The Paths page names a translation's address by the translation, lists addresses naming two
/// items, and shows of each only what the reader may view.
#[corlith_db::test]
async fn the_paths_page_shows_translations_and_double_addresses_as_far_as_the_reader_may(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    french(ctx).await;
    role(
        ctx,
        "addresses",
        &["admin.access", "content.view_published", PATHS_ADMINISTER],
    )
    .await;
    user(ctx, "keeper", &["addresses"]).await;
    pattern(ctx, "posts/{title}").await;
    let root = principal(ctx, "root").await;
    let apple = article(ctx, "Apple", true, None).await;
    let pomme = translation::add(ctx, &root, apple.id, "fr", None, version("Pomme", true))
        .await
        .expect("translated");
    let plum = article(ctx, "Plum", true, None).await;
    let prune = translation::add(ctx, &root, plum.id, "fr", None, version("Prune", true))
        .await
        .expect("translated");
    let secret = article(ctx, "Secret", false, None).await;

    let mut admin_client = login(&app, "root").await;
    assert_eq!(
        paths_page(&mut admin_client, "").await["collisions"],
        json!([])
    );
    stored_alias(&ctx.db, "und", "/posts/pomme", secret.id).await;
    // The French translation of the plum is withdrawn: its address stays.
    let stored = ctx.entities.get_raw(prune.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        prune.id,
        stored.revision_id,
        version("Prune cachee", false),
        false,
    )
    .await
    .expect("unpublished");

    let props = paths_page(&mut admin_client, "").await;
    let shown = row(&props, "/posts/pomme", "fr");
    assert_eq!(shown["title"], json!("Pomme"));
    assert_eq!(shown["language"]["name"], json!("Français"));
    assert_eq!(
        shown["edit_url"],
        json!(format!("/admin/content/content/{}/edit", pomme.id))
    );
    assert_eq!(
        row(&props, "/posts/prune", "fr")["title"],
        json!("Prune cachee")
    );
    let collisions = props["collisions"].as_array().expect("collisions");
    assert_eq!(collisions.len(), 1, "{collisions:?}");
    assert_eq!(collisions[0]["path"], json!("/posts/pomme"));
    let titles: Vec<&Value> = collisions[0]["held"]
        .as_array()
        .expect("held")
        .iter()
        .map(|held| &held["title"])
        .collect();
    assert!(titles.contains(&&json!("Pomme")), "{titles:?}");
    assert!(titles.contains(&&json!("Secret")), "{titles:?}");

    let mut keeper = login(&app, "keeper").await;
    let props = paths_page(&mut keeper, "").await;
    let hidden = row(&props, "/posts/prune", "fr");
    assert_eq!(hidden["title"], Value::Null);
    assert_eq!(hidden["edit_url"], Value::Null);
    let held = props["collisions"][0]["held"].as_array().expect("held");
    assert_eq!(held.len(), 2, "{held:?}");
    let unseen = held
        .iter()
        .find(|held| held["language"].is_null())
        .expect("the unpublished item's");
    assert_eq!(unseen["title"], Value::Null);
    assert_eq!(unseen["edit_url"], Value::Null);
    assert!(!props.to_string().contains("Secret"), "{props}");
    assert!(!props.to_string().contains("Prune cachee"), "{props}");
    assert_eq!(props["can_redirect"], json!(false));
}

fn crumbs(layout: &Value) -> Vec<(String, Value)> {
    layout["breadcrumbs"]
        .as_array()
        .expect("breadcrumbs")
        .iter()
        .map(|crumb| {
            (
                crumb["title"].as_str().unwrap_or_default().to_owned(),
                crumb["href"].clone(),
            )
        })
        .collect()
}

/// The content form's fields of a typed address.
fn typed(path: &str) -> Value {
    json!({ "path": { "manual": true, "alias": path } })
}

/// Breadcrumbs by address in another language look among that language's addresses too, and
/// never name a translation the reader may not view.
#[corlith_db::test]
async fn breadcrumbs_by_address_follow_the_language(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    french(ctx).await;
    pattern(ctx, "{title}").await;
    let root = principal(ctx, "root").await;
    let mut editor = login(&app, "root").await;
    let docs = article(ctx, "Docs", true, None).await;
    let guide = article(ctx, "Guide", true, None).await;
    form_edit(&mut editor, ctx, guide.id, "Guide", typed("/docs/guide")).await;
    let documents = translation::add(ctx, &root, docs.id, "fr", None, version("Documents", true))
        .await
        .expect("translated");
    let manuel = translation::add(ctx, &root, guide.id, "fr", None, version("Manuel", true))
        .await
        .expect("translated");
    form_edit(
        &mut editor,
        ctx,
        documents.id,
        "Documents",
        typed("/papiers"),
    )
    .await;
    form_edit(
        &mut editor,
        ctx,
        manuel.id,
        "Manuel",
        typed("/papiers/manuel"),
    )
    .await;

    let mut visitor = visitor(&app).await;
    let shown = visitor.get("/fr/papiers/manuel").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let trail = crumbs(&shown.page().props["layout"]);
    assert!(
        trail.contains(&("Documents".to_owned(), json!("/fr/papiers"))),
        "{trail:?}"
    );

    let stored = ctx.entities.get_raw(documents.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        documents.id,
        stored.revision_id,
        version("Documents caches", false),
        false,
    )
    .await
    .expect("unpublished");
    let shown = visitor.get("/fr/papiers/manuel").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let trail = crumbs(&shown.page().props["layout"]);
    assert!(
        !trail
            .iter()
            .any(|(title, href)| title.starts_with("Documents") || href == &json!("/fr/papiers")),
        "{trail:?}"
    );
}

/// Eighty-fourth review BZ8: what an item's page metadata was before a save is read where the save
/// writes it, not from this server's cache, which may not know yet what another one stored: that
/// would swallow a save that puts the old value back, and record a wrong `before`.
#[corlith_db::test]
async fn metadata_is_compared_with_what_is_stored_and_not_with_the_cache(db: Db) {
    let slow = |db: Db| {
        app_with(db, |builder| {
            builder.settings(|settings| settings.cache.sync_interval_ms = 600_000)
        })
    };
    let (one, two) = (slow(db.clone()).await, slow(db).await);
    let ctx = one.context();
    admin(ctx).await;
    let id = article(ctx, "First", true, None).await.id;
    let mut here = login(&one, "root").await;
    let mut there = login(&two, "root").await;
    let meta =
        |noindex: bool| json!({ "meta": { "title": "", "description": "", "noindex": noindex } });
    let held = ctx.paths.item_meta(id).await.expect("read");
    assert!(!held.noindex);
    form_edit(&mut there, two.context(), id, "First", meta(true)).await;
    assert_eq!(ctx.paths.item_meta(id).await.expect("read"), held, "cached");
    form_edit(&mut here, ctx, id, "First", meta(false)).await;
    let stored = ctx.paths.store().metadata(id).await.expect("read");
    assert!(
        !stored.unwrap_or_default().noindex,
        "the save was swallowed"
    );
    assert_eq!(records(ctx, "paths.alias.update").await.len(), 2);
}
