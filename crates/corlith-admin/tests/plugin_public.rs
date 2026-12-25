//! What plugins show to visitors, proven with a real guest (`examples/plugins/fairs`): pages in
//! the site's theme at addresses of the site, a form that a visitor without cookies or scripts
//! fills in and gets an answer to, pieces, metadata, calendars, feeds, webhooks, and the page
//! cache that stays on. And what they may not: every hostile reply is refused.

mod common;
mod common_picture;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_cache::ManualClock;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, KvNamespace, NewEntity, RevisionMeta, Subtype};
use corlith_http::HttpError;
use corlith_http::testing::{self, TestClient, TestResponse, assert_inertia_component, form_body};
use corlith_kernel::governance::{Actor, plugins};
use corlith_kernel::host::kv_namespace;
use corlith_kernel::media::NewUpload;
use corlith_kernel::plugin_public::{FILES_PER_MINUTE, VIEWS_PER_MINUTE};
use corlith_kernel::{App, AppBuilder, AppContext, Module, Routes};
use corlith_media::Visibility;
use corlith_plugin::Package;
use corlith_plugin::manifest::Manifest;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

const BOOK: &str = "/plugins/fairs/book";

struct Site {
    app: App,
    clock: Arc<ManualClock>,
}

impl Site {
    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    fn visitor(&self) -> TestClient {
        TestClient::new(self.app.router())
    }

    fn wait(&self, seconds: u64) {
        self.clock.advance(Duration::from_secs(seconds));
    }
}

async fn enable(ctx: &AppContext, guest: &str) {
    let manifest = std::fs::read(format!(
        "{}/../../examples/plugins/{guest}/plugin.toml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("the example's manifest");
    enable_as(ctx, guest, manifest, guest).await;
}

/// Install and enable the component of `guest` as the plugin `id` of `manifest`.
async fn enable_as(ctx: &AppContext, id: &str, manifest: Vec<u8>, guest: &str) {
    let granted = Manifest::parse(&manifest).expect("a manifest").capabilities;
    let wasm = corlith_plugin::testing::example_guest(guest).unwrap_or_else(|e| panic!("{e}"));
    let package = Package::new(manifest, wasm)
        .expect("valid package")
        .to_archive()
        .expect("archive");
    let (operator, id) = (Actor::testing_operator(), name(id));
    plugins::install(ctx, &operator, &package)
        .await
        .expect("installed");
    let consent = ctx
        .plugins
        .review(&id)
        .await
        .expect("review")
        .consent_sha256;
    plugins::enable(
        ctx,
        &operator,
        None,
        &id,
        granted.into_iter().collect(),
        &consent,
        &[],
    )
    .await
    .expect("enabled");
}

/// A site with the `events` plugin running, and a clock the test moves.
async fn site(db: Db) -> Site {
    site_with(db, |builder| builder).await
}

async fn site_with(db: Db, more: impl FnOnce(AppBuilder) -> AppBuilder) -> Site {
    let clock = ManualClock::new(chrono::Utc::now());
    let given = Arc::clone(&clock);
    let app = app_with(db, move |builder| {
        more(builder).clock(given).settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.cache.page_http_max_age_secs = 60;
        })
    })
    .await;
    admin(app.context()).await;
    enable(app.context(), "fairs").await;
    Site { app, clock }
}

/// The first node of `kind` below `value`.
fn find<'a>(value: &'a Value, kind: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) if map.get("type").and_then(Value::as_str) == Some(kind) => Some(value),
        Value::Object(map) => map.values().find_map(|value| find(value, kind)),
        Value::Array(items) => items.iter().find_map(|value| find(value, kind)),
        _ => None,
    }
}

fn form(document: &Value) -> &Value {
    find(document, "form").expect("a form")
}

fn ticket(document: &Value) -> String {
    form(document)["ticket"]
        .as_str()
        .expect("a ticket")
        .to_owned()
}

/// A form as a browser sends it from a page of this site: no script, no token.
fn sent_by_browser(path: &str, fields: &[(&str, &str)]) -> Request<Body> {
    testing::request(Method::POST, path)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("origin", "http://localhost:8080")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form_body(fields)))
        .expect("a request")
}

fn cookies(response: &TestResponse) -> usize {
    response.header_all("set-cookie").len()
}

/// The page of the spring fair and the ticket of its form.
async fn fair(client: &mut TestClient) -> (Value, String) {
    let response = client.get("/events/spring-fair").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let page = assert_inertia_component(&response, "Site/Plugin");
    let document = page.props["document"].clone();
    let ticket = ticket(&document);
    (document, ticket)
}

const ADA: [(&str, &str); 4] = [
    ("name", "Ada"),
    ("email", "ada@example.org"),
    ("seats", "2"),
    ("lunch", "no"),
];

fn with<'a>(ticket: &'a str, fields: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut all = vec![("_ticket", ticket), ("contact-website", "")];
    all.extend_from_slice(fields);
    all
}

/// What the plugin itself last got from a form.
async fn last(ctx: &AppContext) -> Option<String> {
    last_of(ctx, "fairs").await
}

async fn last_of(ctx: &AppContext, plugin: &str) -> Option<String> {
    let held = ctx
        .kv
        .namespace(kv_namespace(&name(plugin)).expect("a name"));
    let value: Option<Value> = held.get("last").await.expect("reads");
    value.map(|value| value.as_str().expect("text").to_owned())
}

#[corlith_db::test]
async fn a_visitor_without_cookies_books_and_gets_a_clear_answer(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let response = visitor.get("/events").await;
    let page = assert_inertia_component(&response, "Site/Plugin");
    assert_eq!(page.props["document"]["title"], "Events");
    // In the site's theme, with links at the site's addresses.
    assert!(page.props["theme"].is_object());
    assert_eq!(
        page.props["layout"]["canonical_url"],
        "http://localhost:8080/events"
    );
    let link = find(&page.props["document"], "link").expect("a link");
    assert_eq!(link["href"], "/events/spring-fair");
    assert_eq!(cookies(&response), 0);

    let (document, sealed) = fair(&mut visitor).await;
    assert_eq!(form(&document)["action"], BOOK);
    let rich = find(&document, "rich_text").expect("text");
    assert!(rich["html"]["safe_html"].is_string(), "{rich}");
    site.wait(5);
    let mut fields = with(&sealed, &ADA);
    // Hidden values are the site's own word: what the browser says of them is not read.
    fields.push(("event", "somebody-elses"));
    fields.push(("extra", "unknown"));
    let answer = visitor
        .send_without_xsrf(sent_by_browser(BOOK, &fields))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let page = assert_inertia_component(&answer, "Site/Plugin");
    let notice = find(&page.props["document"], "notice").expect("a notice");
    assert_eq!(notice["text"], "Thank you, Ada: 2 seats.");
    assert_eq!(cookies(&answer), 0, "nothing to remember");
    assert_eq!(
        last(site.ctx()).await.as_deref(),
        Some("event=spring-fair&name=Ada&email=ada@example.org&seats=2&lunch=no")
    );
}

/// The plugin is told which drawing of a form was sent: one name for one drawing, however often it
/// is sent, and never one of the browser's choice.
#[corlith_db::test]
async fn attack_a_form_sent_twice_is_the_same_drawing_whatever_the_browser_says(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let book = async |visitor: &mut TestClient, sealed: &str| {
        let mut request = sent_by_browser(BOOK, &with(sealed, &ADA));
        let chosen = "chosen".parse().expect("a header");
        request.headers_mut().insert("corlith-drawn", chosen);
        let answer = visitor.send_without_xsrf(request).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
        let kv = site
            .app
            .context()
            .kv
            .namespace(kv_namespace(&name("fairs")).expect("a name"));
        let drawn: Option<Value> = kv.get("drawn").await.expect("reads");
        drawn
            .and_then(|drawn| drawn.as_str().map(str::to_owned))
            .expect("told")
    };
    let (_, one) = fair(&mut visitor).await;
    let (_, two) = fair(&mut visitor).await;
    site.wait(5);
    let first = book(&mut visitor, &one).await;
    assert_eq!(first.len(), 32, "{first}");
    assert_eq!(book(&mut visitor, &one).await, first, "a double click");
    assert_ne!(book(&mut visitor, &two).await, first, "another page");
}

#[corlith_db::test]
async fn wrong_answers_come_back_with_what_was_filled_in(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let (_, sealed) = fair(&mut visitor).await;
    site.wait(5);
    // Lunch asks for the diet, which the page may not have asked for without scripts.
    let fields = with(
        &sealed,
        &[
            ("name", "Ada"),
            ("email", "ada@example.org"),
            ("seats", "9"),
            ("lunch", "yes"),
        ],
    );
    let mut request = sent_by_browser(BOOK, &fields);
    request.headers_mut().insert(
        "referer",
        "http://localhost:8080/events/spring-fair"
            .parse()
            .expect("a header"),
    );
    let refused = visitor.send_without_xsrf(request).await;
    assert_eq!(refused.status, StatusCode::SEE_OTHER);
    assert_eq!(refused.location(), Some("/events/spring-fair"));
    let back = visitor.get("/events/spring-fair").await;
    let page = assert_inertia_component(&back, "Site/Plugin");
    assert!(
        page.props["errors"]["seats"].is_string(),
        "{}",
        page.props["errors"]
    );
    assert!(
        page.props["errors"]["diet"].is_string(),
        "{}",
        page.props["errors"]
    );
    assert_eq!(page.props["old"]["name"], "Ada");
    assert_eq!(
        page.props["old"]["_form"],
        form(&page.props["document"])["key"]
    );
    assert_eq!(last(site.ctx()).await, None, "the plugin never saw it");

    // What the plugin finds wrong itself is shown the same way.
    let sealed = ticket(&page.props["document"]);
    site.wait(5);
    let mut fields = with(&sealed, &ADA);
    fields[3] = ("email", "eve@blocked.example");
    let refused = visitor
        .send_without_xsrf(sent_by_browser(BOOK, &fields))
        .await;
    assert_eq!(refused.status, StatusCode::SEE_OTHER);
    let page = assert_inertia_component(&visitor.get("/events/spring-fair").await, "Site/Plugin");
    assert_eq!(
        page.props["errors"]["form"],
        "We cannot write to this address."
    );
}

/// Every way around the ticket is refused, and nothing of it reaches the plugin.
#[corlith_db::test]
async fn forged_forms_are_refused(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let (_, sealed) = fair(&mut visitor).await;
    site.wait(5);
    let good = with(&sealed, &ADA);

    // From another site, or from who knows where.
    for (header, value) in [
        ("origin", "https://evil.example"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-site", "none"),
    ] {
        let mut request = sent_by_browser(BOOK, &good);
        if header == "sec-fetch-site" {
            request.headers_mut().remove("origin");
        }
        request
            .headers_mut()
            .insert(header, value.parse().expect("a header"));
        let response = visitor.send_without_xsrf(request).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{header}: {value}");
    }
    let mut silent = sent_by_browser(BOOK, &good);
    silent.headers_mut().remove("origin");
    silent.headers_mut().remove("sec-fetch-site");
    let response = site.visitor().send_without_xsrf(silent).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN, "silent");

    // No ticket, a made-up one, or one of another action.
    let mut signed_in = login(&site.app, "root").await;
    let others = signed_in.get("/events/spring-fair").await;
    let others = ticket(&assert_inertia_component(&others, "Site/Plugin").props["document"]);
    site.wait(5);
    let other = if sealed.ends_with('x') { 'y' } else { 'x' };
    let tampered = format!("{}{other}", &sealed[..sealed.len() - 1]);
    for (what, path, ticket) in [
        ("none", BOOK, ""),
        ("made up", BOOK, "abc"),
        ("changed", BOOK, tampered.as_str()),
        (
            "of another address",
            "/plugins/fairs/cancel",
            sealed.as_str(),
        ),
    ] {
        let response = visitor
            .send_without_xsrf(sent_by_browser(path, &with(ticket, &ADA)))
            .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{what}");
        assert_inertia_component(&response, "Site/Plugin");
    }
    assert_eq!(last(site.ctx()).await, None);
    // A visitor's ticket is no use against somebody signed in, whose own is.
    for (ticket, status) in [
        (sealed.as_str(), StatusCode::FORBIDDEN),
        (others.as_str(), StatusCode::OK),
    ] {
        let response = signed_in
            .send_without_xsrf(sent_by_browser(BOOK, &with(ticket, &ADA)))
            .await;
        assert_eq!(response.status, status);
    }
    let before = last(site.ctx()).await;

    // A program that fills in everything.
    let mut trapped = good.clone();
    trapped[1].1 = "https://spam.example";
    let response = visitor
        .send_without_xsrf(sent_by_browser(BOOK, &trapped))
        .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(last(site.ctx()).await, before);

    // One that is faster than anyone, and a page left open for days.
    let (_, fresh) = fair(&mut visitor).await;
    let response = visitor
        .send_without_xsrf(sent_by_browser(BOOK, &with(&fresh, &ADA)))
        .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER, "too fast");
    site.wait(3 * 86_400);
    let response = visitor
        .send_without_xsrf(sent_by_browser(BOOK, &with(&fresh, &ADA)))
        .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER, "too late");
    assert_eq!(last(site.ctx()).await, before);
}

#[corlith_db::test]
async fn an_action_asks_first_and_a_checkout_is_left_for_with_a_page(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let page =
        assert_inertia_component(&visitor.get("/plugins/fairs/showcase").await, "Site/Plugin");
    let table = find(&page.props["document"], "table").expect("a table");
    let cancel = &table["actions"][0][0];
    assert_eq!(cancel["action"], "/plugins/fairs/cancel");
    let sealed = cancel["ticket"].as_str().expect("a ticket");
    let asked = visitor
        .send_without_xsrf(sent_by_browser(
            "/plugins/fairs/cancel",
            &[("_ticket", sealed)],
        ))
        .await;
    assert_eq!(asked.status, StatusCode::OK);
    let page = assert_inertia_component(&asked, "Site/Plugin");
    let question = find(&page.props["document"], "confirm").expect("a question");
    assert_eq!(question["text"], "Cancel the spring fair?");
    assert_eq!(last(site.ctx()).await, None, "not before the answer");
    let again = question["ticket"].as_str().expect("the ticket");
    let done = visitor
        .send_without_xsrf(sent_by_browser(
            "/plugins/fairs/cancel",
            &[("_ticket", again), ("_confirmed", "true")],
        ))
        .await;
    assert_eq!(done.status, StatusCode::OK);
    assert_eq!(last(site.ctx()).await.as_deref(), Some("cancelled"));

    // Rows chosen together: at least one, and only those that were there.
    let table =
        assert_inertia_component(&visitor.get("/plugins/fairs/showcase").await, "Site/Plugin");
    let table = find(&table.props["document"], "table")
        .expect("a table")
        .clone();
    let bulk = table["bulk"]["actions"][0]["ticket"]
        .as_str()
        .expect("a ticket");
    for (ids, status) in [
        (vec![], StatusCode::UNPROCESSABLE_ENTITY),
        (vec![("ids", "7")], StatusCode::UNPROCESSABLE_ENTITY),
        (vec![("ids", "1"), ("ids", "3")], StatusCode::OK),
    ] {
        let mut fields = vec![("_ticket", bulk)];
        fields.extend(ids);
        let response = visitor
            .send_without_xsrf(sent_by_browser("/plugins/fairs/cancel", &fields))
            .await;
        assert_eq!(response.status, status, "{fields:?}");
    }
}

/// The addresses are the site's to give: an administrator moves or removes them, old ones stop
/// answering, and no item takes one.
#[corlith_db::test]
async fn an_administrator_moves_the_pages(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    assert_redirect(&visitor.get("/plugins/fairs/").await, 302, "/events");
    assert_redirect(
        &visitor.get("/plugins/fairs/event/night-walk?x=1").await,
        302,
        "/events/night-walk?x=1",
    );

    let mut root = login(&site.app, "root").await;
    let page = page(&mut root, "/admin/paths/plugins", "Admin/Paths/Plugins").await;
    let pages = &page.props["plugins"][0]["pages"];
    assert_eq!(pages[0]["address"], "/events");
    assert_eq!(pages[0]["in_use"], true);
    let save = async |root: &mut TestClient, addresses: Value| {
        let body = json!({ "addresses": addresses });
        send(
            root,
            Method::PUT,
            "/admin/paths/plugins/fairs",
            body,
            "/admin/paths/plugins",
        )
        .await
    };
    for wrong in [
        "fairs",
        "/login",
        "/admin",
        "/fairs/{other}",
        "/{slug}",
        "/a b/{slug}",
    ] {
        let response = save(&mut root, json!({ "event/{slug}": wrong })).await;
        let errors = errors_after(&mut root, &response, "/admin/paths/plugins").await;
        assert!(
            errors["addresses.event/{slug}"].is_string(),
            "{wrong}: {errors}"
        );
    }
    let response = save(
        &mut root,
        json!({ "": "", "event/{slug}": "/fairs/{slug}" }),
    )
    .await;
    assert_redirect(&response, 303, "/admin/paths/plugins");
    assert_eq!(visitor.get("/events").await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        visitor.get("/events/night-walk").await.status,
        StatusCode::NOT_FOUND
    );
    let moved = visitor.get("/fairs/night-walk").await;
    let moved = assert_inertia_component(&moved, "Site/Plugin");
    assert_eq!(moved.props["document"]["title"], "Night walk");
    let own = visitor.get("/plugins/fairs/").await;
    let own = assert_inertia_component(&own, "Site/Plugin");
    let link = find(&own.props["document"], "link").expect("a link");
    assert_eq!(link["href"], "/fairs/spring-fair");

    // Someone without the permission sees and changes nothing.
    role(site.ctx(), "editor", &["admin.access"]).await;
    user(site.ctx(), "eddie", &["editor"]).await;
    let mut eddie = login(&site.app, "eddie").await;
    let response = save(&mut eddie, json!({ "": "/mine" })).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(visitor.get("/mine").await.status, StatusCode::NOT_FOUND);
}

#[corlith_db::test]
async fn hostile_replies_are_refused(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    for how in [
        "script",
        "elsewhere",
        "logout",
        "other-plugin",
        "node",
        "ticket",
        "confirm",
        "redirect",
    ] {
        let response = visitor.get(&format!("/plugins/fairs/bad/{how}")).await;
        assert!(
            response.status.is_server_error(),
            "{how}: {}",
            response.status
        );
        let page = assert_inertia_component(&response, "Error");
        assert!(page.props.get("document").is_none(), "{how}");
        assert!(!response.text().contains("evil.example"), "{how}");
    }
    // A form that asks for a secret is left out; the page stays.
    let response = visitor.get("/plugins/fairs/bad/secret").await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(!response.text().contains("Your password"));
    let shown = &assert_inertia_component(&response, "Site/Plugin").props["document"]["body"][0];
    assert_eq!(shown, &json!({ "type": "form", "withheld": true }));
    let html = visitor.get("/plugins/fairs/bad/html").await;
    assert!(
        html.status.is_server_error()
            || (html
                .header("content-type")
                .is_some_and(|kind| !kind.contains("html"))
                || html
                    .header("content-security-policy")
                    .is_some_and(|policy| policy.contains("sandbox"))),
        "{:?}",
        html.header("content-type")
    );
    let cookie = visitor.get("/plugins/fairs/bad/cookie").await;
    assert_eq!(cookies(&cookie), 0);
    // An administration route stays one.
    let bookings = visitor.get("/plugins/fairs/bookings").await;
    assert_ne!(bookings.status, StatusCode::OK);
}

#[corlith_db::test]
async fn calendars_and_feeds_are_written_by_the_host(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let calendar = visitor.get("/plugins/fairs/calendar").await;
    assert_eq!(
        calendar.header("content-type"),
        Some("text/calendar; charset=utf-8")
    );
    let text = calendar.text();
    assert!(text.starts_with("BEGIN:VCALENDAR\r\n"), "{text}");
    assert!(text.contains("DTSTART;VALUE=DATE:20270417"), "{text}");
    let feed = visitor.get("/plugins/fairs/feed").await;
    assert_eq!(
        feed.header("content-type"),
        Some("application/rss+xml; charset=utf-8")
    );
    assert!(
        feed.text()
            .contains("<link>http://localhost:8080/events/spring-fair</link>")
    );
    // The app cannot show one: the browser asks for it itself.
    let asked = visitor.inertia_get("/plugins/fairs/calendar").await;
    assert_eq!(asked.status, StatusCode::CONFLICT);
    assert_eq!(
        asked.header("x-inertia-location"),
        Some("/plugins/fairs/calendar")
    );
}

fn webhook(signature: &str, body: &str) -> Request<Body> {
    testing::request(Method::POST, "/plugins/fairs/paid")
        .header("content-type", "application/json")
        .header("x-pay-signature", signature)
        .body(Body::from(body.to_owned()))
        .expect("a request")
}

/// The front page's piece `at`, as an anonymous visitor sees it.
async fn piece(client: &mut TestClient, at: usize) -> (String, TestResponse) {
    let response = client.get("/").await;
    let page = assert_inertia_component(&response, "Site/Home");
    let zones = match page.props["layout"]["zones"].get("feature") {
        Some(zone) => zone.clone(),
        None => page.props["theme"]["pieces"]["feature"].clone(),
    };
    let text = zones[at]["document"]["body"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no piece in {}", page.props["layout"]))
        .to_owned();
    (text, response)
}

async fn place(site: &Site, pieces: &[(&str, Value)]) -> TestResponse {
    let mut root = login(&site.app, "root").await;
    let placements: Vec<Value> = pieces
        .iter()
        .map(|(piece, settings)| {
            json!({
                "id": piece, "zone": "feature", "title": "",
                "piece": { "kind": "plugin", "plugin": "fairs", "name": piece, "settings": settings },
            })
        })
        .collect();
    let body = json!({ "placements": placements });
    send(
        &mut root,
        Method::PUT,
        "/admin/placements",
        body,
        "/admin/placements",
    )
    .await
}

/// The page cache stays on with a plugin installed. A piece that may be kept is, until its plugin
/// writes something; one that may not is asked for anew every time.
#[corlith_db::test]
async fn pages_stay_cached_and_a_change_of_the_plugin_is_seen(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let anonymous = corlith_auth::Principal::anonymous(Vec::<String>::new());
    assert_eq!(ctx.pages.bypass_reason(&anonymous), None);
    assert_redirect(
        &place(&site, &[("next", json!({ "count": 1 }))]).await,
        303,
        "/admin/placements",
    );
    site.wait(1);

    let mut visitor = site.visitor();
    let (said, response) = piece(&mut visitor, 0).await;
    assert_eq!(said, "No news.");
    assert_eq!(cookies(&response), 0);
    piece(&mut visitor, 0).await;
    let before = ctx.pages.stats();
    piece(&mut visitor, 0).await;
    let after = ctx.pages.stats();
    assert!(after.hits > before.hits, "{before:?} {after:?}");
    assert_eq!(after.bypassed, before.bypassed);

    // A payment service calls: no cookie, no token, its signature in a header.
    let mut service = site.visitor();
    let wrong = service.send_without_xsrf(webhook("wrong", "x")).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        wrong.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    let right = service
        .send_without_xsrf(webhook("right", "One seat sold"))
        .await;
    assert_eq!(
        (right.status, right.text().as_str()),
        (StatusCode::OK, "ok")
    );
    assert_eq!(cookies(&right), 0);
    assert_eq!(piece(&mut visitor, 0).await.0, "One seat sold");

    place(&site, &[("next", json!({})), ("clock", json!({}))]).await;
    let (first, response) = piece(&mut visitor, 1).await;
    assert!(
        response
            .header("cache-control")
            .is_some_and(|value| value.contains("no-cache")),
        "{:?}",
        response.header("cache-control")
    );
    assert_ne!(piece(&mut visitor, 1).await.0, first);

    // A setting it does not have is refused.
    let refused = place(&site, &[("next", json!({ "count": "many" }))]).await;
    assert_eq!(refused.status, StatusCode::SEE_OTHER);
    assert_eq!(
        piece(&mut visitor, 1).await.0.split(' ').next(),
        Some("Asked")
    );
}

/// A form is drawn as was chosen where it was placed. A look that is no look is refused, so nothing
/// but names reaches the page; and it is no part of what the form holds the visitor to.
#[corlith_db::test]
async fn a_form_has_the_look_chosen_for_its_place(db: Db) {
    let site = site(db).await;
    let round = json!({ "look": "colours=accent;corners=round" });
    let placed = place(&site, &[("place", round.clone()), ("next", json!({}))]).await;
    assert_redirect(&placed, 303, "/admin/placements");
    let shown = async || {
        site.wait(1);
        let response = site.visitor().get("/").await;
        let page = assert_inertia_component(&response, "Site/Home");
        let zones = &page.props["layout"]["zones"]["feature"];
        let zones = if zones.is_null() {
            &page.props["theme"]["pieces"]["feature"]
        } else {
            zones
        };
        zones[0]["document"]["body"][0].clone()
    };
    let form = shown().await;
    assert_eq!(form["look"]["colours"], "accent");
    assert_eq!(form["look"]["corners"], "round");
    assert_eq!(form["fields"][0]["layout"], json!({ "width": "half" }));
    assert_eq!(form["fields"][2]["layout"]["label_hidden"], true);

    for bad in [
        "colours=red",
        "corners=round;}body{display:none",
        "class=btn",
        "corners=round;corners=square",
    ] {
        let refused = place(&site, &[("place", json!({ "look": bad }))]).await;
        assert_eq!(refused.status, StatusCode::SEE_OTHER, "{bad}");
        assert_eq!(shown().await["look"], form["look"], "{bad} was refused");
    }
    // Left empty, it is the theme's again.
    place(&site, &[("place", json!({ "look": "" }))]).await;
    assert_eq!(shown().await["look"]["colours"], "page");
}

/// What an input can be beside its kind: the site adds the lines of icons, and holds the visitor to
/// the steps, the list and what cannot be changed.
#[corlith_db::test]
async fn inputs_are_drawn_with_the_sites_icons_and_checked_again(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let shown = visitor.get("/plugins/fairs/inputs").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let document = assert_inertia_component(&shown, "Site/Plugin").props["document"].clone();
    let drawn = form(&document);
    let field = |name: &str| {
        let fields = drawn["fields"].as_array().expect("fields");
        let found = fields.iter().find(|field| field["name"] == name);
        found.expect("the field").clone()
    };
    let lines = &field("travel")["marks"]["van"]["lines"];
    assert!(lines.as_str().is_some_and(|lines| lines.starts_with('M')));
    assert_eq!(field("holder")["readonly"], true);
    assert_eq!(field("country")["searchable"], true);
    assert_eq!(cookies(&shown), 0);
}

/// Icons, rows of links and people go out with the site's drawings, and a mail or a call as it is.
#[corlith_db::test]
async fn people_and_links_are_drawn_with_the_sites_icons(db: Db) {
    let site = site(db).await;
    let shown = site.visitor().get("/plugins/fairs/showcase").await;
    let document = assert_inertia_component(&shown, "Site/Plugin").props["document"].clone();
    let sections = document["body"].as_array().expect("nodes");
    let children = sections
        .iter()
        .filter_map(|section| section["children"].as_array())
        .find(|children| children.iter().any(|child| child["type"] == "person"))
        .expect("the section");
    let node = |kind: &str| {
        let found = children.iter().find(|child| child["type"] == kind);
        found.expect("the node").clone()
    };
    let (icon, row, person) = (node("icon"), node("links"), node("person"));
    for drawn in [
        &icon,
        &row["links"][0],
        &row["links"][1],
        &person["links"][0],
    ] {
        let lines = drawn["lines"].as_str();
        assert!(lines.is_some_and(|lines| lines.starts_with('M')), "{drawn}");
    }
    assert_eq!(row["links"][0]["href"], "mailto:?subject=Spring%20fair");
    assert_eq!(person["links"][0]["href"], "tel:+31-20-1234567");
    assert_eq!(cookies(&shown), 0);
}

/// A piece hears which item or term its page shows: of each page its own, kept pages included, and
/// nothing where the visitor sees none.
#[corlith_db::test]
async fn a_piece_hears_only_of_the_item_its_visitor_sees(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let topics = name("topics");
    let operator = corlith_kernel::governance::Actor::testing_operator();
    corlith_kernel::terms::create_set(ctx, &operator, topics.clone(), "Topics", "")
        .await
        .expect("a set");
    let term = corlith_entity::EntityData::new("Pears").published(true);
    let term = corlith_entity::NewEntity::new(name("term"), topics, term);
    let term = ctx
        .entities
        .create(term, corlith_entity::RevisionMeta::default())
        .await
        .expect("a term");
    let first = article(ctx, "First", true, None).await;
    let second = article(ctx, "Second", true, None).await;
    let draft = article(ctx, "Draft", false, None).await;
    place(&site, &[("here", json!({}))]).await;
    site.wait(1);

    /// What the piece in the zone says of its page.
    async fn heard(client: &mut TestClient, path: &str) -> (StatusCode, Value) {
        let response = client.inertia_get(path).await;
        let page = response.page();
        let zones = match page
            .props
            .get("layout")
            .and_then(|layout| layout["zones"].get("feature"))
        {
            Some(zone) => zone.clone(),
            None => page.props["theme"]["pieces"]["feature"].clone(),
        };
        let said = zones[0]["document"]["body"][0]["text"].as_str();
        let said = said.unwrap_or_else(|| panic!("{path}: {:?}", page.props));
        (response.status, serde_json::from_str(said).expect("JSON"))
    }
    let content = |id: uuid::Uuid| format!("/content/{id}");
    let mut root = login(&site.app, "root").await;
    let mut visitor = site.visitor();
    // Twice: the second time everything is kept.
    for _ in 0..2 {
        for item in [&first, &second] {
            let (_, page) = heard(&mut visitor, &content(item.id)).await;
            assert_eq!(
                page["item"],
                json!({ "type": "content", "id": item.id, "subtype": "article" })
            );
            assert_eq!(page.get("term"), None);
            assert_eq!(page["knows"], false, "a kept piece is told of no visitor");
        }
        let (_, page) = heard(&mut visitor, &format!("/term/{}", term.id)).await;
        assert_eq!(
            page["term"],
            json!({ "type": "term", "id": term.id, "subtype": "topics" })
        );
        assert_eq!(page.get("item"), None);
        let (_, page) = heard(&mut visitor, "/").await;
        assert_eq!((page.get("item"), page.get("term")), (None, None));

        // Security: somebody who may see the draft does not leave it behind for others.
        let (status, page) = heard(&mut root, &content(draft.id)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page["item"]["id"], json!(draft.id));
        assert_eq!(page["knows"], false);
        let (status, page) = heard(&mut visitor, &content(draft.id)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!((page.get("item"), page.get("term")), (None, None), "{page}");
    }
    // Nor does it stay when it is taken back.
    let raw = ctx.entities.get_raw(first.id).await.expect("there");
    ctx.entities
        .update(
            first.id,
            raw.revision_id,
            raw.data().published(false),
            corlith_entity::RevisionMeta::default(),
        )
        .await
        .expect("taken back");
    let (status, page) = heard(&mut visitor, &content(first.id)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(page.get("item"), None);
}

/// A piece that is never kept knows its visitor, and nobody else gets what it said to one: not
/// another guest, not somebody signed in, not a cache on the way. Being looked at sets no cookie.
#[corlith_db::test]
async fn a_piece_that_is_not_kept_knows_its_visitor_and_tells_no_other(db: Db) {
    let site = site(db).await;
    place(&site, &[("again", json!({}))]).await;
    let ada = user(site.ctx(), "ada", &[]).await;
    site.wait(1);
    async fn said(client: &mut TestClient) -> String {
        let (said, response) = piece(client, 0).await;
        assert_eq!(cookies(&response), 0, "looking sets no cookie");
        let kept = response.header("cache-control").unwrap_or_default();
        assert!(
            kept.contains("private") && kept.contains("no-cache"),
            "{kept}"
        );
        said
    }
    let (mut guest, mut other) = (site.visitor(), site.visitor());
    let mut account = login(&site.app, "ada").await;
    for _ in 0..2 {
        assert_eq!(said(&mut guest).await, "new, no account");
        assert_eq!(said(&mut other).await, "new, no account");
    }

    let shown = guest.get("/plugins/fairs/message").await;
    let document = assert_inertia_component(&shown, "Site/Plugin").props["document"].clone();
    let sealed = ticket(&document);
    site.wait(5);
    let fields = with(&sealed, &[("email", "bo@example.org"), ("text", "Hello")]);
    let answer = guest
        .send_without_xsrf(sent_by_browser("/plugins/fairs/message", &fields))
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert!(cookies(&answer) > 0, "who took part is remembered");

    for _ in 0..2 {
        assert_eq!(said(&mut guest).await, "remembered, no account");
        assert_eq!(said(&mut other).await, "new, no account");
        let (own, _) = piece(&mut account, 0).await;
        assert_eq!(own, format!("new, {}", ada.id));
        assert_eq!(said(&mut site.visitor()).await, "new, no account");
    }
}

/// An access hook has only those packages asked anew that can know what visitors may see: what
/// another one draws is still kept.
#[corlith_db::test]
async fn a_hook_leaves_pieces_kept_that_know_nothing_of_content(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let open = corlith_core::handler_fn(|_: Value| async { Ok(json!({ "allowed": true })) });
    ctx.hooks.register("entity.content.access", "club", 0, open);
    let anonymous = corlith_auth::Principal::anonymous(Vec::<String>::new());
    assert!(ctx.pages.bypass_reason(&anonymous).is_some());
    place(&site, &[("here", json!({}))]).await;
    site.wait(1);
    let mut visitor = site.visitor();
    let mut note = async || {
        let (said, _) = piece(&mut visitor, 0).await;
        serde_json::from_str::<Value>(&said).expect("JSON")["note"].clone()
    };
    // Twice: what the saves left to do may still run at the first.
    for _ in 0..2 {
        assert_eq!(note().await, Value::Null);
    }
    // Behind the back of what is kept.
    ctx.kv
        .namespace(kv_namespace(&name("fairs")).expect("a name"))
        .set("note", &json!("new"))
        .await
        .expect("stored");
    assert_eq!(note().await, Value::Null, "not asked again");
}

/// Every heading of an item's body has an anchor, once on the page, and a piece that asks for them
/// hears them: those this visitor sees, of this page, kept pages included.
#[corlith_db::test]
async fn a_piece_hears_the_headings_of_the_page_its_visitor_sees(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let story = Subtype::new(name("content"), name("story"), "Story")
        .with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("composition"),
        ))
        .with_field(FieldDefinition::new(
            name("inside"),
            "Inside",
            name("formatted_text"),
        ))
        .with_field(FieldDefinition::new(
            name("notes"),
            "Notes",
            name("formatted_text"),
        ));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
    let hide = corlith_core::handler_fn(|payload: Value| async move {
        let sees = payload["context"]["admin"] == true;
        Ok(json!({ "hidden": if sees { json!([]) } else { json!(["inside"]) } }))
    });
    ctx.hooks
        .register("entity.content.story.view_fields", "probe", 0, hide);
    let write = async |title: &str, first: &str| {
        let body = json!({ "parts": [
            { "kind": "heading", "id": "a", "level": 2, "text": [{ "text": first }] },
            { "kind": "heading", "id": "b", "level": 3, "text": [{ "text": "No" }, { "text": "tes" }] },
        ] });
        let formatted = |text: &str| json!({ "value": text, "format": "markdown" });
        let data = EntityData::new(title)
            .published(true)
            .field("body", body)
            .field("inside", formatted("## Only for the house"))
            .field(
                "notes",
                formatted("## Notes\n\nText\n\n### <script>x</script> & more"),
            );
        let new = NewEntity::new(name("content"), name("story"), data);
        let made = corlith_kernel::text::as_site(ctx.entities.create(new, RevisionMeta::default()));
        made.await.expect("a story").id
    };
    let one = write("One", "First steps").await;
    let two = write("Two", "Second steps").await;
    place(&site, &[("contents", json!({})), ("here", json!({}))]).await;
    site.wait(1);
    let links = async |client: &mut TestClient, id: uuid::Uuid| {
        let response = client.inertia_get(&format!("/content/{id}")).await;
        let page = response.page();
        let zones = match page.props["layout"]["zones"].get("feature") {
            Some(zone) => zone.clone(),
            None => page.props["theme"]["pieces"]["feature"].clone(),
        };
        let nodes = zones[0]["document"]["body"]
            .as_array()
            .expect("links")
            .clone();
        let links: Vec<(String, String)> = nodes
            .iter()
            .map(|node| {
                let text = |key: &str| node[key].as_str().expect("text").to_owned();
                (text("text"), text("href"))
            })
            .collect();
        // One that did not ask for them hears none.
        let here = zones[1]["document"]["body"][0]["text"]
            .as_str()
            .expect("text");
        assert!(!here.contains("outline"), "{here}");
        // Each is on the page, once.
        let shown = format!("{}{}", page.props["display"], page.props["markup"]);
        for (_, href) in &links {
            let anchor = href.strip_prefix('#').expect("of this page");
            let in_text = shown.matches(&format!("id=\\\"{anchor}\\\"")).count();
            let in_parts = shown.matches(&format!("\"anchor\":\"{anchor}\"")).count();
            assert_eq!(in_text + in_parts, 1, "{anchor}: {shown}");
        }
        links
    };
    let mut visitor = site.visitor();
    let mut root = login(&site.app, "root").await;
    for _ in 0..2 {
        for (id, first) in [(one, "First steps"), (two, "Second steps")] {
            let found = links(&mut visitor, id).await;
            let texts: Vec<&str> = found.iter().map(|(text, _)| text.as_str()).collect();
            assert_eq!(
                texts[..3],
                [&format!("2 {first}"), "3 Notes", "2 Notes"],
                "{texts:?}"
            );
            assert_eq!(texts.len(), 4, "{texts:?}");
            // The anchor the text had stays; the composition's heading gets the next.
            assert_eq!(found[1].1, "#text-notes-2");
            assert_eq!(found[2].1, "#text-notes");
            assert!(
                !texts.concat().contains("house"),
                "a field the visitor may not see"
            );
            let found = links(&mut root, id).await;
            assert!(found.iter().any(|(text, _)| text == "2 Only for the house"));
        }
    }
}

/// The same on a designed page, where the piece is one of its parts: a heading keeps the anchor its
/// designer named, no other gets it, and what only looks like a heading is none.
#[corlith_db::test]
async fn a_piece_of_a_designed_page_hears_its_headings(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("body"), "Body", name("composition"))
            .settings(json!({ "design": true })),
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
    let heading = |id: &str, level: u8, text: &str| json!({ "kind": "heading", "id": id, "level": level, "text": [{ "text": text }] });
    let body = json!({
        "parts": [
            { "kind": "piece", "id": "list", "plugin": "fairs", "name": "contents", "settings": {} },
            heading("plain", 2, "Notes"),
            heading("looks", 0, "Not one"),
            { "kind": "group", "id": "box", "parts": [heading("named", 3, "Prices")] },
            heading("same", 2, "Prices"),
        ],
        "design": { "version": 1, "parts": { "named": { "anchor": "text-prices" } } },
    });
    let data = EntityData::new("One").published(true).field("body", body);
    let new = NewEntity::new(name("content"), name("story"), data);
    let made = corlith_kernel::text::as_site(ctx.entities.create(new, RevisionMeta::default()));
    let id = made.await.expect("a story").id;
    let mut visitor = site.visitor();
    let response = visitor.inertia_get(&format!("/content/{id}")).await;
    let display = response.page().props["display"].clone();
    let parts = display["items"][0]["values"][0]["parts"].clone();
    let nodes = parts[0]["document"]["body"].as_array().expect("links");
    let told: Vec<_> = nodes
        .iter()
        .map(|node| (node["text"].as_str(), node["href"].as_str()))
        .collect();
    assert_eq!(
        told,
        [
            (Some("2 Notes"), Some("#text-notes")),
            (Some("3 Prices"), Some("#text-prices")),
            (Some("2 Prices"), Some("#text-prices-2")),
        ],
        "{display}"
    );
    let shown = parts.to_string();
    for (_, href) in told {
        let anchor = format!(
            "\"anchor\":\"{}\"",
            href.expect("an address").replace('#', "")
        );
        assert_eq!(shown.matches(&anchor).count(), 1, "{anchor}: {shown}");
    }
}

/// `page.props` runs around the kept page, not inside it: the page is kept, and what the plugin
/// says is asked for each time.
#[corlith_db::test]
async fn a_page_props_hook_leaves_the_page_cache_on_and_is_still_heard(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    enable(ctx, "hello").await;
    let anonymous = corlith_auth::Principal::anonymous(Vec::<String>::new());
    assert_eq!(ctx.pages.bypass_reason(&anonymous), None);
    let mut visitor = site.visitor();
    let greeting = async |visitor: &mut TestClient| {
        let response = visitor.get("/").await;
        assert_inertia_component(&response, "Site/Home").props["hello"].clone()
    };
    for _ in 0..2 {
        assert_eq!(greeting(&mut visitor).await, "Hello, world!");
    }
    let before = ctx.pages.stats();
    let said = greeting(&mut visitor).await;
    assert_eq!(ctx.pages.stats().hits, before.hits + 1);
    // Changed behind the cache's back: heard all the same, and still from the cache.
    ctx.kv
        .namespace(kv_namespace(&name("hello")).expect("a name"))
        .set("name", &json!("Zelda"))
        .await
        .expect("stored");
    assert_eq!(said, "Hello, world!");
    assert_eq!(greeting(&mut visitor).await, "Hello, Zelda!");
    assert_eq!(ctx.pages.stats().hits, before.hits + 2);
    assert_eq!(ctx.pages.stats().bypassed, before.bypassed);
}

/// The ticket of the first node of `kind`.
fn sealed(document: &Value, kind: &str) -> String {
    let node = find(document, kind).expect("the node");
    node["ticket"].as_str().expect("a ticket").to_owned()
}

/// A table to edit and a schedule take back only what was drawn: other cells, other entries and
/// values that do not fit never reach the plugin.
#[corlith_db::test]
async fn tables_and_schedules_take_back_only_what_was_drawn(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let shown = visitor.get("/plugins/fairs/larger").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let document = assert_inertia_component(&shown, "Site/Plugin").props["document"].clone();
    // The other package is not there: nothing of it is shown, and nothing breaks.
    assert_eq!(
        find(&document, "piece").expect("a piece"),
        &json!({ "type": "piece" })
    );
    let (grid, entry) = (
        sealed(&document, "grid"),
        find(&document, "schedule").expect("a schedule")["entries"][0].clone(),
    );
    let moved = entry["ticket"].as_str().expect("a ticket").to_owned();
    site.wait(10);
    let (stock, to) = ("/plugins/fairs/stock", "/plugins/fairs/move");
    let day = "2027-04-17T09:00";
    for (path, fields) in [
        (stock, vec![("_ticket", &*grid), ("chairs.count", "-1")]),
        (stock, vec![("_ticket", &*grid), ("sofas.count", "1")]),
        (stock, vec![("_ticket", &*grid), ("chairs.price", "1")]),
        (stock, vec![("_ticket", &*moved), ("chairs.count", "1")]),
        (
            to,
            vec![("_ticket", &*moved), ("id", "fair"), ("starts", day)],
        ),
        (
            to,
            vec![("_ticket", &*moved), ("id", "setup"), ("starts", "soon")],
        ),
    ] {
        visitor
            .send_without_xsrf(sent_by_browser(path, &fields))
            .await;
        assert_eq!(last(site.ctx()).await, None, "{path} {fields:?}");
    }
    let fields = [("_ticket", &*grid), ("chairs.count", "80")];
    let saved = visitor
        .send_without_xsrf(sent_by_browser(stock, &fields))
        .await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(last(site.ctx()).await.as_deref(), Some("chairs.count=80"));
    let fields = [("_ticket", &*moved), ("id", "setup"), ("starts", day)];
    visitor
        .send_without_xsrf(sent_by_browser(to, &fields))
        .await;
    let stored = last(site.ctx()).await.expect("moved");
    assert!(
        stored.contains("id=setup&starts=2027-04-17T09:00"),
        "{stored}"
    );
}

/// A `piece` node shows what the other package draws, addressed to that package.
#[corlith_db::test]
async fn a_page_shows_another_packages_piece(db: Db) {
    let site = site(db).await;
    // The same guest under another name, without the addresses the first one has.
    let folder = format!(
        "{}/../../examples/plugins/fairs",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(format!("{folder}/plugin.toml")).expect("the manifest");
    let text: String = text
        .replace("fairs", "stalls")
        .replace("[optional_dependencies]\nstalls = \"*\"\n", "")
        .replace("[[slots]]\npackage = \"stalls\"\npiece = \"next\"\n", "")
        .lines()
        .filter(|line| !line.starts_with("mount ="))
        .map(|line| format!("{line}\n"))
        .collect();
    enable_as(site.ctx(), "stalls", text.into_bytes(), "fairs").await;
    let shown = site.visitor().get("/plugins/fairs/larger").await;
    let document = assert_inertia_component(&shown, "Site/Plugin").props["document"].clone();
    let piece = find(&document, "piece").expect("a piece");
    assert_eq!(piece["plugin"], "stalls");
    assert_eq!(piece["document"]["body"][0]["text"], "No news.");
    assert_eq!(piece.get("settings"), None);
}

#[corlith_db::test]
async fn a_plugin_tells_search_engines_about_its_pages(db: Db) {
    let site = site(db).await;
    let page = site.visitor().get("/events/bread-course").await;
    assert_eq!(
        page.text()
            .matches("<script type=\"application/ld+json\">{\"")
            .count(),
        1
    );
    let page = assert_inertia_component(&page, "Site/Plugin");
    let meta = &page.props["layout"]["meta"];
    assert!(
        meta["description"]
            .as_str()
            .expect("text")
            .starts_with("From flour")
    );
    let data: Value =
        serde_json::from_str(meta["json_ld"][0].as_str().expect("text")).expect("JSON");
    assert_eq!(data["name"], "Bread course");
    let missing = site.visitor().get("/events/nothing").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_inertia_component(&missing, "Site/Plugin");
}

/// Each client has its own limit; the answer says when to come back.
#[corlith_db::test]
async fn a_client_that_asks_too_often_is_told_to_wait(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let mut refused = None;
    for _ in 0..200 {
        let response = visitor.get("/events").await;
        if response.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(response);
            break;
        }
    }
    let refused = refused.expect("a limit");
    assert!(refused.header("retry-after").is_some());
    assert_inertia_component(&refused, "Site/Plugin");
    // The rest of the site still answers, and so does the page a minute later.
    assert_eq!(visitor.get("/").await.status, StatusCode::OK);
    site.wait(61);
    assert_eq!(visitor.get("/events").await.status, StatusCode::OK);
}

const PICTURE: &str = "/plugins/fairs/picture";

/// A gallery is one page and hundreds of pictures: they take nothing from what its visitor may look
/// at, and have a limit of their own.
#[corlith_db::test]
async fn pictures_do_not_use_up_the_pages(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    for asked in 0..400 {
        let picture = visitor.get(&format!("{PICTURE}/stall")).await;
        assert_eq!(picture.status, StatusCode::OK, "picture {asked}");
    }
    assert_eq!(visitor.get("/events").await.status, StatusCode::OK);
    let mut answered = 400;
    let refused = loop {
        let picture = visitor.get(&format!("{PICTURE}/hall")).await;
        if picture.status == StatusCode::TOO_MANY_REQUESTS {
            break picture;
        }
        answered += 1;
        assert!(answered <= FILES_PER_MINUTE, "no limit");
    };
    assert!(refused.header("retry-after").is_some());
    assert_eq!(answered, FILES_PER_MINUTE);
    // Pages are still there, and pictures a minute later.
    assert_eq!(visitor.get("/events").await.status, StatusCode::OK);
    site.wait(61);
    let again = visitor.get(&format!("{PICTURE}/hall")).await;
    assert_eq!(again.status, StatusCode::OK);
}

/// The limit of pictures is no way round the limit of pages: not on the picture's own route, not
/// with what a browser may not keep, not by asking for what is not there, and not by asking for a
/// picture before each page.
#[corlith_db::test]
async fn attack_pages_on_the_route_of_a_picture_count_as_pages(db: Db) {
    let site = site(db).await;
    for (before, wanted, status) in [
        ("stall", "page", StatusCode::OK),
        ("stall", "today", StatusCode::OK),
        ("stall", "none", StatusCode::NOT_FOUND),
    ] {
        let mut visitor = site.visitor();
        let mut seen = 0;
        for _ in 0..(3 * VIEWS_PER_MINUTE) {
            visitor.get(&format!("{PICTURE}/{before}")).await;
            let page = visitor.get(&format!("{PICTURE}/{wanted}")).await;
            if page.status == StatusCode::TOO_MANY_REQUESTS {
                assert!(page.header("retry-after").is_some());
                assert!(!page.text().contains("A page"), "withheld");
            } else {
                assert_eq!(page.status, status, "{wanted}");
                seen += 1;
            }
        }
        assert_eq!(seen, VIEWS_PER_MINUTE, "{wanted}");
        let other = visitor.get("/events").await;
        assert_eq!(other.status, StatusCode::TOO_MANY_REQUESTS, "{wanted}");
        // Nor does the package run for more of them: not even its pictures are asked for.
        if wanted == "none" {
            let picture = visitor.get(&format!("{PICTURE}/{before}")).await;
            assert_eq!(picture.status, StatusCode::TOO_MANY_REQUESTS);
        }
        site.wait(61);
    }
}

/// A large gallery asks for more pictures at once than its package may answer or keep waiting. What
/// was refused before the package ran takes nothing from its visitor: the pictures come when they
/// are asked for again, and so do pages.
#[corlith_db::test]
async fn pictures_refused_in_a_rush_are_served_afterwards(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let slow = format!("{PICTURE}/slow");
    assert_eq!(visitor.get(&slow).await.status, StatusCode::OK);
    let (mut asked, mut refused) = (0, 0);
    // The site's clock stands still: no limit fills up again.
    while refused <= VIEWS_PER_MINUTE {
        let mut rush = tokio::task::JoinSet::new();
        for _ in 0..80 {
            let (mut visitor, slow) = (site.visitor(), slow.clone());
            rush.spawn(async move { visitor.get(&slow).await.status });
        }
        while let Some(status) = rush.join_next().await {
            asked += 1;
            match status.expect("answered") {
                StatusCode::OK => {}
                StatusCode::SERVICE_UNAVAILABLE => refused += 1,
                other => panic!("{other} after {asked} pictures, {refused} of them refused"),
            }
        }
        assert!(
            asked < FILES_PER_MINUTE - 100,
            "only {refused} were refused"
        );
    }
    for path in [slow.as_str(), "/events"] {
        let mut status = StatusCode::SERVICE_UNAVAILABLE;
        // Until the package has time again: its budget is measured by the machine's clock.
        for _ in 0..60 {
            status = visitor.get(path).await.status;
            if status != StatusCode::SERVICE_UNAVAILABLE {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert_eq!(status, StatusCode::OK, "{path}");
    }
}

/// A file of the library a package answers with is for this visitor, like all it answers: no
/// shared cache keeps it, and the browser asks again and is not sent it twice.
#[corlith_db::test]
async fn a_public_file_of_the_library_is_answered_privately(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let root = ctx.users.find_by_username("root").await.expect("reads");
    let root = root.expect("an account").id;
    let root = ctx.access.principal_for(Some(root)).await.expect("root");
    let sound = [&[0, 0, 0, 24][..], b"ftypM4A \0\0\x02\0isomiso2", &[7; 64]].concat();
    let upload = NewUpload {
        filename: "bell.m4a".to_owned(),
        declared_type: None,
        visibility: Visibility::Public,
    };
    let actor = Actor::principal(&root);
    let kept = ctx
        .media
        .upload(ctx, &root, &actor, None, upload, sound.as_slice())
        .await
        .expect("kept");
    let mut visitor = site.visitor();
    let path = format!("{PICTURE}/{}", kept.id);
    let first = visitor.get(&path).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.header("cache-control"), Some("private, no-cache"));
    let again = testing::request(Method::GET, &path)
        .header("if-none-match", first.header("etag").expect("a tag"))
        .body(Body::empty())
        .expect("a request");
    let second = visitor.send(again).await;
    assert_eq!(second.status, StatusCode::NOT_MODIFIED);
    assert_eq!(second.header("cache-control"), Some("private, no-cache"));
}

/// A browser that has a picture is not sent it again; how long it does not even ask is the
/// package's to say.
#[corlith_db::test]
async fn a_picture_is_sent_once(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let ask = |tag: &str| {
        testing::request(Method::GET, &format!("{PICTURE}/stall"))
            .header("if-none-match", tag)
            .body(Body::empty())
            .expect("a request")
    };
    let first = visitor.get(&format!("{PICTURE}/stall")).await;
    assert_eq!(first.header("cache-control"), Some("private, no-cache"));
    let tag = first.header("etag").expect("a tag").to_owned();
    let second = visitor.send(ask(&tag)).await;
    assert_eq!(second.status, StatusCode::NOT_MODIFIED);
    assert_eq!(second.text(), "");
    assert_eq!(second.header("etag"), Some(tag.as_str()));
    assert_eq!(visitor.send(ask("\"other\"")).await.status, StatusCode::OK);

    let kept = visitor.get(&format!("{PICTURE}/hall")).await;
    assert_eq!(kept.header("cache-control"), Some("private, max-age=600"));
    let never = visitor.get(&format!("{PICTURE}/today")).await;
    assert_eq!(never.header("cache-control"), Some("no-store"));
    assert_eq!(never.header("etag"), None);
}

/// What a region that asks for itself again sends.
async fn refresh(client: &mut TestClient, path: &str) -> TestResponse {
    let version = client.version().map(str::to_owned);
    let request = testing::inertia_get(path, version.as_deref())
        .header("x-corlith-region", "refresh")
        .body(Body::empty())
        .expect("a request");
    client.send(request).await
}

/// A page left open is not a person at the keyboard: it keeps nobody signed in, and takes no
/// message meant for the next page that is looked at.
#[corlith_db::test]
async fn a_region_that_refreshes_leaves_the_session_alone(db: Db) {
    let site = site(db).await;
    let mut root = login(&site.app, "root").await;
    let seats = "/plugins/fairs/seats";
    let looked_at = root.inertia_get(seats).await;
    assert_eq!(looked_at.status, StatusCode::OK, "{}", looked_at.text());
    assert_ne!(cookies(&looked_at), 0, "a page renews the session");

    step_up(&mut root).await;
    for path in [seats, "/plugins/fairs/office"] {
        let refreshed = refresh(&mut root, path).await;
        assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.text());
        assert!(refreshed.page().props["document"].is_object());
        assert_eq!(cookies(&refreshed), 0, "{path} renewed the session");
        assert!(refreshed.page().flash.is_none(), "{path} took the message");
    }
    let next = root.inertia_get("/plugins/fairs/office").await;
    assert!(next.page().flash.is_some(), "the message waited");

    // Signed out meanwhile: no way to sign in is prepared, which would lead back to a region.
    let refused = refresh(&mut site.visitor(), "/plugins/fairs/office").await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert_eq!(cookies(&refused), 0);
}

/// Pages left open behind one address do not use up what the people there may look at.
#[corlith_db::test]
async fn refreshes_have_a_limit_of_their_own(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    visitor.get("/events").await;
    let mut answered = 0;
    let refused = loop {
        let response = refresh(&mut visitor, "/plugins/fairs/seats").await;
        if response.status == StatusCode::TOO_MANY_REQUESTS {
            break response;
        }
        answered += 1;
        assert!(answered < 1_000, "no limit");
    };
    assert!(refused.header("retry-after").is_some());
    assert_eq!(visitor.get("/events").await.status, StatusCode::OK);
}

/// Something of a plugin inside an item's own content.
#[corlith_db::test]
async fn a_piece_inside_content_is_drawn_with_the_page(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let choices = corlith_kernel::plugin_public::pieces::choices(ctx)
        .await
        .expect("choices");
    assert_eq!(choices[0]["name"], "next");
    assert_eq!(choices[0]["settings"]["count"]["type"], "integer");
    let body = FieldDefinition::new(name("body"), "Body", name("composition"));
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(body);
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story)
        .await
        .expect("subtype");
    let write = async |plugin: &str, piece: &str| {
        let parts = json!({ "parts": [
            { "kind": "paragraph", "id": "p", "text": [{ "text": "Before" }] },
            { "kind": "piece", "id": "x", "plugin": plugin, "name": piece, "settings": { "count": 1 } },
        ] });
        let data = EntityData::new("Programme")
            .published(true)
            .field("body", parts);
        let new = NewEntity::new(name("content"), name("story"), data);
        corlith_kernel::text::as_site(ctx.entities.create(new, RevisionMeta::default())).await
    };
    assert!(write("fairs", "unknown").await.is_err());
    assert!(write("nobody", "next").await.is_err());
    let item = write("fairs", "next").await.expect("a story");
    let mut visitor = site.visitor();
    for _ in 0..2 {
        let shown = visitor.get(&format!("/content/{}", item.id)).await;
        let page = assert_inertia_component(&shown, "Site/Entity");
        let part = find_part(&page.props["display"]).expect("a part");
        let drawn = &page.props["layout"]["parts"][part];
        assert_eq!(drawn["plugin"], "fairs");
        assert_eq!(
            find(&drawn["document"], "link").expect("a link")["href"],
            "/events/spring-fair"
        );
    }
}

/// The key of the first plugin's piece below `value`.
fn find_part(value: &Value) -> Option<&str> {
    match value {
        Value::Object(map) if map.get("part").and_then(Value::as_str) == Some("piece") => {
            map.get("key").and_then(Value::as_str)
        }
        Value::Object(map) => map.values().find_map(find_part),
        Value::Array(items) => items.iter().find_map(find_part),
        _ => None,
    }
}

/// A form with a file as a browser sends it.
fn with_file(path: &str, fields: &[(&str, &str)], file: (&str, &str, &[u8])) -> Request<Body> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--b\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    let (field, name, bytes) = file;
    body.extend_from_slice(
        format!("--b\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: application/pdf\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--b--\r\n");
    testing::request(Method::POST, path)
        .header("content-type", "multipart/form-data; boundary=b")
        .header("origin", "http://localhost:8080")
        .header("sec-fetch-site", "same-origin")
        .header("referer", "http://localhost:8080/plugins/fairs/apply")
        .body(Body::from(body))
        .expect("a request")
}

/// The answer to a challenge as a person gives it.
fn solved(challenge: &Value) -> String {
    let words = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let question = challenge["question"].as_str().expect("a question");
    let sum: usize = question
        .split(|c: char| !c.is_alphabetic())
        .filter_map(|word| words.iter().position(|known| *known == word))
        .map(|at| at + 1)
        .sum();
    sum.to_string()
}

const APPLY: &str = "/plugins/fairs/apply";
const PLAN: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n";

async fn applying(client: &mut TestClient) -> Value {
    let page = client.get(APPLY).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    assert_inertia_component(&page, "Site/Plugin")
        .props
        .clone()
        .into()
}

/// A form with a file and a challenge: whoever does not answer it, or answers wrongly, twice with
/// one question, or with another form's, does not reach the plugin, and no file is kept. What was
/// typed is still there, but the file must be chosen again.
#[corlith_db::test]
async fn a_form_with_a_file_and_a_challenge(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let mut visitor = site.visitor();
    let props = applying(&mut visitor).await;
    let shown = form(&props["document"]).clone();
    let (sealed, asked) = (
        shown["ticket"].as_str().expect("a ticket").to_owned(),
        shown["challenge"].clone(),
    );
    let token = asked["token"].as_str().expect("a token").to_owned();
    let right = solved(&asked);
    site.wait(10);
    let send = |answer: &str, token: &str| {
        with_file(
            APPLY,
            &[
                ("_ticket", &sealed),
                ("trade", "Pears"),
                ("_challenge", token),
                ("_answer", answer),
            ],
            ("plan", "stall.pdf", PLAN),
        )
    };
    for (answer, token) in [
        ("0", token.as_str()),
        (&right, &token),
        (&right, "forged"),
        ("", ""),
    ] {
        let refused = visitor.send_without_xsrf(send(answer, token)).await;
        assert_eq!(refused.status, StatusCode::SEE_OTHER, "{answer} {token}");
        let props = applying(&mut visitor).await;
        assert!(
            props["errors"]["_answer"].is_array() || props["errors"]["_answer"].is_string(),
            "{props}"
        );
        assert!(
            props["errors"]["plan"].to_string().contains("file again"),
            "{}",
            props["errors"]
        );
        assert_eq!(props["old"]["trade"], "Pears");
        assert_eq!(props["old"].get("_answer"), None);
        let new = &form(&props["document"])["challenge"]["token"];
        assert_ne!(new, &json!(token), "a new question");
        assert_eq!(last(ctx).await, None);
    }
    site.wait(61);

    // Met, by a new question: the plugin gets an id, and nobody else gets the file.
    let props = applying(&mut visitor).await;
    let asked = form(&props["document"])["challenge"].clone();
    let sent = visitor
        .send_without_xsrf(send(
            &solved(&asked),
            asked["token"].as_str().expect("a token"),
        ))
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.text());
    assert!(sent.text().contains("We have stall.pdf"), "{}", sent.text());
    let stored = last(ctx).await.expect("applied");
    let id = stored.strip_prefix("Pears: ").expect("an id").to_owned();
    let admin_only = format!("/plugins/fairs/plans/{id}");
    for path in [format!("/files/{id}"), admin_only.clone()] {
        let status = visitor.get(&path).await.status;
        assert_ne!(status, StatusCode::OK, "{path}");
    }
    let mut root = login(&site.app, "root").await;
    assert_eq!(
        root.get(&format!("/files/{id}")).await.status,
        StatusCode::NOT_FOUND
    );
    let given = root.get(&admin_only).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.text());
    assert_eq!(given.body.as_ref() as &[u8], PLAN);
    assert_eq!(
        given.header("content-type"),
        Some("application/octet-stream")
    );
    assert!(
        given
            .header("content-disposition")
            .is_some_and(|value| value.starts_with("attachment"))
    );
}

/// A file is what its name says, or it is refused in words: whether its package has a holding
/// area or gets the file with the request.
#[corlith_db::test]
async fn a_disguised_file_reaches_no_package(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let manifest = include_str!("../../../examples/plugins/fairs/plugin.toml")
        .replace("\"uploads\", ", "")
        .replace("fairs", "bare")
        .replace("mount = \"/events", "mount = \"/bare");
    enable_as(ctx, "bare", manifest.into_bytes(), "fairs").await;
    let page: &[u8] = b"<!doctype html><script>alert(1)</script>";
    let drawing: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let cases: [(&str, &[u8]); 5] = [
        ("plan.txt", page),
        ("plan.pdf", drawing),
        ("plan.txt", b"#!/bin/sh\nrm -r x"),
        ("plan.pdf", b"just text"),
        ("plan.txt", PLAN),
    ];
    let mut visitor = site.visitor();
    for package in ["fairs", "bare"] {
        for (name, bytes) in cases {
            site.wait(61);
            let path = format!("/plugins/{package}/apply");
            let shown = visitor.get(&path).await;
            let document = shown.page().props["document"].clone();
            let asked = &form(&document)["challenge"];
            let answer = solved(asked);
            site.wait(10);
            let fields = [
                ("_ticket", form(&document)["ticket"].as_str().expect("one")),
                ("trade", "Pears"),
                ("_challenge", asked["token"].as_str().expect("a token")),
                ("_answer", &answer),
            ];
            let refused = visitor
                .send_without_xsrf(with_file(&path, &fields, ("plan", name, bytes)))
                .await;
            assert_eq!(refused.status, StatusCode::SEE_OTHER, "{package} {name}");
            let props = visitor.get(&path).await.page().props;
            assert!(
                props["errors"]["plan"].is_string(),
                "{package} {name}: {}",
                props["errors"]
            );
            assert_eq!(last_of(ctx, package).await, None, "{package} {name}");
        }
    }
}

/// What `components/document/ChallengeField.tsx` sends once its worker is done: no answer, but
/// the work, found the way `lib/challenge.ts` finds it.
#[corlith_db::test]
async fn a_browser_that_did_the_work_needs_no_answer(db: Db) {
    use sha2::{Digest, Sha256};
    let site = site(db).await;
    let mut visitor = site.visitor();
    for right in [false, true] {
        let props = applying(&mut visitor).await;
        let shown = form(&props["document"]).clone();
        let asked = &shown["challenge"];
        let salt = asked["work"]["salt"].as_str().expect("a salt");
        let bits = asked["work"]["bits"].as_u64().expect("bits") as u32;
        let does = |n: &u32| {
            let digest = Sha256::digest(format!("{salt}:{n}"));
            let start = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
            (start.leading_zeros() >= bits) == right
        };
        let work = (0u32..).find(does).expect("some number").to_string();
        site.wait(10);
        let sent = visitor
            .send_without_xsrf(with_file(
                APPLY,
                &[
                    ("_ticket", shown["ticket"].as_str().expect("a ticket")),
                    ("trade", "Pears"),
                    ("_challenge", asked["token"].as_str().expect("a token")),
                    ("_work", &work),
                    ("_answer", ""),
                ],
                ("plan", "stall.pdf", PLAN),
            ))
            .await;
        let expected = if right {
            StatusCode::OK
        } else {
            StatusCode::SEE_OTHER
        };
        assert_eq!(sent.status, expected, "{}", sent.text());
        assert_eq!(last(site.ctx()).await.is_some(), right);
    }
}

/// A button of a row has no room for a question: it is asked on a page of its own.
#[corlith_db::test]
async fn an_action_with_a_challenge_asks_on_a_page_of_its_own(db: Db) {
    let site = site(db).await;
    let mut visitor = site.visitor();
    let props = applying(&mut visitor).await;
    let table = find(&props["document"], "table").expect("a table");
    let sealed = table["actions"][0][0]["ticket"]
        .as_str()
        .expect("a ticket")
        .to_owned();
    site.wait(10);
    let path = "/plugins/fairs/withdraw";
    let mut fields = vec![("_ticket".to_owned(), sealed)];
    for right in [false, true] {
        let sent: Vec<(&str, &str)> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let asked = visitor
            .send_without_xsrf(sent_by_browser(path, &sent))
            .await;
        let page = assert_inertia_component(&asked, "Site/Plugin");
        let question = find(&page.props["document"], "confirm")
            .expect("the question")
            .clone();
        assert_eq!(last(site.ctx()).await, None);
        let answer = if right {
            solved(&question["challenge"])
        } else {
            "0".to_owned()
        };
        // It cannot be taken back, so it is asked about in red, and each time.
        assert_eq!(question["danger"], true);
        fields.truncate(1);
        fields.push(("_confirmed".into(), "true".into()));
        fields.push((
            "_challenge".into(),
            question["challenge"]["token"]
                .as_str()
                .expect("a token")
                .into(),
        ));
        fields.push(("_answer".into(), answer));
    }
    let sent: Vec<(&str, &str)> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    visitor
        .send_without_xsrf(sent_by_browser(path, &sent))
        .await;
    assert_eq!(last(site.ctx()).await.as_deref(), Some("withdrawn"));
}

/// A piece kept with its page still asks each visitor a question of their own, and no browser
/// may show that page again without asking.
#[corlith_db::test]
async fn a_form_in_a_cached_page_has_its_own_challenge_each_time(db: Db) {
    let site = site(db).await;
    place(&site, &[("apply", json!({}))]).await;
    site.wait(1);
    let mut seen = std::collections::BTreeSet::new();
    let before = site.ctx().pages.stats();
    for _ in 0..4 {
        let response = site.visitor().get("/").await;
        let page = assert_inertia_component(&response, "Site/Home");
        let shown = find(&page.props["layout"]["zones"], "form").expect("the form");
        let token = shown["challenge"]["token"].as_str().expect("a token");
        assert!(seen.insert(token.to_owned()), "asked twice");
        assert!(
            response
                .header("cache-control")
                .is_some_and(|value| value.contains("no-cache"))
        );
    }
    assert!(
        site.ctx().pages.stats().hits > before.hits,
        "the page is kept"
    );
}

/// Send the action `label` of `actions` from `page`, as the browser of `client` does.
async fn act(
    client: &mut TestClient,
    actions: &Value,
    label: &str,
    page: &str,
    more: &[(&str, &str)],
) -> TestResponse {
    let action = actions.as_array().expect("actions").iter();
    let action = action
        .clone()
        .find(|action| action["label"] == label)
        .expect(label);
    let mut fields = vec![("_ticket", action["ticket"].as_str().expect("a ticket"))];
    fields.extend(more);
    let mut request = sent_by_browser(action["action"].as_str().expect("an address"), &fields);
    let referer = format!("http://localhost:8080{page}");
    let referer = referer.parse().expect("a header");
    request.headers_mut().insert("referer", referer);
    client.send(request).await
}

/// Sections, filters, rows that stay ticked and red questions, for visitors and in the
/// administration alike.
#[corlith_db::test]
async fn a_list_works_the_same_on_the_site_and_in_the_administration(db: Db) {
    let site = site(db).await;
    for (place, component) in [("desk", "Site/Plugin"), ("office", "Admin/Plugins/Page")] {
        let mut client = if place == "desk" {
            site.visitor()
        } else {
            login(&site.app, "root").await
        };
        let here = format!("/plugins/fairs/{place}");
        let page = client.get(&format!("{here}?text=a&kind=food")).await;
        let page = assert_inertia_component(&page, component);
        let document = &page.props["document"];
        let sections = find(document, "list").expect("sections");
        assert_eq!(sections["style"], "row");
        assert_eq!(sections["items"][0]["current"], true);
        assert_eq!(sections["items"][0]["href"], here.as_str());
        assert_eq!(form(document)["compact"], true);
        assert_eq!(form(document)["more_after"], 2);
        let table = find(document, "table").expect("a table").clone();
        assert_eq!(table["rows"].as_array().expect("rows").len(), 2, "filtered");
        assert_eq!(table["actions"][0][1]["more"], true);
        site.wait(10);

        // Down, and the row is still ticked.
        let bulk = &table["bulk"]["actions"];
        let page = act(&mut client, bulk, "Down", &here, &[("ids", "pears")]).await;
        let page = assert_inertia_component(&page, component);
        let table = find(&page.props["document"], "table").expect("a table");
        assert_eq!(table["bulk"]["chosen"], json!(["pears"]));
        assert_eq!(last(site.ctx()).await.as_deref(), Some("down pears"));

        // Asked in red. The way back is a page, although the last one was an answer to a form.
        let answered = format!("{here}/down");
        for (actions, words, more) in [
            (
                &table["actions"][0],
                "Remove Bread? This cannot be undone.",
                None,
            ),
            (&table["bulk"]["actions"], "", Some(("ids", "lamps"))),
        ] {
            let more: Vec<_> = more.into_iter().collect();
            let asked = act(&mut client, actions, "Remove", &answered, &more).await;
            let page = assert_inertia_component(&asked, component);
            let question = find(&page.props["document"], "confirm").expect("a question");
            assert_eq!(question["danger"], true);
            assert_eq!(question["label"], "Remove");
            assert_eq!(question["text"], words);
            assert_eq!(question["back"], here.as_str());
            assert_eq!(last(site.ctx()).await.as_deref(), Some("down pears"));
        }
        let elsewhere = [("ids", "lamps"), ("_back", "https://evil.example/")];
        let bulk = &table["bulk"]["actions"];
        let asked = act(&mut client, bulk, "Remove", &here, &elsewhere).await;
        let page = assert_inertia_component(&asked, component);
        let question = find(&page.props["document"], "confirm").expect("a question");
        assert_eq!(question["back"], here.as_str(), "never to another site");
        let sure = [("ids", "lamps"), ("_confirmed", "true")];
        act(&mut client, bulk, "Remove", &here, &sure).await;
        assert_eq!(last(site.ctx()).await.as_deref(), Some("remove lamps"));
        // Back in order for the next.
        act(&mut client, bulk, "Up", &here, &[("ids", "pears")]).await;
    }
}

/// Whoever asked for more than a package has time for is told what became of it and to try again,
/// not that the server failed: the administrator on the page they came from, a visitor on a page.
#[corlith_db::test]
async fn an_action_that_was_not_finished_says_so(db: Db) {
    let site = site_with(db, |builder| {
        builder.settings(|settings| settings.plugins.call_timeout_ms = 700)
    })
    .await;
    let held = &site.ctx().kv;
    let held = held.namespace(kv_namespace(&name("fairs")).expect("a name"));
    held.set("slow", &json!("yes")).await.expect("written");
    let slow = [("ids", "pears")];
    let bulk = |response: &TestResponse, component: &str| {
        let page = assert_inertia_component(response, component);
        find(&page.props["document"], "table").expect("a table")["bulk"]["actions"].clone()
    };

    let (mut root, office) = (login(&site.app, "root").await, "/plugins/fairs/office");
    let actions = bulk(&root.get(office).await, "Admin/Plugins/Page");
    site.wait(10);
    let mut told = Vec::new();
    for _ in 0..6 {
        let answer = act(&mut root, &actions, "Down", office, &slow).await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.text());
        assert_eq!(answer.header("location"), Some(office));
        // The dashboard shows it too: no package is needed for that.
        let page = root.get("/admin/plugins").await;
        let page = page.page();
        told.push(page.props["errors"]["form"].to_string());
    }
    assert!(told[0].contains("A part of it may be done"), "{told:?}");
    // It failed five times: now it is not even asked.
    assert!(told[5].contains("Nothing was changed"), "{told:?}");
    let refused = root.get(office).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.header("retry-after"), Some("60"));
    let page = assert_inertia_component(&refused, "Error");
    let said = page.props["message"].as_str().expect("a message");
    assert!(said.contains("Try again in a minute"), "{said}");

    let (mut visitor, desk) = (site.visitor(), "/plugins/fairs/desk");
    let actions = bulk(&visitor.get(desk).await, "Site/Plugin");
    site.wait(10);
    let answer = act(&mut visitor, &actions, "Down", desk, &slow).await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answer.header("retry-after"), Some("10"));
    let page = assert_inertia_component(&answer, "Site/Plugin");
    let notice = find(&page.props["document"], "notice").expect("words");
    let said = notice["text"].as_str().expect("a text");
    assert!(said.contains("A part of it may be done"), "{said}");
}

/// The site's own limit holds for a visitor's form, not a smaller one of the framework: a file
/// just under it arrives, and more is answered in words.
#[corlith_db::test]
async fn a_large_file_arrives_and_a_larger_one_gets_a_readable_413(db: Db) {
    const LIMIT: usize = corlith_http::security::SecurityConfig::DEFAULT_BODY_LIMIT;
    let site = site(db).await;
    let ctx = site.ctx();
    let mut visitor = site.visitor();
    for (size, fits) in [(LIMIT - 2_000, true), (LIMIT, false)] {
        let props = applying(&mut visitor).await;
        let shown = form(&props["document"]).clone();
        let asked = &shown["challenge"];
        let answer = solved(asked);
        site.wait(10);
        let fields = [
            ("_ticket", shown["ticket"].as_str().expect("a ticket")),
            ("trade", "Pears"),
            ("_challenge", asked["token"].as_str().expect("a token")),
            ("_answer", &answer),
        ];
        let mut plan = PLAN.to_vec();
        plan.resize(size, b'\n');
        let request = with_file(APPLY, &fields, ("plan", "stall.pdf", &plan));
        let (mut parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.expect("read");
        assert_eq!(body.len() <= LIMIT, fits);
        // As a browser declares it.
        parts.headers.insert("content-length", body.len().into());
        let request = Request::from_parts(parts, Body::from(body));
        let answer = visitor.send_without_xsrf(request).await;
        if fits {
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
            assert!(
                last(ctx)
                    .await
                    .is_some_and(|last| last.starts_with("Pears: "))
            );
        } else {
            assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
            assert!(answer.text().contains("(8 MB)"), "{}", answer.text());
        }
    }
}

/// A picture that is larger than its field allows once the host wrote it anew is refused in words,
/// also where the package gets it with the request (fiftieth review, BA6).
#[corlith_db::test]
async fn a_picture_that_grows_past_its_field_reaches_no_package_without_uploads(db: Db) {
    let site = site(db).await;
    let ctx = site.ctx();
    let manifest = include_str!("../../../examples/plugins/fairs/plugin.toml")
        .replace("\"uploads\", ", "")
        .replace("fairs", "bare")
        .replace("mount = \"/events", "mount = \"/bare");
    enable_as(ctx, "bare", manifest.into_bytes(), "fairs").await;
    let path = "/plugins/bare/apply";
    let mut visitor = site.visitor();
    // The field takes 8 MiB: the first is far below that anew, the second only as it was sent.
    for (side, fits) in [(300, true), (2_800, false)] {
        let picture = common_picture::palette_png(side);
        assert!(picture.len() < 8 * 1024 * 1024 - 2_000, "{}", picture.len());
        let shown = visitor.get(path).await.page().props["document"].clone();
        let shown = form(&shown);
        let asked = &shown["challenge"];
        let answer = solved(asked);
        site.wait(10);
        let fields = [
            ("_ticket", shown["ticket"].as_str().expect("a ticket")),
            ("trade", "Pears"),
            ("_challenge", asked["token"].as_str().expect("a token")),
            ("_answer", &answer),
        ];
        let sent = visitor
            .send_without_xsrf(with_file(path, &fields, ("plan", "stall.png", &picture)))
            .await;
        if fits {
            assert_ne!(sent.status, StatusCode::SEE_OTHER, "{}", sent.text());
            site.wait(61);
            continue;
        }
        assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.text());
        let errors = visitor.get(path).await.page().props["errors"].clone();
        assert!(errors["plan"].to_string().contains("rewritten"), "{errors}");
    }
}

/// A photograph says nothing of its place and camera to a package that gets it with the request
/// either, and one that cannot be read as a picture does not come through.
#[corlith_db::test]
async fn a_photograph_in_a_request_says_nothing_beside_itself(db: Db) {
    use common_picture::{PHONE, SAID};
    let site = site(db).await;
    let ctx = site.ctx();
    let manifest = include_str!("../../../examples/plugins/fairs/plugin.toml")
        .replace("\"uploads\", ", "")
        .replace("fairs", "bare")
        .replace("mount = \"/events", "mount = \"/bare");
    enable_as(ctx, "bare", manifest.into_bytes(), "fairs").await;
    let sent = String::from_utf8_lossy(PHONE);
    assert!(
        SAID.iter().all(|said| sent.contains(said)),
        "or it proves nothing"
    );
    let path = "/plugins/bare/apply";
    let mut visitor = site.visitor();
    let broken = &PHONE[..PHONE.len() / 2];
    let noise = [b"\xFF\xD8\xFF\xE0".as_slice(), &[7; 300]].concat();
    for (bytes, arrives) in [(noise.as_slice(), false), (broken, false), (PHONE, true)] {
        let shown = visitor.get(path).await.page().props["document"].clone();
        let shown = form(&shown);
        let asked = &shown["challenge"];
        let answer = solved(asked);
        site.wait(10);
        let fields = [
            ("_ticket", shown["ticket"].as_str().expect("a ticket")),
            ("trade", "Pears"),
            ("_challenge", asked["token"].as_str().expect("a token")),
            ("_answer", &answer),
        ];
        let answer = visitor
            .send_without_xsrf(with_file(path, &fields, ("plan", "stall.jpg", bytes)))
            .await;
        site.wait(61);
        if !arrives {
            assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.text());
            let errors = visitor.get(path).await.page().props["errors"].clone();
            assert!(errors["plan"].is_string(), "{errors}");
            assert_eq!(last_of(ctx, "bare").await, None);
            continue;
        }
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
        let got = last_of(ctx, "bare").await.expect("it arrived");
        assert!(got.contains("stall.jpg") && got.contains("JFIF"), "{got}");
        for said in SAID {
            assert!(!got.contains(said), "{said}");
        }
    }
}

/// A form of the site's own administration that takes two steps.
struct TwoSteps;

impl Module for TwoSteps {
    fn name(&self) -> &'static str {
        "two_steps"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> Routes {
        Routes::new().post("/admin/two-steps", two_steps)
    }
}

async fn two_steps(State(ctx): State<AppContext>) -> Result<&'static str, HttpError> {
    let kv = ctx.kv.namespace(name("two_steps"));
    kv.set("first", &json!(true)).await?;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    kv.set("second", &json!(true)).await?;
    Ok("done")
}

/// Send `request` to the server, wait until `begun` says it was begun, and hang up.
async fn press_and_leave<F: Future<Output = bool>>(
    address: SocketAddr,
    head: &str,
    fields: &[(&str, &str)],
    begun: impl Fn() -> F,
) {
    let body = form_body(fields);
    let request = format!(
        "POST {head}\r\nHost: localhost:8080\r\nOrigin: http://localhost:8080\r\n\
         Sec-Fetch-Site: same-origin\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(address).await.expect("connects");
    stream.write_all(request.as_bytes()).await.expect("sends");
    for _ in 0..2_000 {
        if begun().await {
            return;
        }
        let mut answer = vec![0; 4096];
        if let Ok(read) = stream.try_read(&mut answer) {
            let answer = String::from_utf8_lossy(&answer[..read]).into_owned();
            panic!("answered already: {answer}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never begun: {head}");
}

/// A browser that leaves right after a button was pressed, on the real server over TCP: what was
/// begun is carried out, by a plugin a visitor sends a form to and by the site's own
/// administration, and a server that stops waits for it.
#[corlith_db::test]
async fn what_was_begun_is_carried_out_when_the_browser_leaves(db: Db) {
    let site = site_with(db, |builder| builder.module(TwoSteps)).await;
    let ctx = site.ctx().clone();
    let (_, sealed) = fair(&mut site.visitor()).await;
    site.wait(5);
    let root = login(&site.app, "root").await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let address = listener.local_addr().expect("an address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(site.app.serve_with_shutdown(listener, async move {
        let _ = stopped.await;
    }));

    let of_plugin = ctx
        .kv
        .namespace(kv_namespace(&name("fairs")).expect("a name"));
    let of_site = ctx.kv.namespace(name("two_steps"));
    let holds = async |held: &KvNamespace, key: &str| held.get(key).await.expect("reads").is_some();
    let mut slow = ADA;
    slow[0].1 = "Slow";
    let head = format!("{BOOK} HTTP/1.1");
    press_and_leave(address, &head, &with(&sealed, &slow), || {
        holds(&of_plugin, "last")
    })
    .await;
    let cookie = |name: &str| root.cookie(name).unwrap_or_default().to_owned();
    let (session, token) = (cookie("corlith_session"), cookie("XSRF-TOKEN"));
    let head = format!(
        "/admin/two-steps HTTP/1.1\r\nX-XSRF-TOKEN: {token}\r\n\
         Cookie: corlith_session={session}; XSRF-TOKEN={token}"
    );
    press_and_leave(address, &head, &[], || holds(&of_site, "first")).await;

    stop.send(()).expect("the server runs");
    let served = tokio::time::timeout(Duration::from_secs(60), server).await;
    served.expect("stops").expect("ends").expect("served");
    let ends = (
        holds(&of_plugin, "drawn").await,
        holds(&of_site, "second").await,
    );
    assert_eq!(ends, (true, true), "the plugin's call, the site's own form");
}
