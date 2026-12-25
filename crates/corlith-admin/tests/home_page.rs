//! The site's home page (`SiteConfig::home_page`): the list of newest items, or one published
//! item, whose only address `/` then is; and the content type a new site has for designed pages.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_db::schema::{Migration, Sql, Step};
use corlith_entity::{Entity, RevisionMeta};
use corlith_http::inertia::Page;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::{App, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

const CONFIG: &str = "/admin/config";

/// What the setting says of `item`; empty for the list.
fn named(item: Option<Uuid>) -> String {
    item.map(|id| format!("item:{id}")).unwrap_or_default()
}

async fn choose(root: &mut TestClient, item: Option<Uuid>) -> TestResponse {
    let settings = json!({ "name": "Mill", "front_page_subtype": "", "home_page": named(item) });
    send(root, Method::PUT, CONFIG, settings, CONFIG).await
}

/// Three published articles, the first of them at `/welcome` and chosen as the home page.
async fn site(db: Db) -> (App, TestClient, Entity) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let new = "/admin/content/content/new/article";
    let body = json!({
        "title": "Welcome", "published": true, "fields": { "body": "Come in" },
        "path": { "alias": "/welcome", "manual": true },
    });
    let made = send(&mut root, Method::POST, new, body, new).await;
    assert_eq!(made.status, StatusCode::FOUND, "{}", made.text());
    for title in ["One", "Two"] {
        article(ctx, title, true, None).await;
    }
    let found = ctx.paths.alias_at("/welcome").await.expect("reads");
    let item = found.expect("an alias").entity_id;
    let item = ctx.entities.get_raw(item).await.expect("the item");
    assert_redirect(&choose(&mut root, Some(item.id)).await, 303, CONFIG);
    (app, root, item)
}

async fn publish(ctx: &AppContext, id: Uuid, published: bool) {
    let stored = ctx.entities.get_raw(id).await.expect("the item");
    let change = |data: &mut corlith_entity::EntityData| {
        data.status = published;
        Ok(())
    };
    let meta = RevisionMeta::default();
    let saved = ctx.entities.edit(id, stored.revision_id, meta, change);
    saved.await.expect("saved");
}

/// The titles `/` lists.
async fn listed(client: &mut TestClient) -> Vec<String> {
    let page = page(client, "/", "Site/Home").await;
    let items = page.props["items"]["items"].as_array().expect("items");
    let titles = items.iter().map(|item| item["title"].as_str());
    let mut titles: Vec<String> = titles.map(|t| t.expect("a title").to_owned()).collect();
    titles.sort();
    titles
}

/// The item shown at `path`, which is its own address or the home page.
async fn shown(client: &mut TestClient, path: &str) -> Page {
    let component = match path {
        "/" | "/fr" => "Site/Home",
        _ => "Site/Entity",
    };
    let page = page(client, path, component).await;
    assert!(page.props.contains_key("entity"), "{path} shows the list");
    page
}

/// Where `path` leads.
async fn leads(client: &mut TestClient, path: &str) -> (StatusCode, String) {
    let answer = client.get(path).await;
    let to = answer.location().unwrap_or_default().to_owned();
    (answer.status, to)
}

fn home() -> (StatusCode, String) {
    (StatusCode::FOUND, "/".to_owned())
}

#[corlith_db::test]
async fn a_chosen_item_is_the_home_page_and_has_one_address(db: Db) {
    let (app, mut root, item) = site(db).await;
    let ctx = app.context();
    let mut stranger = visitor(&app).await;
    for _ in 0..2 {
        let page = shown(&mut stranger, "/").await;
        assert_eq!(page.props["entity"]["title"], json!("Welcome"));
        let layout = &page.props["layout"];
        assert_eq!(layout["canonical_url"], json!("http://localhost:8080/"));
        assert_eq!(
            layout["breadcrumbs"],
            json!([{ "title": "Home", "href": null }])
        );
        assert_eq!(layout["meta"]["title"], json!("Welcome"));
        assert_eq!(layout["meta"]["og"]["type"], json!("website"));
    }
    let internal = format!("/content/{}", item.id);
    for path in ["/welcome", internal.as_str()] {
        assert_eq!(leads(&mut stranger, path).await, home(), "{path}");
    }
    let first = TestClient::new(app.router()).get("/").await;
    assert_eq!(first.header("set-cookie"), None);

    // The description written for search engines is said there; the sitemap has it once.
    let sitemap = async |client: &mut TestClient| client.get("/sitemap/1.xml").await.text();
    let map = sitemap(&mut stranger).await;
    assert_eq!(map.matches("<loc>").count(), 3, "{map}");
    assert!(map.contains("<loc>http://localhost:8080/</loc>"), "{map}");
    assert!(
        !map.contains("welcome") && !map.contains(&internal),
        "{map}"
    );
    let edit = format!("/admin/content/content/{}/edit", item.id);
    let body = json!({
        "title": "Welcome", "published": true, "fields": { "body": "Come in" },
        "revision_id": item.revision_id,
        "meta": { "title": "", "description": "All about us", "noindex": true },
    });
    let path = format!("/admin/content/content/{}", item.id);
    let saved = send(&mut root, Method::PUT, &path, body, &edit).await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    let page = shown(&mut stranger, "/").await;
    assert_eq!(
        page.props["layout"]["meta"]["description"],
        json!("All about us")
    );
    let map = sitemap(&mut stranger).await;
    assert!(!map.contains("<loc>http://localhost:8080/</loc>"), "{map}");

    // Back to the list: the item is at its own address again.
    assert_redirect(&choose(&mut root, None).await, 303, CONFIG);
    assert_eq!(listed(&mut stranger).await, ["One", "Two", "Welcome"]);
    shown(&mut stranger, "/welcome").await;
    let stored = ctx.config.get("system.site").await.expect("reads");
    assert_eq!(stored.expect("stored")["home_page"], json!(""));
}

#[corlith_db::test]
async fn what_visitors_may_not_see_is_not_shown_at_home(db: Db) {
    let (app, mut root, item) = site(db).await;
    let ctx = app.context();
    let mut stranger = visitor(&app).await;
    // Kept, then changed: the page kept is not served again.
    for _ in 0..2 {
        shown(&mut stranger, "/").await;
    }
    publish(ctx, item.id, false).await;
    assert_eq!(listed(&mut stranger).await, ["One", "Two"]);
    assert_eq!(stranger.get("/welcome").await.status, StatusCode::NOT_FOUND);
    // Whoever may see it finds it at its own address, and the list at `/`.
    listed(&mut root).await;
    shown(&mut root, "/welcome").await;
    // The rest of the settings can still be saved.
    assert_redirect(&choose(&mut root, Some(item.id)).await, 303, CONFIG);

    publish(ctx, item.id, true).await;
    shown(&mut stranger, "/").await;
    assert_eq!(leads(&mut stranger, "/welcome").await, home());

    // Published, but not for visitors any more, then for them again.
    let grant = async |permissions: Vec<String>| {
        let grants = [("anonymous".to_owned(), permissions)].into();
        governance::save_grants(ctx, &Actor::testing_operator(), grants, false, &[])
            .await
            .expect("saved");
    };
    grant(Vec::new()).await;
    assert!(listed(&mut stranger).await.is_empty());
    assert!(!stranger.get("/").await.text().contains("Welcome"));
    shown(&mut root, "/").await;
    grant(vec!["content.view_published".to_owned()]).await;
    shown(&mut stranger, "/").await;

    ctx.entities.delete(item.id).await.expect("deleted");
    assert_eq!(listed(&mut stranger).await, ["One", "Two"]);
}

#[corlith_db::test]
async fn only_a_published_item_can_be_chosen_by_who_runs_the_site(db: Db) {
    let (app, mut root, item) = site(db.clone()).await;
    let ctx = app.context();
    let draft = article(ctx, "Draft", false, None).await;
    for wrong in [draft.id, Uuid::nil()] {
        let refused = choose(&mut root, Some(wrong)).await;
        let errors = errors_after(&mut root, &refused, CONFIG).await;
        assert_eq!(
            errors,
            json!({ "home_page": "is not a published content item" })
        );
    }
    role(ctx, "editor", &["admin.access", "content.view_unpublished"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(choose(&mut eddie, None).await.status, StatusCode::FORBIDDEN);
    let page = page(&mut root, CONFIG, "Admin/Config/Index").await;
    assert_eq!(
        page.props["site_settings"]["home_page"],
        json!(named(Some(item.id)))
    );
    // Configuration from another site names an item this one does not have.
    let settings = json!({ "name": "Mill", "front_page_subtype": "", "home_page": named(Some(Uuid::now_v7())) });
    ctx.config
        .set("system.site", &settings)
        .await
        .expect("stored");
    let app = common::app(db).await;
    let mut stranger = visitor(&app).await;
    assert_eq!(listed(&mut stranger).await, ["One", "Two", "Welcome"]);
}

#[corlith_db::test]
async fn each_language_has_its_home_page(db: Db) {
    let (app, _root, item) = site(db).await;
    let ctx = app.context();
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
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let root = root.expect("the administrator");
    let edit = EntityEdit {
        title: "Bienvenue".into(),
        published: true,
        fields: serde_json::Map::new(),
    };
    let french = translation::add(ctx, &root, item.id, "fr", None, edit).await;
    let french = french.expect("translated");
    let mut stranger = visitor(&app).await;
    let page = shown(&mut stranger, "/fr").await;
    assert_eq!(page.props["entity"]["title"], json!("Bienvenue"));
    let layout = &page.props["layout"];
    let french_home = layout["canonical_url"].as_str().expect("an address");
    let french_home = french_home
        .strip_prefix("http://localhost:8080")
        .expect("this site's")
        .to_owned();
    assert!(["/fr", "/fr/"].contains(&french_home.as_str()));
    let alternates = layout["alternates"].as_array().expect("alternates");
    let of = |code: &str| {
        let found = alternates.iter().find(|a| a["hreflang"] == json!(code));
        found.expect("the language")["href"].clone()
    };
    assert_eq!(of("en"), json!("http://localhost:8080/"));
    assert_eq!(of("x-default"), json!("http://localhost:8080/"));
    assert_eq!(of("fr"), layout["canonical_url"]);
    for path in [
        "/fr/welcome".to_owned(),
        format!("/fr/content/{}", item.id),
        format!("/content/{}", french.id),
    ] {
        assert_eq!(
            leads(&mut stranger, &path).await,
            (StatusCode::FOUND, french_home.clone()),
            "{path}"
        );
    }
    assert_eq!(leads(&mut stranger, "/welcome").await, home());
    let map = stranger.get("/fr/sitemap/1.xml").await.text();
    assert_eq!(map.matches("<loc>").count(), 1, "{map}");
    // Hidden again, its words are shown to nobody; the original stands in.
    publish(ctx, french.id, false).await;
    let page = shown(&mut stranger, "/fr").await;
    assert_eq!(page.props["entity"]["title"], json!("Welcome"));
}

#[corlith_db::test]
async fn blocks_and_links_of_the_front_page_know_the_chosen_item(db: Db) {
    let (app, mut root, item) = site(db).await;
    let url = "/admin/placements";
    let text = |id: &str, conditions: Value| {
        json!({
            "id": id, "zone": "footer", "title": "", "conditions": conditions,
            "piece": { "kind": "text", "text": id },
        })
    };
    let placed = json!({ "placements": [
        text("by_path", json!({ "paths": ["/"] })),
        text("by_kind", json!({ "page_kinds": ["home"] })),
        text("items", json!({ "page_kinds": ["item"] })),
        text("articles", json!({ "subtypes": ["article"] })),
    ] });
    let saved = send(&mut root, Method::PUT, url, placed, url).await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    let menu = json!({ "label": "Main", "links": [
        { "id": "start", "title": "", "target": { "kind": "item", "id": item.id }, "position": 0, "enabled": true, "children": [] },
    ] });
    let saved = send(
        &mut root,
        Method::PUT,
        "/admin/menus/main",
        menu,
        "/admin/menus/main",
    )
    .await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    let mut stranger = visitor(&app).await;
    let page = shown(&mut stranger, "/").await;
    let layout = &page.props["layout"];
    let there = layout["zones"]["footer"].as_array().expect("the footer");
    let there: Vec<_> = there.iter().map(|piece| piece["id"].clone()).collect();
    assert_eq!(there, ["by_path", "by_kind", "articles"]);
    let link = &layout["menus"]["main"][0];
    assert_eq!(link["href"], json!("/"));
    assert_eq!(link["active"], json!(true));
}

#[corlith_db::test]
async fn a_new_site_can_design_pages_and_an_older_one_is_offered_it(db: Db) {
    let app = common::app(db.clone()).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let types = async |client: &mut TestClient| {
        let page = page(client, "/admin/structure", "Admin/Structure/Index").await;
        let types = page.props["entity_types"].as_array().expect("types");
        let content = types.iter().find(|kind| kind["name"] == json!("content"));
        content.expect("content")["subtypes"].clone()
    };
    let first = types(&mut root).await;
    let kind = first[1].clone();
    assert_eq!(kind["name"], json!("designed_page"));
    assert_eq!(kind["label"], json!("Designed page"));
    let field = &kind["fields"][0];
    assert_eq!(field["field_type"], json!("composition"));
    assert_eq!(field["cardinality"], json!(1));
    assert_eq!(field["settings"]["design"], json!(true));

    // Made, designed and shown at `/`.
    let new = "/admin/content/content/new/designed_page";
    let words = json!({
        "parts": [{ "kind": "box", "id": "b", "parts": [
            { "kind": "paragraph", "id": "p", "text": [{ "text": "Hello there" }] },
        ] }],
        "design": { "version": 1, "parts": { "b": { "name": "Opening" } } },
    });
    let body = json!({
        "title": "Start", "published": true, "fields": { "body": words }, "design": "body",
    });
    let made = send(&mut root, Method::POST, new, body, new).await;
    let designer = made.location().expect("the designer").to_owned();
    assert!(designer.ends_with("/design?field=body"), "{designer}");
    let item = designer.split('/').nth(4).expect("the item");
    let item = Uuid::parse_str(item).expect("an id");
    assert_redirect(&choose(&mut root, Some(item)).await, 303, CONFIG);
    let mut stranger = visitor(&app).await;
    let page = shown(&mut stranger, "/").await;
    assert_eq!(page.props["byline"], json!(false));
    assert!(stranger.get("/").await.text().contains("Hello there"));

    // A site from before it: nothing is added until somebody who may asks for it.
    choose(&mut root, None).await;
    ctx.entities.delete(item).await.expect("deleted");
    let gone = "/admin/structure/content/designed_page";
    send(
        &mut root,
        Method::DELETE,
        gone,
        json!({}),
        "/admin/structure",
    )
    .await;
    assert_eq!(types(&mut root).await.as_array().expect("types").len(), 2);
    let app = common::app(db).await;
    let ctx = app.context();
    let mut root = login(&app, "root").await;
    assert_eq!(types(&mut root).await.as_array().expect("types").len(), 2);
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddie", &["editor"]).await;
    let add = "/admin/structure/designed-page";
    let mut eddie = login(&app, "eddie").await;
    let refused = send(&mut eddie, Method::POST, add, json!({}), "/admin/structure").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let added = send(&mut root, Method::POST, add, json!({}), "/admin/structure").await;
    assert_redirect(&added, 302, "/admin/structure");
    assert_eq!(types(&mut root).await, first, "as a new site has it");
    let again = send(&mut root, Method::POST, add, json!({}), "/admin/structure").await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

/// The type and the way it is shown stand together or not at all: where the second could not be
/// written, the first is not there either, and asking again makes both.
#[corlith_db::test]
async fn a_half_made_type_is_not_left_behind(db: Db) {
    const PAGE: &str = "presentation.content.designed_page.full";
    const REFUSE: &str = "ALTER TABLE config ADD CONSTRAINT tripwire \
         CHECK (name <> 'presentation.content.designed_page.full')";
    const TRIPWIRE: Migration = Migration::new(
        "test",
        "0001_tripwire",
        &[Step::Raw {
            postgres: Sql::Run(REFUSE),
            mysql: Sql::Run(REFUSE),
            sqlite: Sql::Run(
                "CREATE TRIGGER tripwire BEFORE INSERT ON config \
                 WHEN NEW.name = 'presentation.content.designed_page.full' \
                 BEGIN SELECT RAISE(ABORT, 'tripwire'); END",
            ),
        }],
    );
    const LIFTED: Migration = Migration::new(
        "test",
        "0002_lifted",
        &[Step::Raw {
            postgres: Sql::Run("ALTER TABLE config DROP CONSTRAINT tripwire"),
            mysql: Sql::Run("ALTER TABLE config DROP CONSTRAINT tripwire"),
            sqlite: Sql::Run("DROP TRIGGER tripwire"),
        }],
    );
    let app = app(db.clone()).await;
    let ctx = app.context();
    let (content, designed) = (name("content"), name("designed_page"));
    let actor = Actor::testing_operator();
    let first = ctx.config.get(PAGE).await.expect("reads");
    assert!(first.is_some(), "a new site has it");
    let deleted = ctx
        .entity_access
        .delete_subtype(&actor, &content, &designed);
    deleted.await.expect("deleted");
    db.migrate(&[TRIPWIRE]).await.expect("tripwire");
    let half = corlith_kernel::system::add_designed_page(ctx, &actor).await;
    half.expect_err("its presentation cannot be written");
    assert!(ctx.subtypes.get(&content, &designed).await.is_err());

    db.migrate(&[TRIPWIRE, LIFTED]).await.expect("lifted");
    let whole = corlith_kernel::system::add_designed_page(ctx, &actor).await;
    whole.expect("made");
    assert_eq!(ctx.config.get(PAGE).await.expect("reads"), first);
}
