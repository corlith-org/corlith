//! Languages and translations through HTTP, on every backend: the page cache and the
//! language of a request, the HTML root, redirects and host names, `hreflang`, per-language
//! sitemaps and aliases, and the admin's translation pages. Adversarial tests first.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::Principal;
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_kernel::governance::Actor;
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppContext, EntityEdit};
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

fn languages() -> LanguageSettings {
    let mut settings = LanguageSettings::default();
    settings
        .languages
        .push(language("fr", "Français", Direction::Ltr));
    settings
        .languages
        .push(language("ar", "العربية", Direction::Rtl));
    settings
}

async fn configure(ctx: &AppContext, settings: LanguageSettings) {
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages saved");
}

async fn stories(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(FieldDefinition::new(name("code"), "Code", name("text"))),
        )
        .await
        .expect("subtype");
}

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

async fn root(ctx: &AppContext) -> Principal {
    let user = admin(ctx).await;
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

/// A published English story "Hello" with a published French translation "Bonjour".
async fn site(db: Db) -> (App, Principal, Entity, Entity) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx, languages()).await;
    stories(ctx).await;
    let root = root(ctx).await;
    let original = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit(
                "Hello",
                true,
                json!({ "summary": "Greeting", "code": "S-1" }),
            ),
        )
        .await
        .expect("story");
    let french = translation::add(
        ctx,
        &root,
        original.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "Salut" })),
    )
    .await
    .expect("translated");
    // The subtype's invalidation runs on a task of its own; it lands before the first read, not
    // in the middle of it (where it discards what that read stores).
    ctx.pages.settle().await;
    (app, root, original, french)
}

async fn title_at(client: &mut corlith_http::testing::TestClient, path: &str) -> String {
    let page = page(client, path, "Site/Entity").await;
    page.props["entity"]["title"]
        .as_str()
        .expect("a title")
        .to_owned()
}

// -- adversarial ------------------------------------------------------------------------------

/// The page cache keys every page by its language: a cached French page is never served for
/// English and the reverse, and a translation unpublished after its page was cached is not
/// served from the cache.
#[corlith_db::test]
async fn the_page_cache_never_serves_one_language_for_another(db: Db) {
    let (app, root, original, french) = site(db).await;
    let ctx = app.context();
    let mut visitor = visitor(&app).await;
    let english = format!("/content/{}", original.id);
    let in_french = format!("/fr/content/{}", original.id);
    for _ in 0..2 {
        assert_eq!(title_at(&mut visitor, &english).await, "Hello");
        assert_eq!(title_at(&mut visitor, &in_french).await, "Bonjour");
    }
    assert!(ctx.pages.stats().hits >= 2, "{:?}", ctx.pages.stats());
    // Unpublished: the French page falls back to the original, never the cached translation.
    translation::save(
        ctx,
        &root,
        french.id,
        french.revision_id,
        edit("Bonjour", false, json!({ "summary": "Salut" })),
        false,
    )
    .await
    .expect("unpublished");
    assert_eq!(title_at(&mut visitor, &in_french).await, "Hello");
    // The translation's own id is not a way to its unpublished content either.
    let direct = visitor
        .inertia_get(&format!("/content/{}", french.id))
        .await;
    assert_eq!(direct.status, StatusCode::NOT_FOUND, "{}", direct.text());
}

/// With `Accept-Language` choosing, the header is part of the cache key and of `Vary`.
#[corlith_db::test]
async fn accept_language_pages_vary_by_the_header(db: Db) {
    let (app, _root, original, _french) = site(db).await;
    let ctx = app.context();
    let mut settings = languages();
    settings.resolution.accept_language = true;
    configure(ctx, settings).await;
    let mut visitor = visitor(&app).await;
    let path = format!("/content/{}", original.id);
    for (header, title) in [
        ("fr-CH, en;q=0.5", "Bonjour"),
        ("en", "Hello"),
        ("fr", "Bonjour"),
        ("de", "Hello"),
    ] {
        let request = corlith_http::testing::inertia_get(&path, visitor.version())
            .header("accept-language", header)
            .body(axum::body::Body::empty())
            .expect("request");
        let response = visitor.send(request).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        assert_eq!(
            response.page().props["entity"]["title"],
            json!(title),
            "{header}"
        );
        let vary = response.header_all("vary").join(", ").to_ascii_lowercase();
        if header != "de" {
            assert!(
                vary.contains("accept-language") || vary.contains("cookie"),
                "{vary}"
            );
        }
    }
}

/// Prefixes and host names never send a visitor elsewhere: a remainder naming another host is
/// not found (no `Location`), an unknown `Host` chooses nothing, and canonical addresses come
/// from the configured base URL, never from `Host`.
#[corlith_db::test]
async fn language_resolution_makes_no_open_redirect_and_ignores_unknown_hosts(db: Db) {
    let (app, _root, original, _french) = site(db).await;
    let ctx = app.context();
    let mut settings = languages();
    settings.resolution.domain = true;
    settings.languages[1].domain = Some("fr.example.org".into());
    configure(ctx, settings).await;
    let mut visitor = visitor(&app).await;
    for path in [
        "/fr//evil.example",
        "/fr//evil.example/x",
        "/fr/%2F%2Fevil.example",
        "/fr/%5Cevil.example",
    ] {
        let response = visitor.get(path).await;
        assert!(
            response
                .location()
                .is_none_or(|location| location.starts_with('/') && !location.starts_with("//")),
            "{path}: {:?}",
            response.location()
        );
        assert_ne!(response.status, StatusCode::OK, "{path}");
    }
    let path = format!("/content/{}", original.id);
    for (host, title) in [
        ("evil.example", "Hello"),
        ("fr.example.org", "Bonjour"),
        ("fr.example.org.evil.example", "Hello"),
    ] {
        let request = corlith_http::testing::inertia_get(&path, visitor.version())
            .header("host", host)
            .body(axum::body::Body::empty())
            .expect("request");
        let response = visitor.send(request).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{host}: {}",
            response.text()
        );
        let page = response.page();
        assert_eq!(page.props["entity"]["title"], json!(title), "{host}");
        let canonical = page.props["layout"]["canonical_url"]
            .as_str()
            .expect("canonical");
        assert!(
            canonical.starts_with(&ctx.settings.app.base_url),
            "{host}: {canonical}"
        );
        assert!(!canonical.contains("evil"), "{canonical}");
    }
}

// -- the language of a page ---------------------------------------------------------------------

/// The HTML root carries the page's language and direction; the shared prop says the same.
#[corlith_db::test]
async fn the_html_root_carries_lang_and_dir(db: Db) {
    let (app, root, original, _french) = site(db).await;
    let ctx = app.context();
    translation::add(
        ctx,
        &root,
        original.id,
        "ar",
        None,
        edit("مرحبا", true, json!({ "summary": "تحية" })),
    )
    .await
    .expect("translated");
    let mut visitor = visitor(&app).await;
    let html = visitor
        .get(&format!("/ar/content/{}", original.id))
        .await
        .text();
    assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"), "{html}");
    let html = visitor.get("/").await.text();
    assert!(html.contains("<html lang=\"en\">"), "{html}");
    let arabic = page(
        &mut visitor,
        &format!("/ar/content/{}", original.id),
        "Site/Entity",
    )
    .await;
    assert_eq!(arabic.props["language"]["code"], json!("ar"));
    assert_eq!(arabic.props["language"]["dir"], json!("rtl"));
    assert_eq!(arabic.props["language"]["source"], json!("url"));
    assert_eq!(arabic.props["entity"]["language"], json!("ar"));
    // A language with no version falls back to the original, which says it is English.
    let mut settings = languages();
    settings
        .languages
        .push(language("de", "Deutsch", Direction::Ltr));
    configure(ctx, settings).await;
    let german = page(
        &mut visitor,
        &format!("/de/content/{}", original.id),
        "Site/Entity",
    )
    .await;
    assert_eq!(german.props["entity"]["language"], json!("en"));
}

/// `hreflang` alternates name the published versions only; the switcher every language.
#[corlith_db::test]
async fn hreflang_alternates_name_published_versions(db: Db) {
    let (app, root, original, _french) = site(db).await;
    let ctx = app.context();
    translation::add(
        ctx,
        &root,
        original.id,
        "ar",
        None,
        edit("مسودة", false, json!({})),
    )
    .await
    .expect("an unpublished translation");
    let mut visitor = visitor(&app).await;
    let page = page(
        &mut visitor,
        &format!("/fr/content/{}", original.id),
        "Site/Entity",
    )
    .await;
    let layout = &page.props["layout"];
    let base = ctx.settings.app.base_url.trim_end_matches('/').to_owned();
    assert_eq!(
        layout["canonical_url"],
        json!(format!("{base}/fr/content/{}", original.id))
    );
    let alternates: Vec<(String, String)> = layout["alternates"]
        .as_array()
        .expect("alternates")
        .iter()
        .map(|alternate| {
            (
                alternate["hreflang"].as_str().expect("code").to_owned(),
                alternate["href"].as_str().expect("href").to_owned(),
            )
        })
        .collect();
    assert_eq!(
        alternates,
        [
            ("en".to_owned(), format!("{base}/content/{}", original.id)),
            (
                "x-default".to_owned(),
                format!("{base}/content/{}", original.id)
            ),
            (
                "fr".to_owned(),
                format!("{base}/fr/content/{}", original.id)
            ),
        ]
    );
    let switcher = layout["languages"].as_array().expect("switcher");
    assert_eq!(switcher.len(), 3);
    assert_eq!(switcher[1]["current"], json!(true));
    assert_eq!(switcher[2]["available"], json!(false));
    assert_eq!(
        switcher[2]["href"],
        json!(format!("/ar/content/{}", original.id))
    );
}

/// Each enabled language has its own sitemap of the versions published in it.
#[corlith_db::test]
async fn sitemaps_list_each_languages_published_versions(db: Db) {
    let (app, root, original, french) = site(db).await;
    let ctx = app.context();
    let mut visitor = visitor(&app).await;
    let base = ctx.settings.app.base_url.trim_end_matches('/').to_owned();
    let index = visitor.get("/sitemap.xml").await.text();
    for page in ["/sitemap/1.xml", "/fr/sitemap/1.xml", "/ar/sitemap/1.xml"] {
        assert!(index.contains(&format!("{base}{page}")), "{page}: {index}");
    }
    let french_map = visitor.get("/fr/sitemap/1.xml").await.text();
    assert!(
        french_map.contains(&format!("{base}/fr/content/{}", original.id)),
        "{french_map}"
    );
    assert!(
        french_map.contains(&format!("<loc>{base}/fr</loc>")),
        "{french_map}"
    );
    let english_map = visitor.get("/sitemap/1.xml").await.text();
    assert!(
        english_map.contains(&format!("{base}/content/{}", original.id)),
        "{english_map}"
    );
    assert!(!english_map.contains("/fr/"), "{english_map}");
    let arabic_map = visitor.get("/ar/sitemap/1.xml").await.text();
    assert!(
        !arabic_map.contains(&original.id.to_string()),
        "{arabic_map}"
    );
    translation::save(
        ctx,
        &root,
        french.id,
        french.revision_id,
        edit("Bonjour", false, json!({})),
        false,
    )
    .await
    .expect("unpublished");
    let french_map = visitor.get("/fr/sitemap/1.xml").await.text();
    assert!(
        !french_map.contains(&original.id.to_string()),
        "{french_map}"
    );
}

// -- the admin ---------------------------------------------------------------------------------

/// A translator adds and edits a translation through the admin; a shared field in the edit is
/// refused and the original is unchanged; the translation's alias is its item's in French.
#[corlith_db::test]
async fn a_translator_works_through_the_admin(db: Db) {
    let (app, _root, original, _french) = site(db).await;
    let ctx = app.context();
    role(
        ctx,
        "translator",
        &[
            "admin.access",
            "content.story.translate_any",
            "language.ar.translate",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "tom", &["translator"]).await;
    let mut client = login(&app, "tom").await;
    let overview_url = format!("/admin/content/content/{}/translations", original.id);
    let overview = page(&mut client, &overview_url, "Admin/Content/Translations").await;
    let rows = overview.props["languages"].as_array().expect("rows");
    let arabic = rows
        .iter()
        .find(|row| row["code"] == json!("ar"))
        .expect("ar");
    assert_eq!(arabic["can_add"], json!(true));
    let french = rows
        .iter()
        .find(|row| row["code"] == json!("fr"))
        .expect("fr");
    assert_eq!(french["can_add"], json!(false));
    assert_eq!(french["translation"]["can_edit"], json!(false));

    let new_url = format!("{overview_url}/ar/new");
    let form = page(&mut client, &new_url, "Admin/Content/Form").await;
    assert_eq!(form.props["translation"]["mode"], json!("add"));
    let offered: Vec<&str> = form.props["entry_form"]["components"]
        .as_array()
        .expect("components")
        .iter()
        .filter_map(|component| component["field"].as_str())
        .collect();
    assert_eq!(
        offered,
        ["summary"],
        "a translation's form offers per-language fields only"
    );
    // The French form is refused: tom translates into Arabic only.
    let refused = client.inertia_get(&format!("{overview_url}/fr/new")).await;
    assert_ne!(refused.status, StatusCode::OK);

    let response = send(
        &mut client,
        Method::POST,
        &format!("{overview_url}/ar"),
        json!({
            "title": "مرحبا",
            "published": true,
            "fields": { "summary": "تحية" },
            "path": { "alias": "/marhaba", "manual": true },
        }),
        &new_url,
    )
    .await;
    assert_redirect(&response, 302, &overview_url);
    let arabic = translation::translation_in(ctx, &original, "ar")
        .await
        .expect("read")
        .expect("added");
    assert_eq!(arabic.title, "مرحبا");

    // A shared value in an edit is refused; the original keeps its own.
    let edit_url = format!("/admin/content/content/{}/edit", arabic.id);
    let form = page(&mut client, &edit_url, "Admin/Content/Form").await;
    assert_eq!(form.props["translation"]["mode"], json!("edit"));
    let response = send(
        &mut client,
        Method::PUT,
        &format!("/admin/content/content/{}", arabic.id),
        json!({
            "title": "مرحبا",
            "published": true,
            "revision_id": arabic.revision_id,
            "fields": { "summary": "تحية", "code": "HACKED" },
        }),
        &edit_url,
    )
    .await;
    // Held to the translation's form: `code` is not offered, so it is not taken.
    assert_eq!(response.status.as_u16(), 303, "{}", response.text());
    let stored = ctx.entities.get_raw(original.id).await.expect("original");
    assert_eq!(stored.fields["code"], json!("S-1"));
    assert_eq!(stored.revision_id, original.revision_id);
    let saved = ctx.entities.get_raw(arabic.id).await.expect("translation");
    assert!(!saved.fields.contains_key("code"));

    // The alias is the item's in Arabic; the translation's own id leads there.
    let mut visitor = visitor(&app).await;
    assert_eq!(title_at(&mut visitor, "/ar/marhaba").await, "مرحبا");
    let moved = visitor.get(&format!("/content/{}", arabic.id)).await;
    assert_redirect(&moved, 301, "/ar/marhaba");
    // The original's page in Arabic redirects to the Arabic alias.
    let moved = visitor.get(&format!("/ar/content/{}", original.id)).await;
    assert_redirect(&moved, 301, "/ar/marhaba");
}

/// Twenty-first review M2, the admin's door: adding a translation to an item the translator may
/// not view answers exactly as adding one to an item that does not exist — whatever source
/// language the form names, and whether the hidden item has a translation in it — and the
/// add form is refused alike. Nothing is written.
#[corlith_db::test]
async fn attack_the_add_form_tells_no_hidden_item_from_a_missing_one(db: Db) {
    let (app, root, _original, _french) = site(db).await;
    let ctx = app.context();
    role(
        ctx,
        "translator",
        &[
            "admin.access",
            "content.story.translate_any",
            "language.ar.translate",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "tom", &["translator"]).await;
    let draft = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Draft", false, json!({ "summary": "x", "code": "D-1" })),
        )
        .await
        .expect("draft");
    let french = translation::add(
        ctx,
        &root,
        draft.id,
        "fr",
        None,
        edit("Brouillon", false, json!({})),
    )
    .await
    .expect("French");
    let nowhere = uuid::Uuid::now_v7();
    let mut client = login(&app, "tom").await;
    let referer = "/admin/content";
    let at = |item: uuid::Uuid| format!("/admin/content/content/{item}/translations/ar");
    for source in [Value::Null, json!("fr"), json!("ar"), json!("de")] {
        let body = json!({ "title": "x", "fields": { "summary": "y" }, "source": source });
        let mut answers = Vec::new();
        for item in [draft.id, nowhere] {
            let response = send(&mut client, Method::POST, &at(item), body.clone(), referer).await;
            let errors = if response.status.as_u16() == 303 {
                Some(errors_after(&mut client, &response, referer).await)
            } else {
                None
            };
            // The page names its own address; the item's id is the one thing asked differently.
            let text = response.text().replace(&item.to_string(), "ITEM");
            answers.push((
                response.status,
                response.location().map(str::to_owned),
                text,
                errors,
            ));
        }
        assert_eq!(answers[0], answers[1], "source {source}");
    }
    let mut seen = Vec::new();
    for item in [draft.id, nowhere] {
        let response = client.inertia_get(&format!("{}/new", at(item))).await;
        seen.push((
            response.status,
            response.text().replace(&item.to_string(), "ITEM"),
        ));
    }
    assert_eq!(seen[0], seen[1], "the add form");
    // Twenty-third review P2: the translation overview answers the hidden item, its hidden
    // translation's own id and an id nobody holds alike, and so does the item's edit form
    // (`EntityAccess::load`).
    for page in ["translations", "edit"] {
        let mut seen = Vec::new();
        for item in [draft.id, french.id, nowhere] {
            let response = client
                .inertia_get(&format!("/admin/content/content/{item}/{page}"))
                .await;
            seen.push((
                response.status,
                response.text().replace(&item.to_string(), "ITEM"),
            ));
        }
        assert_eq!(seen[0], seen[2], "P2: the {page} page of a hidden item");
        assert_eq!(
            seen[1], seen[2],
            "P2: the {page} page of a hidden translation"
        );
    }
    assert!(
        translation::translation_in(ctx, &draft, "ar")
            .await
            .expect("read")
            .is_none()
    );
}

/// The languages page is for `languages.administer`; problems come back by field.
#[corlith_db::test]
async fn the_languages_page_saves_through_the_gate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/languages", "Admin/Languages/Index").await;
    assert_eq!(page.props["settings"]["default"], json!("en"));
    let mut bad = serde_json::to_value(languages()).expect("json");
    bad["languages"][1]["prefix"] = json!("admin");
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/languages",
        bad,
        "/admin/languages",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/languages").await;
    assert!(errors.get("languages.1.prefix").is_some(), "{errors}");
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/languages",
        serde_json::to_value(languages()).expect("json"),
        "/admin/languages",
    )
    .await;
    assert_redirect(&response, 303, "/admin/languages");
    assert!(
        ctx.languages
            .settings()
            .await
            .expect("settings")
            .language("ar")
            .is_some()
    );

    user(ctx, "editor", &[]).await;
    let mut editor = login(&app, "editor").await;
    let refused = editor.inertia_get("/admin/languages").await;
    assert_ne!(refused.status, StatusCode::OK);
}

/// An account's own choice of language decides the admin's language (and only the admin's).
#[corlith_db::test]
async fn the_admin_follows_the_accounts_choice(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx, languages()).await;
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/account/language",
        json!({ "language": "ar" }),
        "/admin",
    )
    .await;
    assert_redirect(&response, 303, "/admin");
    let html = client.get("/admin").await.text();
    assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"), "{html}");
    let page = page(&mut client, "/admin", "Admin/Dashboard").await;
    assert_eq!(page.props["language"]["source"], json!("preference"));
    // The public site keeps resolving by URL.
    let html = client.get("/").await.text();
    assert!(html.contains("<html lang=\"en\">"), "{html}");
    // A language the site does not have is refused.
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/account/language",
        json!({ "language": "xx" }),
        "/admin",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin").await;
    assert!(errors.get("language").is_some(), "{errors}");
}

/// Term sets are translatable like content: a term's page shows its translation in the
/// language of the address, and its translation overview is the content one's.
#[corlith_db::test]
async fn terms_are_translated_like_items(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    configure(ctx, languages()).await;
    let root = root(ctx).await;
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    let term = ctx
        .entity_access
        .create(
            &root,
            name("term"),
            name("topics"),
            edit("Weather", true, json!({})),
        )
        .await
        .expect("term");
    translation::add(
        ctx,
        &root,
        term.id,
        "fr",
        None,
        edit("Météo", true, json!({})),
    )
    .await
    .expect("translated");
    let mut visitor = visitor(&app).await;
    let english = page(&mut visitor, &format!("/term/{}", term.id), "Site/Term").await;
    assert_eq!(english.props["term"]["title"], json!("Weather"));
    let french = page(&mut visitor, &format!("/fr/term/{}", term.id), "Site/Term").await;
    assert_eq!(french.props["term"]["title"], json!("Météo"));
    assert_eq!(french.props["term"]["language"], json!("fr"));
    let mut client = login(&app, "root").await;
    let overview = page(
        &mut client,
        &format!("/admin/content/term/{}/translations", term.id),
        "Admin/Content/Translations",
    )
    .await;
    assert_eq!(overview.props["item"]["title"], json!("Weather"));
}
