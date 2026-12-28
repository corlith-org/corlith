//! The pieces of error pages through HTTP, on every backend. An error page answers any address, so
//! what it shows is kept by which placements the address matches and never by the address: a
//! flood of unknown ones makes one entry, and no visitor sees what was made for another address's
//! conditions, menu trail, language or signed-in account.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppContext, paths};
use corlith_paths::menu::{LinkTarget, MenuLink};
use serde_json::{Value, json};

const URL: &str = "/admin/placements";

async fn set(app: &App, placements: Value) {
    let mut root = login(app, "root").await;
    let response = send(
        &mut root,
        Method::PUT,
        URL,
        json!({ "placements": placements }),
        URL,
    )
    .await;
    assert_redirect(&response, 303, URL);
}

fn text(id: &str, words: &str, conditions: Value) -> Value {
    json!({ "id": id, "zone": "feature", "title": "", "piece": { "kind": "text", "text": words }, "conditions": conditions })
}

/// The pieces of the zone on the error page at `path`.
async fn missing(client: &mut TestClient, path: &str) -> Vec<Value> {
    let response = client.inertia_get(path).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    let page = response.page();
    assert_eq!(page.component, "Error", "{path}");
    page.props["theme"]["pieces"]["feature"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn ids(pieces: &[Value]) -> Vec<&str> {
    pieces
        .iter()
        .filter_map(|piece| piece["id"].as_str())
        .collect()
}

/// How many results of zones of pieces are kept (the sign-in page's among them).
async fn kept(ctx: &AppContext) -> usize {
    let rows: Vec<(Value,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("tags")
                .from("cache_entries")
                .and_where(Expr::col("bin").eq("paths"))
                .to_owned(),
        )
        .await
        .expect("read");
    rows.iter()
        .filter(|(tags,)| tags.to_string().contains("theme.placements"))
        .count()
}

async fn block(ctx: &AppContext, title: &str, published: bool) -> uuid::Uuid {
    ctx.entities
        .create(
            NewEntity::new(
                name("block"),
                name("basic"),
                EntityData::new(title)
                    .published(published)
                    .field("body", json!(title)),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("block")
        .id
}

async fn site(app: &App) {
    let ctx = app.context();
    admin(ctx).await;
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("block"), name("basic"), "Basic piece")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
}

#[corlith_db::test]
async fn unknown_addresses_share_what_their_conditions_match(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(&app).await;
    set(
        &app,
        json!([
            text("all", "Everywhere", json!({})),
            text("news", "Old news", json!({ "paths": ["/news/*"] })),
            text("shop", "Closed shop", json!({ "paths": ["/shop/*"] })),
        ]),
    )
    .await;
    let mut visitor = visitor(&app).await;
    let before = kept(ctx).await;
    assert_eq!(ids(&missing(&mut visitor, "/nowhere-0").await), ["all"]);
    assert_eq!(kept(ctx).await, before + 1, "kept for the next address");
    for number in 1..20 {
        let path = format!("/nowhere-{number}");
        assert_eq!(ids(&missing(&mut visitor, &path).await), ["all"]);
    }
    assert_eq!(
        kept(ctx).await,
        before + 1,
        "a flood of addresses makes no entries"
    );
    // What one address's conditions match is not shown at another, in either order.
    for _ in 0..2 {
        assert_eq!(
            ids(&missing(&mut visitor, "/news/a").await),
            ["all", "news"]
        );
        assert_eq!(
            ids(&missing(&mut visitor, "/shop/a").await),
            ["all", "shop"]
        );
        assert_eq!(
            ids(&missing(&mut visitor, "/news/b").await),
            ["all", "news"]
        );
        assert_eq!(ids(&missing(&mut visitor, "/elsewhere").await), ["all"]);
    }
    assert_eq!(kept(ctx).await, before + 3);
}

#[corlith_db::test]
async fn a_menu_marks_the_address_asked_for_and_no_other(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(&app).await;
    let link = |id: &str, path: &str| MenuLink {
        id: id.into(),
        title: id.into(),
        target: LinkTarget::Path { path: path.into() },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    let links = vec![link("first", "/first"), link("second", "/second")];
    paths::save_menu(ctx, &Actor::testing_operator(), "main", "Main menu", links)
        .await
        .expect("menu");
    set(
        &app,
        json!([{ "id": "menu", "zone": "feature", "piece": { "kind": "menu", "menu": "main" } }]),
    )
    .await;
    let mut visitor = visitor(&app).await;
    let before = kept(ctx).await;
    for (path, marked) in [
        ("/first", [true, false]),
        ("/second", [false, true]),
        ("/neither", [false, false]),
        ("/first", [true, false]),
    ] {
        let pieces = missing(&mut visitor, path).await;
        let links = pieces[0]["links"].as_array().expect("links");
        let active: Vec<bool> = links.iter().map(|link| link["active"] == true).collect();
        assert_eq!(active, marked, "{path}");
    }
    assert_eq!(kept(ctx).await, before + 1);
}

#[corlith_db::test]
async fn an_account_and_a_language_and_a_change_each_have_their_own(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(&app).await;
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
    let draft = block(ctx, "Secret plans", false).await;
    let public = block(ctx, "About us", true).await;
    let placed = |last: Value| {
        json!([
            { "id": "plans", "zone": "feature", "piece": { "kind": "content", "item": draft } },
            { "id": "about", "zone": "feature", "piece": { "kind": "content", "item": public } },
            last,
        ])
    };
    let french = text("french", "Bonjour", json!({ "languages": ["fr"] }));
    set(&app, placed(french)).await;
    // The administrator sees the draft on the page; nothing of that is kept.
    let mut root = login(&app, "root").await;
    let before = kept(ctx).await;
    assert_eq!(
        ids(&missing(&mut root, "/nowhere").await),
        ["plans", "about"]
    );
    assert_eq!(kept(ctx).await, before);
    let mut visitor = visitor(&app).await;
    for _ in 0..2 {
        assert_eq!(ids(&missing(&mut visitor, "/nowhere").await), ["about"]);
        assert_eq!(
            ids(&missing(&mut visitor, "/fr/nowhere").await),
            ["about", "french"]
        );
    }
    assert_eq!(
        ids(&missing(&mut root, "/nowhere").await),
        ["plans", "about"]
    );
    // A changed item reaches the next visitor, and so do changed placements.
    let stored = ctx.entities.get_raw(public).await.expect("block");
    let data = EntityData::new("All about us")
        .published(true)
        .field("body", json!("About us"));
    ctx.entities
        .update(public, stored.revision_id, data, RevisionMeta::default())
        .await
        .expect("saved");
    let pieces = missing(&mut visitor, "/nowhere").await;
    assert_eq!(pieces[0]["item"]["title"], "All about us");
    set(&app, placed(text("new", "Just in", json!({})))).await;
    assert_eq!(
        ids(&missing(&mut visitor, "/nowhere").await),
        ["about", "new"]
    );
}
