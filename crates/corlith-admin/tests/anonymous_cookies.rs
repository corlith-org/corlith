//! Which answers set a cookie, for someone who is not signed in: a public page sets none and
//! starts no session, whatever its kind; a page with a form that posts starts one, so the form
//! works; and nothing about the protection of the forms is weaker for it.
//!
//! Sessions are kept in the database here, so "no session" is counted in its table.

mod common;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::settings::Registration;
use corlith_db::sea_query::{Expr, Func, Query};
use corlith_db::{Backend, Db};
use corlith_entity::{EntityData, NewEntity, RevisionMeta};
use corlith_http::headers::{SESSION_COOKIE, XSRF_COOKIE};
use corlith_http::testing::{self, TestClient, TestResponse, assert_inertia_component};
use corlith_kernel::cards::{self, CardSettings, Pages};
use corlith_kernel::governance::{Actor, plugins};
use corlith_kernel::pages::CachedPage;
use corlith_kernel::{App, EntityEdit, listings};
use corlith_mail::testing::MemoryTransport;
use corlith_plugin::Package;
use serde_json::{Value, json};
use uuid::Uuid;

/// The rows of the session table.
async fn sessions(db: &Db) -> i64 {
    let count = Query::select()
        .expr(Func::count(Expr::val(1)))
        .from("tower_sessions")
        .to_owned();
    let count = match db.backend() {
        Backend::Postgres => Query::select()
            .expr(Func::count(Expr::val(1)))
            .from(("tower_sessions", "session"))
            .to_owned(),
        _ => count,
    };
    let (rows,): (i64,) = db.fetch_one(&count).await.expect("session table");
    rows
}

/// The site: database sessions, open registration, mail.
async fn site(db: Db) -> App {
    app_with(db, |builder| {
        builder
            .database_sessions()
            .mail_transport(std::sync::Arc::new(MemoryTransport::new()))
            .settings(|settings| {
                settings.accounts.registration = Registration::Open;
                settings.mail = serde_json::from_value(json!({})).expect("mail section");
                settings.cache.page_http_max_age_secs = 60;
            })
    })
    .await
}

struct Content {
    article: Uuid,
    term: Uuid,
    card: Uuid,
}

/// One page of every kind.
async fn content(app: &App) -> Content {
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let ada = user(ctx, "ada", &["administrator"]).await;
    let article = article(ctx, "Notes", true, Some(&ada)).await.id;
    corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
        .await
        .expect("set");
    let term = ctx
        .entities
        .create(
            NewEntity::new(
                name("term"),
                name("topics"),
                EntityData::new("Languages").published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
        .id;
    let listing = serde_json::from_value(json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["article"],
        "page_size": 10, "sort": [{ "by": "title" }],
        "page": { "path": "/news", "title": "News", "feed": "atom" },
    }))
    .expect("a listing");
    listings::save(ctx, &operator, listing, true)
        .await
        .expect("listing");
    cards::save_settings(
        ctx,
        &operator,
        CardSettings {
            pages: Pages::Chosen,
            bylines: true,
            ..CardSettings::default()
        },
    )
    .await
    .expect("card settings");
    let principal = ctx
        .access
        .principal_for(Some(ada.id))
        .await
        .expect("principal");
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    let card = cards::save(
        ctx,
        &principal,
        &Actor::unattended(ada.id),
        ada.id,
        None,
        EntityEdit {
            title: "Ada Lovelace".to_owned(),
            published: true,
            fields: serde_json::Map::new(),
        },
        Some(agreed),
    )
    .await
    .expect("card")
    .id;
    Content {
        article,
        term,
        card,
    }
}

/// The path of a page of `kind`: exhaustive, so a new kind of public page is checked too.
fn page_path(content: &Content, kind: CachedPage) -> String {
    match kind {
        CachedPage::Home => "/".to_owned(),
        CachedPage::Entity => format!("/content/{}", content.article),
        CachedPage::Term => format!("/term/{}", content.term),
        CachedPage::Listing => "/news".to_owned(),
        CachedPage::Search => "/search?q=notes".to_owned(),
        CachedPage::Card => cards::page_path(content.card),
    }
}

fn cookies(response: &TestResponse) -> Vec<&str> {
    response.header_all("set-cookie")
}

/// The two cookies of `response`, both set and none removed.
#[track_caller]
fn assert_starts_a_session(response: &TestResponse, what: &str) {
    for name in [SESSION_COOKIE, XSRF_COOKIE] {
        assert!(
            cookies(response)
                .iter()
                .any(|c| c.starts_with(&format!("{name}=")) && !c.starts_with(&format!("{name}=;"))),
            "{what} sets no {name}: {:?}",
            cookies(response)
        );
    }
}

async fn post(client: &mut TestClient, path: &str, body: Value, referer: &str) -> TestResponse {
    send(client, Method::POST, path, body, referer).await
}

#[corlith_db::test]
async fn no_public_page_sets_a_cookie_or_starts_a_session(db: Db) {
    let app = site(db.clone()).await;
    let content = content(&app).await;
    let mut paths: Vec<(String, u16)> = CachedPage::ALL
        .iter()
        .map(|kind| (page_path(&content, *kind), 200))
        .collect();
    // The documents and answers around them.
    paths.extend(
        [
            ("/?offset=nonsense&utm_source=x", 200),
            ("/search", 200),
            ("/news/feed", 200),
            ("/robots.txt", 200),
            ("/sitemap.xml", 200),
            ("/content", 404),
            ("/no-such-page", 404),
            ("/files/00000000-0000-7000-8000-000000000000", 404),
            ("/plugins/none/", 404),
        ]
        .map(|(path, status)| (path.to_owned(), status)),
    );
    for (path, status) in &paths {
        // Twice: rendered, then (a cached kind) served from the page cache.
        for round in 0..2 {
            for visit in ["document", "client-side", "head"] {
                let mut fresh = TestClient::new(app.router());
                let response = match visit {
                    "document" => fresh.get(path).await,
                    "client-side" => fresh.inertia_get(path).await,
                    _ => {
                        let request = testing::request(Method::HEAD, path)
                            .body(Body::empty())
                            .expect("request");
                        fresh.send(request).await
                    }
                };
                assert_eq!(response.status.as_u16(), *status, "{visit} {path}");
                assert_eq!(
                    cookies(&response),
                    Vec::<&str>::new(),
                    "{visit} {path}, round {round}"
                );
            }
        }
    }
    assert_eq!(sessions(&db).await, 0, "a page view stored a session");
    assert!(
        app.context().pages.stats().hits > 0,
        "some came from the cache"
    );
}

/// The policy of a public page is what it was, and a page (from the cache or not) holds no
/// token of a visitor who has one.
#[corlith_db::test]
async fn a_public_page_holds_nothing_of_the_visitors_session(db: Db) {
    let app = site(db).await;
    let content = content(&app).await;
    for kind in CachedPage::ALL {
        let path = page_path(&content, *kind);
        let mut with_session = visitor(&app).await;
        let token = with_session.cookie(XSRF_COOKIE).expect("token").to_owned();
        let session = with_session.cookie(SESSION_COOKIE).expect("id").to_owned();
        let own = with_session.inertia_get(&path).await;
        let other = TestClient::new(app.router()).inertia_get(&path).await;
        for response in [&own, &other] {
            assert_eq!(response.status, StatusCode::OK);
            assert!(!response.text().contains(&token), "{path} holds a token");
            assert!(!response.text().contains(&session), "{path} holds an id");
            let policy = response.header("cache-control").expect("a policy");
            assert!(
                policy
                    .split(", ")
                    .any(|d| d == "private" || d == "no-store"),
                "{path}: {policy}"
            );
        }
        assert_eq!(own.text(), other.text(), "{path} differs by session");
    }
}

/// Each account form, opened by a visitor who has no cookie yet (as a document and by a
/// client-side visit from a public page), can be submitted.
#[corlith_db::test]
async fn a_visitor_without_cookies_can_submit_every_account_form(db: Db) {
    let app = site(db.clone()).await;
    let account = user(app.context(), "alice", &[]).await;
    let token = format!("{}.{}", Uuid::now_v7(), "a".repeat(64));
    let forms = [
        (
            "/login",
            json!({ "identifier": "alice", "password": PASSWORD }),
            "/",
        ),
        ("/register", json!({ "email": "new@example.com" }), "/login"),
        (
            "/forgot-password",
            json!({ "email": "alice@example.com" }),
            "/login",
        ),
        (
            "/verify",
            json!({ "token": token, "username": "x", "password": "p", "password_confirmation": "q" }),
            "/verify",
        ),
        (
            "/reset-password",
            json!({ "token": token, "password": "p", "password_confirmation": "q" }),
            "/reset-password",
        ),
    ];
    for (path, body, next) in &forms {
        for client_side in [false, true] {
            let what = format!("{path}, client-side {client_side}");
            let mut fresh = TestClient::new(app.router());
            let home = fresh.get("/").await;
            assert_eq!(cookies(&home), Vec::<&str>::new(), "{what}");
            let form = if client_side {
                fresh.inertia_get(path).await
            } else {
                fresh.get(path).await
            };
            assert_eq!(form.status, StatusCode::OK, "{what}");
            assert_starts_a_session(&form, &what);
            let answer = post(&mut fresh, path, body.clone(), path).await;
            assert!(answer.status.is_redirection(), "{what}: {}", answer.status);
            let location = answer.location().expect("a location").to_owned();
            assert!(location.starts_with(next), "{what}: to {location}");
            // What the answer left in the session is shown by the next page.
            let shown = fresh.follow(&answer, true).await.page();
            match *path {
                "/login" => assert_eq!(shown.props["auth"]["user"]["id"], json!(account.id)),
                "/register" | "/forgot-password" => {
                    assert!(shown.flash.is_some(), "{what}: the message is shown");
                }
                _ => assert!(
                    shown.props["errors"]["password_confirmation"].is_string(),
                    "{what}: {}",
                    shown.props["errors"]
                ),
            }
        }
    }
}

/// Without a session there is no token to match: nothing a visitor (or another site) sends
/// stands in for one, and the refusal itself hands out the token a retry needs.
#[corlith_db::test]
async fn a_post_without_a_session_is_refused_whatever_it_carries(db: Db) {
    let app = site(db).await;
    user(app.context(), "alice", &[]).await;
    let body = json!({ "identifier": "alice", "password": PASSWORD });
    let login = |header: Option<&str>| {
        let mut request = testing::inertia(Method::POST, "/login", None)
            .header("content-type", "application/json");
        if let Some(header) = header {
            request = request.header("x-xsrf-token", header);
        }
        request.body(Body::from(body.to_string())).expect("request")
    };
    // A header alone; a header matching a cookie the sender chose; the same with a session id
    // of the sender's choosing; an empty pair.
    let guess = "g".repeat(43);
    let forged = "AAAAAAAAAAAAAAAAAAAAAA";
    for (header, xsrf, session) in [
        (None, None, None),
        (Some(guess.as_str()), None, None),
        (Some(guess.as_str()), Some(guess.as_str()), None),
        (Some(guess.as_str()), Some(guess.as_str()), Some(forged)),
        (Some(""), Some(""), None),
    ] {
        let mut client = TestClient::new(app.router());
        client.get("/").await;
        if let Some(value) = xsrf {
            client.set_cookie(XSRF_COOKIE, value);
        }
        if let Some(value) = session {
            client.set_cookie(SESSION_COOKIE, value);
        }
        let refused = client.send_without_xsrf(login(header)).await;
        let what = format!("header {header:?}, cookie {xsrf:?}, session {session:?}");
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{what}");
        assert_inertia_component(&refused, "Error");
        assert_starts_a_session(&refused, &what);
        assert_ne!(client.cookie(XSRF_COOKIE), Some(guess.as_str()), "{what}");
        assert_ne!(client.cookie(SESSION_COOKIE), Some(forged), "{what}");
        let retried = client.send(login(None)).await;
        assert_eq!(retried.status, StatusCode::FOUND, "{what}: the retry");
    }
}

/// A session cookie naming no live session is dropped, with the token that went with it, and
/// is never adopted by the session a form starts.
#[corlith_db::test]
async fn a_dead_session_cookie_is_dropped_and_never_adopted(db: Db) {
    let app = site(db.clone()).await;
    user(app.context(), "alice", &[]).await;
    for dead in ["AAAAAAAAAAAAAAAAAAAAAA", "not a session id", ""] {
        let mut client = TestClient::new(app.router());
        client.set_cookie(SESSION_COOKIE, dead);
        client.set_cookie(XSRF_COOKIE, "stale");
        let before = sessions(&db).await;
        let page = client.get("/").await;
        assert_eq!(page.status, StatusCode::OK);
        assert_eq!(client.cookie(SESSION_COOKIE), None, "{dead:?} is removed");
        assert_eq!(client.cookie(XSRF_COOKIE), None, "with its token");
        assert_eq!(sessions(&db).await, before, "nothing is stored for it");
        assert_eq!(cookies(&client.get("/").await), Vec::<&str>::new());

        // Straight to the form with the dead cookies.
        client.set_cookie(SESSION_COOKIE, dead);
        client.set_cookie(XSRF_COOKIE, "stale");
        assert_starts_a_session(&client.get("/login").await, "the form");
        let started = client.cookie(SESSION_COOKIE).expect("started").to_owned();
        assert_ne!(started, dead);
        assert_ne!(client.cookie(XSRF_COOKIE), Some("stale"));
        let body = json!({ "identifier": "alice", "password": PASSWORD });
        let answer = post(&mut client, "/login", body, "/login").await;
        assert_redirect(&answer, 302, "/");
        let signed_in = client.cookie(SESSION_COOKIE).expect("signed in");
        assert_ne!(signed_in, started, "the id changes at sign-in");
        // The id from before the sign-in names nothing.
        let mut old = TestClient::new(app.router());
        old.set_cookie(SESSION_COOKIE, &started);
        let shown = old.get("/").await.page();
        assert_eq!(shown.props["auth"]["user"], Value::Null);
    }
}

/// What starts a session besides a form: the page a visitor was sent to sign in from.
#[corlith_db::test]
async fn the_page_a_visitor_was_going_to_is_remembered(db: Db) {
    let app = site(db).await;
    admin(app.context()).await;
    let mut client = TestClient::new(app.router());
    client.get("/").await;
    let sent_away = client.get("/admin/people").await;
    assert_redirect(&sent_away, 302, "/login");
    client.follow(&sent_away, false).await;
    let body = json!({ "identifier": "root", "password": PASSWORD });
    let answer = post(&mut client, "/login", body, "/login").await;
    assert_redirect(&answer, 302, "/admin/people");
}

/// Someone signed in keeps their session and token on public pages, can sign out from one, and
/// signing out ends that session.
#[corlith_db::test]
async fn signed_in_people_keep_their_session_on_public_pages(db: Db) {
    let app = site(db).await;
    let content = content(&app).await;
    let mut client = login(&app, "ada").await;
    let session = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    for kind in CachedPage::ALL {
        let path = page_path(&content, *kind);
        let response = client.inertia_get(&path).await;
        assert_eq!(response.status, StatusCode::OK, "{path}");
        assert!(response.page().props["auth"]["user"].is_object(), "{path}");
        assert_eq!(client.cookie(SESSION_COOKIE), Some(session.as_str()));
        assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()));
    }
    // A lost token cookie comes back with the next page, public or not.
    client.remove_cookie(XSRF_COOKIE);
    client.inertia_get("/").await;
    assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()));

    let answer = post(&mut client, "/logout", json!({}), "/").await;
    assert_redirect(&answer, 302, "/");
    assert_ne!(
        client.cookie(XSRF_COOKIE),
        Some(token.as_str()),
        "a new token"
    );
    let home = client.follow(&answer, true).await.page();
    assert_eq!(home.props["auth"]["user"], Value::Null);
    assert!(home.clear_history, "the browser's history is cleared");
    let mut old = TestClient::new(app.router());
    old.set_cookie(SESSION_COOKIE, &session);
    let shown = old.get("/").await.page();
    assert_eq!(shown.props["auth"]["user"], Value::Null);
}

/// The sign-in page is where a session ended elsewhere (a changed password) is found out:
/// making the page ends it, and the form on it works all the same.
#[corlith_db::test]
async fn the_form_works_when_its_own_page_ends_the_session(db: Db) {
    let app = site(db).await;
    let alice = user(app.context(), "alice", &[]).await;
    let mut client = sign_in(&app, "alice").await;
    let ended = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    app.context()
        .users
        .end_sessions(&corlith_auth::testing::authorized(), alice.id)
        .await
        .expect("ended");
    let form = client.inertia_get("/login").await;
    assert_eq!(form.page().props["auth"]["user"], Value::Null);
    assert!(form.page().clear_history);
    assert_starts_a_session(&form, "the form");
    assert_ne!(client.cookie(XSRF_COOKIE), Some(ended.as_str()));
    let body = json!({ "identifier": "alice", "password": PASSWORD });
    let answer = post(&mut client, "/login", body, "/login").await;
    assert_redirect(&answer, 302, "/");
}

/// Whether `client` holds both cookies or neither, and the token of its session when both: a
/// sign-in is refused for its password, not for its token.
async fn assert_holds_a_pair_or_nothing(client: &mut TestClient, what: &str) {
    let (session, token) = (client.cookie(SESSION_COOKIE), client.cookie(XSRF_COOKIE));
    assert_eq!(session.is_some(), token.is_some(), "{what}");
    if token.is_some() {
        let body = json!({ "identifier": "alice", "password": "wrong" });
        let answer = post(client, "/login", body, "/login").await;
        assert_redirect(&answer, 303, "/login");
    }
}

/// Review 46 AM2: a session that ends outside the page's own handler (an error page's shared
/// props, a web API request) takes its token along, and a token left over alone is removed by
/// the web API too.
#[corlith_db::test]
async fn a_token_never_outlives_a_session_ended_by_an_error_or_the_web_api(db: Db) {
    let app = app_with(db, |builder| {
        builder
            .database_sessions()
            .settings(|settings| settings.api.enabled = true)
    })
    .await;
    let alice = user(app.context(), "alice", &[]).await;
    for path in [
        "/no-such-page",
        "/content/not-an-id",
        "/plugins/none/",
        "/api/v1/me",
        "/api/v1/no-such-route",
    ] {
        let mut client = sign_in(&app, "alice").await;
        let ended = client.cookie(XSRF_COOKIE).expect("token").to_owned();
        app.context()
            .users
            .end_sessions(&corlith_auth::testing::authorized(), alice.id)
            .await
            .expect("ended");
        client.get(path).await;
        assert_ne!(client.cookie(XSRF_COOKIE), Some(ended.as_str()), "{path}");
        assert_holds_a_pair_or_nothing(&mut client, path).await;
    }
    for (path, session) in [
        ("/api/v1/me", None),
        ("/api/v1/me", Some("AAAAAAAAAAAAAAAAAAAAAA")),
        ("/api/v1/no-such-route", None),
    ] {
        let mut client = TestClient::new(app.router());
        client.set_cookie(XSRF_COOKIE, "stale");
        if let Some(session) = session {
            client.set_cookie(SESSION_COOKIE, session);
        }
        client.get(path).await;
        assert_eq!(client.cookie(XSRF_COOKIE), None, "{path}, {session:?}");
        assert_eq!(client.cookie(SESSION_COOKIE), None, "{path}, {session:?}");
    }
    // Someone signed in keeps both through the web API.
    let mut client = sign_in(&app, "alice").await;
    let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    assert_eq!(client.get("/api/v1/me").await.status, StatusCode::OK);
    assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()));
}

/// Review 46 AM4: a plugin's page with text, links and a form that is a `GET` holds nothing to
/// post, so it sets no cookie and stores no session.
#[corlith_db::test]
async fn a_plugins_page_without_a_posting_form_sets_no_cookie(db: Db) {
    let app = app_with(db.clone(), |builder| {
        builder
            .database_sessions()
            .settings(|settings| settings.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    let manifest = "id = \"reading\"\nname = \"Reading\"\nversion = \"1.0.0\"\n\
                    api_version = \"0.3\"\n\n\
                    [[routes]]\nmethod = \"GET\"\npath = \"ui-reading\"\n\
                    permission = \"plugin.reading.view\"\n\n\
                    [[permissions]]\nid = \"plugin.reading.view\"\ntitle = \"Read\"\n\
                    restricted = false\n";
    let wasm = corlith_plugin::testing::example_guest("hostile").unwrap_or_else(|e| panic!("{e}"));
    let package = Package::new(manifest.as_bytes().to_vec(), wasm)
        .expect("valid package")
        .to_archive()
        .expect("archive");
    let (operator, id) = (Actor::testing_operator(), name("reading"));
    plugins::install(ctx, &operator, &package)
        .await
        .expect("installed");
    let consent = ctx
        .plugins
        .review(&id)
        .await
        .expect("review")
        .consent_sha256;
    plugins::enable(ctx, &operator, None, &id, [].into(), &consent, &[])
        .await
        .expect("enabled");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            corlith_auth::ANONYMOUS_ROLE,
            "plugin.reading.view",
        )
        .await
        .expect("granted");
    for client_side in [false, true] {
        let mut client = TestClient::new(app.router());
        let path = "/plugins/reading/ui-reading";
        let response = if client_side {
            client.inertia_get(path).await
        } else {
            client.get(path).await
        };
        assert_eq!(response.status, StatusCode::OK);
        let page = assert_inertia_component(&response, "Admin/Plugins/Page");
        let shown = page.props["document"]["body"].to_string();
        for part in ["\"text\"", "\"link\"", "\"form\"", "\"GET\""] {
            assert!(shown.contains(part), "no {part} in {shown}");
        }
        assert_eq!(cookies(&response), Vec::<&str>::new(), "{client_side}");
    }
    assert_eq!(sessions(&db).await, 0);
}

/// A plugin's public page: its form works for a visitor without cookies, and an answer of the
/// plugin that is no form starts nothing.
#[corlith_db::test]
async fn a_plugins_public_form_works_and_its_other_answers_set_nothing(db: Db) {
    let app = app_with(db.clone(), |builder| {
        builder
            .database_sessions()
            .settings(|settings| settings.plugins.allow_unsigned = true)
    })
    .await;
    let ctx = app.context();
    let title = "title = \"View the hello page\"\n";
    let manifest =
        std::fs::read_to_string(corlith_plugin::testing::examples_dir().join("hello/plugin.toml"))
            .expect("manifest")
            .replace("\r\n", "\n");
    assert!(manifest.contains(title));
    let manifest = manifest.replace(title, &format!("{title}restricted = false\n"))
        + "\n[[routes]]\nmethod = \"GET\"\npath = \"raw\"\npermission = \"plugin.hello.view\"\n";
    let wasm = corlith_plugin::testing::example_guest("hello").unwrap_or_else(|e| panic!("{e}"));
    let package = Package::new(manifest.into_bytes(), wasm)
        .expect("valid package")
        .to_archive()
        .expect("archive");
    let (operator, id) = (Actor::testing_operator(), name("hello"));
    plugins::install(ctx, &operator, &package)
        .await
        .expect("installed");
    let review = ctx.plugins.review(&id).await.expect("review");
    let granted = ["log", "kv"].map(|c| c.parse().expect("capability")).into();
    plugins::enable(
        ctx,
        &operator,
        None,
        &id,
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
    for permission in ["plugin.hello.view", "plugin.hello.greet"] {
        ctx.roles
            .grant(
                &corlith_auth::testing::authorized(),
                corlith_auth::ANONYMOUS_ROLE,
                permission,
            )
            .await
            .expect("granted");
    }

    let mut client = TestClient::new(app.router());
    for path in ["/", "/plugins/hello", "/plugins/hello/raw"] {
        assert_eq!(
            cookies(&client.get(path).await),
            Vec::<&str>::new(),
            "{path}"
        );
    }
    assert_eq!(sessions(&db).await, 0);
    let form = client.inertia_get("/plugins/hello/").await;
    assert_inertia_component(&form, "Admin/Plugins/Page");
    assert_starts_a_session(&form, "the form's page");
    let path = "/plugins/hello/greet";
    let page = form.page();
    let nodes = page.props["document"]["body"].as_array();
    let ticket = nodes
        .into_iter()
        .flatten()
        .find_map(|node| node["ticket"].as_str());
    let greeting = json!({ "name": "Ada", "_ticket": ticket.expect("the form's ticket") });
    let request = testing::inertia(Method::POST, path, client.version())
        .header("content-type", "application/json")
        .body(Body::from(greeting.to_string()))
        .expect("request");
    let refused = client.clone().send_without_xsrf(request).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let saved = post(&mut client, path, greeting, "/plugins/hello/").await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.page().props["document"]["title"], json!("Saved"));
}
