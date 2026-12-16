//! Interface translation through HTTP, on every backend: the catalogue a page names and the
//! render version that carries it, the catalogue's address, right-to-left languages, the
//! admin's own language, and the site's overrides (who may write them, what they may hold).
//! Adversarial tests first.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;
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
    language::save_settings(app.context(), &Actor::operator(), settings)
        .await
        .expect("languages saved");
    app
}

/// The catalogue address a full page load of `path` names (its preload link).
async fn catalogue_href(client: &mut TestClient, path: &str) -> (String, String) {
    let response = client.get(path).await;
    assert_eq!(response.status, StatusCode::OK, "{path}");
    let html = response.text();
    let start = html.find("data-messages").expect("a catalogue link");
    let tag_start = html[..start].rfind("<link").expect("a link tag");
    let tag = &html[tag_start..start];
    let href = tag
        .split("href=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("an href")
        .to_owned();
    (href, html)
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
        &Actor::operator(),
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
