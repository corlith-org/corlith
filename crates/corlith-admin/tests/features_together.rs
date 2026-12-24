//! Review stages, site search, operational events and the fifteenth review's fixes, built
//! apart and tested together through HTTP, on every backend. Each test holds an invariant one
//! feature keeps that another could break: a pending version changes nothing anyone sees (no
//! address, no search result, no quoted word); a pending sign-in is anonymous on every new
//! page; the search page's address cannot be taken; the events log never stores a second
//! step's codes or a listing's continuation.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{Secret, time_step};
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::stages::items::{MoveRequest, Version};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{AppContext, EntityEdit};
use corlith_search::SearchSettings;
use serde_json::{Value, json};
use uuid::Uuid;

// ---------------------------------------------------------------------------------------
// The site: `report` in a stage set, searched, with generated aliases and a second language.

fn editorial() -> Value {
    json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true },
            { "name": "retired", "label": "Retired" }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true },
            { "name": "retire", "label": "Retire", "from": ["published"], "to": "retired",
              "note_required": true }
        ],
        "subtypes": ["report"]
    })
}

async fn site(ctx: &AppContext) {
    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report").with_field(
                FieldDefinition::new(name("body"), "Body", name("text")).per_language(true),
            ),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(editorial()).expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "report",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let settings: SearchSettings =
        serde_json::from_value(json!({ "fields": { "content.report": ["body"] } }))
            .expect("search settings");
    corlith_kernel::search::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("searched");
    let base = [
        "admin.access",
        "content.report.create",
        "content.report.edit_any",
        "content.view_published",
        "content.view_unpublished",
    ];
    let mut writer = base.to_vec();
    writer.push("stage_move.editorial.submit");
    role(ctx, "writer", &writer).await;
    let mut publisher = base.to_vec();
    publisher.extend([
        "stage_move.editorial.submit",
        "stage_move.editorial.publish",
    ]);
    role(ctx, "publisher", &publisher).await;
    user(ctx, "wanda", &["writer"]).await;
    user(ctx, "pete", &["publisher"]).await;
    admin(ctx).await;
    jobs(ctx).await;
}

/// Run every due job (search index updates, mail).
async fn jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs ran");
}

async fn as_user(ctx: &AppContext, username: &str) -> corlith_auth::Principal {
    let user = ctx
        .users
        .find_by_username(username)
        .await
        .expect("read")
        .expect("user");
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

fn edit(title: &str, body: &str) -> EntityEdit {
    let mut fields = serde_json::Map::new();
    fields.insert("body".into(), json!(body));
    EntityEdit {
        title: title.to_owned(),
        published: false,
        fields,
    }
}

/// Submit `id` (as wanda) and publish it (as pete): its latest version goes live.
async fn make_live(ctx: &AppContext, id: Uuid) -> Entity {
    for (who, mv) in [("wanda", "submit"), ("pete", "publish")] {
        let principal = as_user(ctx, who).await;
        let row = ctx.entities.get_raw(id).await.expect("row");
        ctx.entity_access
            .make_move(
                &principal,
                id,
                row.latest_revision_id(),
                Version::Latest,
                &MoveRequest::new(mv, ""),
            )
            .await
            .unwrap_or_else(|error| panic!("{mv}: {error:?}"));
    }
    let row = ctx.entities.get_raw(id).await.expect("row");
    assert!(row.status, "made live");
    row
}

/// A report written by wanda and made live.
async fn live_report(ctx: &AppContext, title: &str, body: &str) -> Entity {
    let wanda = as_user(ctx, "wanda").await;
    let draft = ctx
        .entity_access
        .create(&wanda, name("content"), name("report"), edit(title, body))
        .await
        .expect("draft");
    make_live(ctx, draft.id).await
}

/// Save `id` through the content form as `client` with a new title and body (no move): for a
/// published item, a pending version in the starting stage.
async fn form_save(client: &mut TestClient, id: Uuid, title: &str, body: &str) {
    let edit_page = format!("/admin/content/content/{id}/edit");
    let form = page(client, &edit_page, "Admin/Content/Form").await;
    let revision = form.props["entity"]["revision_id"].clone();
    let saved = send(
        client,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        json!({
            "title": title,
            "published": false,
            "fields": { "body": body },
            "entry_form": "default",
            "revision_id": revision,
        }),
        &edit_page,
    )
    .await;
    assert!(
        matches!(saved.status.as_u16(), 302 | 303),
        "{}",
        saved.text()
    );
}

/// The titles of a search page or the web API's search, as plain text.
fn found_titles(items: &Value) -> Vec<String> {
    items
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            item["title"]
                .as_array()
                .expect("segments")
                .iter()
                .map(|segment| segment["text"].as_str().expect("text"))
                .collect()
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Stages and paths.

/// A pending version's title named the item's generated alias: the content form wrote the
/// item's paths for the version it saved — for a published item in review stages, the
/// pending one — so an unreviewed (embargoed) title became the live item's address and left
/// a redirect at it, for the original and for a translation. The addresses follow the current
/// version; and a translation that was never live has no alias at all (fifteenth review F20,
/// "never published" under stages meaning never live), and search results name none.
#[corlith_db::test]
async fn attack_a_pending_version_cannot_name_the_items_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let report = live_report(ctx, "Harbour report", "Ships come and go.").await;
    assert_eq!(
        ctx.paths
            .alias_of("content", report.id)
            .await
            .expect("alias")
            .as_deref(),
        Some("/harbour-report")
    );

    // A translation in a stage that is not live: no alias in its language.
    let root = as_user(ctx, "root").await;
    let french = translation::add(
        ctx,
        &root,
        report.id,
        "fr",
        None,
        edit("Rapport secret", "Des navires."),
    )
    .await
    .expect("translated");
    assert!(!french.status);
    assert_eq!(french.stage.as_deref(), Some("draft"));
    assert_eq!(
        ctx.paths
            .alias_of_in("content", report.id, "fr")
            .await
            .expect("alias"),
        None,
        "a translation never live has an alias from its title"
    );
    let visitor_principal = ctx.access.principal_for(None).await.expect("anonymous");
    let addresses =
        corlith_kernel::listings::addresses(ctx, &visitor_principal, "content", &[report.id], "fr")
            .await
            .expect("addresses");
    let address = addresses
        .values()
        .next()
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(!address.contains("rapport"), "{address}");

    // The writer edits the live original through the form: a pending version.
    let mut wanda = login(&app, "wanda").await;
    form_save(&mut wanda, report.id, "Embargoed merger", "Secret plans.").await;
    let row = ctx.entities.get_raw(report.id).await.expect("row");
    assert_eq!(
        row.title, "Harbour report",
        "the row stays the live version"
    );
    assert!(row.pending.is_some(), "a pending version was written");
    assert_eq!(
        ctx.paths
            .alias_of("content", report.id)
            .await
            .expect("alias")
            .as_deref(),
        Some("/harbour-report"),
        "a pending version's title named the item's address"
    );
    let mut anonymous = visitor(&app).await;
    for path in ["/embargoed-merger", "/fr/embargoed-merger"] {
        let response = anonymous.get(path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(
        anonymous.get("/harbour-report").await.status,
        StatusCode::OK
    );

    // The translation goes live: it gets its alias then; a pending version of it does not
    // change it.
    make_live(ctx, french.id).await;
    assert_eq!(
        ctx.paths
            .alias_of_in("content", report.id, "fr")
            .await
            .expect("alias")
            .as_deref(),
        Some("/rapport-secret")
    );
    form_save(&mut wanda, french.id, "Fusion cachee", "Plans.").await;
    assert_eq!(
        ctx.paths
            .alias_of_in("content", report.id, "fr")
            .await
            .expect("alias")
            .as_deref(),
        Some("/rapport-secret"),
        "a pending translation's title named its address"
    );
    assert_eq!(
        anonymous.get("/fr/fusion-cachee").await.status,
        StatusCode::NOT_FOUND
    );

    // Once the pending version goes live, the address follows it.
    make_live(ctx, report.id).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", report.id)
            .await
            .expect("alias")
            .as_deref(),
        Some("/embargoed-merger")
    );
}

// ---------------------------------------------------------------------------------------
// Stages and search.

/// The search index holds current versions only: a pending version's words are never found,
/// counted or quoted — not on the search page, the web API or the admin content list, not
/// even for its own writer — until it goes live.
#[corlith_db::test]
async fn attack_a_pending_versions_words_cannot_be_found(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    site(ctx).await;
    let report = live_report(ctx, "Harbour report", "Ships come and go.").await;
    let mut wanda = login(&app, "wanda").await;
    form_save(
        &mut wanda,
        report.id,
        "Zanzibar merger",
        "Zanzibar terms agreed.",
    )
    .await;
    jobs(ctx).await;
    // A full rebuild reads the rows too.
    corlith_kernel::search::rebuild(ctx, None)
        .await
        .expect("rebuilt");

    let mut anonymous = visitor(&app).await;
    let mut pete = login(&app, "pete").await;
    for (who, client) in [
        ("anonymous", &mut anonymous),
        ("wanda", &mut wanda),
        ("pete", &mut pete),
    ] {
        let found = page(client, "/search?q=zanzibar", "Site/Search").await;
        assert_eq!(
            found.props["found"]["total"],
            json!(0),
            "{who}: a pending version's words were found"
        );
        let api = client.get("/api/v1/search?q=zanzibar").await;
        assert_eq!(api.status, StatusCode::OK, "{}", api.text());
        assert_eq!(api.json()["total"], json!(0), "{who}");
        // The live version is found, and only its words are quoted.
        let live = page(client, "/search?q=harbour", "Site/Search").await;
        assert_eq!(
            found_titles(&live.props["found"]["items"]),
            ["Harbour report"]
        );
        let quoted = serde_json::to_string(&live.props["found"]).expect("json");
        assert!(
            !quoted.to_lowercase().contains("zanzibar"),
            "{who}: {quoted}"
        );
    }
    let listed = page(
        &mut wanda,
        "/admin/content/content?text=zanzibar",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(listed.props["items"]["total"], json!(0));

    // Live: found.
    make_live(ctx, report.id).await;
    jobs(ctx).await;
    let found = page(&mut anonymous, "/search?q=zanzibar", "Site/Search").await;
    assert_eq!(
        found_titles(&found.props["found"]["items"]),
        ["Zanzibar merger"]
    );
}

// ---------------------------------------------------------------------------------------
// Two-step sign-in and the new pages.

fn code(secret: &Secret, offset: i64) -> String {
    format!(
        "{:06}",
        secret.code_at(time_step(chrono::Utc::now()) + offset)
    )
}

/// Give `user` an authenticator directly (as the gate would).
async fn enrol(ctx: &AppContext, user: Uuid) {
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    let witness = corlith_auth::testing::authorized();
    for _ in 0..3 {
        let setup = ctx
            .users
            .start_two_step(&witness, user, &key)
            .await
            .expect("setup started");
        if ctx
            .users
            .confirm_two_step(
                &witness,
                user,
                &setup.binding,
                &code(&setup.secret, -1),
                &key,
            )
            .await
            .is_ok()
        {
            return;
        }
    }
    panic!("could not enrol");
}

async fn password(client: &mut TestClient, username: &str) -> TestResponse {
    client
        .inertia_json(
            Method::POST,
            "/login",
            &json!({ "identifier": username, "password": PASSWORD }),
        )
        .await
}

/// A sign-in that still owes its second step (a code, or an enrolment code before a first
/// authenticator) is anonymous on the search page, the web API's search, the review stages'
/// pages, the review queue, the search settings and the events page.
#[corlith_db::test]
async fn a_pending_sign_in_is_anonymous_on_the_new_pages(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    site(ctx).await;
    let everything = [
        "admin.access",
        "content.view_published",
        "content.view_unpublished",
        "stages.administer",
        "search.administer",
        "events.view",
        "import.administer",
    ];
    role(ctx, "keeper", &everything).await;
    role(ctx, "marked", &everything).await;
    let kim = user(ctx, "kim", &["keeper"]).await;
    enrol(ctx, kim.id).await;
    user(ctx, "morgan", &["marked"]).await;
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        "marked",
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("role marked");
    let wanda = as_user(ctx, "wanda").await;
    ctx.entity_access
        .create(
            &wanda,
            name("content"),
            name("report"),
            edit("Quokka draft", "Unpublished quokka."),
        )
        .await
        .expect("draft");
    jobs(ctx).await;
    // Signed in fully, the account sees the draft and the pages.
    let mut full = login(&app, "wanda").await;
    let seen = page(&mut full, "/search?q=quokka", "Site/Search").await;
    assert_eq!(seen.props["found"]["total"], json!(1));

    for (username, next) in [
        ("kim", "/login/two-step"),
        ("morgan", "/login/two-step/setup"),
    ] {
        let mut pending = visitor(&app).await;
        assert_redirect(&password(&mut pending, username).await, 302, next);
        let found = page(&mut pending, "/search?q=quokka", "Site/Search").await;
        assert_eq!(found.props["found"]["total"], json!(0), "{username}");
        assert_eq!(found.props["auth"]["user"], Value::Null, "{username}");
        let api = pending.get("/api/v1/search?q=quokka").await;
        assert_eq!(api.status, StatusCode::OK, "{}", api.text());
        assert_eq!(api.json()["total"], json!(0), "{username}");
        for path in [
            "/admin/stages",
            "/admin/stages/editorial",
            "/admin/review",
            "/admin/search",
            "/admin/search/status",
            "/admin/events",
            "/admin/imports",
        ] {
            let response = pending.inertia_get(path).await;
            assert_ne!(
                response.status,
                StatusCode::OK,
                "{username}: {path} answered a pending sign-in"
            );
            assert!(
                !response.text().contains("Editorial review"),
                "{username}: {path}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// The search page's address.

/// `/search` is the search page's: no listing, alias or redirect can take it (or a path below
/// it), and a generated alias steps aside.
#[corlith_db::test]
async fn the_search_page_keeps_its_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for path in ["/search", "/search/more"] {
        let listing: corlith_listing::Listing = serde_json::from_value(json!({
            "name": "found", "label": "Found", "entity_type": "content", "subtypes": ["report"],
            "page": { "path": path, "title": "Found" },
        }))
        .expect("a listing");
        assert!(
            corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
                .await
                .is_err(),
            "a listing took {path}"
        );
        assert!(
            corlith_kernel::paths::save_redirect(
                ctx,
                &Actor::testing_operator(),
                None,
                path,
                "/",
                301
            )
            .await
            .is_err(),
            "a redirect took {path}"
        );
    }
    let item = live_report(ctx, "Search", "A report called Search.").await;
    let generated = ctx.paths.alias_of("content", item.id).await.expect("alias");
    assert_ne!(generated.as_deref(), Some("/search"));
    assert!(
        corlith_kernel::paths::set_alias(ctx, &Actor::testing_operator(), item.id, "/search")
            .await
            .is_err(),
        "an alias took /search"
    );
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, "/search?q=report", "Site/Search").await;
}

// ---------------------------------------------------------------------------------------
// Operational events.

/// The events log keeps warnings and errors from the logs: none of them may carry a mailed
/// enrolment code, a setup secret, recovery codes or a listing's continuation, whichever
/// path they take (a guard for later log lines; the capture layer is installed here as the
/// command line installs it).
#[corlith_db::test]
async fn stored_events_hold_no_second_step_codes_or_continuations(db: Db) {
    use tracing_subscriber::layer::SubscriberExt;
    let subscriber = tracing_subscriber::registry().with(corlith_kernel::events::CaptureLayer);
    let _guard = tracing::subscriber::set_default(subscriber);

    let transport = corlith_mail::testing::MemoryTransport::new();
    let mailbox = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .settings(|s| s.api.enabled = true)
    })
    .await;
    let ctx = app.context();
    site(ctx).await;
    // The layer is live: a warning of Corlith's own is captured.
    tracing::warn!(target: "corlith_admin::probe", "probe");

    // A first authenticator at sign-in: a mailed code (a wrong one first), the secret, the
    // recovery codes.
    role(ctx, "marked", &["admin.access"]).await;
    user(ctx, "morgan", &["marked"]).await;
    governance::update_role_with(
        ctx,
        &Actor::testing_operator(),
        "marked",
        corlith_auth::RoleUpdate::default(),
        Some(true),
    )
    .await
    .expect("role marked");
    let mut client = visitor(&app).await;
    assert_redirect(
        &password(&mut client, "morgan").await,
        302,
        "/login/two-step/setup",
    );
    jobs(ctx).await;
    let mails = mailbox.take();
    let mailed = mails
        .iter()
        .filter_map(|mail| mail.text.as_deref())
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
        .find(|word| word.len() == 19 && word.matches('-').count() == 3)
        .expect("a mailed code")
        .to_owned();
    let wrong = client
        .inertia_json(
            Method::POST,
            "/login/two-step/setup",
            &json!({ "otp": "ABCD-EFGH-JKLM-NPQR" }),
        )
        .await;
    assert_ne!(wrong.status, StatusCode::OK);
    let proved = client
        .inertia_json(
            Method::POST,
            "/login/two-step/setup",
            &json!({ "otp": mailed }),
        )
        .await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.text());
    let secret_text = proved.page().props["enrolment"]["secret"]
        .as_str()
        .expect("secret")
        .to_owned();
    let mut secrets = vec![mailed, secret_text.clone()];
    let secret = {
        const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let (mut bytes, mut buffer, mut bits) = (Vec::new(), 0_u32, 0);
        for c in secret_text.chars() {
            let value = u32::try_from(ALPHABET.find(c).expect("base32")).expect("fits");
            buffer = (buffer << 5) | value;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                bytes.push(u8::try_from((buffer >> bits) & 0xff).expect("a byte"));
            }
        }
        Secret::from_bytes(&bytes)
    };
    let done = client
        .inertia_json(
            Method::POST,
            "/login/two-step/setup",
            &json!({ "otp": code(&secret, 0) }),
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    let codes = done.page().props["recovery_codes"].clone();
    secrets.extend(
        codes
            .as_array()
            .expect("recovery codes")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned),
    );
    jobs(ctx).await;

    // A listing whose pages continue through sealed cursors (an access hook decides).
    for n in 0..25 {
        live_report(ctx, &format!("Item {n:02}"), "Words.").await;
    }
    ctx.hooks.register(
        "entity.content.report.access",
        "probe",
        0,
        corlith_core::handler_fn(|_payload: Value| async move { Ok(json!({ "allowed": true })) }),
    );
    let listing: corlith_listing::Listing = serde_json::from_value(json!({
        "name": "items", "label": "Items", "entity_type": "content", "subtypes": ["report"],
        "page_size": 10, "sort": [{ "by": "title" }], "api": true,
        "page": { "path": "/items", "title": "Items" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("listing");
    let mut anonymous = visitor(&app).await;
    let first = page(&mut anonymous, "/items", "Site/Listing").await;
    let next = first.props["results"]["next"]
        .as_str()
        .expect("a continuation")
        .to_owned();
    page(
        &mut anonymous,
        &format!("/items?after={next}"),
        "Site/Listing",
    )
    .await;
    let api = anonymous.get("/api/v1/listings/items/items").await.json();
    let cursor = api["next_cursor"].as_str().expect("a cursor").to_owned();
    anonymous
        .get(&format!("/api/v1/listings/items/items?cursor={cursor}x"))
        .await;
    secrets.extend([next, cursor]);

    corlith_kernel::events::drain_captured(&ctx.events).await;
    let stored = ctx
        .events
        .list(&corlith_kernel::events::EventQuery {
            limit: 1000,
            ..Default::default()
        })
        .await
        .expect("events");
    assert!(
        stored.items.iter().any(|event| event.message == "probe"),
        "the capture layer is not live: {:?}",
        stored.items
    );
    let text = serde_json::to_string(&stored.items).expect("json");
    for secret in &secrets {
        assert!(
            !text.contains(secret.as_str()),
            "{secret} was stored: {text}"
        );
    }
}
