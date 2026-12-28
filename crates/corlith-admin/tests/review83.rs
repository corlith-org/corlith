//! Attacks of the eighty-third review through HTTP, on every backend: design sheets on pages that
//! take a password, the zones of error pages kept by what an address matches, what the job pages
//! show of a request that waits, whose the choice about update mail is, forms of 2 MiB, and
//! plugins' names in the menu.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::{Body, Bytes};
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::Principal;
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_display::{Component, LabelPlacement, Presentation};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::PageStyles;
use corlith_http::inertia::Page;
use corlith_http::testing::{TestClient, TestResponse, inertia};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::Actor;
use corlith_kernel::themes::ThemeStyles;
use corlith_kernel::{App, AppContext, MenuRegistry};
use corlith_mail::SendError;
use corlith_mail::testing::MemoryTransport;
use corlith_plugin::MainPage;
use serde_json::{Value, json};

const BASE: &str = "http://localhost:8080";

async fn app_with_mail(db: Db) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Open)
    })
    .await;
    (app, sent)
}

async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// The `token=` of the link to `page` in the text of `email`.
fn token_in(email: &corlith_mail::Email, page: &str) -> String {
    let text = email.text.as_deref().expect("text body");
    let link = format!("{BASE}{page}?token=");
    let start = text
        .find(&link)
        .unwrap_or_else(|| panic!("no {page} link in {text}"));
    let token = text[start + link.len()..].split_whitespace().next();
    token.expect("a token").to_owned()
}

// ---------------------------------------------------------------------------------------------
// A design's sheet and the pages that take a password
// ---------------------------------------------------------------------------------------------

fn designed(words: &str) -> Value {
    json!({
        "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": words }] }],
        "design": { "version": 1, "parts": { "p": { "styles": { "self": { "base": {
            "text_colour": { "hex": "#aa0000" },
        } } } } } },
    })
}

async fn create(ctx: &AppContext, kind: (&str, &str), title: &str, fields: Value) -> Entity {
    let mut data = EntityData::new(title).published(true);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name(kind.0), name(kind.1), data),
        RevisionMeta::default(),
    ))
    .await
    .expect("created")
}

/// A block type whose body can be designed, and a designed block in a zone of every page.
async fn a_designed_piece_everywhere(app: &App) {
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let kind = Subtype::new(name("block"), name("basic"), "basic").with_field(
        FieldDefinition::new(name("body"), "Body", name("composition"))
            .settings(json!({ "design": true })),
    );
    ctx.entity_access
        .create_subtype(&operator, kind.clone())
        .await
        .expect("subtype");
    let mut presentation = Presentation::default_for(&kind, &name("full"), ctx.display.registry());
    presentation
        .hidden
        .retain(|hidden| hidden.as_str() != "body");
    presentation.components = vec![Component {
        field: name("body"),
        presenter: name("composition"),
        settings: json!({}),
        label: LabelPlacement::None,
        section: None,
    }];
    corlith_kernel::display::save_presentation(ctx, &operator, presentation)
        .await
        .expect("presentation");
    let piece = create(
        ctx,
        ("block", "basic"),
        "Notice",
        json!({ "body": designed("Closed on Mondays") }),
    )
    .await;
    let witness = corlith_auth::testing::authorized();
    for role in ["anonymous", "authenticated"] {
        let granted = ctx.roles.grant(&witness, role, "block.view_published");
        granted.await.expect("granted");
    }
    let mut root = login(app, "root").await;
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/placements",
        json!({ "placements": [
            { "id": "notice", "zone": "feature", "piece": { "kind": "content", "item": piece.id } },
        ] }),
        "/admin/placements",
    )
    .await;
    assert_redirect(&response, 303, "/admin/placements");
}

/// Every page that asks for a password shows the designed piece in its zone and is sent none of
/// the design's sheets, in the props or in the document a browser loads.
#[corlith_db::test]
async fn a_designs_sheet_reaches_no_page_that_takes_a_password(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    admin(ctx).await;
    user(ctx, "ann", &[]).await;
    a_designed_piece_everywhere(&app).await;
    let mut anyone = visitor(&app).await;

    // The piece does bring its sheet where it may.
    let home = anyone.get("/").await.text();
    assert!(
        home.contains("<link rel=\"stylesheet\" href=\"/design-styles/"),
        "the design is drawn"
    );

    // A link to choose a password by, and one to confirm a sign-up by.
    post(
        &mut anyone,
        "/forgot-password",
        json!({ "email": "ann@example.com" }),
    )
    .await;
    post(
        &mut anyone,
        "/register",
        json!({ "email": "new@example.com" }),
    )
    .await;
    deliver(ctx).await;
    let reset = sent.last_to("ann@example.com").expect("a reset");
    let reset = token_in(&reset, "/reset-password");
    let verify = sent.last_to("new@example.com").expect("a confirmation");
    let verify = token_in(&verify, "/verify");

    let mut hers = sign_in(&app, "ann").await;
    let public = [
        "/login".to_owned(),
        "/register".to_owned(),
        "/forgot-password".to_owned(),
        format!("/reset-password?token={reset}"),
        format!("/verify?token={verify}"),
    ];
    let mut seen = Vec::new();
    for (client, paths) in [
        (&mut anyone, &public[..]),
        (&mut hers, &["/account/address".to_owned()][..]),
    ] {
        for path in paths {
            let response = client.inertia_get(path).await;
            assert_eq!(response.status, StatusCode::OK, "{path}");
            let page = response.page();
            assert!(
                page.component.starts_with("Auth/"),
                "{path}: {}",
                page.component
            );
            assert_eq!(
                page.props["theme"]["pieces"]["feature"][0]["id"], "notice",
                "{path} shows the piece"
            );
            assert_eq!(page.props.get("page_styles"), None, "{path}");
            let document = client.get(path).await.text();
            for link in document.split("<link ").skip(1) {
                let link = link.split('>').next().unwrap_or_default();
                assert!(
                    !link.contains("/design-styles/"),
                    "{path} links a design: {link}"
                );
            }
            seen.push(page.component);
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            "Auth/Address",
            "Auth/ForgotPassword",
            "Auth/Login",
            "Auth/Register",
            "Auth/ResetPassword",
            "Auth/Verify",
        ]
    );
}

/// The second guard, for a page that says `page_styles` all the same (a handler of `page.props`,
/// a later change): the document of no account page links a design's sheet.
#[test]
fn the_document_of_an_account_page_links_no_design_whatever_the_page_says() {
    let page = |component: &str| -> Page {
        serde_json::from_value(json!({
            "component": component,
            "props": {
                "theme": { "tokens": "/theme-tokens/t/a.css", "stylesheets": ["/theme-assets/t/b/x.css"] },
                "page_styles": { "sheets": ["/design-styles/site/d.css", "/design-styles/c/e.css"] },
            },
            "url": "/",
            "version": "",
        }))
        .expect("a page")
    };
    let designs = |component: &str| {
        let sheets = ThemeStyles.stylesheets(&page(component));
        sheets
            .iter()
            .filter(|sheet| sheet.starts_with("/design-styles/"))
            .count()
    };
    assert_eq!(designs("Site/Home"), 2);
    for component in [
        "Auth/Login",
        "Auth/Register",
        "Auth/ForgotPassword",
        "Auth/ResetPassword",
        "Auth/Verify",
        "Auth/SignInLink",
        "Auth/Address",
        "Auth/ConfirmAddress",
        "Auth/TwoStep",
        "Auth/Pass",
        "Admin/Dashboard",
    ] {
        assert_eq!(designs(component), 0, "{component}");
    }
}

// ---------------------------------------------------------------------------------------------
// The zones of error pages
// ---------------------------------------------------------------------------------------------

fn text(id: &str, words: &str, conditions: Value) -> Value {
    json!({ "id": id, "zone": "feature", "title": "", "piece": { "kind": "text", "text": words }, "conditions": conditions })
}

async fn missing(client: &mut TestClient, path: &str) -> Vec<String> {
    let response = client.inertia_get(path).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    let page = response.page();
    assert_eq!(page.component, "Error", "{path}");
    let pieces = page.props["theme"]["pieces"]["feature"].as_array().cloned();
    let pieces = pieces.unwrap_or_default();
    let ids = pieces.iter().filter_map(|piece| piece["id"].as_str());
    ids.map(str::to_owned).collect()
}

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

/// An attacker asks for hundreds of addresses made to match the conditions in every way they
/// can. Each address is shown exactly what it matches, a role's pieces go to nobody else in
/// either order, and the entries kept are as many as there are ways to match, not addresses.
#[corlith_db::test]
async fn a_flood_of_addresses_keeps_as_many_zones_as_there_are_ways_to_match(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    user(ctx, "ann", &[]).await;
    let mut root = login(&app, "root").await;
    let placements = json!([
        text("all", "Everywhere", json!({})),
        text("a", "Below a", json!({ "paths": ["/a/*"] })),
        text("ab", "Below a/b", json!({ "paths": ["/a/b/*"] })),
        text("abc", "Below a/b/c", json!({ "paths": ["/a/b/c/*"] })),
        text(
            "not-a",
            "Not below a",
            json!({ "paths": ["/a/*"], "exclude_paths": true })
        ),
        text("x", "At x only", json!({ "paths": ["/x"] })),
        text(
            "members",
            "For members",
            json!({ "roles": ["authenticated"] })
        ),
        text("guests", "For guests", json!({ "roles": ["anonymous"] })),
        text(
            "errors",
            "On error pages",
            json!({ "page_kinds": ["error"] })
        ),
        text(
            "home",
            "On the front page",
            json!({ "page_kinds": ["home"] })
        ),
    ]);
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/placements",
        json!({ "placements": placements }),
        "/admin/placements",
    )
    .await;
    assert_redirect(&response, 303, "/admin/placements");

    let expected = |path: &str, member: bool| -> Vec<String> {
        let below = |prefix: &str| path == prefix || path.starts_with(&format!("{prefix}/"));
        let mut ids = vec!["all"];
        if below("/a") {
            ids.push("a");
        }
        if below("/a/b") {
            ids.push("ab");
        }
        if below("/a/b/c") {
            ids.push("abc");
        }
        if !below("/a") {
            ids.push("not-a");
        }
        if path == "/x" {
            ids.push("x");
        }
        ids.push(if member { "members" } else { "guests" });
        ids.push("errors");
        ids.into_iter().map(str::to_owned).collect()
    };
    let mut hers = sign_in(&app, "ann").await;
    let mut anyone = visitor(&app).await;
    let before = kept(ctx).await;
    let stems = [
        "/a", "/a/b", "/a/b/c", "/x", "/y", "/a/b/c/d", "/ab", "/a/bc",
    ];
    for round in 0..40 {
        for stem in stems {
            let path = match round {
                0 => stem.to_owned(),
                _ => format!("{stem}/{round}-{}", round * 7919 % 1013),
            };
            // The member first on even rounds, the visitor first on odd ones.
            if round % 2 == 0 {
                assert_eq!(
                    missing(&mut hers, &path).await,
                    expected(&path, true),
                    "{path}"
                );
            }
            assert_eq!(
                missing(&mut anyone, &path).await,
                expected(&path, false),
                "{path}"
            );
            if round % 2 == 1 {
                assert_eq!(
                    missing(&mut hers, &path).await,
                    expected(&path, true),
                    "{path}"
                );
            }
        }
    }
    // 320 addresses each, and five ways to match: not below a (with and without x), below a,
    // below a/b, below a/b/c.
    assert_eq!(kept(ctx).await - before, 5);
}

// ---------------------------------------------------------------------------------------------
// What the job pages show of a request that waits
// ---------------------------------------------------------------------------------------------

/// The mail server is away. A reset was asked for an account and for nobody's address. The list
/// of jobs and the page of each, as an administrator of jobs sees them, name no address and no
/// account.
#[corlith_db::test]
async fn the_job_pages_name_nobody_whose_request_waits(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let ann = user(ctx, "ann", &[]).await;
    for _ in 0..50 {
        sent.fail_next(SendError::transient("connection refused"));
    }
    let mut anyone = visitor(&app).await;
    post(
        &mut anyone,
        "/forgot-password",
        json!({ "email": "ann@example.com" }),
    )
    .await;
    post(
        &mut anyone,
        "/forgot-password",
        json!({ "email": "nobody@example.com" }),
    )
    .await;
    post(
        &mut anyone,
        "/register",
        json!({ "email": "ann@example.com" }),
    )
    .await;
    deliver(ctx).await;
    assert_eq!(sent.sent().len(), 0);

    let mut root = sign_in(&app, "root").await;
    let list = page(&mut root, "/admin/jobs", "Admin/Jobs/Index").await;
    let jobs = list.props["jobs"]["items"]
        .as_array()
        .expect("jobs")
        .clone();
    assert!(jobs.len() >= 3, "{jobs:?}");
    let mut waiting = 0;
    for job in &jobs {
        let path = format!("/admin/jobs/{}", job["id"].as_str().expect("id"));
        let one = page(&mut root, &path, "Admin/Jobs/Show").await;
        for shown in [
            job.to_string(),
            Value::Object(one.props.clone()).to_string(),
        ] {
            let own = shown.replace("root@example.com", "");
            assert!(!own.contains("example.com"), "{own}");
            assert!(!own.contains(&ann.id.to_string()), "{own}");
            assert!(!own.contains("credential_epoch"), "{own}");
        }
        waiting += usize::from(job["state"] == "pending");
    }
    // Info: that two of the three found an account is seen by their state.
    assert_eq!(waiting, 2);
}

// ---------------------------------------------------------------------------------------------
// BX3: the choice about update mail, through the pages
// ---------------------------------------------------------------------------------------------

#[corlith_db::test]
async fn bx3_a_stranger_does_not_choose_update_mail_for_somebody_elses_address(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let mut stranger = visitor(&app).await;
    let ticked = json!({ "email": "victim@example.com", "updates_opt_in": true });
    let response = post(&mut stranger, "/register", ticked).await;
    assert_redirect(&response, 302, "/login");
    deliver(ctx).await;

    // The owner of the address signs up, and leaves the box as it is: empty.
    let mut owner = visitor(&app).await;
    let unticked = json!({ "email": "victim@example.com", "updates_opt_in": false });
    let response = post(&mut owner, "/register", unticked).await;
    assert_redirect(&response, 302, "/login");
    deliver(ctx).await;
    let mail = sent.last_to("victim@example.com").expect("a confirmation");
    let token = token_in(&mail, "/verify");
    let chosen = json!({
        "token": token, "username": "victim",
        "password": "a brand new passphrase 42", "password_confirmation": "a brand new passphrase 42",
    });
    let response = post(&mut owner, "/verify", chosen).await;
    assert_redirect(&response, 302, "/login");
    let account = ctx.users.find_by_email("victim@example.com").await;
    let account = account.expect("reads").expect("there");
    assert_eq!(account.status, corlith_auth::UserStatus::Active);
    let stored = ctx.users.updates_opt_in(account.id).await.expect("reads");
    assert!(
        !stored,
        "the account is recorded as having asked for update mail"
    );
}

// ---------------------------------------------------------------------------------------------
// Forms
// ---------------------------------------------------------------------------------------------

/// A body of `bytes` in parts of 1 KiB, and how many of them were asked for.
fn counted(bytes: usize) -> (Body, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let parts = (0..bytes / 1024).map(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok::<_, std::io::Error>(Bytes::from(vec![b' '; 1024]))
    });
    (Body::from_stream(futures::stream::iter(parts)), asked)
}

/// Who has 2 MiB read: any account that is signed in, whatever it may do, and nobody else. A
/// small form of a visitor is read to its 64 KiB and then dropped, not held.
#[corlith_db::test]
async fn two_megabytes_are_read_for_an_account_and_for_nobody_else(db: Db) {
    let (app, _) = app_with_mail(db).await;
    let ctx = app.context();
    admin(ctx).await;
    user(ctx, "ann", &[]).await;
    let large = "/admin/structure/content";
    let ask = |client: &TestClient, path: &str, bytes: usize| {
        let (body, asked) = counted(bytes);
        let request = inertia(Method::POST, path, client.version())
            .header("content-type", "application/json")
            .body(body)
            .expect("a request");
        (request, asked)
    };
    // An account without any permission: read whole, then refused.
    let mut hers = sign_in(&app, "ann").await;
    let (request, asked) = ask(&hers, large, 2 * 1024 * 1024);
    let response = hers.send(request).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2048,
        "Info: read before the permission"
    );
    // A visitor: nothing of a large form.
    let mut anyone = visitor(&app).await;
    let (request, asked) = ask(&anyone, large, 2 * 1024 * 1024);
    let response = anyone.send(request).await;
    assert_redirect(&response, 302, "/login");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    // A visitor's small form that is too long: answered on the form.
    let (request, _) = ask(&anyone, "/forgot-password", 100 * 1024);
    let response = anyone.send(request).await;
    let errors = anyone.follow(&response, true).await.page().props["errors"].clone();
    assert!(errors["form"].to_string().contains("64 KB"), "{errors}");
}

// ---------------------------------------------------------------------------------------------
// BX4: a plugin's name in the menu (eighty-second review BW13)
// ---------------------------------------------------------------------------------------------

fn main_page(plugin: &str, label: &str) -> MainPage {
    MainPage {
        plugin: name(plugin),
        label: label.to_owned(),
        href: format!("/plugins/{plugin}/"),
        permission: format!("plugin.{plugin}.view"),
    }
}

/// The id stands beside every plugin's name "but one that says just the id". A plugin whose id is
/// another's but for an underscore says the other's id with its name.
#[test]
fn bx4_a_plugin_does_not_pass_for_one_whose_id_differs_by_an_underscore() {
    let menu = MenuRegistry::default();
    let reader = Principal::anonymous([
        "plugin.forms.view",
        "plugin.forms_.view",
        "plugin.f_orms.view",
        "plugin.web_forms.view",
        "plugin.webforms.view",
    ]);
    let mut passed = Vec::new();
    for (trap, name, honest, its_page) in [
        ("forms_", "Forms", "forms", "Contact"),
        ("f_orms", "forms", "forms", "Contact"),
        ("webforms", "Web forms", "web_forms", "Entries"),
        ("web_forms", "WEBFORMS", "webforms", "Entries"),
    ] {
        let pages = vec![main_page(trap, name), main_page(honest, its_page)];
        let tree = menu.grouped(&reader, pages);
        let labels: Vec<&str> = tree[0].children.iter().map(|l| l.label.as_str()).collect();
        if labels.contains(&name) {
            passed.push(format!(
                "`{trap}` is shown as \"{name}\" beside `{honest}`: {labels:?}"
            ));
        }
    }
    assert_eq!(passed, Vec::<String>::new());
}
