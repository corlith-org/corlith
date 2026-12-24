//! Maintenance mode (ARCHITECTURE "Maintenance and deploys"): who is turned away and with what,
//! what goes on working, how a second instance follows, and the gate's checks of the switch.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_core::Error;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::operations::{maintenance_off, maintenance_on};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::maintenance::{MAX_RETRY_AFTER, SITE_MAINTENANCE};
use corlith_kernel::{App, AppContext};
use serde_json::json;

use common::{admin, app_with, article, login, role, user, visitor};

async fn site(db: corlith_db::Db) -> App {
    app_with(db, |builder| {
        builder.settings(|settings| settings.api.enabled = true)
    })
    .await
}

fn header(response: &TestResponse, name: &str) -> String {
    response
        .headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn assert_turned_away(response: &TestResponse, what: &str) {
    assert_eq!(
        response.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{what}: {}",
        response.text()
    );
    assert_eq!(header(response, "retry-after"), "120", "{what}");
    assert_eq!(header(response, "cache-control"), "no-store", "{what}");
}

async fn on(ctx: &AppContext) {
    maintenance_on(ctx, &Actor::testing_operator(), 120)
        .await
        .expect("turned on");
}

#[corlith_db::test]
async fn visitors_are_turned_away_and_administrators_are_not(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "writer", &["writer"]).await;
    let item = article(ctx, "Garden tools", true, Some(&root)).await;
    let address = format!("/content/{}", item.id);
    let mut administrator = login(&app, "root").await;
    let mut writer = login(&app, "writer").await;
    let mut anyone = visitor(&app).await;
    assert_eq!(anyone.get(&address).await.status, StatusCode::OK);

    on(ctx).await;

    // A visitor, whatever they ask for: the page shown before from the cache too.
    for path in ["/", &address, "/admin", "/forgot-password", "/nothing-here"] {
        let page = anyone.get(path).await;
        assert_turned_away(&page, path);
        let text = page.text();
        assert!(text.contains("back soon"), "{path}: {text}");
        assert!(text.contains("about 2 minutes"), "{path}: {text}");
        assert!(text.contains("href=\"/login\""), "{path}: {text}");
        assert!(!text.contains("Garden tools"), "{path}");
        assert!(header(&page, "content-security-policy").contains("default-src 'none'"));
    }
    // A visit of the frontend gets the error in its own form.
    assert_turned_away(&anyone.inertia_get("/").await, "a visit");
    // An account without the permission is turned away like anyone.
    assert_turned_away(&writer.get("/admin").await, "a writer");
    // Whoever may use the site goes on with all of it, forms included.
    for path in ["/", &address, "/admin"] {
        let page = administrator.get(path).await;
        assert_eq!(page.status, StatusCode::OK, "{path}: {}", page.text());
    }
    // Signing in and out goes on.
    assert_eq!(anyone.get("/login").await.status, StatusCode::OK);
    let link = anyone.get("/sign-in-link").await;
    assert_ne!(link.status, StatusCode::SERVICE_UNAVAILABLE);
    let mut late = login(&app, "root").await;
    assert_eq!(late.get("/admin").await.status, StatusCode::OK);
    // So do the health check and the interface's own files.
    assert_eq!(anyone.get("/healthz").await.status, StatusCode::OK);

    maintenance_off(ctx, &Actor::testing_operator())
        .await
        .expect("turned off");
    assert_eq!(anyone.get(&address).await.status, StatusCode::OK);
    assert_eq!(writer.get("/admin").await.status, StatusCode::OK);
}

fn api(token: Option<&str>) -> Request<Body> {
    let mut request = Request::builder().method(Method::GET).uri("/api/v1/me");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    request.body(Body::empty()).expect("request")
}

/// The web API is there for a session that may use the site, and for no token.
#[corlith_db::test]
async fn the_web_api_answers_no_token(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let token = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner: root.id,
            name: "a program".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let mut session = login(&app, "root").await;
    role(ctx, "plain", &["site.status"]).await;
    user(ctx, "plain", &["plain"]).await;
    let mut other = login(&app, "plain").await;
    assert_eq!(other.send(api(None)).await.status, StatusCode::OK);
    let mut program = TestClient::new(app.router());
    let before = program.send_without_xsrf(api(Some(&token))).await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.text());

    on(ctx).await;
    for (who, token) in [("a token", Some(token.as_str())), ("no one", None)] {
        let refused = program.send_without_xsrf(api(token)).await;
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "{who}");
        assert_eq!(header(&refused, "retry-after"), "120", "{who}");
        assert_eq!(refused.json()["error"]["code"], "maintenance", "{who}");
    }
    let refused = other.send(api(None)).await;
    assert_eq!(
        refused.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a session without the permission"
    );
    let answered = session.send(api(None)).await;
    assert_eq!(answered.status, StatusCode::OK, "{}", answered.text());
}

/// The page is in the request's language, and signing in from it stays in it.
#[corlith_db::test]
async fn the_page_speaks_the_visitors_language(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut settings = ctx.languages.settings().await.expect("settings");
    settings.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: Some("fr".into()),
        domain: None,
    });
    settings.resolution.url_prefix = true;
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
    on(ctx).await;
    let mut anyone = TestClient::new(app.router());
    let page = anyone.get("/fr").await;
    assert_turned_away(&page, "French");
    let text = page.text();
    assert!(text.contains("lang=\"fr\""), "{text}");
    assert!(text.contains("bientôt"), "{text}");
    assert!(text.contains("href=\"/fr/login\""), "{text}");
}

/// Another process goes by its own reading of the state, at once when it asks every time and
/// within the interval otherwise.
#[corlith_db::test]
async fn another_instance_follows(db: corlith_db::Db) {
    let one = site(db.clone()).await;
    let two = app_with(db, |builder| {
        builder.settings(|settings| settings.cache.sync_interval_ms = 60_000)
    })
    .await;
    let mut on_two = TestClient::new(two.router());
    assert_eq!(on_two.get("/").await.status, StatusCode::OK);
    on(one.context()).await;
    // Whatever the cache's own interval, a second is the longest it takes.
    tokio::time::sleep(corlith_kernel::maintenance::MAX_INTERVAL).await;
    assert_turned_away(&on_two.get("/").await, "the other instance");
}

/// Exploit (sixty-eighth review BI3): an entry this version cannot read — written by a newer one
/// during its deploy, or damaged — was taken for no maintenance at all. It turns visitors away;
/// the health check, signing in and an administrator go on, and turning it off removes it.
#[corlith_db::test]
async fn bi3_an_entry_that_cannot_be_read_is_on_and_can_be_turned_off(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let entries = ctx.kv.namespace(common::name("kernel"));
    entries
        .set("maintenance", &json!({ "mode": "read_only" }))
        .await
        .expect("a newer version's");
    let mut anyone = TestClient::new(app.router());
    let page = anyone.get("/").await;
    assert_eq!(page.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header(&page, "retry-after"), "300");
    for path in ["/healthz", "/login"] {
        assert_eq!(anyone.get(path).await.status, StatusCode::OK, "{path}");
    }
    let mut administrator = login(&app, "root").await;
    let page = administrator.get("/admin").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());

    // It can be made a person's own, whose time is then known, and turned off.
    let state = maintenance_on(ctx, &Actor::testing_operator(), 60)
        .await
        .expect("on");
    assert!(state.since.is_some());
    entries
        .set("maintenance", &json!("all day"))
        .await
        .expect("damaged");
    maintenance_off(ctx, &Actor::testing_operator())
        .await
        .expect("off")
        .expect("it was on");
    assert_eq!(entries.get("maintenance").await.expect("read"), None);
    assert_eq!(anyone.get("/").await.status, StatusCode::OK);
}

async fn records(ctx: &AppContext) -> Vec<serde_json::Value> {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("maintenance.set".to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .map(|entry| entry.summary)
    .collect()
}

async fn actor(ctx: &AppContext, username: &str, stepped_up: bool) -> Actor {
    let account = ctx
        .users
        .find_by_username(username)
        .await
        .expect("read")
        .expect("there");
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, stepped_up).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    )
}

/// The switch asks for the permission and the step-up, both ways; what is refused changes
/// nothing and what is done is recorded once.
#[corlith_db::test]
async fn the_switch_is_gated_and_audited(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    role(ctx, "operator", &[SITE_MAINTENANCE]).await;
    role(ctx, "other", &["site.status"]).await;
    user(ctx, "holder", &["operator"]).await;
    user(ctx, "other", &["other"]).await;
    let holder = actor(ctx, "holder", true).await;
    let other = actor(ctx, "other", true).await;
    let not_confirmed = actor(ctx, "holder", false).await;

    let refused = maintenance_on(ctx, &other, 120).await.expect_err("refused");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused}");
    maintenance_on(ctx, &not_confirmed, 120)
        .await
        .expect_err("no step-up");
    for seconds in [0, MAX_RETRY_AFTER + 1] {
        let refused = maintenance_on(ctx, &holder, seconds)
            .await
            .expect_err("refused");
        assert!(matches!(refused, Error::Validation(_)), "{refused}");
    }
    assert_eq!(ctx.maintenance.now().await, None);
    assert!(records(ctx).await.is_empty());

    let first = maintenance_on(ctx, &holder, 120).await.expect("on");
    let again = maintenance_on(ctx, &holder, 120).await.expect("on");
    assert_eq!(first, again);
    let longer = maintenance_on(ctx, &holder, 600).await.expect("on");
    assert_eq!((&longer.since, longer.retry_after), (&first.since, 600));

    let refused = maintenance_off(ctx, &other).await.expect_err("refused");
    assert!(matches!(refused, Error::AccessDenied(_)), "{refused}");
    maintenance_off(ctx, &not_confirmed)
        .await
        .expect_err("no step-up");
    assert_eq!(ctx.maintenance.now().await, Some(longer.clone()));
    assert_eq!(
        maintenance_off(ctx, &holder).await.expect("off"),
        Some(longer)
    );
    assert_eq!(maintenance_off(ctx, &holder).await.expect("off"), None);

    let recorded = records(ctx).await;
    assert_eq!(recorded.len(), 3, "{recorded:?}");
    assert_eq!(recorded[0], json!({ "on": false }));
    assert_eq!(recorded[1]["retry_after"], 600);
    assert_eq!(recorded[2]["retry_after"], 120);
}

/// Turning maintenance on and off loses no page that was cached: a deploy warms the caches
/// before it ends.
#[corlith_db::test]
async fn cached_pages_outlive_the_switch(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    article(ctx, "Garden tools", true, None).await;
    let warmed = corlith_kernel::deploy::warm(ctx).await;
    assert_eq!((warmed.pages, warmed.problems.len()), (2, 0), "{warmed:?}");
    let entries = |usage: Vec<corlith_cache::BinUsage>| {
        usage
            .into_iter()
            .filter(|bin| bin.bin == "pages")
            .map(|bin| (bin.tier.as_str(), bin.entries))
            .collect::<Vec<_>>()
    };
    let before = entries(ctx.cache.usage().await.expect("usage"));
    assert!(
        before.iter().any(|(_, entries)| *entries >= 2),
        "{before:?}"
    );
    on(ctx).await;
    maintenance_off(ctx, &Actor::testing_operator())
        .await
        .expect("off");
    // A visitor's request finds the warmed page: it adds none.
    let page = TestClient::new(app.router()).get("/").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text().contains("Garden tools"));
    assert_eq!(entries(ctx.cache.usage().await.expect("usage")), before);
}

/// A home page the site chose, an item or a listing, is warmed like the list and gives way to
/// the maintenance page like it.
#[corlith_db::test]
async fn a_chosen_home_page_is_warmed_and_turned_off(db: corlith_db::Db) {
    let app = site(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let item = article(ctx, "Garden tools", true, Some(&root)).await;
    article(ctx, "Another page", true, Some(&root)).await;
    let listing = serde_json::from_value(json!({
        "name": "garden",
        "label": "The garden",
        "entity_type": "content",
        "subtypes": ["article"],
        "page": { "path": "/garden", "title": "The garden" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    for (home, pages, shown) in [
        // `/` and the other item: the chosen one has no other address.
        (format!("item:{}", item.id), 2, "Garden tools"),
        // The two items: a listing is rendered for its first visitor.
        ("listing:garden".to_owned(), 2, "The garden"),
    ] {
        ctx.save_site(corlith_kernel::SiteConfig {
            home_page: home.clone(),
            ..ctx.site().await.expect("site")
        })
        .await
        .expect("chosen");
        let warmed = corlith_kernel::deploy::warm(ctx).await;
        assert_eq!(
            (warmed.pages, warmed.problems.as_slice()),
            (pages, &[][..]),
            "{home}"
        );
        let mut anyone = visitor(&app).await;
        let page = anyone.get("/").await;
        assert_eq!(page.status, StatusCode::OK, "{home}");
        assert!(page.text().contains(shown), "{home}: {}", page.text());
        on(ctx).await;
        assert_turned_away(&anyone.get("/").await, &home);
        maintenance_off(ctx, &Actor::testing_operator())
            .await
            .expect("turned off");
    }
}
