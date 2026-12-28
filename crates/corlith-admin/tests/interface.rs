//! Interface translation through HTTP, on every backend: the catalogue a page names and the
//! render version that carries it, the catalogue's address, right-to-left languages, the
//! admin's own language, and the site's overrides (who may write them, what they may hold).
//! Adversarial tests first.

mod common;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, inertia_get};
use corlith_kernel::governance::Actor;
use corlith_kernel::language::interface::{self, INTERFACE_OVERRIDE, Overrides};
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};

fn language(code: &str, name: &str, direction: Direction) -> Language {
    Language {
        code: code.into(),
        name: name.into(),
        direction,
        enabled: true,
        prefix: None,
        domain: None,
    }
}

async fn site(db: Db) -> App {
    let app = app(db).await;
    let mut settings = LanguageSettings::default();
    settings
        .languages
        .push(language("fr", "Français", Direction::Ltr));
    settings
        .languages
        .push(language("ar", "العربية", Direction::Rtl));
    language::save_settings(app.context(), &Actor::testing_operator(), settings)
        .await
        .expect("languages saved");
    app
}

/// The catalogue address a full page load of `path` names (its preload link).
async fn catalogue_href(client: &mut TestClient, path: &str) -> (String, String) {
    let response = client.get(path).await;
    assert_eq!(response.status, StatusCode::OK, "{path}");
    let html = response.text();
    (catalogue_link(&html), html)
}

/// The catalogue address the document `html` names.
fn catalogue_link(html: &str) -> String {
    let start = html.find("data-messages").expect("a catalogue link");
    let tag_start = html[..start].rfind("<link").expect("a link tag");
    let tag = &html[tag_start..start];
    tag.split("href=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("an href")
        .to_owned()
}

async fn catalogue(client: &mut TestClient, href: &str) -> (Value, String) {
    let response = client.get(href).await;
    assert_eq!(response.status, StatusCode::OK, "{href}");
    let cache = response
        .header("cache-control")
        .unwrap_or_default()
        .to_owned();
    (
        serde_json::from_str(&response.text()).expect("a JSON catalogue"),
        cache,
    )
}

async fn overrides(
    ctx: &AppContext,
    code: &str,
    messages: &[(&str, &str)],
) -> Result<(), corlith_core::Error> {
    interface::save_overrides(
        ctx,
        &Actor::testing_operator(),
        code,
        Overrides {
            messages: messages
                .iter()
                .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
                .collect(),
        },
    )
    .await
}

// -- adversarial ------------------------------------------------------------------------------

/// Overrides are hostile input: markup, hidden direction controls, variables the message does
/// not have, references to other messages and unknown ids are refused on save — through the
/// page as well — and nothing is stored.
#[corlith_db::test]
async fn hostile_overrides_are_refused(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    for (id, text) in [
        ("common-save", "<img src=x onerror=alert(1)>"),
        ("common-save", "Save\u{202e}evas"),
        ("common-save", "Save { $password }"),
        ("common-save", "{ common-delete }"),
        ("common-save", "&lt;b&gt;"),
        ("no-such-message", "Hello"),
    ] {
        let refused = overrides(ctx, "fr", &[(id, text)]).await;
        assert!(
            matches!(refused, Err(corlith_core::Error::Validation(_))),
            "{id} = {text:?} was accepted"
        );
    }
    assert!(
        ctx.interface
            .overrides("fr")
            .await
            .expect("read")
            .messages
            .is_empty()
    );
    let user = admin(ctx).await;
    let mut client = login(&app, &user.username).await;
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/interface",
        json!({ "language": "fr", "id": "common-save", "text": "<b>Enregistrer</b>" }),
        "/admin/interface",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/interface").await;
    assert!(errors.get("messages.common-save").is_some(), "{errors}");
}

/// Overriding the wording needs the restricted `interface.override`: an editor who may use the
/// admin cannot read or write overrides.
#[corlith_db::test]
async fn only_holders_of_the_permission_override_the_wording(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access"]).await;
    user(ctx, "editor1", &["editor"]).await;
    let mut editor = login(&app, "editor1").await;
    assert_eq!(
        editor.inertia_get("/admin/interface").await.status,
        StatusCode::FORBIDDEN
    );
    let response = send(
        &mut editor,
        Method::PUT,
        "/admin/interface",
        json!({ "language": "fr", "id": "common-save", "text": "Garder" }),
        "/admin",
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "{}",
        response.text()
    );
    let refused = interface::save_overrides(
        ctx,
        &Actor::unattended(user(ctx, "editor2", &["editor"]).await.id),
        "fr",
        Overrides {
            messages: [("common-save".to_owned(), "Garder".to_owned())].into(),
        },
    )
    .await;
    assert!(refused.is_err(), "saved without {INTERFACE_OVERRIDE}");
    assert!(
        ctx.interface
            .overrides("fr")
            .await
            .expect("read")
            .messages
            .is_empty()
    );
}

/// A page shown with one catalogue never continues with another: an Inertia visit naming a
/// different catalogue is answered with a full page load (409 and its address).
#[corlith_db::test]
async fn a_visit_from_another_catalogue_is_a_full_page_load(db: Db) {
    let app = site(db).await;
    let mut client = visitor(&app).await;
    let english = client.inertia_get("/").await.page().version;
    let (assets, hash) = english
        .split_once('~')
        .expect("the catalogue in the version");
    let french = client.inertia_get("/fr").await.page().version;
    assert_ne!(english, french, "each language has its own catalogue");
    client.set_version(Some(&english));
    let moved = client.inertia_get("/fr").await;
    assert_eq!(moved.status, StatusCode::CONFLICT);
    assert!(
        moved
            .header("x-inertia-location")
            .is_some_and(|location| location.ends_with("/fr"))
    );
    client.set_version(Some(&format!("{assets}~{hash}")));
    assert_eq!(client.inertia_get("/").await.status, StatusCode::OK);
    // An override changes the catalogue: a page loaded before it is loaded in full again.
    overrides(app.context(), "en", &[("common-search", "Find")])
        .await
        .expect("saved");
    client.set_version(Some(&english));
    assert_eq!(client.inertia_get("/").await.status, StatusCode::CONFLICT);
}

// -- behaviour --------------------------------------------------------------------------------

/// Each page names its language's catalogue, public or admin; the catalogue is served at that
/// address (cached for good while current, never once superseded), in the language, with
/// English where the language has no wording, and right to left where the language is.
#[corlith_db::test]
async fn pages_name_their_languages_catalogue(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut client = visitor(&app).await;
    let (href, html) = catalogue_href(&mut client, "/fr").await;
    assert!(href.starts_with("/interface/fr/public."), "{href}");
    assert!(html.contains("<html lang=\"fr\">"), "{html}");
    let (french, cache) = catalogue(&mut client, &href).await;
    assert_eq!(french["lang"], "fr");
    assert_eq!(french["m"]["common-save"], "Enregistrer");
    assert!(
        french["m"].get("admin-interface-title").is_none(),
        "the public catalogue has no admin messages"
    );
    assert!(cache.contains("immutable"), "{cache}");
    // Right to left: the document and the catalogue say so; English fills in.
    let (href, html) = catalogue_href(&mut client, "/ar").await;
    assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"), "{html}");
    let (arabic, _) = catalogue(&mut client, &href).await;
    assert_eq!(arabic["rtl"], true);
    assert_eq!(arabic["m"]["common-save"], "Save");
    // An address whose hash is no longer current is answered with the current catalogue, uncached.
    let stale = href.replace("public.", "public.0000");
    let (_, cache) = catalogue(&mut client, &stale).await;
    assert_eq!(cache, "no-store");
    for missing in [
        "/interface/xx/public.0.json",
        "/interface/fr/server.0.json",
        "/interface/fr/public.json",
    ] {
        assert_eq!(
            client.get(missing).await.status,
            StatusCode::NOT_FOUND,
            "{missing}"
        );
    }
    // The admin's pages name the admin catalogue.
    let user = admin(ctx).await;
    let mut admin_client = login(&app, &user.username).await;
    let (href, _) = catalogue_href(&mut admin_client, "/admin").await;
    assert!(href.starts_with("/interface/en/admin."), "{href}");
    let (english, _) = catalogue(&mut admin_client, &href).await;
    assert_eq!(english["m"]["admin-interface-title"], "Interface text");
}

/// The Page Designer's wording is a quarter of the administration's: only addresses that may be
/// the designer's are sent it. Going from one to the other is a visit like any other. Whoever asks
/// for a catalogue that is no longer current, or for the present one, gets the whole.
#[corlith_db::test]
async fn only_the_designers_pages_are_sent_its_wording(db: Db) {
    const WORD: &str = "admin-design-add";
    let app = site(db).await;
    let user = admin(app.context()).await;
    let mut client = login(&app, &user.username).await;
    let design = "/admin/content/content/0190a000-0000-7000-8000-000000000000/design";
    let (plain, _) = catalogue_href(&mut client, "/admin").await;
    // No such item: the page that says so is sent what the designer's address is.
    let whole = catalogue_link(&client.get(design).await.text());
    assert_ne!(plain, whole);
    for (href, has) in [(plain.as_str(), false), (whole.as_str(), true)] {
        let (english, cache) = catalogue(&mut client, href).await;
        assert_eq!(english["m"].get(WORD).is_some(), has, "{href}");
        assert_eq!(english["m"]["admin-interface-title"], "Interface text");
        assert!(cache.contains("immutable"), "{href}: {cache}");
    }
    let (present, cache) = catalogue(&mut client, "/interface/en/admin.present.json").await;
    assert!(present["m"].get(WORD).is_some());
    assert_eq!(cache, "no-store");
    let version = client.inertia_get("/admin").await.page().version;
    // The page that needs the rest says so, and its version names where it is.
    for (path, status, more) in [
        (design, StatusCode::NOT_FOUND, true),
        ("/admin/interface", StatusCode::OK, false),
    ] {
        let request = inertia_get(path, Some(&version)).body(Body::empty());
        let answer = client.send(request.expect("request")).await;
        assert_eq!(answer.status, status, "{path}");
        let page = answer.page();
        assert_eq!((page.version, page.whole_wording), (version.clone(), more));
    }
    // The designer reads the media library and other pages from its own, which holds the whole.
    let held = version
        .rsplit_once('~')
        .expect("a catalogue's hash")
        .0
        .to_owned()
        + "~"
        + whole.rsplit('.').nth(1).expect("the hash in the address");
    let request = inertia_get("/admin/media", Some(&held)).body(Body::empty());
    let answer = client.send(request.expect("request")).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.page().version, held);
}

/// What only some pages show goes to those pages alone: a page of the site does not carry the
/// wording of the sign-in security page, which `/account/security` does; in the administration
/// the same holds for it and for image renditions, a listing's form and the links to a preview.
#[corlith_db::test]
async fn only_the_pages_that_show_it_are_sent_a_pages_own_wording(db: Db) {
    const SECURITY: &str = "auth-security-title";
    let app = site(db).await;
    let user = admin(app.context()).await;
    let mut client = login(&app, &user.username).await;
    let item = "0190a000-0000-7000-8000-000000000000";
    let share = format!("/admin/content/content/{item}/share-links");
    let cases = [
        ("/", SECURITY, false),
        ("/account", SECURITY, false),
        ("/account/security", SECURITY, true),
        ("/account/security", "auth-second-step-label", true),
        ("/", "auth-second-step-label", false),
        ("/admin", SECURITY, false),
        ("/admin", "auth-second-step-label", true),
        ("/admin/account/security", SECURITY, true),
        ("/admin", "admin-renditions-title", false),
        ("/admin/media", "admin-renditions-title", false),
        ("/admin/media/renditions", "admin-renditions-title", true),
        ("/admin/listings", "admin-listings-groups-field", false),
        ("/admin/listings/new", "admin-listings-groups-field", true),
        ("/admin", "admin-content-share-title", false),
        (share.as_str(), "admin-content-share-title", true),
    ];
    for (path, word, has) in cases {
        // A page that says an item is not there is sent what its address is.
        let href = catalogue_link(&client.get(path).await.text());
        let (english, cache) = catalogue(&mut client, &href).await;
        assert_eq!(english["m"].get(word).is_some(), has, "{path}: {word}");
        assert!(cache.contains("immutable"), "{path}: {cache}");
    }
}

/// A visit from a page with part of the wording to one with the whole, and back, goes on in the
/// same document, on the site and in the administration, whoever asked before (no answer depends
/// on what the browser has). Another scope, another language and changed wording, even of a message
/// only the whole has, still load the document anew.
#[corlith_db::test]
async fn visits_between_the_part_and_the_whole_go_on(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let user = admin(ctx).await;
    let mut client = login(&app, &user.username).await;
    let mut versions = Vec::new();
    for (plain, special) in [
        ("/", "/account/security"),
        ("/admin", "/admin/account/security"),
    ] {
        let version = client.inertia_get(plain).await.page().version;
        let whole = catalogue_link(&client.get(special).await.text());
        let named = version.rsplit_once('~').expect("a hash").1;
        assert_eq!(whole.rsplit('.').nth(1), Some(named), "{special}");
        for (path, more) in [(special, true), (plain, false), (special, true)] {
            let request = inertia_get(path, Some(&version)).body(Body::empty());
            let answer = client.send(request.expect("request")).await;
            assert_eq!(answer.status, StatusCode::OK, "{path}");
            let page = answer.page();
            assert_eq!(
                (&page.version, page.whole_wording),
                (&version, more),
                "{path}"
            );
        }
        versions.push((version, plain, special));
    }
    let refused = async |client: &mut TestClient, version: &str, path: &str| {
        let request = inertia_get(path, Some(version)).body(Body::empty());
        let answer = client.send(request.expect("request")).await;
        assert_eq!(answer.status, StatusCode::CONFLICT, "{path}");
        assert!(answer.header("x-inertia-location").is_some(), "{path}");
    };
    let (public, administration) = (versions[0].0.clone(), versions[1].0.clone());
    refused(&mut client, &public, "/admin/account/security").await;
    refused(&mut client, &administration, "/account/security").await;
    refused(&mut client, &public, "/fr/account/security").await;
    overrides(ctx, "en", &[("auth-security-title", "Keys")])
        .await
        .expect("saved");
    for (version, plain, special) in &versions {
        refused(&mut client, version, plain).await;
        refused(&mut client, version, special).await;
    }
}

/// An override replaces a message's wording in its language (server messages included) and
/// shows on the page with its hidden characters written out; removing it restores the
/// catalogue's wording. The admin follows the account's own language: flash messages and menu
/// labels are in it.
#[corlith_db::test]
async fn overrides_change_the_wording_of_one_language(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let user = admin(ctx).await;
    let mut client = login(&app, &user.username).await;
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/account/language",
        json!({ "language": "fr" }),
        "/admin",
    )
    .await;
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    let shown = flash_after(&mut client, &response).await;
    assert_eq!(
        shown,
        ["Votre langue a été enregistrée."],
        "the preference's own message is in French"
    );
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/interface",
        json!({ "language": "fr", "id": "common-save", "text": "Garder\u{200f}" }),
        "/admin/interface",
    )
    .await;
    let flash = flash_after(&mut client, &response).await;
    assert_eq!(flash, ["Le texte de « common-save » est enregistré."]);
    let page = page(
        &mut client,
        "/admin/interface?language=fr&q=common-save",
        "Admin/Interface/Index",
    )
    .await;
    // The language shown is the page's own prop: the shared `language` (the request's) is
    // another and keeps its shape (checked by `page`).
    assert_eq!(page.props["interface_language"], "fr");
    let row = &page.props["rows"][0];
    assert_eq!(row["id"], "common-save");
    assert_eq!(row["override"], "Garder\u{200f}");
    assert_eq!(row["override_revealed"], "Garder\u{27e8}U+200F\u{27e9}");
    assert_eq!(row["translation"], "Enregistrer");
    let menu = page.props["menu"].to_string();
    assert!(menu.contains("Textes de l’interface"), "{menu}");
    let mut visitor = visitor(&app).await;
    let (href, _) = catalogue_href(&mut visitor, "/fr").await;
    let (french, _) = catalogue(&mut visitor, &href).await;
    assert_eq!(french["m"]["common-save"], "Garder\u{200f}");
    let (href, _) = catalogue_href(&mut visitor, "/").await;
    let (english, _) = catalogue(&mut visitor, &href).await;
    assert_eq!(
        english["m"]["common-save"], "Save",
        "other languages keep their wording"
    );
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/interface",
        json!({ "language": "fr", "id": "common-save", "text": "" }),
        "/admin/interface",
    )
    .await;
    assert_eq!(response.status.as_u16(), 303);
    let (href, _) = catalogue_href(&mut visitor, "/fr").await;
    let (french, _) = catalogue(&mut visitor, &href).await;
    assert_eq!(french["m"]["common-save"], "Enregistrer");
    assert!(
        ctx.interface
            .overrides("fr")
            .await
            .expect("read")
            .messages
            .is_empty()
    );
}

/// The example plugin `hello` at `version`, with an English catalogue saying `greeting`.
fn plugin_with_catalogue(version: &str, greeting: &str) -> Vec<u8> {
    let manifest =
        std::fs::read_to_string(corlith_plugin::testing::examples_dir().join("hello/plugin.toml"))
            .expect("manifest")
            .replace("version = \"0.1.0\"", &format!("version = \"{version}\""))
            + "\n[catalogues]\nen = \"locales/en.ftl\"\n";
    let component =
        corlith_plugin::testing::example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let mut package =
        corlith_plugin::Package::new(manifest.into_bytes(), component).expect("package");
    package
        .insert_asset(
            "locales/en.ftl",
            format!("pkg-hello-greeting = {greeting}\n").into_bytes(),
        )
        .expect("catalogue");
    package.to_archive().expect("archive")
}

/// What the example plugin needs granted to start.
fn granted() -> std::collections::BTreeSet<corlith_plugin::Capability> {
    ["log", "kv"]
        .iter()
        .map(|capability| capability.parse().expect("capability"))
        .collect()
}

/// Thirtieth review, the interface package catalogues (kept by each process outside
/// `corlith-cache`): a package's catalogue installed, upgraded and removed on one instance, and
/// a site override of its wording, reach the other instance's catalogue once its plugin state is
/// refreshed (as its refresh loop does) — removing the last package included.
#[corlith_db::test]
async fn package_catalogues_follow_installs_upgrades_removals_and_overrides(db: Db) {
    let plugins = tempfile::tempdir().expect("dir");
    let build = |db: Db| {
        let dir = plugins.path().to_owned();
        app_with(db, move |builder| {
            builder
                .plugins_dir(dir)
                .settings(|settings| settings.plugins.allow_unsigned = true)
        })
    };
    let one = build(db.clone()).await;
    let two = build(db).await;
    admin(one.context()).await;
    let mut root = login(&one, "root").await;
    async fn read(one: &App, root: &mut TestClient) -> String {
        one.context().plugins.refresh().await.expect("refreshed");
        let (href, _) = catalogue_href(root, "/admin").await;
        catalogue(root, &href).await.0.to_string()
    }
    let ctx = two.context();
    let hello = corlith_core::Identifier::new("hello").expect("id");
    let operator = Actor::testing_operator();
    assert!(!read(&one, &mut root).await.contains("pkg-hello-greeting"));
    // Installed and enabled.
    corlith_kernel::governance::plugins::install(
        ctx,
        &operator,
        &plugin_with_catalogue("0.1.0", "Hello one"),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.manager().review(&hello).await.expect("review");
    corlith_kernel::governance::plugins::enable(
        ctx,
        &operator,
        None,
        &hello,
        granted(),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
    assert!(
        read(&one, &mut root).await.contains("Hello one"),
        "installed"
    );
    // A site override of its wording, then none.
    let mut overridden = Overrides::default();
    overridden
        .messages
        .insert("pkg-hello-greeting".to_owned(), "Overridden".to_owned());
    interface::save_overrides(ctx, &operator, "en", overridden)
        .await
        .expect("overridden");
    let after = read(&one, &mut root).await;
    assert!(
        after.contains("Overridden") && !after.contains("Hello one"),
        "{after}"
    );
    interface::save_overrides(ctx, &operator, "en", Overrides::default())
        .await
        .expect("cleared");
    assert!(read(&one, &mut root).await.contains("Hello one"));
    // Upgraded.
    corlith_kernel::governance::plugins::install(
        ctx,
        &operator,
        &plugin_with_catalogue("0.1.1", "Hello two"),
    )
    .await
    .expect("upgrade installed");
    if let Ok(candidate) = ctx.plugins.manager().review_candidate(&hello).await {
        corlith_kernel::governance::plugins::approve(
            ctx,
            &operator,
            None,
            &hello,
            &candidate.version,
            granted(),
            &candidate.consent_sha256,
            &candidate.removed_restrictions,
        )
        .await
        .expect("approved");
    }
    let after = read(&one, &mut root).await;
    assert!(
        after.contains("Hello two") && !after.contains("Hello one"),
        "upgraded: {after}"
    );
    // Removed: the last package.
    corlith_kernel::governance::plugins::uninstall(ctx, &operator, None, &hello, None)
        .await
        .expect("uninstalled");
    let after = read(&one, &mut root).await;
    assert!(
        !after.contains("pkg-hello-greeting"),
        "the removed package's wording is still served: {after}"
    );
}
