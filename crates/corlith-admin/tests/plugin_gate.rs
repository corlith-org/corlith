//! A package's gate (`site:gate`), through the whole application and a real guest, `warden`
//! (`examples/plugins`). Whatever a package sets, an administrator reaches the administration,
//! signing in works and the health check answers; what is closed is closed everywhere.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::{Method, StatusCode};
use corlith_cache::ManualClock;
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_entity::Entity;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::cards::{self, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::plugin_visitors::gate;
use corlith_kernel::routes::Routes;
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit, Module};
use corlith_plugin::{PluginPrincipal, PluginRequest};
use serde_json::{Value, json};

mod common;
mod common_card;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;
#[allow(dead_code)]
mod common_picture;
use common::{article, login, page, send, user, visitor};
use common_clerk::{id, install_and_enable, package_of};

const LINKS: &str = "/told/links";
const FILES: &str = "/told/files";

/// Asks the package `courier` for the links it is told of, within the request of whoever comes.
#[derive(Debug)]
struct Told;

impl Module for Told {
    fn name(&self) -> &'static str {
        "told"
    }

    fn version(&self) -> &'static str {
        "0.0.0"
    }

    fn routes(&self) -> Routes {
        Routes::new().get(LINKS, links).get(FILES, files)
    }
}

async fn links(State(ctx): State<AppContext>) -> Json<Value> {
    let call = json!({ "do": "links", "query": {} });
    Json(ask(&ctx, "courier", "call", call).await)
}

/// The same for the files the package `frames` is told of.
async fn files(State(ctx): State<AppContext>) -> Json<Value> {
    let call = json!({ "do": "media_query", "query": {} });
    Json(ask(&ctx, "frames", "call", call).await)
}

async fn site(db: Db) -> (App, Arc<ManualClock>) {
    let clock = ManualClock::fixed();
    let app = common::app_with(db, |builder: AppBuilder| {
        builder
            .module(Told)
            .clock(clock.clone())
            .settings(|settings| {
                settings.plugins.allow_unsigned = true;
                settings.plugins.call_timeout_ms = 60_000;
                settings.api.enabled = true;
            })
    })
    .await;
    let ctx = app.context();
    warden(ctx, "warden").await;
    common::admin(ctx).await;
    (app, clock)
}

async fn warden(ctx: &AppContext, name: &str) {
    let package = package_of("warden", name, "1.0.0", |manifest| {
        // An address of the site is one package's.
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
    ask(ctx, name, "manage", call).await
}

/// What `name`'s route `path` answers to whoever may use it.
async fn ask(ctx: &AppContext, name: &str, path: &str, call: Value) -> Value {
    let request = PluginRequest {
        method: "POST".into(),
        path: path.into(),
        body: call.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from([format!("plugin.{name}.{path}")]),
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

async fn close(ctx: &AppContext, rules: Value) {
    set(ctx, "warden", json!({ "do": "gate", "rules": rules })).await;
}

fn whole() -> Value {
    json!([{ "name": "all", "answer": { "show": "teaser", "message": "Opening soon" } }])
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

async fn password(ctx: &AppContext, password: &str) {
    corlith_kernel::governance::plugins::save_settings(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id("warden"),
        &[("password".to_owned(), json!(password))].into(),
    )
    .await
    .expect("saved");
}

/// What must hold whatever a package set: health, the sign-in page and signing in, and the
/// administration for the administrator who signed in.
async fn not_locked_out(app: &App) {
    let mut stranger = TestClient::new(app.router());
    for path in ["/healthz", "/login", "/forgot-password"] {
        let answer = stranger.get(path).await;
        // No mail transport in tests: password reset is off, which is not a gate's answer.
        let expected = if path == "/forgot-password" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        assert_eq!(answer.status, expected, "{path}: {}", answer.text());
    }
    let asked = stranger.get("/admin").await;
    assert!(
        asked.location().is_some_and(|to| to.starts_with("/login")),
        "{:?}",
        asked.status
    );
    let mut root = login(app, "root").await;
    page(&mut root, "/admin/plugins", "Admin/Plugins/Index").await;
    page(&mut root, "/admin/plugins/site", "Admin/Plugins/Site").await;
    page(
        &mut root,
        "/admin/account/security",
        "Admin/Account/Security",
    )
    .await;
    assert_eq!(
        status(&mut root, "/").await,
        StatusCode::OK,
        "an administrator sees the site"
    );
}

#[corlith_db::test]
async fn nothing_a_package_sets_locks_an_administrator_out(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    warden(ctx, "other").await;
    for name in ["warden", "other"] {
        set(ctx, name, json!({ "do": "gate", "rules": whole() })).await;
    }
    for path in [
        "/login",
        "/Login/",
        "/forgot-password",
        "/admin/plugins",
        "/account",
        "/files",
    ] {
        let rules = json!([{ "name": "a", "scope": { "path": path }, "answer": { "show": "teaser", "message": "x" } }]);
        let code = refused(ctx, "warden", json!({ "do": "gate", "rules": rules })).await;
        assert_eq!(code, "invalid", "{path}");
    }
    not_locked_out(&app).await;
    // A mistyped address of the administration, or of the health check, leads nowhere else.
    let mut root = login(&app, "root").await;
    for path in ["/admin/nothing", "/healthz/x", "/login/nothing"] {
        assert_eq!(
            status(&mut root, path).await,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    // The site is closed to everyone else, and the package can be switched off from inside.
    let mut stranger = visitor(&app).await;
    assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
    // A package that crashes until it is suspended opens nothing.
    for _ in 0..12 {
        let crash = PluginRequest {
            method: "POST".into(),
            path: "manage".into(),
            body: br#"{"do":"crash"}"#.to_vec(),
            principal: PluginPrincipal {
                user_id: None,
                permissions: BTreeSet::from(["plugin.warden.manage".to_owned()]),
            },
            ..PluginRequest::default()
        };
        let crashed = ctx.plugins.handle_request(&id("warden"), crash).await;
        assert!(crashed.is_err());
    }
    common_clerk::remove(ctx, "other").await;
    assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
    not_locked_out(&app).await;
    corlith_kernel::governance::plugins::disable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &id("warden"),
        None,
    )
    .await
    .expect("switched off");
    assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
}

#[corlith_db::test]
async fn what_is_closed_is_closed_everywhere(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    let open = at(&app, "Open news", "/news/open").await;
    let closed = at(&app, "Members letter", "/members/letter").await;
    let hidden = article(ctx, "Unpublished plan", false, None).await;
    let mut stranger = visitor(&app).await;
    assert_eq!(
        status(&mut stranger, "/members/letter").await,
        StatusCode::OK
    );
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("the index is written");
    // Every list has it while nothing is closed.
    for path in [
        "/",
        "/sitemap/1.xml",
        "/search?q=letter",
        "/api/v1/types/article/items",
    ] {
        let text = stranger.get(path).await.text();
        let named = text.contains("Members letter") || text.contains("/members/letter");
        assert!(named, "{path}: {text}");
    }

    let scopes = [
        json!({ "path": "/members" }),
        json!({ "path": "/Members/" }),
        json!({ "item": closed.id }),
        json!({ "item": closed.id, "subtype": "article", "path": "/members" }),
    ];
    for scope in scopes {
        close(
            ctx,
            json!([{
                "name": "members", "scope": scope,
                "answer": { "show": "teaser", "message": "For members" },
            }]),
        )
        .await;
        let shut = stranger.get("/members/letter").await;
        assert_eq!(shut.status, StatusCode::FORBIDDEN, "{scope}");
        assert!(shut.text().contains("Members letter") && shut.text().contains("For members"));
        let kept = shut.header("cache-control").unwrap_or_default();
        assert!(kept.contains("private"), "{kept}");
        // By every other spelling and address of it, and wherever items are listed.
        for path in [
            "/members/letter/",
            "/MEMBERS/letter",
            "/%6dembers/letter",
            &format!("/content/{}", closed.id),
            "/",
            "/sitemap/1.xml",
            "/search?q=letter",
            &format!("/api/v1/types/article/items/{}", closed.id),
            "/api/v1/types/article/items",
        ] {
            let mut answer = stranger.get(path).await;
            if answer.status.is_redirection() {
                let to = answer.location().expect("somewhere").to_owned();
                answer = stranger
                    .get(to.trim_start_matches("http://localhost:8080"))
                    .await;
            }
            assert!(
                !answer.text().contains("The secret of Members"),
                "{scope} {path}"
            );
            let listed = !path.contains("/letter") && !path.contains(&closed.id.to_string());
            if listed {
                let text = answer.text();
                let named = text.contains("Members letter") || text.contains("/members/letter");
                assert!(!named, "{scope} {path}");
            } else {
                assert_ne!(answer.status, StatusCode::OK, "{scope} {path}");
            }
        }
        assert_eq!(status(&mut stranger, "/news/open").await, StatusCode::OK);
        let home = stranger.get("/").await;
        assert!(home.text().contains("Open news"), "{}", open.id);
    }
    // Of an item they could not see anyway, visitors learn nothing.
    close(
        ctx,
        json!([{
            "name": "articles", "scope": { "subtype": "article" },
            "answer": { "show": "teaser", "message": "x" },
        }]),
    )
    .await;
    let nothing = stranger.get(&format!("/content/{}", hidden.id)).await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND);
    assert!(!nothing.text().contains("Unpublished plan"));
    // An administrator sees all of it.
    let mut root = login(&app, "root").await;
    assert_eq!(status(&mut root, "/members/letter").await, StatusCode::OK);

    // From a time on, until another.
    let time = |hours: i64| {
        let at = corlith_cache::Clock::now(&*clock) + chrono::TimeDelta::hours(hours);
        at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    };
    close(
        ctx,
        json!([{
            "name": "later", "roles": ["member"], "scope": { "from": time(1), "until": time(2) },
            "answer": { "show": "document", "status": "soon",
                        "document": { "version": 1, "title": "Back soon", "body": [] } },
        }]),
    )
    .await;
    assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
    clock.advance(Duration::from_secs(3_601));
    let soon = stranger.get("/").await;
    assert_eq!(soon.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(soon.text().contains("Back soon"));
    assert_eq!(soon.page().component, "Site/Plugin");
    assert_eq!(soon.header("set-cookie"), None);
    assert_eq!(
        soon.page().props["document"]["body"],
        json!([{ "type": "link", "text": "Sign in", "href": "/login?to=/" }])
    );
    assert_eq!(status(&mut stranger, "/healthz").await, StatusCode::OK);
    clock.advance(Duration::from_secs(3_600));
    assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
}

#[corlith_db::test]
async fn rules_hold_together_and_send_nobody_in_circles(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    warden(ctx, "other").await;
    at(&app, "Join us", "/join").await;
    at(&app, "Inside", "/inside/a").await;
    let mut stranger = visitor(&app).await;
    let to = |name: &str, scope: Value, page: &str| json!([{ "name": name, "scope": scope, "roles": ["member"], "answer": { "show": "page", "path": page } }]);
    // The page a rule names is open, and shows its item.
    close(ctx, to("a", json!({}), "/join")).await;
    let sent = stranger.get("/inside/a").await;
    assert_eq!(
        (sent.status, sent.location()),
        (StatusCode::FOUND, Some("/join"))
    );
    let join = stranger.get("/join").await;
    assert_eq!(join.status, StatusCode::OK, "{}", join.text());
    // Two packages, each sending to what the other closes: refused, not sent around.
    close(ctx, to("a", json!({ "path": "/inside" }), "/join")).await;
    let other = to("b", json!({ "path": "/join" }), "/inside/a");
    set(ctx, "other", json!({ "do": "gate", "rules": other })).await;
    for path in ["/inside/a", "/join"] {
        assert_eq!(
            status(&mut stranger, path).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    // Whoever has the role passes both; whoever has another does not.
    common::role(ctx, "member", &["content.view_published"]).await;
    common::role(ctx, "guest", &["content.view_published"]).await;
    user(ctx, "ada", &["member"]).await;
    user(ctx, "eve", &["guest"]).await;
    let mut ada = common::sign_in(&app, "ada").await;
    let mut eve = common::sign_in(&app, "eve").await;
    assert_eq!(status(&mut ada, "/inside/a").await, StatusCode::OK);
    assert_eq!(status(&mut eve, "/inside/a").await, StatusCode::FORBIDDEN);
}

async fn enter(client: &mut TestClient, password: &str, to: &str) -> TestResponse {
    let route = "/login/pass/warden/members";
    client.get(route).await;
    send(
        client,
        Method::POST,
        route,
        json!({ "password": password, "to": to }),
        route,
    )
    .await
}

fn members() -> Value {
    json!([{
        "name": "members", "scope": { "path": "/members" }, "password_setting": "password",
        "private_link": true, "answer": { "show": "teaser", "message": "For members" },
    }])
}

#[corlith_db::test]
async fn a_password_opens_what_it_closes_and_nothing_else(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    close(ctx, members()).await;
    let mut client = visitor(&app).await;
    // Without a password set nobody passes, not even with an empty one.
    assert_eq!(
        status(&mut client, "/login/pass/warden/members").await,
        StatusCode::NOT_FOUND
    );
    enter(&mut client, "", "/members/letter").await;
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );

    password(ctx, "open sesame").await;
    let shut = client.get("/members/letter").await.text();
    assert!(
        shut.contains("/login/pass/warden/members?to=/members/letter"),
        "{shut}"
    );
    let wrong = enter(&mut client, "open says me", "/members/letter").await;
    let errors = common::errors_after(&mut client, &wrong, "/login/pass/warden/members").await;
    assert!(errors["password"].is_string(), "{errors}");
    assert!(client.cookie("corlith-pass").is_none());
    let right = enter(&mut client, "open sesame", "https://evil.example/").await;
    assert_eq!(right.location(), Some("/"), "never to another site");
    let letter = client.get("/members/letter").await;
    assert_eq!(letter.status, StatusCode::OK);
    assert!(letter.text().contains("The secret of Members letter"));
    // What one visitor may see is kept for no other.
    let mut other = visitor(&app).await;
    assert_eq!(
        status(&mut other, "/members/letter").await,
        StatusCode::FORBIDDEN
    );

    // Another package's rule of the same name, a forged pass, an old one, a changed password.
    let pass = client.cookie("corlith-pass").expect("a pass").to_owned();
    for forged in [&pass[..pass.len() - 2], "x", "{}"] {
        other.set_cookie("corlith-pass", forged);
        assert_eq!(
            status(&mut other, "/members/letter").await,
            StatusCode::FORBIDDEN
        );
    }
    warden(ctx, "other").await;
    let theirs = json!([{ "name": "members", "scope": { "path": "/members" }, "answer": { "show": "teaser", "message": "x" } }]);
    set(ctx, "other", json!({ "do": "gate", "rules": theirs })).await;
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    set(ctx, "other", json!({ "do": "gate", "rules": [] })).await;
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    password(ctx, "another").await;
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    enter(&mut client, "another", "/").await;
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    clock.advance(Duration::from_secs(30 * 86_400));
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );

    // Tries are limited; then the right one does not help either.
    for _ in 0..12 {
        enter(&mut client, "guess", "/").await;
    }
    enter(&mut client, "another", "/").await;
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    not_locked_out(&app).await;
}

#[corlith_db::test]
async fn an_administrators_private_link_opens_until_it_is_ended(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    close(ctx, members()).await;
    let links = "/admin/plugins/site/links";
    let ask = json!({ "plugin": "warden", "rule": "members", "days": 3 });
    let make = async || {
        let mut root = login(&app, "root").await;
        let made = send(
            &mut root,
            Method::POST,
            links,
            ask.clone(),
            "/admin/plugins/site",
        )
        .await;
        let link = made.page().props["link"]
            .as_str()
            .expect("a link")
            .to_owned();
        link.strip_prefix("http://localhost:8080")
            .expect("this site's")
            .to_owned()
    };
    // Nobody but an administrator of plugins makes one.
    common::role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "eddy", &["editor"]).await;
    let mut ed = login(&app, "eddy").await;
    let refused = send(&mut ed, Method::POST, links, ask.clone(), "/admin").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let link = make().await;
    let mut client = visitor(&app).await;
    assert_eq!(client.get(&link).await.location(), Some("/members"));
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    let mut late = visitor(&app).await;
    assert_eq!(
        status(&mut late, &link[..link.len() - 1]).await,
        StatusCode::NOT_FOUND
    );
    clock.advance(Duration::from_secs(3 * 86_400));
    assert_eq!(
        status(&mut late, &link).await,
        StatusCode::NOT_FOUND,
        "its time is over"
    );
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );

    let link = make().await;
    client.get(&link).await;
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    let mut root = login(&app, "root").await;
    send(
        &mut root,
        Method::DELETE,
        links,
        ask.clone(),
        "/admin/plugins/site",
    )
    .await;
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(status(&mut late, &link).await, StatusCode::NOT_FOUND);
    // One made after that works.
    let link = make().await;
    late.get(&link).await;
    assert_eq!(status(&mut late, "/members/letter").await, StatusCode::OK);
}

/// What an anonymous request to the web API answers.
async fn api(app: &App, path: &str) -> TestResponse {
    TestClient::new(app.router()).get(path).await
}

#[corlith_db::test]
async fn the_web_api_says_no_more_than_the_pages(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    let resolve = "/api/v1/paths/resolve?path=/members/letter";
    assert_eq!(api(&app, resolve).await.status, StatusCode::OK);
    close(ctx, members()).await;
    let shut = api(&app, resolve).await;
    assert_eq!(shut.status, StatusCode::NOT_FOUND, "{}", shut.text());
    assert_eq!(
        api(&app, "/api/v1/types/article/items").await.status,
        StatusCode::OK
    );
    // The whole site: nothing at all, menus and types included, but for whoever passes.
    close(ctx, whole()).await;
    for path in [
        resolve,
        "/api/v1/types",
        "/api/v1/menus/main",
        "/api/v1/types/article/items",
    ] {
        let shut = api(&app, path).await;
        assert_eq!(
            shut.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            shut.text()
        );
    }
    let mut root = login(&app, "root").await;
    assert_eq!(
        status(&mut root, "/api/v1/types/article/items").await,
        StatusCode::OK
    );
}

#[corlith_db::test]
async fn both_addresses_of_a_page_are_closed(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    warden(ctx, "other").await;
    let mut stranger = visitor(&app).await;
    let rule = |path: &str| json!([{ "name": "a", "scope": { "path": path }, "answer": { "show": "teaser", "message": "x" } }]);
    let addresses = ["/privacy", "/plugins/warden/page"];
    let open = stranger.get("/privacy").await;
    assert!(open.text().contains("The warden's page"));
    // The address inside the site leads to the one an administrator sees.
    let inside = stranger.get("/plugins/warden/page").await;
    assert_eq!(inside.location(), Some("/privacy"));
    set(
        ctx,
        "other",
        json!({ "do": "gate", "rules": rule("/privacy") }),
    )
    .await;
    for address in addresses {
        let answer = stranger.get(address).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{address}");
        assert!(!answer.text().contains("The warden's page"), "{address}");
    }
    // A rule names the address of the site, never the one inside it.
    let inside = json!({ "do": "gate", "rules": rule("/plugins/warden/page") });
    assert_eq!(refused(ctx, "other", inside).await, "invalid");
    // Its own package's rules never close a package's own pages.
    set(ctx, "other", json!({ "do": "gate", "rules": [] })).await;
    set(
        ctx,
        "warden",
        json!({ "do": "gate", "rules": rule("/privacy") }),
    )
    .await;
    assert_eq!(status(&mut stranger, "/privacy").await, StatusCode::OK);
    set(ctx, "warden", json!({ "do": "gate", "rules": [] })).await;
    // An address without a canonical form is closed by any rule for a path.
    set(
        ctx,
        "other",
        json!({ "do": "gate", "rules": rule("/members") }),
    )
    .await;
    let long = format!("/members/{}", "a".repeat(3_000));
    assert_ne!(status(&mut stranger, &long).await, StatusCode::OK);
}

#[corlith_db::test]
async fn what_one_visitor_may_see_is_kept_for_nobody(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    close(ctx, members()).await;
    password(ctx, "open sesame").await;
    let mut passed = visitor(&app).await;
    enter(&mut passed, "open sesame", "/").await;
    // Whoever passes comes first, on pages that are always open too.
    for path in ["/login", "/nothing/here", "/", "/search?q=letter"] {
        passed.get(path).await;
        let seen = visitor(&app).await.get(path).await;
        assert!(!seen.text().contains("Members letter"), "{path}");
    }
    // The whole site closed: what stays open names nothing of it.
    let soon = json!({ "version": 1, "title": "Opening soon", "body": [] });
    let drawn = json!([{ "name": "all", "answer":
        { "show": "document", "status": "soon", "document": soon } }]);
    close(ctx, drawn).await;
    let mut stranger = visitor(&app).await;
    for path in ["/", "/login"] {
        let page = json!(stranger.get(path).await.page().props);
        let menus = page["layout"]["menus"].as_object();
        // The closed page has the site's menus, and nothing in them.
        assert!(path != "/" || menus.is_some_and(|menus| !menus.is_empty()));
        for menu in menus.into_iter().flat_map(|menus| menus.values()) {
            assert_eq!(menu, &json!([]), "{path}: {menus:?}");
        }
    }
}

#[corlith_db::test]
async fn a_package_without_the_right_closes_nothing(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let package = package_of("warden", "meek", "1.0.0", |manifest| {
        manifest
            .replace("\"site:gate\", ", "")
            .replace("mount = \"/privacy\"\n", "")
    });
    install_and_enable(ctx, "meek", &package).await;
    let code = refused(ctx, "meek", json!({ "do": "gate", "rules": whole() })).await;
    assert_eq!(code, "capability_denied");
    assert_eq!(status(&mut visitor(&app).await, "/").await, StatusCode::OK);
}

// ---------------------------------------------------------------------------------------
// The gate's independent review: each of these was open.

/// The site without the warden.
async fn bare(db: Db) -> App {
    let app = common::app_with(db, |builder: AppBuilder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
            settings.api.enabled = true;
        })
    })
    .await;
    common::admin(app.context()).await;
    app
}

async fn crash(ctx: &AppContext) {
    let request = PluginRequest {
        method: "POST".into(),
        path: "manage".into(),
        body: br#"{"do":"crash"}"#.to_vec(),
        principal: PluginPrincipal {
            user_id: None,
            permissions: BTreeSet::from(["plugin.warden.manage".to_owned()]),
        },
        ..PluginRequest::default()
    };
    let crashed = ctx.plugins.handle_request(&id("warden"), request).await;
    assert!(crashed.is_err());
}

/// Review 1: a version that asked for no gate came back by itself, and the site was open.
#[corlith_db::test]
async fn only_an_administrator_opens_what_a_package_closed(db: Db) {
    let app = bare(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let without = |version: &str| {
        package_of("warden", "warden", version, |manifest| {
            manifest.replace("\"site:gate\", ", "")
        })
    };
    let approve = async |version: &str| {
        let review = ctx.plugins.manager().review_candidate(&id("warden")).await;
        let review = review.expect("a review");
        let granted = review
            .capabilities
            .iter()
            .map(|asked| asked.capability.clone())
            .collect();
        governance::plugins::approve(
            ctx,
            &operator,
            None,
            &id("warden"),
            &version.parse().expect("a version"),
            granted,
            &review.consent_sha256,
            &review.removed_restrictions,
        )
        .await
        .expect("approved");
        review.removed_restrictions
    };
    install_and_enable(ctx, "warden", &without("1.0.0")).await;
    let with = package_of("warden", "warden", "1.1.0", |manifest| manifest);
    governance::plugins::install(ctx, &operator, &with)
        .await
        .expect("staged");
    assert!(approve("1.1.0").await.is_empty());
    close(ctx, whole()).await;
    let mut stranger = visitor(&app).await;
    for _ in 0..4 {
        assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
        crash(ctx).await;
    }
    assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
    let done = governance::plugins::maintain(ctx, None).await;
    let done = done.expect("maintained");
    assert_eq!(done.probation.len(), 1, "the version failed its probation");
    assert_eq!(done.probation[0].rolled_back_to, None);
    assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
    // Administrators come in, and are told why it is closed.
    not_locked_out(&app).await;
    let mut root = login(&app, "root").await;
    let told = page(&mut root, "/admin/plugins/site", "Admin/Plugins/Site").await;
    assert_eq!(
        told.props["held"][0]["plugin"], "warden",
        "{:?}",
        told.props
    );
    let reason = told.props["held"][0]["reason"].as_str().expect("a reason");
    assert!(reason.contains("1.1.0 failed its probation"), "{reason}");

    // An update that asks for no gate any more waits, and says what it would open.
    let staged = governance::plugins::install(ctx, &operator, &without("1.2.0")).await;
    staged.expect("staged");
    assert_eq!(status(&mut stranger, "/").await, StatusCode::FORBIDDEN);
    assert_eq!(approve("1.2.0").await, ["site:gate"]);
    assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
}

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

fn teaser(scope: &Value) -> Value {
    json!([{ "name": "r", "scope": scope, "private_link": true,
             "answer": { "show": "teaser", "message": "Closed" } }])
}

/// Review 2: the short message named an unpublished translation of a published item.
#[corlith_db::test]
async fn an_unpublished_translation_is_named_to_nobody(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    french(ctx).await;
    let operator = Actor::testing_operator();
    corlith_kernel::paths::save_pattern(ctx, &operator, "content", "article", "{title}", "", "")
        .await
        .expect("a pattern");
    let item = article(ctx, "About X", true, None).await;
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let root = root.expect("the administrator");
    let edit = |published| EntityEdit {
        title: "Fusion secrete".into(),
        published,
        fields: serde_json::Map::new(),
    };
    let french = translation::add(ctx, &root, item.id, "fr", None, edit(false)).await;
    let french = french.expect("translated").id;
    let save = async |published| {
        let stored = ctx.entities.get_raw(french).await.expect("stored");
        translation::save(
            ctx,
            &root,
            french,
            stored.revision_id,
            edit(published),
            false,
        )
        .await
        .expect("saved");
    };
    // Published once, it has an address; hidden again, it keeps it.
    save(true).await;
    save(false).await;
    let alias = ctx.paths.alias_of_in("content", item.id, "fr").await;
    let alias = alias.expect("reads").expect("an address");
    let ways = [format!("/content/{french}"), format!("/fr{alias}")];
    let mut stranger = visitor(&app).await;
    let mut before = Vec::new();
    for way in &ways {
        before.push(status(&mut stranger, way).await);
    }
    assert_eq!(before, [StatusCode::NOT_FOUND; 2]);
    close(ctx, teaser(&json!({ "subtype": "article" }))).await;
    for way in &ways {
        let answer = stranger.get(way).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{way}");
        assert!(!answer.text().contains("Fusion secrete"), "{way}");
    }
    // The published ones are closed, and named.
    let original = stranger.get(&format!("/content/{}", item.id)).await;
    assert_eq!(original.status, StatusCode::FORBIDDEN);
    assert!(original.text().contains("About X"));
    save(true).await;
    for way in &ways {
        let answer = stranger.get(way).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{way}");
    }
}

/// Review 3: error pages are drawn outside the gate, with the site's zones.
#[corlith_db::test]
async fn an_error_page_shows_nothing_of_a_closed_site(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let mut root = login(&app, "root").await;
    let placed = json!({ "placements": [{ "id": "a", "zone": "feature", "title": "",
        "piece": { "kind": "text", "text": "Launching the Falcon" }, "conditions": {} }] });
    let route = "/admin/placements";
    let saved = send(&mut root, Method::PUT, route, placed, route).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.text());
    let mut stranger = visitor(&app).await;
    let missing = ["/login/nope", "/files/nope", "/account/nope"];
    for path in missing {
        let answer = stranger.get(path).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            answer.text().contains("Falcon"),
            "{path}: open, it is there"
        );
    }
    close(ctx, teaser(&json!({}))).await;
    for path in ["/", "/login", "/x"].into_iter().chain(missing) {
        let answer = stranger.get(path).await;
        assert!(!answer.text().contains("Falcon"), "{path}");
    }
    // Administrators see their site, and whoever has a pass.
    assert!(root.get("/login/nope").await.text().contains("Falcon"));
    let link = private_link(ctx).await;
    stranger.get(&link).await;
    assert!(stranger.get("/login/nope").await.text().contains("Falcon"));
}

/// Review 4: a rule for a language's address was taken, and closed nothing.
#[corlith_db::test]
async fn a_rule_for_a_languages_address_closes_or_is_refused(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    // Made before there is the language.
    close(ctx, teaser(&json!({ "path": "/fr/search" }))).await;
    let mut stranger = visitor(&app).await;
    assert_eq!(status(&mut stranger, "/search?q=a").await, StatusCode::OK);
    french(ctx).await;
    for path in ["/fr/search?q=a", "/search?q=a"] {
        assert_eq!(
            status(&mut stranger, path).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let sending = json!([{ "name": "r", "scope": { "path": "/search" },
        "answer": { "show": "page", "path": "/fr/join" } }]);
    for rules in [
        teaser(&json!({ "path": "/fr" })),
        teaser(&json!({ "path": "/FR/search" })),
        sending,
    ] {
        let code = refused(ctx, "warden", json!({ "do": "gate", "rules": rules })).await;
        assert_eq!(code, "invalid", "{rules}");
    }
    close(ctx, teaser(&json!({ "path": "/francophones" }))).await;
}

async fn private_link(ctx: &AppContext) -> String {
    let link = gate::private_link(ctx, &id("warden"), "r", 300).await;
    let link = link.expect("a link");
    let link = link.strip_prefix("http://localhost:8080");
    link.expect("this site's").to_owned()
}

/// Review 5 and 6: ended links worked again once the package was installed anew, and stood in the
/// access log.
#[corlith_db::test]
async fn a_link_that_ended_never_works_again(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    close(ctx, teaser(&json!({}))).await;
    let mut passed = visitor(&app).await;
    let link = private_link(ctx).await;
    // The log leaves out the query, and with it what opens the site.
    let (path, key) = link.split_once('?').expect("a query");
    assert_eq!(path, "/login/link");
    assert!(key.len() > 40);
    passed.get(&link).await;
    assert_eq!(status(&mut passed, "/").await, StatusCode::OK);
    for ended in [true, false] {
        if ended {
            let ended = gate::end_links(ctx, &id("warden"), "r").await;
            ended.expect("ended");
            assert_eq!(status(&mut passed, "/").await, StatusCode::FORBIDDEN);
        }
        common_clerk::remove(ctx, "warden").await;
        warden(ctx, "warden").await;
        close(ctx, teaser(&json!({}))).await;
        // One made now makes no old one good.
        let fresh = private_link(ctx).await;
        let mut late = visitor(&app).await;
        assert_eq!(status(&mut late, &link).await, StatusCode::NOT_FOUND);
        for client in [&mut late, &mut passed] {
            assert_eq!(status(client, "/").await, StatusCode::FORBIDDEN);
        }
        late.get(&fresh).await;
        assert_eq!(status(&mut late, "/").await, StatusCode::OK);
    }
}

/// Links are a rule's, not its name's: what a package drops and sets again has none.
#[corlith_db::test]
async fn links_end_with_their_rule(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let open = teaser(&json!({}));
    let mut shut = open.clone();
    shut[0]["private_link"] = json!(false);
    for between in [json!([]), shut] {
        close(ctx, open.clone()).await;
        let link = private_link(ctx).await;
        let mut passed = visitor(&app).await;
        passed.get(&link).await;
        // Set again as it was, all goes on.
        close(ctx, open.clone()).await;
        assert_eq!(status(&mut passed, "/").await, StatusCode::OK);
        close(ctx, between.clone()).await;
        close(ctx, open.clone()).await;
        private_link(ctx).await;
        assert_eq!(
            status(&mut passed, "/").await,
            StatusCode::FORBIDDEN,
            "{between}"
        );
        let mut late = visitor(&app).await;
        assert_eq!(
            status(&mut late, &link).await,
            StatusCode::NOT_FOUND,
            "{between}"
        );
    }
}

/// A package that may not read a type is not told which closed item of it holds a link, also when
/// whoever asks it has a pass.
#[corlith_db::test]
async fn a_closed_item_is_not_named_beside_a_link(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let courier = package_of("courier", "courier", "1.0.0", |manifest| manifest);
    install_and_enable(ctx, "courier", &courier).await;
    let item = article(ctx, "Members letter", true, None).await;
    let now = corlith_db::Timestamp::now();
    let link = "a".repeat(64);
    for insert in [
        Query::insert()
            .into_table("plugin_links")
            .columns(["id", "address", "status", "tried_at", "due_at"])
            .values([
                link.as_str().into(),
                "https://partner.example/".into(),
                404.into(),
                now.into(),
                now.into(),
            ])
            .expect("a row")
            .to_owned(),
        Query::insert()
            .into_table("plugin_link_uses")
            .columns(["link", "item", "entity_type"])
            .values([link.as_str().into(), item.id.into(), "content".into()])
            .expect("a row")
            .to_owned(),
    ] {
        ctx.db.execute(&insert).await.expect("written");
    }
    let mut ann = visitor(&app).await;
    let told = ann.get(LINKS).await.json();
    assert_eq!(
        told["ok"]["links"][0]["items"][0]["id"],
        json!(item.id),
        "{told}"
    );
    close(ctx, teaser(&json!({ "subtype": "article" }))).await;
    assert_eq!(ann.get(LINKS).await.json()["ok"]["links"], json!([]));
    ann.get(&private_link(ctx).await).await;
    let page = format!("/content/{}", item.id);
    assert_eq!(status(&mut ann, &page).await, StatusCode::OK);
    assert_eq!(
        ann.get(LINKS).await.json()["ok"]["links"],
        json!([]),
        "with a pass"
    );
}

/// Review 7: rules for an account's card did nothing at its page.
#[corlith_db::test]
async fn an_accounts_card_is_closed_like_an_item(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let settings = CardSettings {
        pages: Pages::Chosen,
        ..CardSettings::default()
    };
    cards::save_settings(ctx, &operator, settings.clone())
        .await
        .expect("settings");
    governance::grant(
        ctx,
        &operator,
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("granted");
    let ada = user(ctx, "ada", &[]).await;
    let subtype = cards::subtype(ctx).await.expect("the type");
    let card = cards::save(
        ctx,
        &ctx.access.principal_for(Some(ada.id)).await.expect("ada"),
        &Actor::unattended(ada.id),
        ada.id,
        None,
        EntityEdit {
            title: "Ada Lovelace".into(),
            published: true,
            fields: serde_json::Map::new(),
        },
        Some(cards::Consent::offered(&settings, &subtype)),
    )
    .await
    .expect("a card");
    let path = cards::page_path(card.id);
    let mut stranger = visitor(&app).await;
    assert_eq!(status(&mut stranger, &path).await, StatusCode::OK);
    for scope in [json!({ "item": card.id }), json!({ "subtype": "card" })] {
        close(ctx, teaser(&scope)).await;
        assert_eq!(
            status(&mut stranger, &path).await,
            StatusCode::FORBIDDEN,
            "{scope}"
        );
        let told = api(&app, &format!("/api/v1/cards/{}", card.id)).await;
        assert!(!told.text().contains("Ada"), "{scope}: {}", told.text());
        let mut root = login(&app, "root").await;
        assert_eq!(status(&mut root, &path).await, StatusCode::OK);
        stranger.get(&private_link(ctx).await).await;
        assert_eq!(status(&mut stranger, &path).await, StatusCode::OK);
        stranger = visitor(&app).await;
    }
}

/// A picture on a card is closed with the card, at every address, and open to whoever passes.
#[corlith_db::test]
async fn the_picture_of_a_closed_card_is_closed_with_it(db: Db) {
    let (app, _) = site(db).await;
    let common_card::Portrait {
        app,
        ada,
        client: mut owner,
        file,
    } = common_card::portrait_on(app).await;
    let ctx = app.context();
    let card = cards::card_id(ctx, ada.id).await.expect("reads");
    let card = card.expect("a card");
    let picture = format!("/files/{file}");
    let mut stranger = visitor(&app).await;
    assert_eq!(status(&mut stranger, &picture).await, StatusCode::OK);
    for scope in [
        json!({ "item": card }),
        json!({ "subtype": "card" }),
        json!({ "path": "/cards" }),
        json!({}),
    ] {
        close(ctx, teaser(&scope)).await;
        for path in common_card::addresses(&file) {
            let answer = status(&mut stranger, &path).await;
            assert!(!answer.is_success(), "{scope} {path}: {answer}");
        }
        assert_eq!(status(&mut owner, &picture).await, StatusCode::OK);
        let mut guest = visitor(&app).await;
        guest.get(&private_link(ctx).await).await;
        assert_eq!(status(&mut guest, &picture).await, StatusCode::OK);
    }
    close(ctx, teaser(&json!({ "subtype": "article" }))).await;
    assert_eq!(status(&mut stranger, &picture).await, StatusCode::OK);
}

/// What `media:public` tells a package is what a stranger may see, also while it answers somebody
/// who passes the gate.
#[corlith_db::test]
async fn a_pass_tells_no_package_the_files_of_what_is_closed(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let clerk = package_of("clerk", "clerk", "1.0.0", |manifest| manifest);
    install_and_enable(ctx, "clerk", &clerk).await;
    let frames = package_of("clerk", "frames", "1.0.0", |manifest| {
        manifest.replace("\"media:read\"", "\"media:public\"")
    });
    install_and_enable(ctx, "frames", &frames).await;
    let named = |name: &str| corlith_core::Identifier::new(name).expect("a name");
    let paper = corlith_entity::FieldDefinition::new(named("paper"), "Paper", named("file"));
    let report = corlith_entity::Subtype::new(named("content"), named("report"), "Report");
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), report.with_field(paper))
        .await
        .expect("a type");
    let save = json!({ "do": "media_save", "bytes": b"the plan",
        "file": { "name": "plan.txt", "alt": "A plan", "private": false } });
    let saved = ask(ctx, "clerk", "call", save).await;
    let file = saved["ok"]["id"].clone();
    assert!(file.is_string(), "{saved}");
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let edit = EntityEdit {
        title: "Report".into(),
        published: true,
        fields: serde_json::Map::from_iter([("paper".to_owned(), json!({ "file_id": file }))]),
    };
    let root = root.expect("the administrator");
    let made = ctx
        .entity_access
        .create(&root, named("content"), named("report"), edit);
    let item = made.await.expect("made");
    let mut ann = visitor(&app).await;
    let told = async |client: &mut TestClient| {
        let answer = client.get(FILES).await.json();
        let items = answer["ok"]["items"].as_array();
        items.unwrap_or_else(|| panic!("{answer}")).len()
    };
    assert_eq!(told(&mut ann).await, 1);
    close(ctx, teaser(&json!({ "subtype": "report" }))).await;
    assert_eq!(told(&mut ann).await, 0);
    ann.get(&private_link(ctx).await).await;
    let page = format!("/content/{}", item.id);
    assert_eq!(status(&mut ann, &page).await, StatusCode::OK);
    assert_eq!(told(&mut ann).await, 0, "with a pass");
}

/// Review 9: whoever used the browser after somebody signed out had their pass.
#[corlith_db::test]
async fn signing_out_leaves_no_pass(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    user(ctx, "ada", &[]).await;
    close(ctx, teaser(&json!({}))).await;
    let mut ada = common::sign_in(&app, "ada").await;
    ada.get(&private_link(ctx).await).await;
    assert_eq!(status(&mut ada, "/").await, StatusCode::OK);
    let out = send(&mut ada, Method::POST, "/logout", json!({}), "/").await;
    assert_eq!(out.location(), Some("/"));
    assert!(ada.cookie("corlith-pass").is_none_or(str::is_empty));
    assert_eq!(status(&mut ada, "/").await, StatusCode::FORBIDDEN);
}

// ---------------------------------------------------------------------------------------
// Going on after signing in

async fn sign_in_to(client: &mut TestClient, to: &str) -> TestResponse {
    let body = json!({ "identifier": "ada", "password": common::PASSWORD, "to": to });
    client.inertia_json(Method::POST, "/login", &body).await
}

#[corlith_db::test]
async fn signing_in_goes_on_to_the_closed_page(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    common::role(ctx, "member", &[]).await;
    let ada = user(ctx, "ada", &["member"]).await;
    let mut rules = members();
    rules[0]["roles"] = json!(["member"]);
    close(ctx, rules).await;
    let mut client = TestClient::new(app.router());
    let shut = client.get("/members/letter?page=2").await;
    let way = shut.page().props["sign_in"]
        .as_str()
        .expect("a way in")
        .to_owned();
    assert_eq!(way, "/login?to=/members/letter%3Fpage%3D2");
    let asked = client.get(&way).await;
    assert_eq!(asked.page().props["to"], "/members/letter?page=2");
    // An address somebody was sent steers no sign-in that does not say so itself.
    let mut other = visitor(&app).await;
    other.get(&way).await;
    let done = sign_in_to(&mut other, "").await;
    assert_eq!(done.location(), Some("/"));
    let done = sign_in_to(&mut client, "/members/letter?page=2").await;
    assert_eq!(done.location(), Some("/members/letter?page=2"));
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);

    // One with letters outside ASCII is sent as browsers write it.
    let mut other = visitor(&app).await;
    let shut = other.get("/members/%C3%BCber?q=%C3%A9").await;
    let way = shut.page().props["sign_in"].as_str().map(str::to_owned);
    let asked = other.get(&way.expect("a way in")).await;
    assert_eq!(asked.page().props["to"], "/members/%C3%BCber?q=%C3%A9");
    let done = sign_in_to(&mut other, "/members/über?q=é ö").await;
    assert_eq!(
        done.location(),
        Some("/members/%C3%BCber?q=%C3%A9%20%C3%B6")
    );

    // Never to another site, neither from the address nor from the form.
    let long = format!("/{}", "a".repeat(2_001));
    for bad in [
        "https://evil.example/",
        "//evil.example",
        "/\\evil.example",
        "\\/evil.example",
        "javascript:alert(1)",
        "/a\r\nx: y",
        "/\t/evil.example",
        "evil.example",
        "",
        &long,
    ] {
        let mut client = visitor(&app).await;
        let encoded: String = bad.bytes().map(|byte| format!("%{byte:02X}")).collect();
        let asked = client.get(&format!("/login?to={encoded}")).await;
        assert_eq!(asked.page().props["to"], Value::Null, "{bad}");
        let done = sign_in_to(&mut client, bad).await;
        assert_eq!(done.location(), Some("/"), "{bad}");
    }

    // With a second factor, also where another account was signed in, whose session ends.
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    let code = |secret: &corlith_auth::Secret, offset: i64| {
        let step = corlith_auth::time_step(chrono::Utc::now()) + offset;
        format!("{:06}", secret.code_at(step))
    };
    let setup = ctx.users.start_two_step(&witness, ada.id, &key).await;
    let setup = setup.expect("started");
    let first = code(&setup.secret, -1);
    let codes = ctx
        .users
        .confirm_two_step(&witness, ada.id, &setup.binding, &first, &key)
        .await
        .expect("confirmed");
    let recovery = codes.shown();
    for (mut client, otp) in [
        (visitor(&app).await, &recovery[0]),
        (login(&app, "root").await, &recovery[1]),
    ] {
        let asked = sign_in_to(&mut client, "/members/letter").await;
        assert_eq!(asked.location(), Some("/login/two-step"));
        assert_eq!(
            status(&mut client, "/members/letter").await,
            StatusCode::FORBIDDEN,
            "the password alone lets nobody in"
        );
        let otp = json!({ "otp": otp });
        let done = client.inertia_json(Method::POST, "/login/two-step", &otp);
        assert_eq!(done.await.location(), Some("/members/letter"));
        assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    }
}

// ---------------------------------------------------------------------------------------
// How long somebody stays let in

fn staying(stay: &Value) -> Value {
    let mut rules = members();
    rules[0]["stay"] = stay.clone();
    rules
}

/// The `Set-Cookie` of `response` for `name`.
fn set_cookie(response: &TestResponse, name: &str) -> Option<String> {
    let set = response.header_all("set-cookie").into_iter();
    let mut set = set.filter(|set| set.starts_with(&format!("{name}=")));
    set.next().map(str::to_owned)
}

#[corlith_db::test]
async fn a_rule_says_how_long_somebody_stays_let_in(db: Db) {
    const DAY: Duration = Duration::from_secs(86_400);
    const PASS: &str = "corlith-pass";
    const BROWSER: &str = "corlith-pass-browser";
    let (app, clock) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    password(ctx, "open sesame").await;
    for (stay, days) in [(json!({ "days": 90 }), 90), (json!({ "days": 1 }), 1)] {
        close(ctx, staying(&stay)).await;
        let mut client = visitor(&app).await;
        let entered = enter(&mut client, "open sesame", "/").await;
        let cookie = set_cookie(&entered, PASS).expect("a pass");
        let age = format!("Max-Age={}", days * 86_400);
        assert!(cookie.contains(&age), "{cookie}");
        clock.advance(DAY * days - Duration::from_secs(1));
        assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
        clock.advance(Duration::from_secs(1));
        assert_eq!(
            status(&mut client, "/members/letter").await,
            StatusCode::FORBIDDEN,
            "{days}, also where the browser kept the cookie"
        );
    }

    // Until the browser closes: a cookie without an age, which ends after a day all the same.
    close(ctx, staying(&json!("browser"))).await;
    let mut client = visitor(&app).await;
    let entered = enter(&mut client, "open sesame", "/").await;
    assert_eq!(set_cookie(&entered, PASS), None);
    let cookie = set_cookie(&entered, BROWSER)
        .expect("a pass")
        .to_lowercase();
    assert!(!cookie.contains("max-age") && !cookie.contains("expires"));
    assert!(cookie.contains("httponly"), "{cookie}");
    assert_eq!(status(&mut client, "/members/letter").await, StatusCode::OK);
    // Moved to the cookie that lasts, it is nothing.
    let mut moved = visitor(&app).await;
    moved.set_cookie(PASS, client.cookie(BROWSER).expect("it"));
    assert_eq!(
        status(&mut moved, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    clock.advance(DAY);
    assert_eq!(
        status(&mut client, "/members/letter").await,
        StatusCode::FORBIDDEN
    );

    // A rule that lets people stay for less by now ends what was given before.
    close(ctx, staying(&json!({ "days": 90 }))).await;
    let mut early = visitor(&app).await;
    enter(&mut early, "open sesame", "/").await;
    clock.advance(DAY * 8);
    for (stay, expected) in [
        (Value::Null, StatusCode::OK),
        (json!({ "days": 9 }), StatusCode::OK),
        (json!({ "days": 8 }), StatusCode::FORBIDDEN),
        (json!("browser"), StatusCode::FORBIDDEN),
    ] {
        close(ctx, staying(&stay)).await;
        let found = status(&mut early, "/members/letter").await;
        assert_eq!(found, expected, "{stay}");
    }

    // Signing out ends both kinds.
    user(ctx, "ada", &[]).await;
    let mut ada = common::sign_in(&app, "ada").await;
    enter(&mut ada, "open sesame", "/").await;
    assert_eq!(status(&mut ada, "/members/letter").await, StatusCode::OK);
    send(&mut ada, Method::POST, "/logout", json!({}), "/").await;
    assert!(ada.cookie(BROWSER).is_none_or(str::is_empty));
    assert_eq!(
        status(&mut ada, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
}

// ---------------------------------------------------------------------------------------
// As if it were not there

/// All of an answer but what names the address asked for, and what differs from one request to
/// the next.
fn told(response: &TestResponse, path: &str) -> (StatusCode, Vec<(String, String)>, String) {
    let asked = path.split('?').next().unwrap_or(path);
    let clean = |text: &str| {
        let text = text.replace(path, "X").replace(asked, "X");
        let mut parts = text.split("nonce-");
        let first = parts.next().unwrap_or_default().to_owned();
        parts.fold(first, |all, part| {
            all + "nonce-" + part.trim_start_matches(|c: char| c.is_ascii_alphanumeric())
        })
    };
    let headers = response.headers.iter();
    let mut headers: Vec<(String, String)> = headers
        .filter(|(name, _)| !["date", "x-request-id"].contains(&name.as_str()))
        .map(|(name, value)| {
            (
                name.to_string(),
                clean(&String::from_utf8_lossy(value.as_bytes())),
            )
        })
        .collect();
    headers.sort();
    (response.status, headers, clean(&response.text()))
}

fn hidden(scope: &Value) -> Value {
    json!([{ "name": "r", "scope": scope, "private_link": true, "answer": { "show": "not_found" } }])
}

#[corlith_db::test]
async fn a_hidden_page_is_told_from_no_unknown_one(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let item = at(&app, "Secret plans", "/secret/earlier").await;
    let alias = ctx.paths.store().alias_at("und", "/secret/earlier").await;
    let alias = alias.expect("reads").expect("an alias");
    let operator = Actor::testing_operator();
    // What it was called before leads to it by a redirect.
    corlith_kernel::paths::set_alias(ctx, &operator, alias.id, "/secret/letters")
        .await
        .expect("moved");
    let mut stranger = visitor(&app).await;
    assert!(
        stranger
            .get("/secret/earlier")
            .await
            .status
            .is_redirection()
    );
    let nowhere = uuid::Uuid::now_v7();
    for scope in [
        json!({ "path": "/secret" }),
        json!({ "item": item.id }),
        json!({ "subtype": "article" }),
    ] {
        close(ctx, hidden(&scope)).await;
        for (closed, unknown) in [
            ("/secret/letters".to_owned(), "/unhear/of-this".to_owned()),
            ("/secret/earlier".to_owned(), "/unhear/of-this".to_owned()),
            ("/Secret/Letters".to_owned(), "/Unhear/Of-This".to_owned()),
            ("/secret/letters/".to_owned(), "/unhear/of-this/".to_owned()),
            ("/secret//letters".to_owned(), "/unhear//of-this".to_owned()),
            (
                "/secret/letters?a=b".to_owned(),
                "/unhear/of-this?a=b".to_owned(),
            ),
            (
                format!("/content/{}", item.id),
                format!("/content/{nowhere}"),
            ),
            (
                format!("/content/{}", item.id.to_string().to_uppercase()),
                format!("/content/{}", nowhere.to_string().to_uppercase()),
            ),
            (
                format!("/content/{}?a=b", item.id),
                format!("/content/{nowhere}?a=b"),
            ),
        ] {
            assert_eq!(closed.len(), unknown.len());
            for method in [Method::GET, Method::HEAD, Method::POST, Method::OPTIONS] {
                for inertia in [false, true] {
                    let mut ask = async |path: &str| {
                        let version = stranger.version().map(str::to_owned);
                        let request = if inertia {
                            corlith_http::testing::inertia(method.clone(), path, version.as_deref())
                        } else {
                            corlith_http::testing::request(method.clone(), path)
                        };
                        let request = request.body(axum::body::Body::empty()).expect("a request");
                        stranger.send(request).await
                    };
                    let (a, b) = (ask(&closed).await, ask(&unknown).await);
                    let what = format!("{scope} {method} {closed} {inertia}");
                    assert_eq!(told(&a, &closed), told(&b, &unknown), "{what}");
                }
            }
            let shown = stranger.get(&closed).await.text();
            assert!(!shown.contains("Secret plans") && !shown.contains("/login/"));
        }
        // Nor does the web API say more, nor any list.
        for (closed, unknown) in [
            (
                "/api/v1/paths/resolve?path=/secret/letters".to_owned(),
                "/api/v1/paths/resolve?path=/unhear/of-this".to_owned(),
            ),
            (
                "/api/v1/paths/resolve?path=/secret/earlier".to_owned(),
                "/api/v1/paths/resolve?path=/unhear/of-this".to_owned(),
            ),
            (
                format!("/api/v1/types/article/items/{}", item.id),
                format!("/api/v1/types/article/items/{nowhere}"),
            ),
        ] {
            let (a, b) = (api(&app, &closed).await, api(&app, &unknown).await);
            assert_eq!(a.status, b.status, "{closed}");
            assert_eq!(a.text(), b.text(), "{closed}");
        }
        for list in ["/", "/sitemap/1.xml", "/api/v1/types/article/items"] {
            let text = stranger.get(list).await.text();
            assert!(
                !text.contains("Secret plans") && !text.contains("/secret/"),
                "{list}"
            );
        }
        // Whoever has a link sees it, at its old address as well.
        let mut guest = visitor(&app).await;
        guest.get(&private_link(ctx).await).await;
        assert_eq!(status(&mut guest, "/secret/letters").await, StatusCode::OK);
        assert!(guest.get("/secret/earlier").await.status.is_redirection());
    }
    // A redirect somebody made to what is hidden does not name it, be it an item or not.
    for (from, to) in [("/promo", "/secret/letters"), ("/board", "/secret/board")] {
        corlith_kernel::paths::save_redirect(ctx, &operator, None, from, to, 301)
            .await
            .expect("a redirect");
        close(ctx, json!([])).await;
        assert!(stranger.get(from).await.status.is_redirection(), "{from}");
        close(ctx, hidden(&json!({ "path": "/secret" }))).await;
        let unknown = &"/unhear-of-it"[..from.len()];
        let (a, b) = (stranger.get(from).await, stranger.get(unknown).await);
        assert_eq!(told(&a, from), told(&b, unknown), "{from}");
    }
    // The whole site: the web API answers as if it had nothing, too.
    close(ctx, hidden(&json!({}))).await;
    for path in ["/", "/secret/letters", "/api/v1/types/article/items"] {
        let answer = stranger.get(path).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
    }
    // An account's card: its page is by an id as well.
    close(ctx, hidden(&json!({ "path": "/cards" }))).await;
    let ada = user(ctx, "ada", &[]).await;
    for method in [Method::GET, Method::POST] {
        let mut told_of = Vec::new();
        for id in [ada.id, nowhere] {
            let path = cards::page_path(id);
            let request = corlith_http::testing::request(method.clone(), &path);
            let request = request.body(axum::body::Body::empty()).expect("a request");
            told_of.push(told(&stranger.send(request).await, &path));
        }
        close(ctx, json!([])).await;
        let path = cards::page_path(nowhere);
        let request = corlith_http::testing::request(method.clone(), &path);
        let request = request.body(axum::body::Body::empty()).expect("a request");
        let open = stranger.send(request).await;
        assert_eq!(told_of[0], told_of[1], "{method}");
        assert_eq!(told_of[0].0, open.status, "{method}: as without a rule");
        close(ctx, hidden(&json!({ "path": "/cards" }))).await;
    }
    close(ctx, json!([])).await;
    not_locked_out(&app).await;
}

// ---------------------------------------------------------------------------------------
// What a rule leaves open

fn all_but(scope: &Value, except: &Value) -> Value {
    json!([{ "name": "r", "scope": scope, "except": except, "private_link": true,
             "answer": { "show": "teaser", "message": "Closed" } }])
}

#[corlith_db::test]
async fn what_is_left_open_opens_nothing_else(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let open = at(&app, "Open news", "/members/news/open").await;
    let shut = at(&app, "Members letter", "/members/letter").await;
    let near = at(&app, "Newsroom desk", "/members/newsroom").await;
    let draft = article(ctx, "Unpublished plan", false, None).await;
    let mut stranger = visitor(&app).await;
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("the index is written");
    let news = json!([{ "path": "/members/news" }]);
    let section = json!({ "path": "/members" });
    let articles = json!({ "subtype": "article" });
    // Every rule here leaves `open` alone open, each in another way.
    for (scope, except) in [
        (section.clone(), news.clone()),
        (section.clone(), json!([{ "path": "/Members/News/" }])),
        (section.clone(), json!([{ "item": open.id }])),
        (
            section.clone(),
            json!([{ "item": open.id, "subtype": "article", "path": "/members/news" }]),
        ),
        (articles.clone(), news.clone()),
        (json!({}), news.clone()),
        (
            json!({}),
            json!([{ "path": "/members/news", "subtype": "article" }]),
        ),
    ] {
        let what = format!("{scope} {except}");
        close(ctx, all_but(&scope, &except)).await;
        for path in ["/members/news/open", "/Members/News/Open"] {
            let mut answer = stranger.get(path).await;
            if answer.status.is_redirection() {
                answer = stranger.get("/members/news/open").await;
            }
            assert_eq!(answer.status, StatusCode::OK, "{what} {path}");
            assert!(answer.text().contains("The secret of Open news"), "{what}");
        }
        for item in [&shut, &near] {
            let ways = [
                format!("/content/{}", item.id),
                "/members/letter".to_owned(),
                "/members/letter/".to_owned(),
                "/members//letter".to_owned(),
                "/members/news/../letter".to_owned(),
                "/members/news/%2e%2e/letter".to_owned(),
                "/members/news%2f..%2fletter".to_owned(),
                "/members/newsroom".to_owned(),
            ];
            for way in ways {
                let answer = stranger.get(&way).await;
                assert_ne!(answer.status, StatusCode::OK, "{what} {way}");
                assert!(!answer.text().contains("The secret of"), "{what} {way}");
            }
        }
        // An item nobody may know of is answered as one that is not there.
        let mut plan = Vec::new();
        for id in [draft.id, uuid::Uuid::now_v7()] {
            let path = format!("/content/{id}");
            let answer = stranger.get(&path).await;
            plan.push(told(&answer, &path));
        }
        assert_eq!(plan[0], plan[1], "{what}");
        // The lists agree with the pages.
        let is_whole = scope == json!({});
        for list in [
            "/sitemap/1.xml",
            "/search?q=members",
            "/search?q=letter",
            "/api/v1/types/article/items",
            "/",
        ] {
            let text = stranger.get(list).await.text();
            for name in [
                "Members letter",
                "/members/letter",
                "Newsroom desk",
                "/newsroom",
            ] {
                assert!(!text.contains(name), "{what} {list}: {name}");
            }
        }
        let listed = api(&app, "/api/v1/types/article/items").await;
        let one = api(&app, &format!("/api/v1/types/article/items/{}", shut.id)).await;
        if is_whole {
            // While the site is closed the web API is, whatever pages are left open.
            assert_eq!(listed.status, StatusCode::FORBIDDEN, "{what}");
            assert_eq!(one.status, StatusCode::FORBIDDEN, "{what}");
        } else {
            assert!(
                listed.text().contains("Open news"),
                "{what}: {}",
                listed.text()
            );
            assert_eq!(one.status, StatusCode::NOT_FOUND, "{what}");
        }
    }

    // The start page alone; an unknown address stays closed like the rest.
    close(ctx, all_but(&json!({}), &json!([{ "path": "/" }]))).await;
    let start = stranger.get("/").await;
    assert_eq!(start.status, StatusCode::OK);
    assert!(!start.text().contains("Open news"), "lists stay closed");
    for path in ["/members/news/open", "/search?q=news", "/nothing"] {
        assert_eq!(
            status(&mut stranger, path).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }

    // Two rules: what one leaves open the other still closes.
    warden(ctx, "other").await;
    close(ctx, all_but(&section, &news)).await;
    let rules = all_but(&json!({ "path": "/members/news" }), &json!([]));
    set(ctx, "other", json!({ "do": "gate", "rules": rules })).await;
    assert_eq!(
        status(&mut stranger, "/members/news/open").await,
        StatusCode::FORBIDDEN
    );
    set(ctx, "other", json!({ "do": "gate", "rules": [] })).await;

    // An item that is moved out of what is left open is closed at once.
    let alias = ctx
        .paths
        .store()
        .alias_at("und", "/members/news/open")
        .await;
    let alias = alias.expect("reads").expect("an alias");
    let operator = Actor::testing_operator();
    corlith_kernel::paths::set_alias(ctx, &operator, alias.id, "/members/moved")
        .await
        .expect("moved");
    for path in ["/members/moved", &format!("/content/{}", open.id)] {
        assert_ne!(status(&mut stranger, path).await, StatusCode::OK, "{path}");
    }
    let listed = api(&app, "/api/v1/types/article/items").await;
    assert!(!listed.text().contains("Open news"));
}

/// A translation is open or closed with its original, on its page and in lists.
#[corlith_db::test]
async fn a_translation_is_left_open_with_its_original_only(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    french(ctx).await;
    let operator = Actor::testing_operator();
    corlith_kernel::paths::save_pattern(
        ctx,
        &operator,
        "content",
        "article",
        "news/{title}",
        "",
        "",
    )
    .await
    .expect("a pattern");
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let root = root.expect("the administrator");
    let shut = at(&app, "Members letter", "/members/letter").await;
    let open = at(&app, "Join us", "/members/join").await;
    let mut addresses = Vec::new();
    for (item, title) in [(&shut, "Lettre secrete"), (&open, "Rejoignez")] {
        let edit = EntityEdit {
            title: title.into(),
            published: true,
            fields: serde_json::Map::new(),
        };
        let made = translation::add(ctx, &root, item.id, "fr", None, edit).await;
        let id = made.expect("translated").id;
        let alias = ctx.paths.alias_of_in("content", item.id, "fr").await;
        let alias = alias.expect("reads").expect("an address");
        assert!(alias.starts_with("/news/"), "{alias}");
        addresses.push([format!("/content/{id}"), format!("/fr{alias}")]);
    }
    let mut stranger = visitor(&app).await;
    // The French addresses alone would leave open what the others close, and the other way round.
    for (except, joined) in [
        (json!([{ "path": "/news" }]), false),
        (json!([{ "path": "/members/join" }]), false),
        (
            json!([{ "path": "/members/join" }, { "path": "/news", "subtype": "article" }]),
            false,
        ),
        (
            json!([{ "path": "/members/join" }, { "path": "/news" }]),
            true,
        ),
        (json!([{ "item": open.id }]), true),
    ] {
        close(ctx, all_but(&json!({ "subtype": "article" }), &except)).await;
        for way in &addresses[0] {
            let answer = stranger.get(way).await;
            assert_ne!(answer.status, StatusCode::OK, "{except} {way}");
        }
        for way in &addresses[1] {
            let is_open = stranger.get(way).await.status != StatusCode::FORBIDDEN;
            assert_eq!(is_open, joined, "{except} {way}");
        }
        for list in [
            "/fr",
            "/sitemap/1.xml",
            "/api/v1/types/article/items?lang=fr",
        ] {
            let text = stranger.get(list).await.text();
            assert!(!text.contains("Lettre secrete") && !text.contains("lettre-secrete"));
            assert!(joined || !text.contains("ejoignez"), "{except} {list}");
        }
    }
    // A path is named without a language here as well.
    let rules = all_but(&json!({}), &json!([{ "path": "/fr/news" }]));
    let code = refused(ctx, "warden", json!({ "do": "gate", "rules": rules })).await;
    assert_eq!(code, "invalid");
}

// ---------------------------------------------------------------------------------------
// Roles kept out, and when to ask again

/// Review 1: a rule before the one that hides a page told of it, by its title or by a redirect.
#[corlith_db::test]
async fn what_one_rule_hides_no_other_tells_of(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    // Its rules come before those of the other.
    warden(ctx, "another").await;
    let item = at(&app, "Secret plans", "/secret/earlier").await;
    let alias = ctx.paths.store().alias_at("und", "/secret/earlier").await;
    let alias = alias.expect("reads").expect("an alias");
    let operator = Actor::testing_operator();
    corlith_kernel::paths::set_alias(ctx, &operator, alias.id, "/secret/letters")
        .await
        .expect("moved");
    corlith_kernel::paths::save_redirect(ctx, &operator, None, "/promo", "/secret/letters", 301)
        .await
        .expect("a redirect");
    let nowhere = uuid::Uuid::now_v7();
    let mut stranger = visitor(&app).await;
    let article = json!({ "subtype": "article" });
    let below = json!({ "path": "/secret" });
    let one = json!({ "item": item.id });
    let whole = json!({});
    // What another rule closes, what is hidden, and what visitors get.
    for (other, hides, expected) in [
        (&article, &one, StatusCode::NOT_FOUND),
        (&article, &below, StatusCode::NOT_FOUND),
        (&one, &article, StatusCode::NOT_FOUND),
        (&whole, &one, StatusCode::FORBIDDEN),
        (&whole, &below, StatusCode::FORBIDDEN),
        (&below, &one, StatusCode::FORBIDDEN),
    ] {
        let named = |rules: Value, name: &str| {
            let mut rule = rules[0].clone();
            rule["name"] = json!(name);
            rule
        };
        let hides_path = hides == &below;
        let (tells, hides) = (named(teaser(other), "tells"), named(hidden(hides), "hides"));
        for (first, second) in [
            (json!([tells]), json!([hides])),
            (json!([hides]), json!([tells])),
            (json!([]), json!([tells, hides])),
            (json!([]), json!([hides, tells])),
        ] {
            let rules = json!({ "do": "gate", "rules": first });
            set(ctx, "another", rules).await;
            close(ctx, second.clone()).await;
            let what = format!("{first} {second}");
            for (closed, unknown) in [
                ("/secret/letters".to_owned(), "/secret/unheard".to_owned()),
                ("/secret/earlier".to_owned(), "/secret/unheard".to_owned()),
                (
                    format!("/content/{}", item.id),
                    format!("/content/{nowhere}"),
                ),
                ("/promo".to_owned(), "/nopes".to_owned()),
            ] {
                let a = stranger.get(&closed).await;
                let b = stranger.get(&unknown).await;
                assert_eq!(told(&a, &closed), told(&b, &unknown), "{closed} {what}");
                assert!(!a.text().contains("Secret plans"), "{closed} {what}");
                if closed == "/secret/letters" {
                    // A path hidden first is so whatever is asked for below it.
                    let first = what.find("\"hides\"") < what.find("\"tells\"");
                    let expected = if first && hides_path {
                        StatusCode::NOT_FOUND
                    } else {
                        expected
                    };
                    assert_eq!(a.status, expected, "{what}");
                }
            }
        }
    }
    // Hidden from nobody: the other rule names it, as it did.
    set(ctx, "another", json!({ "do": "gate", "rules": [] })).await;
    close(ctx, teaser(&article)).await;
    let shown = stranger.get("/secret/letters").await;
    assert!(shown.text().contains("Secret plans"));
}

/// Review 5: whoever asked for a hidden address was told to a package as following its link.
#[corlith_db::test]
async fn nobody_follows_a_hidden_link(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let package = package_of("warden", "counter", "1.0.0", |manifest| {
        let manifest = manifest.replace("mount = \"/privacy\"\n", "");
        let manifest = manifest.replace("\"links:short\"", "\"links:short\", \"visits:read\"");
        manifest + "\n[[hooks]]\nname = \"link.followed\"\n"
    });
    install_and_enable(ctx, "counter", &package).await;
    let link = json!({ "path": "/go/partner", "target": "/search", "status": 302,
                       "sponsored": false });
    set(ctx, "counter", json!({ "do": "link", "link": link })).await;
    let follow = async || {
        let request = corlith_http::testing::get("/go/partner").header(
            "user-agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
        );
        let request = request.body(axum::body::Body::empty()).expect("a request");
        visitor(&app).await.send(request).await.status
    };
    let waiting = || {
        let told = format!("{:?}", ctx.happenings_for_tests());
        let told = told.split("waiting: ").nth(1).expect("how many").to_owned();
        told.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    };
    let before = waiting();
    close(ctx, hidden(&json!({ "path": "/go" }))).await;
    assert_eq!(follow().await, StatusCode::NOT_FOUND);
    assert_eq!(waiting(), before, "nobody followed it");
    close(ctx, json!([])).await;
    assert_eq!(follow().await, StatusCode::FOUND);
    assert_ne!(waiting(), before, "a followed one is told");
}

/// The site's own address in full, however it is written, is no other site's.
#[corlith_db::test]
async fn a_full_address_names_no_hidden_page(db: Db) {
    let app = common::app_with(db, |builder: AppBuilder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
            settings.app.base_url = "https://site.example".into();
        })
    })
    .await;
    let ctx = app.context();
    warden(ctx, "warden").await;
    let mut stranger = visitor(&app).await;
    let ask = async |client: &mut TestClient, path: &str, inertia: bool| {
        let version = client.version().map(str::to_owned);
        let request = if inertia {
            corlith_http::testing::inertia(Method::GET, path, version.as_deref())
        } else {
            corlith_http::testing::request(Method::GET, path)
        };
        let request = request.body(axum::body::Body::empty()).expect("a request");
        client.send(request).await
    };
    let store = async |ctx: &AppContext, table: &'static str, column: &'static str, to: &str| {
        let update = corlith_db::sea_query::Query::update()
            .table(table)
            .value(column, to)
            .to_owned();
        ctx.db.execute(&update).await.expect("written");
    };
    // As the package may say it, and as it may be stored.
    let link = json!({ "path": "/go/there", "target": "https://SITE.example/secret/letters",
                       "status": 302, "sponsored": false });
    set(ctx, "warden", json!({ "do": "link", "link": link })).await;
    // One an administrator made while the site had another address.
    let operator = Actor::testing_operator();
    let elsewhere = "https://old.example/secret/letters";
    corlith_kernel::paths::save_redirect(ctx, &operator, None, "/promo", elsewhere, 301)
        .await
        .expect("a redirect");
    let origins = [
        "",
        "https://site.example",
        "https://SITE.Example",
        "HTTPS://site.example:443",
    ];
    for origin in origins {
        let target = format!("{origin}/secret/letters?a=b#c");
        store(ctx, "plugin_short_links", "target", &target).await;
        for inertia in [false, true] {
            close(ctx, json!([])).await;
            let open = ask(&mut stranger, "/go/there", inertia).await;
            // The app is told where to go by a header, for the part after `#`.
            let to = open.location().or(open.header("x-inertia-redirect"));
            let to = to.map(|to| to.trim_start_matches("https://site.example"));
            assert_eq!(to, Some("/secret/letters?a=b#c"), "{target} {inertia}");
            close(ctx, hidden(&json!({ "path": "/secret" }))).await;
            let shut = ask(&mut stranger, "/go/there", inertia).await;
            let unknown = ask(&mut stranger, "/no/there", inertia).await;
            assert_eq!(
                told(&shut, "/go/there"),
                told(&unknown, "/no/there"),
                "{target} {inertia}"
            );
        }
    }
    for origin in &origins[1..] {
        let target = format!("{origin}/secret/letters");
        store(ctx, "path_redirects", "target", &target).await;
        for inertia in [false, true] {
            let shut = ask(&mut stranger, "/promo", inertia).await;
            let unknown = ask(&mut stranger, "/nopes", inertia).await;
            assert_eq!(
                told(&shut, "/promo"),
                told(&unknown, "/nopes"),
                "{target} {inertia}"
            );
        }
    }
    // Another site stays one.
    let other = "https://site.example:444/secret/letters";
    store(ctx, "plugin_short_links", "target", other).await;
    let away = ask(&mut stranger, "/go/there", true).await;
    assert_eq!(away.status, StatusCode::CONFLICT);
    assert_eq!(
        away.header("x-inertia-location"),
        Some("https://site.example:444/secret/letters")
    );
}

/// Review 6: the target of a redirect was looked for in the language of the request.
#[corlith_db::test]
async fn a_redirect_names_no_hidden_translation(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    french(ctx).await;
    let operator = Actor::testing_operator();
    corlith_kernel::paths::save_pattern(ctx, &operator, "content", "article", "{title}", "", "")
        .await
        .expect("a pattern");
    let item = article(ctx, "About X", true, None).await;
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = ctx.access.principal_for(root.map(|root| root.id)).await;
    let root = root.expect("the administrator");
    let edit = EntityEdit {
        title: "Fusion secrete".into(),
        published: true,
        fields: serde_json::Map::new(),
    };
    translation::add(ctx, &root, item.id, "fr", None, edit)
        .await
        .expect("translated");
    let alias = ctx.paths.alias_of_in("content", item.id, "fr").await;
    let alias = alias.expect("reads").expect("an address");
    let own = ctx.paths.alias_of_in("content", item.id, "und").await;
    let own = own.expect("reads").expect("an address");
    for (from, to) in [("/promo", format!("/fr{alias}")), ("/promi", own)] {
        corlith_kernel::paths::save_redirect(ctx, &operator, None, from, &to, 301)
            .await
            .expect("a redirect");
        // Asked for in either language.
        for from in [from.to_owned(), format!("/fr{from}")] {
            let mut stranger = visitor(&app).await;
            close(ctx, json!([])).await;
            let open = stranger.get(&from).await;
            assert!(open.status.is_redirection(), "{from}");
            close(ctx, hidden(&json!({ "item": item.id }))).await;
            let unknown = from.replace("/prom", "/nope");
            let (a, b) = (stranger.get(&from).await, stranger.get(&unknown).await);
            assert_eq!(told(&a, &from), told(&b, &unknown), "{from} to {to}");
        }
    }
}

#[corlith_db::test]
async fn a_role_kept_out_passes_in_no_way(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    at(&app, "Members letter", "/members/letter").await;
    for role in ["member", "banned"] {
        common::role(ctx, role, &[]).await;
    }
    user(ctx, "ada", &["member"]).await;
    user(ctx, "bob", &["member", "banned"]).await;
    user(ctx, "eve", &["banned", "administrator"]).await;
    password(ctx, "open sesame").await;
    let mut rules = members();
    rules[0]["roles"] = json!(["member"]);
    rules[0]["kept_out"] = json!(["banned"]);
    close(ctx, rules.clone()).await;
    let mut ada = common::sign_in(&app, "ada").await;
    assert_eq!(status(&mut ada, "/members/letter").await, StatusCode::OK);
    let mut bob = common::sign_in(&app, "bob").await;
    let link = gate::private_link(ctx, &id("warden"), "members", 30).await;
    let link = link.expect("a link");
    enter(&mut bob, "open sesame", "/").await;
    bob.get(link.trim_start_matches("http://localhost:8080"))
        .await;
    let shut = bob.get("/members/letter").await;
    assert_eq!(shut.status, StatusCode::FORBIDDEN);
    let page = shut.page();
    assert_eq!(page.props["pass"], Value::Null, "no way in is offered");
    assert_eq!(page.props["sign_in"], Value::Null);
    let listed = bob.get("/api/v1/types/article/items").await;
    assert!(!listed.text().contains("Members letter"));
    // Those who run the site cannot be kept out of it.
    let mut eve = common::sign_in(&app, "eve").await;
    assert_eq!(status(&mut eve, "/members/letter").await, StatusCode::OK);

    // Everybody but one role: strangers and accounts pass.
    rules[0]["roles"] = json!(["anonymous", "authenticated"]);
    close(ctx, rules.clone()).await;
    let mut stranger = visitor(&app).await;
    assert_eq!(
        status(&mut stranger, "/members/letter").await,
        StatusCode::OK
    );
    assert_eq!(status(&mut ada, "/members/letter").await, StatusCode::OK);
    assert_eq!(
        status(&mut bob, "/members/letter").await,
        StatusCode::FORBIDDEN
    );
    // Nor does it help to see unpublished items: without the role that sees everything.
    let sees = corlith_kernel::access::view_permission("content", false);
    let sees: &[&str] = &[&sees, "content.view_published"];
    common::role(ctx, "reviewer", sees).await;
    user(ctx, "rita", &["reviewer"]).await;
    user(ctx, "dan", &["reviewer", "banned"]).await;
    let mut rita = common::sign_in(&app, "rita").await;
    let mut dan = common::sign_in(&app, "dan").await;
    let item = ctx.paths.alias_at("/members/letter").await.expect("reads");
    let by_id = format!("/content/{}", item.expect("an alias").entity_id);
    for scope in [
        json!({ "subtype": "article" }),
        json!({ "path": "/members" }),
    ] {
        for roles in [json!(["anonymous", "authenticated"]), json!([])] {
            let mut rules = rules.clone();
            rules[0]["scope"] = scope.clone();
            rules[0]["roles"] = roles;
            close(ctx, rules).await;
            assert!(
                rita.get(&by_id).await.status.is_redirection(),
                "{scope}: to its address"
            );
            for (who, sees) in [(&mut rita, true), (&mut dan, false)] {
                for path in ["/api/v1/types/article/items", "/sitemap/1.xml", "/"] {
                    let answer = who.get(path).await;
                    let shown = answer.text().contains("Members letter");
                    // The sitemap is everybody's: it names addresses.
                    let expected = sees && !path.contains("sitemap");
                    assert_eq!(shown, expected, "{scope} {path} {}", answer.text());
                }
            }
            for path in [by_id.as_str(), "/members/letter"] {
                assert_eq!(
                    status(&mut dan, path).await,
                    StatusCode::FORBIDDEN,
                    "{path}"
                );
            }
        }
    }
    // A role the site does not have keeps nobody out: whoever runs the site is told.
    let mut root = login(&app, "root").await;
    let mut wrong = rules.clone();
    wrong[0]["kept_out"] = json!(["banned", "bannned"]);
    for (rules, unknown) in [(rules.clone(), json!([])), (wrong, json!(["bannned"]))] {
        close(ctx, rules).await;
        let shown = root.get("/admin/plugins/site").await.page();
        assert_eq!(shown.props["closed"][0]["unknown_roles"], unknown);
    }
    // Strangers kept out are asked to sign in.
    rules[0]["roles"] = json!(["authenticated"]);
    rules[0]["kept_out"] = json!(["anonymous"]);
    close(ctx, rules).await;
    let shut = stranger.get("/members/letter").await;
    assert_eq!(shut.status, StatusCode::FORBIDDEN);
    assert_eq!(shut.page().props["sign_in"], "/login?to=/members/letter");
}

#[corlith_db::test]
async fn a_holding_page_says_when_to_ask_again(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    let until = corlith_cache::Clock::now(&*clock) + chrono::TimeDelta::hours(2);
    let mut rules = json!([{
        "name": "soon", "retry_after": 3600,
        "scope": { "until": until.format("%Y-%m-%dT%H:%M:%SZ").to_string() },
        "answer": { "show": "document", "status": "soon",
                    "document": { "version": 1, "title": "Back soon", "body": [] } },
    }]);
    close(ctx, rules.clone()).await;
    let mut stranger = visitor(&app).await;
    assert_eq!(stranger.get("/").await.header("retry-after"), Some("3600"));
    clock.advance(Duration::from_secs(5_400));
    assert_eq!(stranger.get("/").await.header("retry-after"), Some("1800"));
    rules[0]["retry_after"] = Value::Null;
    close(ctx, rules).await;
    let soon = stranger.get("/").await;
    assert_eq!(soon.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(soon.header("retry-after"), None);
}

/// Nor does it tell of a public picture that only a closed card shows.
#[corlith_db::test]
async fn media_public_leaves_out_the_picture_of_a_closed_card(db: Db) {
    let (app, _) = site(db.clone()).await;
    let common_card::Portrait { app, file, .. } = common_card::portrait_on(app).await;
    let ctx = app.context();
    let frames = package_of("clerk", "frames", "1.0.0", |manifest| {
        manifest.replace("\"media:read\"", "\"media:public\"")
    });
    install_and_enable(ctx, "frames", &frames).await;
    // As one of the library's that an editor put there.
    let id = uuid::Uuid::parse_str(&file).expect("an id");
    let public = corlith_db::sea_query::Query::update()
        .table("files")
        .value("visibility", "public")
        .and_where(corlith_db::sea_query::ExprTrait::eq(
            corlith_db::sea_query::Expr::col("id"),
            id,
        ))
        .to_owned();
    db.execute(&public).await.expect("written");
    let mut ann = visitor(&app).await;
    let told = async |client: &mut TestClient| {
        let answer = client.get(FILES).await.json();
        let items = answer["ok"]["items"].as_array();
        items.unwrap_or_else(|| panic!("{answer}")).len()
    };
    assert_eq!(told(&mut ann).await, 1);
    close(ctx, teaser(&json!({ "subtype": "card" }))).await;
    assert_eq!(told(&mut ann).await, 0);
    ann.get(&private_link(ctx).await).await;
    assert_eq!(told(&mut ann).await, 0, "with a pass");
}

/// The live parts of a designed page neither list nor count what is closed, but to who passes; the
/// designer's canvas does not even then.
#[corlith_db::test]
async fn a_designed_page_lists_and_counts_nothing_closed(db: Db) {
    use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    corlith_kernel::terms::create_set(ctx, &operator, id("topics"), "Topics", "")
        .await
        .expect("a set");
    let topic = FieldDefinition::new(id("topic"), "Topic", id("entity_reference"))
        .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] }));
    let body = FieldDefinition::new(id("body"), "Body", id("composition"))
        .settings(json!({ "design": true }));
    for subtype in [
        Subtype::new(id("content"), id("report"), "Report").with_field(topic),
        Subtype::new(id("content"), id("landing"), "Landing").with_field(body),
    ] {
        let made = ctx.entity_access.create_subtype(&operator, subtype).await;
        made.expect("a type");
    }
    let listing = json!({
        "name": "reports", "label": "Reports", "entity_type": "content", "subtypes": ["report"],
        "page_size": 10, "sort": [{ "by": "title" }],
        "show": { "style": "fields", "layout": "list", "fields": ["topic"] },
        "page": { "path": "/reports", "title": "Reports" },
    });
    let listing = serde_json::from_value(listing).expect("a listing");
    corlith_kernel::listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let made = async |kind: (&str, &str), title: &str, fields: Value| {
        let mut data = EntityData::new(title).published(true);
        data.fields = fields.as_object().cloned().unwrap_or_default();
        let new = NewEntity::new(id(kind.0), id(kind.1), data);
        let made = ctx.entities.create(new, RevisionMeta::default());
        let made = corlith_kernel::text::as_site(made).await;
        made.expect("made").id
    };
    let bread = made(("term", "topics"), "Bread", json!({})).await;
    let open = made(("content", "report"), "Open", json!({ "topic": bread })).await;
    let secret = made(("content", "report"), "Secret", json!({ "topic": bread })).await;
    let parts = json!([
        { "kind": "listing", "id": "l", "listing": "reports" },
        { "kind": "terms", "id": "t", "vocabulary": "topics", "counts": true },
    ]);
    let fields = json!({ "body": { "parts": parts, "design": { "version": 1 } } });
    let landing = made(("content", "landing"), "Bakery", fields).await;
    close(ctx, teaser(&json!({ "item": secret }))).await;

    let shown = async |client: &mut TestClient| {
        let page = page(client, &format!("/content/{landing}"), "Site/Entity").await;
        let items = page.props["display"]["items"].as_array().expect("items");
        let body = items.iter().find(|item| item["field"] == "body");
        let parts = body.expect("the body")["values"][0]["parts"].clone();
        (
            parts[0]["found"]["items"]
                .as_array()
                .expect("entries")
                .len(),
            parts[1]["terms"][0]["count"].clone(),
        )
    };
    let mut ann = visitor(&app).await;
    assert_eq!(shown(&mut ann).await, (1, json!(1)));
    ann.get(&private_link(ctx).await).await;
    assert_eq!(shown(&mut ann).await, (2, json!(2)), "with a pass");
    assert_eq!(shown(&mut visitor(&app).await).await, (1, json!(1)));

    let mut root = login(&app, "root").await;
    root.get(&private_link(ctx).await).await;
    let path = format!("/admin/content/content/{landing}/design/render");
    let sent = json!({ "field": "body", "parts": parts });
    let canvas = send(&mut root, Method::POST, &path, sent, "/admin").await;
    assert_eq!(canvas.status, StatusCode::OK, "{}", canvas.text());
    let canvas: Value = serde_json::from_str(&canvas.text()).expect("JSON");
    let entries = canvas["parts"]["l"]["found"]["items"].as_array();
    assert_eq!(entries.expect("entries").len(), 1, "{canvas}");
    assert_eq!(canvas["parts"]["t"]["terms"][0]["count"], 1, "{canvas}");

    // The same where it is hidden, where one is left open, and for a role kept out.
    common::role(ctx, "banned", &[]).await;
    user(ctx, "ada", &[]).await;
    user(ctx, "bob", &["banned"]).await;
    let mut ada = common::sign_in(&app, "ada").await;
    let mut bob = common::sign_in(&app, "bob").await;
    let mut all_but_one = teaser(&json!({ "subtype": "report" }));
    all_but_one[0]["except"] = json!([{ "item": open }]);
    let mut but_a_role = hidden(&json!({ "item": secret }));
    but_a_role[0]["roles"] = json!(["authenticated"]);
    but_a_role[0]["kept_out"] = json!(["banned"]);
    for (rules, passes) in [
        (hidden(&json!({ "item": secret })), 1),
        (all_but_one, 1),
        (but_a_role, 2),
    ] {
        close(ctx, rules.clone()).await;
        for (who, sees) in [
            (&mut visitor(&app).await, 1),
            (&mut ada, passes),
            (&mut bob, 1),
        ] {
            let sees = (usize::try_from(sees).expect("few"), json!(sees));
            assert_eq!(shown(who).await, sees, "{rules}");
        }
        let sent = json!({ "field": "body", "parts": parts });
        let canvas = send(&mut root, Method::POST, &path, sent, "/admin").await;
        let canvas: Value = serde_json::from_str(&canvas.text()).expect("JSON");
        let entries = canvas["parts"]["l"]["found"]["items"].as_array();
        assert_eq!(entries.expect("entries").len(), 1, "{rules}");
        assert_eq!(canvas["parts"]["t"]["terms"][0]["count"], 1, "{rules}");
    }
}

/// `/` is one more address of the item chosen as the home page: closed there as at its own.
#[corlith_db::test]
async fn a_closed_home_page_is_closed_at_every_address(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    french(ctx).await;
    let letter = at(&app, "Members letter", "/members/letter").await;
    at(&app, "Open news", "/news/open").await;
    let mut site = ctx.site().await.expect("settings");
    site.home_page = format!("item:{}", letter.id);
    ctx.save_site(site).await.expect("saved");
    let mut stranger = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let internal = format!("/content/{}", letter.id);
    // Kept while it was open.
    for _ in 0..2 {
        let open = stranger.get("/").await;
        assert!(open.text().contains("The secret of Members letter"));
    }
    for scope in [
        json!({ "path": "/members" }),
        json!({ "item": letter.id }),
        json!({ "subtype": "article" }),
    ] {
        close(ctx, teaser(&scope)).await;
        for path in ["/", "/fr", "/members/letter", internal.as_str()] {
            let shut = stranger.get(path).await;
            assert_eq!(shut.status, StatusCode::FORBIDDEN, "{scope} {path}");
            assert!(!shut.text().contains("The secret of"), "{scope} {path}");
            assert!(shut.text().contains("Closed"), "{scope} {path}");
        }
        let api = api(&app, "/api/v1/paths/resolve?path=/").await;
        assert_eq!(api.status, StatusCode::NOT_FOUND, "{scope}");
        assert_eq!(status(&mut root, "/").await, StatusCode::OK, "{scope}");
    }
    // A page behind a password leads back to `/`.
    password(ctx, "open sesame").await;
    close(ctx, members()).await;
    let shut = stranger.get("/").await;
    assert_eq!(shut.status, StatusCode::FORBIDDEN);
    assert!(shut.text().contains("/login/pass/warden/members?to=/"));
    let entered = enter(&mut stranger, "open sesame", "/").await;
    assert_eq!(entered.location(), Some("/"));
    let open = stranger.get("/").await;
    assert!(open.text().contains("The secret of Members letter"));
    let mut other = visitor(&app).await;
    assert_eq!(status(&mut other, "/").await, StatusCode::FORBIDDEN);
    // Unpublished, it is nothing a rule closes, and named to nobody.
    let unpublished = ctx.entities.edit(
        letter.id,
        ctx.entities
            .get_raw(letter.id)
            .await
            .expect("stored")
            .revision_id,
        corlith_entity::RevisionMeta::default(),
        |data| {
            data.status = false;
            Ok(())
        },
    );
    unpublished.await.expect("unpublished");
    let list = other.get("/").await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.text().contains("Open news") && !list.text().contains("Members letter"));
}

async fn choose_home(ctx: &AppContext, item: Option<uuid::Uuid>) {
    let mut site = ctx.site().await.expect("settings");
    site.home_page = item.map(|id| format!("item:{id}")).unwrap_or_default();
    ctx.save_site(site).await.expect("saved");
}

/// Who leaves the start page open means what it shows, be it a list or an item.
#[corlith_db::test]
async fn a_home_page_left_open_is_open(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let letter = at(&app, "Members letter", "/members/letter").await;
    at(&app, "Other letter", "/members/other").await;
    choose_home(ctx, Some(letter.id)).await;
    let mut stranger = visitor(&app).await;
    let list = "/api/v1/types/article/items";
    for (scope, except, is_open) in [
        (json!({}), json!([{ "path": "/" }]), true),
        (
            json!({}),
            json!([{ "path": "/news" }, { "path": "/" }]),
            true,
        ),
        (
            json!({}),
            json!([{ "path": "/", "subtype": "article" }]),
            true,
        ),
        (
            json!({}),
            json!([{ "path": "/", "subtype": "page" }]),
            false,
        ),
        (json!({}), json!([{ "path": "/news" }]), false),
        (
            json!({ "subtype": "article" }),
            json!([{ "path": "/" }]),
            true,
        ),
        (
            json!({ "subtype": "article" }),
            json!([{ "path": "/news" }]),
            false,
        ),
    ] {
        let mut rules = teaser(&scope);
        rules[0]["except"] = except;
        close(ctx, rules.clone()).await;
        let shown = stranger.get("/").await;
        let text = shown.text();
        if is_open {
            assert_eq!(shown.status, StatusCode::OK, "{rules}");
            assert!(text.contains("The secret of Members letter"), "{rules}");
            // Its own address leads there.
            let own = stranger.get("/members/letter").await;
            assert_eq!(own.location(), Some("/"), "{rules}");
        } else {
            assert_eq!(shown.status, StatusCode::FORBIDDEN, "{rules}");
            assert!(!text.contains("The secret of"), "{rules}");
        }
        let other = status(&mut stranger, "/members/other").await;
        assert_eq!(other, StatusCode::FORBIDDEN, "{rules}");
        // Lists say the same. (While the whole site is closed the web API answers nobody.)
        if scope != json!({}) {
            let listed = api(&app, list).await.text();
            assert_eq!(listed.contains("Members letter"), is_open, "{rules}");
            assert!(!listed.contains("Other letter"), "{rules}");
        }
    }
    // Another item is the home page: this one is closed again.
    let mut rules = teaser(&json!({ "subtype": "article" }));
    rules[0]["except"] = json!([{ "path": "/" }]);
    close(ctx, rules).await;
    choose_home(ctx, None).await;
    assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
    let own = status(&mut stranger, "/members/letter").await;
    assert_eq!(own, StatusCode::FORBIDDEN);
    for path in ["/", list] {
        assert!(
            !stranger.get(path).await.text().contains("Members letter"),
            "{path}"
        );
    }
}

/// A home page that is hidden tells of itself neither at `/`, nor by a redirect there.
#[corlith_db::test]
async fn a_hidden_home_page_shows_the_list(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    warden(ctx, "another").await;
    let item = at(&app, "Secret plans", "/secret/earlier").await;
    at(&app, "Open news", "/news/open").await;
    let alias = ctx.paths.store().alias_at("und", "/secret/earlier").await;
    let alias = alias.expect("reads").expect("an alias");
    let operator = Actor::testing_operator();
    corlith_kernel::paths::set_alias(ctx, &operator, alias.id, "/secret/letters")
        .await
        .expect("moved");
    for (from, to) in [("/promo", "/secret/letters"), ("/start", "/")] {
        corlith_kernel::paths::save_redirect(ctx, &operator, None, from, to, 301)
            .await
            .expect("a redirect");
    }
    let mut stranger = visitor(&app).await;
    let nowhere = uuid::Uuid::now_v7();
    let item_teased = teaser(&json!({ "subtype": "article", "item": item.id }));
    for scope in [
        json!({ "item": item.id }),
        json!({ "path": "/secret" }),
        json!({ "subtype": "article", "path": "/secret" }),
    ] {
        for first in [json!([]), item_teased.clone()] {
            set(ctx, "another", json!({ "do": "gate", "rules": first })).await;
            close(ctx, hidden(&scope)).await;
            let what = format!("{first} {scope}");
            choose_home(ctx, None).await;
            let without = stranger.get("/").await;
            assert_eq!(without.status, StatusCode::OK);
            choose_home(ctx, Some(item.id)).await;
            let shown = stranger.get("/").await;
            assert!(shown.text().contains("Open news"), "{what}");
            assert_eq!(told(&shown, "/?"), told(&without, "/?"), "{what}");
            assert_eq!(
                stranger.get("/start").await.location(),
                Some("/"),
                "{what}: a redirect to the start page goes on"
            );
            for (closed, unknown) in [
                ("/secret/letters".to_owned(), "/secret/unheard".to_owned()),
                ("/secret/earlier".to_owned(), "/secret/unheard".to_owned()),
                ("/promo".to_owned(), "/nopes".to_owned()),
                (
                    format!("/content/{}", item.id),
                    format!("/content/{nowhere}"),
                ),
            ] {
                let (a, b) = (stranger.get(&closed).await, stranger.get(&unknown).await);
                assert_eq!(told(&a, &closed), told(&b, &unknown), "{closed} {what}");
                assert_eq!(a.status, StatusCode::NOT_FOUND, "{closed} {what}");
            }
            let resolved = api(&app, "/api/v1/paths/resolve?path=/").await;
            assert_eq!(resolved.status, StatusCode::NOT_FOUND, "{what}");
            // Who has the link of the one rule sees it, if there is no other.
            if first == json!([]) {
                let mut guest = visitor(&app).await;
                guest.get(&private_link(ctx).await).await;
                let home = guest.get("/").await;
                assert!(home.text().contains("The secret of Secret plans"), "{what}");
            }
        }
    }
    // The whole site: its answer, whichever comes first, and no title.
    let own = json!({ "item": item.id });
    for (first, second, expected) in [
        (whole(), hidden(&own), StatusCode::FORBIDDEN),
        (hidden(&own), whole(), StatusCode::FORBIDDEN),
        (json!([]), hidden(&json!({})), StatusCode::NOT_FOUND),
    ] {
        set(ctx, "another", json!({ "do": "gate", "rules": first })).await;
        close(ctx, second).await;
        let shown = stranger.get("/").await;
        assert_eq!(shown.status, expected, "{first}");
        assert!(!shown.text().contains("Secret plans"), "{first}");
    }
}

/// A rule that sends everybody to the page that is the home page sends them there once.
#[corlith_db::test]
async fn a_home_page_that_closed_pages_lead_to_is_open(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let join = at(&app, "Join us", "/join").await;
    at(&app, "Inside", "/inside").await;
    let mut site = ctx.site().await.expect("settings");
    site.home_page = format!("item:{}", join.id);
    ctx.save_site(site).await.expect("saved");
    let mut stranger = visitor(&app).await;
    for page in ["/join", "/"] {
        let rules =
            json!([{ "name": "a", "scope": {}, "answer": { "show": "page", "path": page } }]);
        close(ctx, rules).await;
        let sent = stranger.get("/inside").await;
        assert_eq!(
            (sent.status, sent.location()),
            (StatusCode::FOUND, Some(page))
        );
        let own = stranger.get("/join").await;
        assert_eq!((own.status, own.location()), (StatusCode::FOUND, Some("/")));
        let home = stranger.get("/").await;
        assert_eq!(home.status, StatusCode::OK, "{page}");
        assert!(home.text().contains("The secret of Join us"), "{page}");
    }
    // Before it opens, the whole site says so, and the home page with it.
    close(ctx, whole()).await;
    let soon = stranger.get("/").await;
    assert_eq!(soon.status, StatusCode::FORBIDDEN);
    assert!(soon.text().contains("Opening soon") && !soon.text().contains("The secret of"));
}

/// A listing is closed with its page, wherever it is shown: as the home page, in the sitemap and in
/// the breadcrumbs of what it lists.
#[corlith_db::test]
async fn a_closed_listing_is_closed_as_the_home_page_and_named_nowhere(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let news = at(&app, "Open news", "/open-news").await;
    let listing = json!({
        "name": "inside", "label": "Inside", "entity_type": "content", "subtypes": ["article"],
        "page_size": 10, "sort": [{ "by": "title" }],
        "show": { "style": "fields", "layout": "list", "fields": ["body"] },
        "page": { "path": "/inside", "title": "Only for members", "breadcrumbs": true },
    });
    let listing = serde_json::from_value(listing).expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("saved");
    let mut stranger = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let named = async |client: &mut TestClient| {
        let sitemap = client.get("/sitemap/1.xml").await.text();
        let item = client.get("/open-news").await;
        assert_eq!(item.status, StatusCode::OK, "{}", news.id);
        (
            sitemap.contains("/inside<"),
            item.text().contains("Only for members"),
        )
    };
    assert_eq!(named(&mut stranger).await, (true, true));

    for at_home in [false, true] {
        let mut settings = ctx.site().await.expect("settings");
        settings.home_page = if at_home { "listing:inside" } else { "" }.to_owned();
        ctx.save_site(settings).await.expect("saved");
        for path in ["/inside", "/listing/inside"] {
            for (rules, expected) in [
                (teaser(&json!({ "path": path })), StatusCode::FORBIDDEN),
                (hidden(&json!({ "path": path })), StatusCode::NOT_FOUND),
            ] {
                close(ctx, json!([])).await;
                assert_eq!(status(&mut stranger, "/").await, StatusCode::OK);
                close(ctx, rules).await;
                let case = format!("{path} {at_home} {expected}");
                let home = stranger.get("/").await;
                let shown = if at_home { expected } else { StatusCode::OK };
                assert_eq!(home.status, shown, "{case}");
                assert!(!home.text().contains("Only for members"), "{case}");
                assert_eq!(status(&mut stranger, "/inside").await, expected, "{case}");
                assert_eq!(named(&mut stranger).await, (false, false), "{case}");
                assert_eq!(status(&mut root, "/").await, StatusCode::OK, "{case}");
            }
        }
    }
}

/// What the site answers beside its routes is no item's address either.
#[corlith_db::test]
async fn what_the_site_serves_is_reserved(db: Db) {
    let (app, _) = site(db).await;
    let reserved = app.context().paths.reserved();
    for path in [
        "/design-styles",
        "/theme-tokens",
        "/account",
        "/sign-in-link",
    ] {
        assert!(reserved.is_reserved(path), "{path}");
    }
    assert!(!reserved.is_reserved("/designs"));
}
