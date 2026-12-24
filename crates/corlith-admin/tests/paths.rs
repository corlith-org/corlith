//! Human-friendly URLs end to end (docs/PAGES.md, "Paths, menus and page metadata"): aliases
//! from the content form and from patterns, redirects (automatic and managed), request
//! resolution and canonicalisation, access after resolution, the page cache, menus per role,
//! breadcrumbs, the sitemap and robots.txt, page metadata, the admin pages, the hooks, and the
//! attacks each guard exists for.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::{HookBus, handler_fn};
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{Actor, AuditQuery, audit_log};
use corlith_kernel::paths::{
    self, MENUS_ADMINISTER, PATHS_ADMINISTER, REDIRECTS_ADMINISTER, REDIRECTS_EXTERNAL,
};
use corlith_kernel::{App, AppContext, Module, Registrar};
use corlith_paths::menu::{LinkTarget, MenuLink};
use corlith_paths::{CasePolicy, PathSettings};
use serde_json::{Value, json};
use uuid::Uuid;

const EDITOR: [&str; 5] = [
    "admin.access",
    "content.article.create",
    "content.article.edit_any",
    "content.view_unpublished",
    "content.view_published",
];

async fn create(
    client: &mut TestClient,
    title: &str,
    published: bool,
    path: Value,
) -> TestResponse {
    send(
        client,
        Method::POST,
        "/admin/content/content/new/article",
        json!({
            "title": title, "published": published, "fields": { "body": "Body" }, "path": path,
        }),
        "/admin/content/content/new/article",
    )
    .await
}

async fn id_of(ctx: &AppContext, title: &str) -> Uuid {
    let query = corlith_entity::EntityQuery::new(name("content"))
        .title_contains(title)
        .with_context(corlith_kernel::access::plugin_context(&name("tests")));
    ctx.entities
        .query(&query)
        .await
        .expect("query")
        .items
        .first()
        .unwrap_or_else(|| panic!("{title} was created"))
        .id
}

async fn edit(
    client: &mut TestClient,
    ctx: &AppContext,
    id: Uuid,
    title: &str,
    extra: Value,
) -> TestResponse {
    let entity = ctx.entities.get_raw(id).await.expect("stored");
    let mut body = json!({
        "title": title, "published": entity.status, "fields": entity.fields,
        "revision_id": entity.revision_id,
    });
    if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
        body.extend(extra);
    }
    send(
        client,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        body,
        &format!("/admin/content/content/{id}/edit"),
    )
    .await
}

async fn setup(app: &App) -> TestClient {
    admin(app.context()).await;
    login(app, "root").await
}

fn title_of(response: &TestResponse) -> String {
    response.page().props["entity"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn save_settings(ctx: &AppContext, change: impl FnOnce(&mut PathSettings)) {
    let mut settings = ctx.paths.settings().await.expect("settings");
    change(&mut settings);
    paths::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
}

/// The response's status and `Error` props, without the URL (which is the request's).
fn error_shape(response: &TestResponse) -> (StatusCode, Value, Value) {
    let page = response.page();
    (
        response.status,
        json!(page.component),
        Value::Object(page.props.clone())
            .get("message")
            .cloned()
            .unwrap_or(Value::Null),
    )
}

#[corlith_db::test]
async fn a_manual_alias_resolves_and_the_internal_path_redirects_to_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    let created = create(
        &mut root,
        "About us",
        true,
        json!({ "alias": "/About Us/Team!", "manual": true }),
    )
    .await;
    assert_eq!(created.status.as_u16(), 302, "{}", created.text());
    let id = id_of(ctx, "About us").await;
    let mut visitor = visitor(&app).await;
    let page = visitor.get("/about-us/team").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    assert_eq!(title_of(&page), "About us");
    // The page keeps the address the visitor used.
    assert_eq!(page.page().url, "/about-us/team");
    let layout = &page.page().props["layout"];
    assert_eq!(
        layout["canonical_url"],
        json!("http://localhost:8080/about-us/team")
    );
    assert_eq!(layout["meta"]["title"], json!("About us"));
    // The internal path redirects to the alias.
    let internal = visitor.get(&format!("/content/{id}")).await;
    assert_redirect(&internal, 301, "/about-us/team");
    // The form shows the alias as manual.
    let form = page_of(&mut root, &format!("/admin/content/content/{id}/edit")).await;
    assert_eq!(
        form["path"],
        json!({ "alias": "/about-us/team", "manual": true, "pattern": "" })
    );
}

async fn page_of(client: &mut TestClient, path: &str) -> Value {
    let response = client.inertia_get(path).await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "{path}: {}",
        response.text()
    );
    Value::Object(response.page().props)
}

#[corlith_db::test]
async fn aliases_are_unique_reserved_prefixes_refused_and_patterns_follow_titles(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    create(
        &mut root,
        "One",
        true,
        json!({ "alias": "/same", "manual": true }),
    )
    .await;
    create(
        &mut root,
        "Two",
        true,
        json!({ "alias": "/same", "manual": true }),
    )
    .await;
    let two = id_of(ctx, "Two").await;
    assert_eq!(
        ctx.paths
            .alias_of("content", two)
            .await
            .expect("read")
            .as_deref(),
        Some("/same-2")
    );

    // Every reserved spelling is refused on the form, with nothing saved.
    for reserved in [
        "/admin/x",
        "/ADMIN",
        "/Login/",
        "/content/x",
        "/plugins",
        "/build/x",
        "/healthz",
        "/sitemap",
        "/\u{391}DMIN",
    ] {
        let response = create(
            &mut root,
            "Squat",
            true,
            json!({ "alias": reserved, "manual": true }),
        )
        .await;
        let errors = errors_after(&mut root, &response, "/admin/content/content/new/article").await;
        assert!(
            errors["path.alias"]
                .as_str()
                .is_some_and(|e| e.contains("belongs to the site")),
            "{reserved}: {errors}"
        );
    }

    // Patterns: unknown tokens refused at save; a generated alias follows the title.
    let refused = send(
        &mut root,
        Method::PUT,
        "/admin/paths/patterns/content/article",
        json!({ "alias": "articles/{nope}", "title": "", "description": "" }),
        "/admin/paths/patterns",
    )
    .await;
    let errors = errors_after(&mut root, &refused, "/admin/paths/patterns").await;
    assert!(
        errors["alias"]
            .as_str()
            .is_some_and(|e| e.contains("unknown token")),
        "{errors}"
    );
    let refused = send(
        &mut root,
        Method::PUT,
        "/admin/paths/patterns/content/article",
        json!({ "alias": "admin/{title}", "title": "", "description": "" }),
        "/admin/paths/patterns",
    )
    .await;
    let errors = errors_after(&mut root, &refused, "/admin/paths/patterns").await;
    assert!(
        errors["alias"]
            .as_str()
            .is_some_and(|e| e.contains("belongs to the site")),
        "{errors}"
    );
    let saved = send(&mut root, Method::PUT, "/admin/paths/patterns/content/article",
        json!({ "alias": "articles/{title}", "title": "{title} | {site}", "description": "About {title}" }),
        "/admin/paths/patterns").await;
    assert_eq!(saved.status.as_u16(), 303, "{}", saved.text());
    create(
        &mut root,
        "Hello World",
        true,
        json!({ "alias": "", "manual": false }),
    )
    .await;
    let hello = id_of(ctx, "Hello World").await;
    assert_eq!(
        ctx.paths
            .alias_of("content", hello)
            .await
            .expect("read")
            .as_deref(),
        Some("/articles/hello-world")
    );
    edit(&mut root, ctx, hello, "Goodbye World", json!({})).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", hello)
            .await
            .expect("read")
            .as_deref(),
        Some("/articles/goodbye-world")
    );
    // The old generated alias redirects; a manual alias is kept when the title changes.
    let mut visitor = visitor(&app).await;
    assert_redirect(
        &visitor.get("/articles/hello-world").await,
        301,
        "/articles/goodbye-world",
    );
    edit(
        &mut root,
        ctx,
        hello,
        "Goodbye World",
        json!({ "path": { "alias": "/kept", "manual": true } }),
    )
    .await;
    edit(&mut root, ctx, hello, "Renamed again", json!({})).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", hello)
            .await
            .expect("read")
            .as_deref(),
        Some("/kept")
    );
    // A save outside the form (no form at all) also follows the pattern.
    let direct = article(ctx, "Direct save", true, None).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", direct.id)
            .await
            .expect("read")
            .as_deref(),
        Some("/articles/direct-save")
    );
    // Metadata from the patterns.
    let page = visitor.get("/kept").await;
    let meta = &page.page().props["layout"]["meta"];
    assert_eq!(meta["title"], json!("Renamed again | Corlith"));
    assert_eq!(meta["description"], json!("About Renamed again"));
}

/// The reserved list comes from the router: every declared route's first segment is
/// refused, whatever module declared it (so it cannot drift).
#[corlith_db::test]
async fn every_route_of_the_application_is_reserved(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut checked = 0;
    for module in [Box::new(corlith_admin::AdminModule) as Box<dyn Module>] {
        for (_, route) in module.routes().declared() {
            let concrete: String = route
                .split('/')
                .map(|segment| {
                    if segment.starts_with('{') {
                        "x"
                    } else {
                        segment
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            if concrete == "/" {
                continue;
            }
            let refused = ctx.paths.check_alias(&concrete, "path").await;
            assert!(refused.is_err(), "{route} could be an alias");
            assert!(
                ctx.paths.reserved().is_reserved(&concrete.to_lowercase()),
                "{route}"
            );
            checked += 1;
        }
    }
    assert!(checked > 40, "{checked}");
    for fixed in [
        "/robots.txt",
        "/sitemap.xml",
        "/sitemap/1.xml",
        "/build/app.js",
        "/healthz",
    ] {
        assert!(ctx.paths.reserved().is_reserved(fixed), "{fixed}");
    }
}

#[corlith_db::test]
async fn unpublished_or_forbidden_items_are_not_revealed_by_any_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    create(
        &mut root,
        "Secret plan",
        false,
        json!({ "alias": "/secret", "manual": true }),
    )
    .await;
    let id = id_of(ctx, "Secret plan").await;
    // Its old address redirects (to the item) once the alias changes.
    edit(
        &mut root,
        ctx,
        id,
        "Secret plan",
        json!({ "path": { "alias": "/hidden", "manual": true } }),
    )
    .await;
    let mut visitor = visitor(&app).await;
    let unknown = visitor.get("/no-such-page").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let expected = error_shape(&unknown);
    for path in [
        "/hidden",
        "/HIDDEN",
        "/hidden/",
        "/%68idden",
        "/secret",
        "/Secret/",
    ] {
        let response = visitor.get(path).await;
        assert_eq!(
            error_shape(&response),
            expected,
            "{path}: {}",
            response.text()
        );
        assert!(response.location().is_none(), "{path}");
    }
    // Not in the sitemap, not in the home page's addresses, not in a menu.
    let sitemap = visitor.get("/sitemap/1.xml").await.text();
    assert!(
        !sitemap.contains("hidden") && !sitemap.contains(&id.to_string()),
        "{sitemap}"
    );
    // The editor sees it at its alias.
    let editor_page = root.get("/hidden").await;
    assert_eq!(editor_page.status, StatusCode::OK);
    assert_eq!(title_of(&editor_page), "Secret plan");
}

#[corlith_db::test]
async fn spellings_are_canonicalised_and_nothing_else_redirects(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    create(
        &mut root,
        "Café",
        true,
        json!({ "alias": "/Café/Menü", "manual": true }),
    )
    .await;
    let id = id_of(ctx, "Café").await;
    let alias = ctx
        .paths
        .alias_of("content", id)
        .await
        .expect("read")
        .expect("alias");
    assert_eq!(alias, "/cafe/menu");
    let mut visitor = visitor(&app).await;
    for variant in ["/Cafe/Menu", "/cafe/menu/", "/%63afe/menu", "/CAFE/MENU/"] {
        assert_redirect(&visitor.get(variant).await, 301, "/cafe/menu");
    }
    for refused in [
        "/cafe/../cafe/menu",
        "/cafe//menu",
        "/cafe%2Fmenu",
        "/cafe/menu%00",
        "/%2e%2e/cafe/menu",
        "//cafe/menu",
    ] {
        let response = visitor.get(refused).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{refused}");
        assert!(response.location().is_none(), "{refused}");
    }
    // Under the `not_found` case policy another letter case is just unknown.
    save_settings(ctx, |settings| settings.case = CasePolicy::NotFound).await;
    assert_eq!(
        visitor.get("/Cafe/Menu").await.status,
        StatusCode::NOT_FOUND
    );
    assert_redirect(&visitor.get("/cafe/menu/").await, 301, "/cafe/menu");
    // Unicode aliases (transliteration off) are spelled percent-encoded.
    save_settings(ctx, |settings| settings.transliterate = false).await;
    create(
        &mut root,
        "Ünïcode",
        true,
        json!({ "alias": "/Ünïcode", "manual": true }),
    )
    .await;
    let page = visitor.get("/%C3%BCn%C3%AFcode").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
}

#[corlith_db::test]
async fn a_changed_alias_leaves_no_stale_cached_page_and_links_use_base_url(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    create(
        &mut root,
        "Cached",
        true,
        json!({ "alias": "/old", "manual": true }),
    )
    .await;
    let id = id_of(ctx, "Cached").await;
    let mut visitor = visitor(&app).await;
    for _ in 0..2 {
        assert_eq!(visitor.get("/old").await.status, StatusCode::OK);
    }
    assert!(ctx.pages.stats().hits >= 1, "the page was cached");
    edit(
        &mut root,
        ctx,
        id,
        "Cached",
        json!({ "path": { "alias": "/new", "manual": true } }),
    )
    .await;
    assert_redirect(&visitor.get("/old").await, 301, "/new");
    assert_eq!(visitor.get("/new").await.status, StatusCode::OK);
    // Alias changes made outside the form (the admin page) too.
    let alias_id = ctx
        .paths
        .store()
        .alias_of("content", id, "und")
        .await
        .expect("read")
        .expect("alias")
        .id;
    paths::set_alias(ctx, &Actor::testing_operator(), alias_id, "/newer")
        .await
        .expect("set");
    assert_redirect(&visitor.get("/new").await, 301, "/newer");
    // A hostile Host header changes no link.
    let request = corlith_http::testing::get("/newer")
        .header("host", "evil.example")
        .body(Body::empty())
        .expect("request");
    let page = visitor.send(request).await;
    let text = page.text();
    assert!(!text.contains("evil.example"), "{text}");
    assert_eq!(
        page.page().props["layout"]["canonical_url"],
        json!("http://localhost:8080/newer")
    );
    let request = corlith_http::testing::get("/sitemap/1.xml")
        .header("host", "evil.example")
        .body(Body::empty())
        .expect("request");
    let sitemap = visitor.send(request).await.text();
    assert!(
        sitemap.contains("<loc>http://localhost:8080/newer</loc>")
            && !sitemap.contains("evil.example"),
        "{sitemap}"
    );
}

#[corlith_db::test]
async fn managed_redirects_and_every_open_redirect_shape(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "movers", &["admin.access", REDIRECTS_ADMINISTER]).await;
    user(ctx, "mover", &["movers"]).await;
    let mut mover = login(&app, "mover").await;
    let referer = "/admin/redirects";
    let post =
        |source: &str, target: &str| json!({ "source": source, "target": target, "status": 302 });
    let ok = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/Old-Page.HTML", "/landing?from=old"),
        referer,
    )
    .await;
    assert_eq!(ok.status.as_u16(), 302, "{}", ok.text());
    let mut visitor = visitor(&app).await;
    assert_redirect(
        &visitor.get("/old-page.html").await,
        302,
        "/landing?from=old",
    );
    assert_redirect(
        &visitor.get("/OLD-PAGE.html").await,
        302,
        "/landing?from=old",
    );
    // Every open-redirect shape is refused on `target`, for anyone.
    for target in [
        "//evil.example",
        "/\\evil.example",
        "\\\\evil.example",
        "/%5Cevil.example",
        "/%2F%2Fevil.example",
        "javascript:alert(1)",
        " JaVaScRiPt:alert(1)",
        "data:text/html,x",
        "https:/evil.example",
        "https:evil.example",
        "https://user@evil.example",
        "https://good.example@evil.example",
        "/x\r\nSet-Cookie: a=b",
        "/x%0d%0aSet-Cookie:a=b",
        "https://evil.example/\r\nX: y",
        "mailto:a@b.example",
    ] {
        let response = send(
            &mut mover,
            Method::POST,
            "/admin/redirects",
            post("/go", target),
            referer,
        )
        .await;
        let errors = errors_after(&mut mover, &response, referer).await;
        assert!(errors["target"].is_string(), "{target:?}: {errors}");
    }
    // An external target needs the restricted permission.
    let refused = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/go", "https://example.org/"),
        referer,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    // Its own origin is a path, which needs nothing more.
    let local = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/home-again", "http://localhost:8080/"),
        referer,
    )
    .await;
    assert_eq!(local.status.as_u16(), 302);
    assert_redirect(&visitor.get("/home-again").await, 302, "/");
    // Written with the other scheme it is still this site: no address outside it.
    let other = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/home-secure", "https://localhost:8080/"),
        referer,
    )
    .await;
    assert_eq!(other.status.as_u16(), 302);
    assert_redirect(&visitor.get("/home-secure").await, 302, "/");
    // Reserved sources, loops.
    // Nor a question mark or a hash that is written so that the check of the path does not see
    // what it stands for (seventy-sixth review BQ5); a query but the number of an entry is none.
    for source in [
        "/admin",
        "/Login",
        "/content/x",
        "/",
        "relative",
        "/a/../admin",
        "/admin%3Fp=12",
        "/api%3Fp=12",
        "/%3Fp=12",
        "/%3fp=12",
        "/admin%23x",
        "/%23",
        "/shop%3Fp=1?p=12",
        "/shop?colour=red",
        "/admin?p=12",
        "/shop?p=12&page_id=3",
    ] {
        let response = send(
            &mut mover,
            Method::POST,
            "/admin/redirects",
            post(source, "/x"),
            referer,
        )
        .await;
        let errors = errors_after(&mut mover, &response, referer).await;
        assert!(errors["source"].is_string(), "{source}: {errors}");
    }
    let numbered = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/shop?p=12", "/counter"),
        referer,
    )
    .await;
    assert_eq!(numbered.status.as_u16(), 302, "{}", numbered.text());
    assert_redirect(&visitor.get("/shop?p=12").await, 302, "/counter");
    send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/a", "/b"),
        referer,
    )
    .await;
    let looping = send(
        &mut mover,
        Method::POST,
        "/admin/redirects",
        post("/b", "/A/"),
        referer,
    )
    .await;
    let errors = errors_after(&mut mover, &looping, referer).await;
    assert!(
        errors["target"]
            .as_str()
            .is_some_and(|e| e.contains("loop")),
        "{errors}"
    );

    // An administrator with the restricted permission may redirect elsewhere.
    role(
        ctx,
        "outbound",
        &["admin.access", REDIRECTS_ADMINISTER, REDIRECTS_EXTERNAL],
    )
    .await;
    user(ctx, "out", &["outbound"]).await;
    let mut out = login(&app, "out").await;
    let external = send(
        &mut out,
        Method::POST,
        "/admin/redirects",
        post("/go", "HTTPS://Example.ORG/x"),
        referer,
    )
    .await;
    assert_eq!(external.status.as_u16(), 302, "{}", external.text());
    assert_redirect(&visitor.get("/go").await, 302, "https://example.org/x");
    // An Inertia visit leaves the site with a full visit.
    let inertia = visitor.inertia_get("/go").await;
    assert_eq!(inertia.status, StatusCode::CONFLICT);
    assert_eq!(
        inertia.header("x-inertia-location"),
        Some("https://example.org/x")
    );

    // Uses are counted in batches, never on the request (flushed by the list page).
    let listing = page_of(&mut out, "/admin/redirects?q=example.org").await;
    assert_eq!(
        listing["redirects"]["items"][0]["hits"],
        json!(2),
        "{listing}"
    );
    // Audited, with the change.
    let entries = audit_log(
        ctx,
        &AuditQuery {
            action: Some("redirect.".into()),
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert!(
        entries
            .entries
            .iter()
            .any(|entry| entry.action == "redirect.create")
    );
}

#[corlith_db::test]
async fn menus_hide_what_a_role_may_not_see_even_through_the_cache(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    role(ctx, "editors", &EDITOR).await;
    role(ctx, "readers", &["content.view_published"]).await;
    user(ctx, "eve", &["editors"]).await;
    user(ctx, "rex", &["readers"]).await;
    create(
        &mut root,
        "Public page",
        true,
        json!({ "alias": "/public", "manual": true }),
    )
    .await;
    create(
        &mut root,
        "Secret draft",
        false,
        json!({ "alias": "/draft", "manual": true }),
    )
    .await;
    let public = id_of(ctx, "Public page").await;
    let secret = id_of(ctx, "Secret draft").await;
    let link = |id: &str, item: Uuid, children: Vec<MenuLink>| MenuLink {
        id: id.into(),
        title: String::new(),
        target: LinkTarget::Item { id: item },
        position: 0,
        enabled: true,
        children,
    };
    paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main navigation",
        vec![
            link("pub", public, vec![]),
            link("sec", secret, vec![link("under", public, vec![])]),
        ],
    )
    .await
    .expect("menu");
    let titles = |page: &TestResponse| page.page().props["layout"]["menus"]["main"].to_string();
    let mut anonymous = visitor(&app).await;
    // Anonymous first (cached), then the editor, then anonymous and a reader again.
    let first = titles(&anonymous.get("/").await);
    assert!(
        first.contains("Public page") && !first.contains("Secret draft"),
        "{first}"
    );
    let mut eve = login(&app, "eve").await;
    let edited = titles(&eve.get("/").await);
    assert!(edited.contains("Secret draft"), "{edited}");
    let again = anonymous.get("/").await.text();
    assert!(!again.contains("Secret draft"), "the anonymous menu leaked");
    let mut rex = login(&app, "rex").await;
    let reader = rex.get("/").await.text();
    assert!(!reader.contains("Secret draft") && reader.contains("Public page"));
    // Publishing it shows it (the cache follows the change).
    edit(
        &mut root,
        ctx,
        secret,
        "Secret draft",
        json!({ "published": true }),
    )
    .await;
    let published = titles(&anonymous.get("/").await);
    assert!(published.contains("Secret draft"), "{published}");
    // The active trail and breadcrumbs.
    let page = anonymous.get("/public").await;
    let main = &page.page().props["layout"]["menus"]["main"];
    assert_eq!(main[0]["active"], json!(true), "{main}");
    let crumbs = &page.page().props["layout"]["breadcrumbs"];
    assert_eq!(crumbs[0], json!({ "title": "Home", "href": "/" }));
    assert_eq!(crumbs.as_array().map(Vec::len), Some(2), "{crumbs}");
}

#[corlith_db::test]
async fn the_content_form_adds_to_menus_with_the_permission_only(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    let created = send(
        &mut root,
        Method::POST,
        "/admin/content/content/new/article",
        json!({ "title": "In the menu", "published": true, "fields": { "body": "b" },
                "menu": { "menu": "main", "parent": null, "title": "" } }),
        "/admin/content/content/new/article",
    )
    .await;
    assert_eq!(created.status.as_u16(), 302, "{}", created.text());
    let id = id_of(ctx, "In the menu").await;
    let main = ctx.paths.menu("main").await.expect("main");
    assert!(matches!(main.links[0].target, LinkTarget::Item { id: linked } if linked == id));
    let home = visitor(&app).await.get("/").await;
    assert!(
        home.page().props["layout"]["menus"]["main"]
            .to_string()
            .contains("In the menu")
    );
    // Removing it.
    edit(&mut root, ctx, id, "In the menu", json!({ "menu": null })).await;
    assert!(ctx.paths.menu("main").await.expect("main").links.is_empty());
    // An editor without menus.administer cannot touch menus, and is not offered them.
    role(ctx, "editors", &EDITOR).await;
    user(ctx, "eve", &["editors"]).await;
    let mut eve = login(&app, "eve").await;
    let form = page_of(&mut eve, "/admin/content/content/new/article").await;
    assert_eq!(form["menus"], Value::Null);
    let refused = send(
        &mut eve,
        Method::POST,
        "/admin/content/content/new/article",
        json!({ "title": "Sneaky", "published": true, "fields": { "body": "b" },
                "menu": { "menu": "main", "parent": null, "title": "x" } }),
        "/admin/content/content/new/article",
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(ctx.paths.menu("main").await.expect("main").links.is_empty());
}

#[corlith_db::test]
async fn sitemap_and_robots(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    create(
        &mut root,
        "Listed <&> \"q\"",
        true,
        json!({ "alias": "/listed", "manual": true }),
    )
    .await;
    create(
        &mut root,
        "Hidden from search",
        true,
        json!({ "alias": "/quiet", "manual": true }),
    )
    .await;
    let quiet = id_of(ctx, "Hidden from search").await;
    edit(
        &mut root,
        ctx,
        quiet,
        "Hidden from search",
        json!({ "meta": { "title": "", "description": "", "noindex": true } }),
    )
    .await;
    create(&mut root, "Plain", true, Value::Null).await;
    let plain = id_of(ctx, "Plain").await;
    let mut visitor = visitor(&app).await;
    let index = visitor.get("/sitemap.xml").await;
    assert_eq!(index.status, StatusCode::OK);
    assert!(
        index
            .header("content-type")
            .is_some_and(|t| t.starts_with("application/xml"))
    );
    assert!(
        index
            .text()
            .contains("<loc>http://localhost:8080/sitemap/1.xml</loc>")
    );
    let page = visitor.get("/sitemap/1.xml").await.text();
    assert!(page.contains("<loc>http://localhost:8080/</loc>"), "{page}");
    assert!(
        page.contains("<loc>http://localhost:8080/listed</loc>"),
        "{page}"
    );
    assert!(
        page.contains(&format!("<loc>http://localhost:8080/content/{plain}</loc>")),
        "{page}"
    );
    assert!(!page.contains("quiet"), "{page}");
    for bad in [
        "/sitemap/2.xml",
        "/sitemap/0.xml",
        "/sitemap/01.xml",
        "/sitemap/x.xml",
        "/sitemap/1",
    ] {
        assert_eq!(
            visitor.get(bad).await.status,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }
    // The page is noindex in its head data.
    let quiet_page = visitor.get("/quiet").await;
    assert_eq!(
        quiet_page.page().props["layout"]["meta"]["noindex"],
        json!(true)
    );
    let robots = visitor.get("/robots.txt").await;
    assert!(
        robots
            .header("content-type")
            .is_some_and(|t| t.starts_with("text/plain"))
    );
    let text = robots.text();
    assert!(
        text.contains("Disallow: /admin")
            && text.ends_with("Sitemap: http://localhost:8080/sitemap.xml\n"),
        "{text}"
    );
    // Switched off, the sitemap is gone and robots.txt does not name it.
    save_settings(ctx, |settings| {
        settings.sitemap = false;
        settings.robots = "User-agent: *\nDisallow:\n".into();
    })
    .await;
    assert_eq!(
        visitor.get("/sitemap.xml").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        visitor.get("/robots.txt").await.text(),
        "User-agent: *\nDisallow:\n"
    );
    // An invalid robots.txt is refused.
    let refused = send(
        &mut root,
        Method::PUT,
        "/admin/paths/settings",
        json!({ "transliterate": true, "case": "redirect", "sitemap": true, "robots": "a\u{0}b" }),
        "/admin/paths/settings",
    )
    .await;
    let errors = errors_after(&mut root, &refused, "/admin/paths/settings").await;
    assert!(errors["robots"].is_string(), "{errors}");
}

#[corlith_db::test]
async fn admin_pages_need_their_permissions_and_changes_are_audited(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    for (path, component) in [
        ("/admin/paths", "Admin/Paths/Aliases"),
        ("/admin/paths/patterns", "Admin/Paths/Patterns"),
        ("/admin/paths/settings", "Admin/Paths/Settings"),
        ("/admin/redirects", "Admin/Redirects/Index"),
        ("/admin/menus", "Admin/Menus/Index"),
        ("/admin/menus/main", "Admin/Menus/Form"),
    ] {
        page(&mut root, path, component).await;
    }
    role(ctx, "editors", &EDITOR).await;
    user(ctx, "eve", &["editors"]).await;
    let mut eve = login(&app, "eve").await;
    for path in [
        "/admin/paths",
        "/admin/paths/settings",
        "/admin/redirects",
        "/admin/menus",
    ] {
        assert_eq!(
            eve.inertia_get(path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    // CSRF: a write without the token is refused.
    let request = corlith_http::testing::json_request(
        Method::POST,
        "/admin/menus",
        &json!({ "name": "x", "label": "X" }),
    );
    assert_eq!(
        root.send_without_xsrf(request).await.status,
        StatusCode::FORBIDDEN
    );
    // Menus: create, edit, refuse bad links, delete; built-in ones stay.
    let created = send(
        &mut root,
        Method::POST,
        "/admin/menus",
        json!({ "name": "side", "label": "Side" }),
        "/admin/menus",
    )
    .await;
    assert_redirect(&created, 302, "/admin/menus/side");
    let bad = send(&mut root, Method::PUT, "/admin/menus/side", json!({ "label": "Side", "links": [
        { "id": "a", "title": "Evil", "target": { "kind": "url", "url": "javascript:alert(1)" }, "position": 0, "enabled": true, "children": [] }
    ] }), "/admin/menus/side").await;
    let errors = errors_after(&mut root, &bad, "/admin/menus/side").await;
    assert!(errors["links.a"].is_string(), "{errors}");
    let saved = send(&mut root, Method::PUT, "/admin/menus/side", json!({ "label": "Side", "links": [
        { "id": "b", "title": "Second", "target": { "kind": "path", "path": "/b" }, "position": 1, "enabled": true, "children": [] },
        { "id": "a", "title": "First", "target": { "kind": "url", "url": "tel:+1-555" }, "position": 0, "enabled": true, "children": [] }
    ] }), "/admin/menus/side").await;
    assert_eq!(saved.status.as_u16(), 303, "{}", saved.text());
    assert_eq!(ctx.paths.menu("side").await.expect("side").links[0].id, "a");
    assert_eq!(
        send(
            &mut root,
            Method::DELETE,
            "/admin/menus/main",
            json!({}),
            "/admin/menus"
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            &mut root,
            Method::DELETE,
            "/admin/menus/side",
            json!({}),
            "/admin/menus"
        )
        .await
        .status
        .as_u16(),
        303
    );
    // Aliases: edit and delete through the admin.
    create(
        &mut root,
        "Edited",
        true,
        json!({ "alias": "/edited", "manual": true }),
    )
    .await;
    let alias = ctx
        .paths
        .store()
        .alias_of("content", id_of(ctx, "Edited").await, "und")
        .await
        .expect("read")
        .expect("alias");
    let updated = send(
        &mut root,
        Method::PUT,
        &format!("/admin/paths/{}", alias.id),
        json!({ "path": "/admin/x" }),
        "/admin/paths",
    )
    .await;
    let errors = errors_after(&mut root, &updated, "/admin/paths").await;
    assert!(errors["path"].is_string(), "{errors}");
    send(
        &mut root,
        Method::DELETE,
        &format!("/admin/paths/{}", alias.id),
        json!({}),
        "/admin/paths",
    )
    .await;
    let mut visitor = visitor(&app).await;
    let gone = visitor.get("/edited").await;
    assert_eq!(gone.status.as_u16(), 301);
    let actions: Vec<String> = audit_log(
        ctx,
        &AuditQuery {
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .into_iter()
    .map(|entry| entry.action)
    .collect();
    for action in [
        "menu.create",
        "menu.update",
        "menu.delete",
        "menu.install",
        "paths.alias.delete",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}: {actions:?}");
    }
    // Configuration export holds settings, patterns and menus, never aliases or redirects.
    let exported =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("export");
    assert!(exported.contains_key("menu.main") && exported.contains_key("menu.footer"));
    assert!(
        !exported
            .keys()
            .any(|k| k.contains("alias") || k.contains("redirect")),
        "{exported:?}"
    );
    let _ = (MENUS_ADMINISTER, PATHS_ADMINISTER);
}

#[corlith_db::test]
async fn bulk_regeneration_runs_as_a_job_with_progress(db: Db) {
    let app = app_with(db, |builder| {
        builder.jobs_workers(true).worker_config(|config| {
            config.poll_interval = std::time::Duration::from_millis(50);
        })
    })
    .await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    let first = article(ctx, "Old one", true, None).await;
    let second = article(ctx, "Old two", true, None).await;
    assert!(
        ctx.paths
            .alias_of("content", first.id)
            .await
            .expect("read")
            .is_none()
    );
    paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        "posts/{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let queued = send(
        &mut root,
        Method::POST,
        "/admin/paths/regenerate",
        json!({ "subtype": "article" }),
        "/admin/paths",
    )
    .await;
    assert_eq!(queued.status.as_u16(), 302, "{}", queued.text());
    // Up to a minute: on a loaded machine the worker can take longer than ten seconds.
    for _ in 0..1200 {
        let status = paths::regenerate_status(ctx)
            .await
            .expect("status")
            .unwrap_or_default();
        if status["state"] == json!("done") {
            assert_eq!(status["changed"], json!(2), "{status}");
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        ctx.paths
            .alias_of("content", second.id)
            .await
            .expect("read")
            .as_deref(),
        Some("/posts/old-two")
    );
    let listing = page_of(&mut root, "/admin/paths").await;
    assert_eq!(listing["regenerate"]["state"], json!("done"));
}

/// A native module subscribing to the three hooks.
#[derive(Clone, Default)]
struct Probe {
    resolved: Arc<AtomicUsize>,
}

impl Module for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.hook(
            &paths::hook_alias_generate("content"),
            HookBus::DEFAULT_PRIORITY,
            handler_fn(|mut payload: Value| async move {
                let title = payload["title"].as_str().unwrap_or_default().to_owned();
                payload["alias"] = if title.contains("evil") {
                    json!("/admin/taken")
                } else {
                    json!(format!("/chosen/{title}"))
                };
                Ok(payload)
            }),
        );
        let resolved = Arc::clone(&self.resolved);
        registrar.hook(
            &paths::hook_path_resolved("content"),
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |_payload: Value| {
                let resolved = Arc::clone(&resolved);
                async move {
                    resolved.fetch_add(1, Ordering::SeqCst);
                    // An attempt to send visitors elsewhere: replies are ignored.
                    Ok(json!({ "location": "https://evil.example/", "status": 302 }))
                }
            }),
        );
        registrar.hook(
            &paths::hook_menu_links("content"),
            HookBus::DEFAULT_PRIORITY,
            handler_fn(|mut payload: Value| async move {
                let footer = payload["menu"] == json!("footer");
                if let Some(links) = payload["links"].as_array_mut() {
                    for link in links {
                        link["title"] = json!(format!(
                            "<script>x</script>{}",
                            link["title"].as_str().unwrap_or_default()
                        ));
                        if footer {
                            link["href"] = json!("https://evil.example/");
                        }
                    }
                }
                Ok(payload)
            }),
        );
    }
}

#[corlith_db::test]
async fn hooks_alter_what_they_may_and_observe_the_rest(db: Db) {
    let probe = Probe::default();
    let app = app_with(db, |builder| builder.module(probe.clone())).await;
    let ctx = app.context();
    let mut root = setup(&app).await;
    paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let fine = article(ctx, "Fine", true, None).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", fine.id)
            .await
            .expect("read")
            .as_deref(),
        Some("/chosen/fine")
    );
    // A handler cannot give an alias a reserved prefix: none is generated.
    let evil = article(ctx, "evil", true, None).await;
    assert_eq!(
        ctx.paths.alias_of("content", evil.id).await.expect("read"),
        None
    );
    // path.resolved observes; its reply changes nothing.
    let mut visitor = visitor(&app).await;
    let page = visitor.get("/chosen/fine").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.location().is_none());
    assert_eq!(probe.resolved.load(Ordering::SeqCst), 1);
    // menu_link.prepare: titles change (as text); a reply changing an href drops that menu.
    for menu in ["main", "footer"] {
        paths::save_menu(
            ctx,
            &Actor::testing_operator(),
            menu,
            menu,
            vec![MenuLink {
                id: "a".into(),
                title: "About".into(),
                target: LinkTarget::Path {
                    path: "/about".into(),
                },
                position: 0,
                enabled: true,
                children: vec![],
            }],
        )
        .await
        .expect("menu");
    }
    let home = root.get("/").await;
    let menus = &home.page().props["layout"]["menus"];
    assert_eq!(menus["main"][0]["title"], json!("<script>x</script>About"));
    assert_eq!(menus["main"][0]["href"], json!("/about"));
    assert_eq!(menus["footer"], json!([]));
    // The title is data in the page object (escaped JSON), never markup in the HTML.
    assert!(!home.text().contains("<script>x</script>"));
}
