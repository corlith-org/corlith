//! What packages do to the whole site (interface 0.3), through the whole application and a real
//! guest, `warden` (`examples/plugins`).

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use corlith_db::Db;
use corlith_entity::Entity;
use corlith_http::testing::TestClient;
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_plugin::{PluginPrincipal, PluginRequest};
use serde_json::{Value, json};

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;
use common::{login, send};
use common_clerk::{id, install_and_enable, package_of, remove};

async fn site(db: Db) -> App {
    let app = common::app_with(db, |builder: AppBuilder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    warden(ctx, "warden").await;
    common::admin(ctx).await;
    app
}

/// The warden as `name`; an address of the site is one package's.
async fn warden(ctx: &AppContext, name: &str) {
    let package = package_of("warden", name, "1.0.0", |manifest| {
        if name == "warden" {
            manifest
        } else {
            manifest.replace("mount = \"/privacy\"\n", "")
        }
    });
    install_and_enable(ctx, name, &package).await;
}

/// What an administrator's request to package `name` answers.
async fn tell(ctx: &AppContext, name: &str, call: Value) -> Value {
    let request = PluginRequest {
        method: "POST".into(),
        path: "manage".into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from([format!("plugin.{name}.manage")]),
        },
        ..PluginRequest::default()
    };
    let answer = ctx.plugins.handle_request(&id(name), request).await;
    serde_json::from_slice(&answer.expect("answers").body).expect("JSON")
}

async fn set(ctx: &AppContext, name: &str, call: Value) {
    let answer = tell(ctx, name, call.clone()).await;
    assert!(answer.get("ok").is_some(), "{call}: {answer}");
}

async fn refused(ctx: &AppContext, name: &str, call: Value) -> String {
    let answer = tell(ctx, name, call.clone()).await;
    let code = answer["error"].as_str();
    code.unwrap_or_else(|| panic!("{call} was not refused: {answer}"))
        .to_owned()
}

async fn status(client: &mut TestClient, path: &str) -> StatusCode {
    client.get(path).await.status
}

/// A published article at `alias`, made through the administration.
async fn at(app: &App, title: &str, alias: &str) -> Entity {
    let mut root = login(app, "root").await;
    let made = send(
        &mut root,
        Method::POST,
        "/admin/content/content/new/article",
        json!({
            "title": title, "published": true,
            "fields": { "body": format!("The secret of {title}") },
            "path": { "alias": alias, "manual": true },
        }),
        "/admin/content/content/new/article",
    )
    .await;
    assert_eq!(made.status, StatusCode::FOUND, "{}", made.text());
    let found = app
        .context()
        .paths
        .alias_at(alias)
        .await
        .expect("reads")
        .expect("an alias");
    app.context()
        .entities
        .get_raw(found.entity_id)
        .await
        .expect("the item")
}

fn link(path: &str, target: &str) -> Value {
    json!({ "do": "link", "link":
        { "path": path, "target": target, "status": 302, "sponsored": true } })
}

const PARTNER: &str = "https://partner.example/?a=1";

#[corlith_db::test]
async fn a_short_link_leads_only_where_nothing_else_is(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    warden(ctx, "other").await;
    at(&app, "Real", "/products/real").await;
    set(ctx, "warden", link("/go/partner", PARTNER)).await;
    // Of another package, of a page, of a package's page, of the site itself.
    for (path, code) in [
        ("/go/partner", "conflict"),
        ("/Go/Partner/", "conflict"),
        ("/products/real", "conflict"),
        ("/privacy", "conflict"),
        ("/login", "conflict"),
        ("/content/new", "conflict"),
        ("/admin/x", "invalid"),
        ("/", "invalid"),
    ] {
        assert_eq!(
            refused(ctx, "other", link(path, "/x")).await,
            code,
            "{path}"
        );
    }
    for target in [
        "http://partner.example/",
        "javascript:alert(1)",
        "//evil.example",
    ] {
        assert_eq!(
            refused(ctx, "warden", link("/go/x", target)).await,
            "invalid"
        );
    }

    let mut client = TestClient::new(app.router());
    let went = client.get("/go/partner").await;
    assert_eq!(went.status, StatusCode::FOUND);
    assert_eq!(went.location(), Some(PARTNER));
    assert_eq!(went.header("x-robots-tag"), Some("noindex, nofollow"));
    assert_eq!(went.header("cache-control"), Some("private, no-store"));
    assert_eq!(went.header("set-cookie"), None);
    // To itself, by way of nothing: no page.
    set(ctx, "warden", link("/go/round", "/go/round")).await;
    assert_eq!(
        status(&mut client, "/go/round").await,
        StatusCode::NOT_FOUND
    );
    set(ctx, "warden", link("/go/here", "/products/real?from=go")).await;
    assert_eq!(
        client.get("/go/here").await.location(),
        Some("/products/real?from=go")
    );

    // Only its own package takes a link away; a page made there later wins.
    let unlink = json!({ "do": "unlink", "path": "/go/partner" });
    assert_eq!(tell(ctx, "other", unlink.clone()).await["ok"], json!(false));
    assert_eq!(tell(ctx, "warden", unlink).await["ok"], json!(true));
    assert_eq!(
        status(&mut client, "/go/partner").await,
        StatusCode::NOT_FOUND
    );
    set(ctx, "warden", link("/go/partner", PARTNER)).await;
    at(&app, "Our own", "/go/partner").await;
    assert_eq!(status(&mut client, "/go/partner").await, StatusCode::OK);

    // They go with their package.
    remove(ctx, "warden").await;
    assert_eq!(status(&mut client, "/go/here").await, StatusCode::NOT_FOUND);
    set(ctx, "other", link("/go/here", "/x")).await;
}

#[corlith_db::test]
async fn a_package_has_so_many_short_links_and_no_more(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    warden(ctx, "other").await;
    let most = i64::try_from(corlith_kernel::plugin_visitors::links::MAX_LINKS).expect("a number");
    set(ctx, "warden", link("/go/first", "/x")).await;
    // All but one of the rest, written as `set_short_link` would.
    let now = corlith_db::Timestamp::now();
    for from in (1..most - 1).step_by(100) {
        let mut insert = corlith_db::sea_query::Query::insert();
        insert.into_table("plugin_short_links").columns([
            "digest",
            "plugin",
            "path",
            "target",
            "status",
            "sponsored",
            "set_at",
        ]);
        for at in from..(from + 100).min(most - 1) {
            insert.values_panic([
                format!("{at:064}").into(),
                "warden".into(),
                format!("/many/{at}").into(),
                "/x".into(),
                302_i64.into(),
                false.into(),
                now.into(),
            ]);
        }
        ctx.db.execute(&insert).await.expect("written");
    }
    set(ctx, "warden", link("/go/last", "/x")).await;
    assert_eq!(
        refused(ctx, "warden", link("/go/more", "/x")).await,
        "limit"
    );
    // One it has may lead elsewhere, another package has its own, and one less makes room.
    set(ctx, "warden", link("/go/last", "/y")).await;
    set(ctx, "other", link("/go/more", "/x")).await;
    set(
        ctx,
        "warden",
        json!({ "do": "unlink", "path": "/go/first" }),
    )
    .await;
    set(ctx, "warden", link("/go/again", "/x")).await;
}

#[corlith_db::test]
async fn a_package_without_the_right_makes_no_short_link(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let without = package_of("warden", "plain", "1.0.0", |manifest| {
        manifest
            .replace("mount = \"/privacy\"\n", "")
            .replace("\"links:short\", ", "")
    });
    install_and_enable(ctx, "plain", &without).await;
    let code = refused(ctx, "plain", link("/go/x", "/y")).await;
    assert_eq!(code, "capability_denied");
}

#[corlith_db::test]
async fn the_sitemap_lists_a_packages_pages_that_anybody_may_open(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut client = TestClient::new(app.router());
    let mut listed = async || client.get("/sitemap/1.xml").await.text();
    assert!(!listed().await.contains("/privacy"));
    let pages = json!([
        { "path": "page", "changed": "2027-01-02T03:04:05Z" },
        { "path": "list/red-shoes" },
        // For people signed in, for the administration, and of nobody.
        { "path": "mine" }, { "path": "manage" }, { "path": "nothing" },
    ]);
    set(ctx, "warden", json!({ "do": "sitemap", "pages": pages })).await;
    let map = listed().await;
    let origin = map.split("<loc>").nth(1).expect("the front page");
    let origin = origin
        .split("/</loc>")
        .next()
        .expect("its address")
        .to_owned();
    // At the address the page has, not the one inside the site.
    assert!(
        map.contains(&format!("<loc>{origin}/privacy</loc>")),
        "{map}"
    );
    assert!(map.contains("2027-01-02"), "{map}");
    assert!(map.contains(&format!(
        "<loc>{origin}/plugins/warden/list/red-shoes</loc>"
    )));
    for hidden in ["/mine", "/manage", "/nothing", "/plugins/warden/page"] {
        assert!(!map.contains(hidden), "{hidden}: {map}");
    }
    // What a rule closes is not listed; the rest is.
    warden(ctx, "other").await;
    let rule = json!([{ "name": "a", "scope": { "path": "/privacy" },
        "answer": { "show": "teaser", "message": "x" } }]);
    set(ctx, "other", json!({ "do": "gate", "rules": rule })).await;
    let map = listed().await;
    assert!(
        !map.contains("/privacy") && map.contains("/list/red-shoes"),
        "{map}"
    );
    set(ctx, "other", json!({ "do": "gate", "rules": [] })).await;
    assert!(listed().await.contains("/privacy"));
    // A path of somebody else's, or elsewhere.
    for path in ["/login", "../other/page", "//evil.example"] {
        let call = json!({ "do": "sitemap", "pages": [{ "path": path }] });
        assert_eq!(refused(ctx, "warden", call).await, "invalid", "{path}");
    }
    // They go with their package.
    remove(ctx, "warden").await;
    let map = listed().await;
    assert!(
        !map.contains("/privacy") && !map.contains("red-shoes"),
        "{map}"
    );
}

#[corlith_db::test]
async fn a_package_without_the_right_names_no_page_for_the_sitemap(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let without = package_of("warden", "plain", "1.0.0", |manifest| {
        manifest
            .replace("mount = \"/privacy\"\n", "")
            .replace(", \"sitemap:pages\"", "")
    });
    install_and_enable(ctx, "plain", &without).await;
    let call = json!({ "do": "sitemap", "pages": [{ "path": "page" }] });
    assert_eq!(refused(ctx, "plain", call).await, "capability_denied");
}

/// A package proposes an address the site has a page at already: the page stays, and stays when it
/// is saved again.
#[corlith_db::test]
async fn a_package_takes_no_page_of_the_site_over(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    remove(ctx, "warden").await;
    let page = at(&app, "Our own privacy", "/privacy").await;
    warden(ctx, "warden").await;
    let mut client = TestClient::new(app.router());
    let ours = "The secret of Our own privacy";
    assert!(client.get("/privacy").await.text().contains(ours));
    let mut root = login(&app, "root").await;
    let edit = format!("/admin/content/content/{}", page.id);
    let saved = send(
        &mut root,
        Method::PUT,
        &edit,
        json!({
            "title": "Our own privacy", "published": true, "revision_id": page.revision_id,
            "fields": { "body": format!("{ours}, again") },
            "path": { "alias": "/privacy", "manual": true },
        }),
        &edit,
    )
    .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.text());
    let shown = client.get("/privacy").await.text();
    assert!(shown.contains("Our own privacy, again"), "{shown}");
    // Whoever chooses the addresses is told that this one is taken.
    let props = common::page(&mut root, "/admin/paths/plugins", "Admin/Paths/Plugins")
        .await
        .props;
    let plugins = props["plugins"].as_array().expect("plugins");
    let mut pages = plugins
        .iter()
        .flat_map(|one| one["pages"].as_array().expect("pages"));
    let taken = pages.find(|one| one["address"] == "/privacy");
    assert_eq!(taken.expect("the page")["in_use"], false, "{props:?}");
}

/// Declares a page in a person's own area, and one that only some may open.
const OWN_PAGES: &str = r#"
[catalogues]
en = "locales/en.ftl"

[[routes]]
method = "GET"
path = "kept/for_some"
audience = "public"
signed_in = true
permission = "plugin.ID.manage"

[[account_pages]]
title = "Mine"
route = "mine"

[[account_pages]]
title = "For some"
route = "kept/for_some"
"#;

/// The warden as `name` with [`OWN_PAGES`], whose catalogue calls them something else.
async fn with_own_pages(ctx: &AppContext, name: &str, words: &str) {
    // An archive is refused without the catalogue it names, so the guest is packed again with it.
    let manifest = std::cell::RefCell::default();
    let plain = package_of("warden", name, "1.0.0", |text| {
        let own = format!("path = \"mine\"\nmount = \"/{name}/mine\"\n");
        let changed = text
            .replace("mount = \"/privacy\"\n", "")
            .replace("path = \"mine\"\n", &own);
        *manifest.borrow_mut() = changed + &OWN_PAGES.replace("ID", name);
        text
    });
    let guest = corlith_plugin::Package::from_archive(&plain).expect("reads");
    let manifest: String = manifest.into_inner();
    let mut package =
        corlith_plugin::Package::new(manifest.into_bytes(), guest.component().to_vec())
            .expect("a package");
    package
        .insert_asset("locales/en.ftl", words.as_bytes().to_vec())
        .expect("an asset");
    install_and_enable(ctx, name, &package.to_archive().expect("packs")).await;
}

/// The pages in the area of whoever `client` is signed in as, and the way there a public page says.
async fn own_area(client: &mut TestClient) -> (Vec<(String, String)>, Option<String>) {
    let area = common::page(client, "/account", "Site/Account").await;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let pages = area.props["pages"].as_array().expect("a list");
    let pages = pages
        .iter()
        .map(|page| (text(&page["title"]), text(&page["href"])))
        .collect();
    let front = common::page(client, "/", "Site/Home").await;
    (
        pages,
        front.props["auth"]["account"].as_str().map(str::to_owned),
    )
}

/// What the manifest promises of `account_pages`: they are in the area of whoever may open them.
#[corlith_db::test]
async fn a_person_finds_the_pages_packages_have_for_them(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    common::user(ctx, "ada", &[]).await;
    let mut ada = common::sign_in(&app, "ada").await;
    let way = Some("/account".to_owned());
    assert_eq!(own_area(&mut ada).await, (Vec::new(), way.clone()));

    with_own_pages(ctx, "desk", "pkg-desk-account-mine = My tickets\n").await;
    with_own_pages(
        ctx,
        "school",
        "pkg-school-account-mine = My courses\npkg-school-account-kept-for-some = Marks\n",
    )
    .await;
    let page = |title: &str, href: &str| (title.to_owned(), href.to_owned());
    let tickets = page("My tickets", "/desk/mine");
    let courses = page("My courses", "/school/mine");
    let both = vec![tickets.clone(), courses.clone()];
    assert_eq!(own_area(&mut ada).await, (both.clone(), way.clone()));

    // The package decides what its page shows; it is asked for this person.
    let kept = ada.get("/account").await;
    let policy = kept.header("cache-control").unwrap_or_default();
    assert!(policy.contains("no-store"), "{policy}");

    // Nobody else is told, nor given a session for asking a public page.
    let mut stranger = common::visitor(&app).await;
    let sent = stranger.get("/account").await;
    assert_eq!(sent.status, StatusCode::FOUND);
    assert_eq!(sent.location(), Some("/login"));
    let mut stranger = common::visitor(&app).await;
    let front = common::page(&mut stranger, "/", "Site/Home").await;
    assert!(front.props["auth"].get("account").is_none());

    // Whoever may open the other page has it too. Two of one name say whose they are.
    let mut root = login(&app, "root").await;
    let (pages, _) = own_area(&mut root).await;
    assert_eq!(
        pages,
        [
            tickets.clone(),
            page("For some", "/plugins/desk/kept/for_some"),
            courses.clone(),
            page("Marks", "/plugins/school/kept/for_some"),
        ]
    );
    with_own_pages(ctx, "tutor", "pkg-tutor-account-mine = My courses\n").await;
    let (pages, _) = own_area(&mut ada).await;
    let named = page("My courses (Warden fixture)", "/tutor/mine");
    assert_eq!(pages[2], named);
    remove(ctx, "tutor").await;

    // What closes a page takes it out of the list, for as long as it is closed.
    let rules = json!([{ "name": "r", "scope": { "path": "/desk" }, "answer": { "show": "teaser", "message": "Later" } }]);
    set(ctx, "warden", json!({ "do": "gate", "rules": rules })).await;
    assert_eq!(own_area(&mut ada).await, (vec![courses], way.clone()));
    set(ctx, "warden", json!({ "do": "gate", "rules": [] })).await;
    assert_eq!(own_area(&mut ada).await, (both, way.clone()));

    // One that does not run has no page.
    remove(ctx, "school").await;
    assert_eq!(own_area(&mut ada).await, (vec![tickets], way.clone()));
    remove(ctx, "desk").await;
    assert_eq!(own_area(&mut ada).await, (Vec::new(), way));
}
