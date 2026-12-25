//! Configuration translation through HTTP, on every backend: the translate pages, who may use
//! them and for which language, saving, and the public pages showing the translated text in
//! their language (and the page cache keeping languages apart). Adversarial tests first.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_entity::overlay_document;
use corlith_kernel::App;
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use serde_json::{Value, json};

const TRANSLATE: &str = "/admin/config-translation";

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

/// English (the site language), French and Arabic; the site's name.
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
    app.context()
        .save_site(corlith_kernel::SiteConfig {
            slogan: String::new(),
            name: "Harbour News".into(),
            front_page_subtype: String::new(),
            visitor_account_links: true,
            icon: None,
            home_page: String::new(),
        })
        .await
        .expect("site");
    app
}

async fn translator(
    app: &App,
    username: &str,
    permissions: &[&str],
) -> corlith_http::testing::TestClient {
    let ctx = app.context();
    let mut granted = vec!["admin.access"];
    granted.extend_from_slice(permissions);
    role(ctx, username, &granted).await;
    user(ctx, username, &[username]).await;
    login(app, username).await
}

#[corlith_db::test]
async fn only_the_languages_translators_hold_are_offered_and_saved(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut claire = translator(&app, "claire", &["language.fr.translate_configuration"]).await;
    // French is offered; Arabic is not hers, and asking for it shows French.
    let page = page(
        &mut claire,
        &format!("{TRANSLATE}?language=ar"),
        "Admin/ConfigTranslation/Index",
    )
    .await;
    assert_eq!(page.props["target"]["code"], "fr");
    let codes: Vec<&str> = page.props["languages"]
        .as_array()
        .expect("languages")
        .iter()
        .filter_map(|language| language["code"].as_str())
        .collect();
    assert_eq!(codes, ["fr"]);
    // Saving Arabic is refused, whatever the form says.
    let response = send(
        &mut claire,
        Method::PUT,
        TRANSLATE,
        json!({ "language": "ar", "document": "system.site", "texts": { "name": "x" } }),
        TRANSLATE,
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::FORBIDDEN,
        "{}",
        response.text()
    );
    assert_eq!(
        ctx.config
            .get(&overlay_document("ar", "system.site"))
            .await
            .expect("read"),
        None
    );
    // Someone who translates no configuration is refused the pages.
    let mut editor = translator(&app, "edward", &["language.fr.translate"]).await;
    assert_eq!(
        editor.inertia_get(TRANSLATE).await.status,
        StatusCode::FORBIDDEN
    );
    // Anything but text is refused, and shown beside its key.
    let referer = format!("{TRANSLATE}?language=fr&document=system.site");
    let response = send(
        &mut claire,
        Method::PUT,
        TRANSLATE,
        json!({ "language": "fr", "document": "system.site", "texts": { "front_page_subtype": "article", "name": "Le\u{202e}port" } }),
        &referer,
    )
    .await;
    let errors = errors_after(&mut claire, &response, &referer).await;
    assert!(errors.get("texts.front_page_subtype").is_some(), "{errors}");
    assert!(errors.get("texts.name").is_some(), "{errors}");
    assert_eq!(
        ctx.config
            .get(&overlay_document("fr", "system.site"))
            .await
            .expect("read"),
        None
    );
}

#[corlith_db::test]
async fn a_document_is_translated_side_by_side_and_shown_in_its_language(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut claire = translator(&app, "claire", &["language.fr.translate_configuration"]).await;
    let index = page(&mut claire, TRANSLATE, "Admin/ConfigTranslation/Index").await;
    let documents = index.props["documents"].as_array().expect("documents");
    let site_document = documents
        .iter()
        .find(|document| document["name"] == "system.site")
        .expect("the site settings are listed");
    assert_eq!(site_document["title"], "Harbour News");
    assert_eq!(site_document["texts"], 1);
    assert_eq!(site_document["translated"], 0);
    assert!(!documents.iter().any(|document| {
        document["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("config_translation."))
    }));
    let referer = format!("{TRANSLATE}?language=fr&document=system.site");
    let edit = page(&mut claire, &referer, "Admin/ConfigTranslation/Edit").await;
    assert_eq!(
        edit.props["rows"],
        json!([{ "key": "name", "kind": "line", "max_chars": 128, "original": "Harbour News", "format": null, "translation": "" }])
    );
    assert_eq!(edit.props["source"]["code"], "en");
    let response = send(
        &mut claire,
        Method::PUT,
        TRANSLATE,
        json!({ "language": "fr", "document": "system.site", "texts": { "name": "Nouvelles du port" } }),
        &referer,
    )
    .await;
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    assert_eq!(response.location(), Some(referer.as_str()));
    let edit = page(&mut claire, &referer, "Admin/ConfigTranslation/Edit").await;
    assert_eq!(edit.props["rows"][0]["translation"], "Nouvelles du port");
    // Visitors see the site's name in the page's language, each language from its own cache
    // entry, the French one first.
    let mut visitor = visitor(&app).await;
    for _ in 0..2 {
        let french = visitor.inertia_get("/fr").await.page();
        assert_eq!(french.props["site"]["name"], "Nouvelles du port");
        let english = visitor.inertia_get("/").await.page();
        assert_eq!(english.props["site"]["name"], "Harbour News");
        let arabic = visitor.inertia_get("/ar").await.page();
        assert_eq!(arabic.props["site"]["name"], "Harbour News");
    }
    // The settings form edits the original.
    let admin_user = admin(ctx).await;
    let mut admin_client = login(&app, &admin_user.username).await;
    let config = page(&mut admin_client, "/admin/config", "Admin/Config/Index").await;
    assert_eq!(config.props["site_settings"]["name"], "Harbour News");
    // A changed translation is seen at once.
    let response = send(
        &mut claire,
        Method::PUT,
        TRANSLATE,
        json!({ "language": "fr", "document": "system.site", "texts": { "name": "Le port" } }),
        &referer,
    )
    .await;
    assert_eq!(response.status.as_u16(), 303);
    let french: Value = visitor.inertia_get("/fr").await.page().props["site"].clone();
    assert_eq!(french["name"], "Le port");
    // The admin menu offers the pages to translators only.
    let menu = page(&mut claire, "/admin", "Admin/Dashboard").await.props["menu"].to_string();
    assert!(menu.contains(TRANSLATE), "{menu}");
    let mut editor = translator(&app, "edward", &["language.fr.translate"]).await;
    let menu = page(&mut editor, "/admin", "Admin/Dashboard").await.props["menu"].to_string();
    assert!(!menu.contains(TRANSLATE), "{menu}");
}
