//! Exploit tests for the fourteenth security review through HTTP, on every backend. Each test
//! failed against the code the review read and passes with its fix.

mod common;

use axum::http::StatusCode;
use common::*;
use corlith_auth::Principal;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::governance::Actor;
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{AppContext, EntityEdit, paths};
use serde_json::{Value, json};

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

async fn root(ctx: &AppContext) -> Principal {
    let user = admin(ctx).await;
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

/// English (the site language) and French, under the `/fr` prefix.
async fn french(ctx: &AppContext) {
    let mut settings = LanguageSettings::default();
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

async fn stories(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story").with_field(
                FieldDefinition::new(name("summary"), "Summary", name("text")).per_language(true),
            ),
        )
        .await
        .expect("subtype");
}

// -- E3 -------------------------------------------------------------------------------------

/// E3: a translation's language-slot alias was published to everyone — in the language
/// switcher, `hreflang`, menus, the front page's links and the redirect of `/fr/content/<id>`
/// — and resolved, so an unpublished translation's slug (made from its embargoed title)
/// leaked to every visitor.
#[corlith_db::test]
async fn e3_an_unpublished_translations_alias_is_never_shown_to_visitors(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    french(ctx).await;
    stories(ctx).await;
    paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let root = root(ctx).await;
    let x = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("About X", true, json!({})),
        )
        .await
        .expect("story");
    assert_eq!(
        ctx.paths
            .alias_of("content", x.id)
            .await
            .expect("alias")
            .as_deref(),
        Some("/about-x")
    );
    let fr = translation::add(
        ctx,
        &root,
        x.id,
        "fr",
        None,
        edit("Fusion secrete", false, json!({})),
    )
    .await
    .expect("translated");
    // Since the fifteenth review's F20 fix a translation never published has no alias at all;
    // one published once and unpublished again keeps the alias it had, hidden.
    assert_eq!(
        ctx.paths
            .alias_of_in("content", x.id, "fr")
            .await
            .expect("alias"),
        None,
        "a translation never published gets no alias from its embargoed title"
    );
    for published in [true, false] {
        let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
        translation::save(
            ctx,
            &root,
            fr.id,
            stored.revision_id,
            edit("Fusion secrete", published, json!({})),
            false,
        )
        .await
        .expect("saved");
    }
    assert_eq!(
        ctx.paths
            .alias_of_in("content", x.id, "fr")
            .await
            .expect("alias")
            .as_deref(),
        Some("/fusion-secrete"),
        "the translation has its own alias in its language"
    );

    let mut visitor = visitor(&app).await;
    for path in ["/about-x", "/fr/about-x", "/fr", "/", "/fr/sitemap/1.xml"] {
        let response = visitor.get(path).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{path}: {}",
            response.text()
        );
        assert!(
            !response.text().contains("fusion-secrete"),
            "E3: {path} shows an unpublished translation's alias"
        );
    }
    let moved = visitor.get(&format!("/fr/content/{}", x.id)).await;
    assert_ne!(
        moved.header("location"),
        Some("/fr/fusion-secrete"),
        "E3: the item's French address names its unpublished translation's alias"
    );
    assert_eq!(
        visitor.get("/fr/fusion-secrete").await.status,
        StatusCode::NOT_FOUND,
        "E3: an unpublished translation's alias resolves"
    );

    // Published, the translation is at its own address for everyone.
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit("Fusion secrete", true, json!({})),
        false,
    )
    .await
    .expect("published");
    let moved = visitor.get(&format!("/fr/content/{}", x.id)).await;
    assert_eq!(moved.header("location"), Some("/fr/fusion-secrete"));
    assert_eq!(
        visitor.get("/fr/fusion-secrete").await.status,
        StatusCode::OK
    );
    assert!(
        visitor
            .get("/about-x")
            .await
            .text()
            .contains("/fr/fusion-secrete")
    );
}

// -- E5 -------------------------------------------------------------------------------------

/// E5: with an admin language preference, the page path kept the URL's language prefix, so
/// `/fr/admin/...` was treated as a public page: the theme prop (and, on its error pages, the
/// theme's stylesheets) reached the admin.
#[corlith_db::test]
async fn e5_the_admin_under_a_language_prefix_is_never_themed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    french(ctx).await;
    let user = admin(ctx).await;
    language::resolve::set_preference(ctx, user.id, Some("fr"))
        .await
        .expect("preference");
    let mut root = login(&app, "root").await;
    for path in ["/fr/admin/nope", "/fr/admin"] {
        let response = root.inertia_get(path).await;
        let page: Value = serde_json::from_slice(&response.body).expect("an Inertia page");
        assert!(
            page["props"].get("theme").is_none(),
            "E5: {path} ({}) carries the theme prop",
            page["component"]
        );
    }
    let html = root.get("/fr/admin/nope").await.text();
    assert!(
        !html.contains("data-theme-style"),
        "E5: an admin error page links theme stylesheets"
    );
    // Without the prefix nothing changes.
    let response = root.inertia_get("/admin").await;
    let page: Value = serde_json::from_slice(&response.body).expect("an Inertia page");
    assert!(page["props"].get("theme").is_none());
}

// -- D13 ------------------------------------------------------------------------------------

/// D13 (fourteenth review E12): a pending unpublish still takes the item offline after a manual
/// republish — whether it should is an open owner decision — but the editor who saves the item
/// published was not told.
#[corlith_db::test]
async fn d13_saving_an_item_published_says_a_pending_unpublish_still_stands(db: Db) {
    use axum::http::Method;
    use corlith_kernel::editorial::schedule::{self, Action};
    let app = app(db).await;
    let ctx = app.context();
    let root_user = admin(ctx).await;
    let root = ctx
        .access
        .principal_for(Some(root_user.id))
        .await
        .expect("principal");
    let item = article(ctx, "Offer", true, Some(&root_user)).await;
    schedule::set(
        ctx,
        &root,
        &Actor::principal(&root),
        &name("content"),
        item.id,
        Action::Unpublish,
        Some(chrono::Utc::now() + chrono::TimeDelta::days(2)),
        Some(item.revision_id),
    )
    .await
    .expect("set")
    .expect("a schedule");
    let mut client = login(&app, "root").await;
    let path = format!("/admin/content/content/{}", item.id);
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "title": "Offer", "published": true, "fields": {}, "revision_id": item.revision_id }),
        &format!("{path}/edit"),
    )
    .await;
    let flash = flash_after(&mut client, &response).await.join(" ");
    assert!(
        flash.contains("still scheduled to be unpublished"),
        "D13: the editor is not told a pending unpublish stands: {flash}"
    );
    // Saved unpublished, there is nothing to say.
    let stored = ctx.entities.get_raw(item.id).await.expect("stored");
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "title": "Offer", "published": false, "fields": {}, "revision_id": stored.revision_id }),
        &format!("{path}/edit"),
    )
    .await;
    let flash = flash_after(&mut client, &response).await.join(" ");
    assert!(!flash.contains("unpublished at"), "{flash}");
}
