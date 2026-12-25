//! Languages in the web API, on every backend: how a request's language is chosen (the
//! `language` parameter, the URL's prefix, `Accept-Language`), that items are shown in the
//! version the caller may view in it and never in one it may not (an unpublished translation, one
//! held in review, a field hidden by field access), translations as sub-resources written
//! through the admin's one save path (translate permissions, token scopes, shared and hidden
//! fields refused, `If-Match`, idempotency), cursors bound to the language, path resolution per
//! language, and messages in the language with codes that never change. The adversarial tests
//! come first.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_api::etag;
use corlith_auth::{NewRole, NewUser, Principal, User};
use corlith_core::{Identifier, handler_fn};
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::language::translation;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(|settings| settings.api.enabled = true)
        .build()
        .await
        .expect("builds")
}

fn language(code: &str, label: &str, enabled: bool) -> Language {
    Language {
        code: code.into(),
        name: label.into(),
        direction: Direction::Ltr,
        enabled,
        prefix: None,
        domain: None,
    }
}

/// English (the site language), French, German, and Spanish (configured, disabled); German
/// falls back to French.
async fn languages(ctx: &AppContext) {
    let mut settings = LanguageSettings::default();
    settings.languages.push(language("fr", "Français", true));
    settings.languages.push(language("de", "Deutsch", true));
    settings.languages.push(language("es", "Español", false));
    settings.fallback.insert("de".into(), vec!["fr".into()]);
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            role,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn token(ctx: &AppContext, owner: Uuid, scopes: Option<&[&str]>) -> String {
    api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner,
            name: "test".to_owned(),
            scopes: scopes.map(|s| s.iter().map(|p| (*p).to_owned()).collect()),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned()
}

async fn principal(ctx: &AppContext, user: &User) -> Principal {
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

/// `story`: per-language `summary` and `secret` (hidden from everyone by field access), shared
/// `code`; `brief`: per-language `summary`.
async fn types(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                )
                .with_field(
                    FieldDefinition::new(name("secret"), "Secret", name("text")).per_language(true),
                )
                .with_field(FieldDefinition::new(name("code"), "Code", name("text"))),
        )
        .await
        .expect("story");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("brief"), "Brief").with_field(
                FieldDefinition::new(name("summary"), "Summary", name("text")).per_language(true),
            ),
        )
        .await
        .expect("brief");
    ctx.hooks.register(
        "entity.content.view_fields",
        "confidential",
        0,
        handler_fn(|_payload: Value| async { Ok(json!({ "hidden": ["secret"] })) }),
    );
}

/// The roles: `editor` (stories and pages, unpublished content), `translator` (French
/// stories and pages), `reader` (published content).
async fn roles(ctx: &AppContext) {
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "api.tokens.own",
            "content.view_published",
            "content.view_unpublished",
            "content.story.create",
            "content.story.edit_any",
            "content.story.delete_any",
            "content.brief.create",
            "content.brief.edit_any",
        ],
    )
    .await;
    role(
        ctx,
        "translator",
        &[
            "admin.access",
            "api.tokens.own",
            "content.view_published",
            "content.story.translate_any",
            "content.brief.translate_any",
            "language.fr.translate",
        ],
    )
    .await;
    role(ctx, "reader", &["api.tokens.own", "content.view_published"]).await;
}

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn edit(title: &str, published: bool, values: Value) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published,
        fields: fields(values),
    }
}

async fn call(
    app: &App,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
    headers: &[(&str, &str)],
) -> TestResponse {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    for (key, value) in headers {
        builder = builder.header(*key, *value);
    }
    let request = builder
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

async fn get(app: &App, path: &str, token: Option<&str>) -> TestResponse {
    call(app, Method::GET, path, token, None, &[]).await
}

fn code(response: &TestResponse) -> String {
    response.json()["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn uuid(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().expect("an id")).expect("a uuid")
}

fn vary(response: &TestResponse) -> String {
    response.header_all("vary").join(", ").to_lowercase()
}

/// A site with its languages, types and roles; an editor, a French translator and a reader,
/// their principals' tokens.
struct Site {
    app: App,
    editor: Principal,
    editor_token: String,
    translator_token: String,
    reader_token: String,
}

async fn site(db: Db) -> Site {
    let app = app(db).await;
    let ctx = app.context();
    languages(ctx).await;
    types(ctx).await;
    roles(ctx).await;
    let editor = user(ctx, "eddie", &["editor"]).await;
    let translator = user(ctx, "tom", &["translator"]).await;
    let reader = user(ctx, "rita", &["reader"]).await;
    let editor_token = token(ctx, editor.id, None).await;
    let translator_token = token(ctx, translator.id, None).await;
    let reader_token = token(ctx, reader.id, None).await;
    let editor = principal(ctx, &editor).await;
    Site {
        app,
        editor,
        editor_token,
        translator_token,
        reader_token,
    }
}

/// A published English story with a shared code and per-language values.
async fn story(site: &Site, title: &str) -> corlith_entity::Entity {
    site.app
        .context()
        .entity_access
        .create(
            &site.editor,
            name("content"),
            name("story"),
            edit(
                title,
                true,
                json!({ "summary": "In English", "secret": "classified", "code": "S-1" }),
            ),
        )
        .await
        .expect("story")
}

// -- the adversarial tests ------------------------------------------------------------------

/// The `language` parameter names only an enabled language of the site, once: anything else —
/// a disabled one, an unknown one, a header-splitting attempt, markup — is `invalid_query`,
/// never echoed, with the same code whatever language the message is in.
#[corlith_db::test]
async fn attack_the_language_parameter_takes_enabled_languages_only(db: Db) {
    let site = site(db).await;
    for (query, header) in [
        ("language=es", "en"),
        ("language=xx", "en"),
        ("language=fr%0d%0aSet-Cookie:%20a=b", "en"),
        ("language=%3Cscript%3Ealert(1)%3C/script%3E", "fr"),
        ("language=fr&language=de", "en"),
        ("language=", "en"),
    ] {
        let response = call(
            &site.app,
            Method::GET,
            &format!("/api/v1/types?{query}"),
            None,
            None,
            &[("accept-language", header)],
        )
        .await;
        assert_eq!(
            response.status.as_u16(),
            400,
            "{query}: {}",
            response.text()
        );
        assert_eq!(code(&response), "invalid_query", "{query}");
        let text = response.text();
        assert!(
            !text.contains("script") && !text.contains("Set-Cookie"),
            "{query}: {text}"
        );
        assert!(
            response
                .header("set-cookie")
                .is_none_or(|c| !c.contains("a=b"))
        );
        assert_eq!(response.header("cache-control"), Some("no-store"));
    }
    // The message follows the language the request had otherwise (French by its header), the
    // code does not.
    let french = call(
        &site.app,
        Method::GET,
        "/api/v1/types?language=xx",
        None,
        None,
        &[("accept-language", "fr")],
    )
    .await;
    let english = call(
        &site.app,
        Method::GET,
        "/api/v1/types?language=xx",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(code(&french), code(&english));
    assert_ne!(
        french.json()["error"]["message"],
        english.json()["error"]["message"],
        "{} / {}",
        french.text(),
        english.text()
    );
}

/// `Accept-Language` of any size or shape answers (the site language when it names nothing
/// usable), says it varies by the header, and is never cached; an explicit `language` or a URL
/// prefix decides without the header.
#[corlith_db::test]
async fn attack_accept_language_of_any_shape_answers_and_varies(db: Db) {
    let site = site(db).await;
    let long = "x".repeat(4000);
    let many = vec!["es"; 200].join(", ");
    for header in [
        long.as_str(),
        many.as_str(),
        "fr;q=1.5",
        "fr;q=abc, de",
        "*",
        ";;;,,,",
        "fr-FR-x-private-use-that-goes-on-and-on",
    ] {
        let response = call(
            &site.app,
            Method::GET,
            "/api/v1",
            None,
            None,
            &[("accept-language", header)],
        )
        .await;
        assert_eq!(response.status, StatusCode::OK, "{header}");
        assert!(vary(&response).contains("accept-language"), "{header}");
        assert_eq!(response.header("cache-control"), Some("no-store"));
        assert!(response.header("content-language").is_some(), "{header}");
    }
    let picked = call(
        &site.app,
        Method::GET,
        "/api/v1",
        None,
        None,
        &[("accept-language", "de;q=0.5, fr-CA;q=0.9")],
    )
    .await;
    assert_eq!(picked.header("content-language"), Some("fr"));
    let explicit = call(
        &site.app,
        Method::GET,
        "/api/v1?language=de",
        None,
        None,
        &[("accept-language", "fr")],
    )
    .await;
    assert_eq!(explicit.header("content-language"), Some("de"));
    assert!(!vary(&explicit).contains("accept-language"));
    let prefixed = call(
        &site.app,
        Method::GET,
        "/fr/api/v1",
        None,
        None,
        &[("accept-language", "de")],
    )
    .await;
    assert_eq!(prefixed.status, StatusCode::OK, "{}", prefixed.text());
    assert_eq!(prefixed.header("content-language"), Some("fr"));
    assert!(!vary(&prefixed).contains("accept-language"));
}

/// Asking for a language never reaches a version the caller may not view: an unpublished
/// translation (and its title) stays hidden from readers and anonymous callers, who get the
/// item's original, in a single read, a list, the translation list and the translation itself
/// (answered exactly like one that does not exist).
#[corlith_db::test]
async fn attack_the_language_never_reaches_an_unpublished_translation(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    translation::add(
        ctx,
        &site.editor,
        item.id,
        "fr",
        None,
        edit("Embargo secret", false, json!({ "summary": "Pas encore" })),
    )
    .await
    .expect("unpublished translation");
    let path = format!("/api/v1/types/story/items/{}", item.id);
    for who in [None, Some(site.reader_token.as_str())] {
        for query in ["?language=fr", "?language=de"] {
            let read = get(&site.app, &format!("{path}{query}"), who).await;
            assert_eq!(read.status, StatusCode::OK, "{}", read.text());
            assert!(!read.text().contains("Embargo"), "{}", read.text());
            let shown = read.json()["item"].clone();
            assert_eq!(shown["title"], json!("Hello"));
            assert_eq!(shown["language"], json!("en"));
            assert_eq!(shown["languages"], json!(["en"]));
            assert_eq!(shown["translation"], Value::Null);
            let list = get(&site.app, &format!("/api/v1/types/story/items{query}"), who).await;
            assert!(!list.text().contains("Embargo"), "{}", list.text());
        }
        let translations = get(&site.app, &format!("{path}/translations"), who).await;
        assert_eq!(
            translations.json()["items"],
            json!([]),
            "{}",
            translations.text()
        );
        let hidden = get(&site.app, &format!("{path}/translations/fr"), who).await;
        let missing = get(&site.app, &format!("{path}/translations/de"), who).await;
        assert_eq!(hidden.status, StatusCode::NOT_FOUND);
        assert_eq!(
            hidden.body, missing.body,
            "an unpublished translation is told apart"
        );
    }
    // The editor, who may view it, reads it in French; the item's revision stays the item's.
    let read = get(
        &site.app,
        &format!("{path}?language=fr"),
        Some(&site.editor_token),
    )
    .await;
    let shown = read.json()["item"].clone();
    assert_eq!(shown["title"], json!("Embargo secret"));
    assert_eq!(shown["language"], json!("fr"));
    assert_eq!(
        shown["fields"]["code"],
        json!("S-1"),
        "shared from the original"
    );
    assert_eq!(shown["revision"], json!(item.revision_id));
    assert_eq!(
        read.header("etag"),
        Some(etag::of(item.revision_id).as_str())
    );
    assert_eq!(shown["translation"]["language"], json!("fr"));
}

/// A translation held in a review stage that is not live is not shown to readers in its
/// language: they get the original until a move publishes it.
#[corlith_db::test]
async fn attack_a_translation_held_in_review_is_not_shown(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }
        ],
        "subtypes": ["story"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    // The translator adds the French version: it begins in the starting stage.
    let added = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/fr", item.id),
        Some(&site.translator_token),
        Some(&json!({ "title": "Brouillon en revue", "fields": { "summary": "Bonjour" } })),
        &[],
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    assert_eq!(
        added.json()["translation"]["stage"]["stage"]["name"],
        json!("draft"),
        "{}",
        added.text()
    );
    for who in [None, Some(site.reader_token.as_str())] {
        let read = get(
            &site.app,
            &format!("/api/v1/types/story/items/{}?language=fr", item.id),
            who,
        )
        .await;
        assert!(!read.text().contains("Brouillon"), "{}", read.text());
        assert_eq!(read.json()["item"]["language"], json!("en"));
    }
}

/// A translation body never carries a shared field (it is the item's, in every language) nor
/// one the caller may not see: both are refused by name (422), nothing is written, and the
/// original's shared value stands. A hidden field is never shown through a translation either.
#[corlith_db::test]
async fn attack_a_translation_body_cannot_carry_shared_or_hidden_fields(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    let path = format!("/api/v1/types/story/items/{}/translations/fr", item.id);
    for (body, field) in [
        (
            json!({ "title": "Bonjour", "fields": { "code": "HIJACKED" } }),
            "fields.code",
        ),
        (
            json!({ "title": "Bonjour", "fields": { "secret": "planted" } }),
            "fields.secret",
        ),
    ] {
        let refused = call(
            &site.app,
            Method::PUT,
            &path,
            Some(&site.translator_token),
            Some(&body),
            &[],
        )
        .await;
        assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
        assert_eq!(code(&refused), "validation_failed");
        assert!(
            refused.json()["error"]["fields"].get(field).is_some(),
            "{}",
            refused.text()
        );
    }
    assert!(
        translation::translation_in(ctx, &item, "fr")
            .await
            .expect("read")
            .is_none(),
        "nothing was written"
    );
    let added = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&json!({ "title": "Bonjour", "published": true, "fields": { "summary": "En français" } })),
        &[],
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    let revision = etag::of(uuid(&added.json()["translation"]["revision"]));
    // Changing it: the shared field is refused again, by name.
    let refused = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&json!({ "fields": { "code": "HIJACKED" } })),
        &[("if-match", &revision)],
    )
    .await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
    let stored = ctx.entities.get_raw(item.id).await.expect("item");
    assert_eq!(stored.fields["code"], json!("S-1"));
    // Read in French by anyone: the hidden field is in no answer.
    for who in [None, Some(site.editor_token.as_str())] {
        let read = get(
            &site.app,
            &format!("/api/v1/types/story/items/{}?language=fr", item.id),
            who,
        )
        .await;
        assert_eq!(read.json()["item"]["title"], json!("Bonjour"));
        assert!(!read.text().contains("classified"), "{}", read.text());
        let own = get(&site.app, &path, who).await;
        assert!(!own.text().contains("classified"), "{}", own.text());
    }
}

/// A token scoped to one content type cannot translate another, and a translator for one
/// language cannot write another: both are refused (403) and nothing is written.
#[corlith_db::test]
async fn attack_a_token_scope_and_language_grants_bound_translation(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    let tom = ctx
        .users
        .find_by_username("tom")
        .await
        .expect("read")
        .expect("tom");
    let pages_only = token(
        ctx,
        tom.id,
        Some(&[
            "admin.access",
            "content.view_published",
            "content.brief.translate_any",
            "language.fr.translate",
        ]),
    )
    .await;
    let path = format!("/api/v1/types/story/items/{}/translations", item.id);
    let body = json!({ "title": "Bonjour", "fields": { "summary": "x" } });
    let scoped = call(
        &site.app,
        Method::PUT,
        &format!("{path}/fr"),
        Some(&pages_only),
        Some(&body),
        &[],
    )
    .await;
    assert_eq!(scoped.status, StatusCode::FORBIDDEN, "{}", scoped.text());
    let german = call(
        &site.app,
        Method::PUT,
        &format!("{path}/de"),
        Some(&site.translator_token),
        Some(&body),
        &[],
    )
    .await;
    assert_eq!(german.status, StatusCode::FORBIDDEN, "{}", german.text());
    let reader = call(
        &site.app,
        Method::PUT,
        &format!("{path}/fr"),
        Some(&site.reader_token),
        Some(&body),
        &[],
    )
    .await;
    assert_eq!(reader.status, StatusCode::FORBIDDEN, "{}", reader.text());
    for code in ["fr", "de"] {
        assert!(
            translation::translation_in(ctx, &item, code)
                .await
                .expect("read")
                .is_none()
        );
    }
    // The reader is stopped before any translate decision: writing needs `admin.access`.
    assert_eq!(
        reader.json()["error"]["message"],
        call(
            &site.app,
            Method::PUT,
            &format!("{path}/de"),
            Some(&site.reader_token),
            Some(&body),
            &[],
        )
        .await
        .json()["error"]["message"],
        "{}",
        reader.text()
    );
    // A translator who may view an unpublished item, but not edit it, may translate it but not
    // publish the translation (the publish rule itself, not a hidden item, refuses it).
    role(
        ctx,
        "proofreader",
        &[
            "admin.access",
            "api.tokens.own",
            "content.view_published",
            "content.view_unpublished",
            "content.story.translate_any",
            "language.fr.translate",
        ],
    )
    .await;
    let paula = user(ctx, "paula", &["proofreader"]).await;
    let proofreader = token(ctx, paula.id, None).await;
    let draft = ctx
        .entity_access
        .create(
            &site.editor,
            name("content"),
            name("story"),
            edit("Draft", false, json!({})),
        )
        .await
        .expect("draft");
    let draft_path = format!("/api/v1/types/story/items/{}/translations/fr", draft.id);
    let published = call(
        &site.app,
        Method::PUT,
        &draft_path,
        Some(&proofreader),
        Some(&json!({ "title": "Brouillon", "published": true })),
        &[],
    )
    .await;
    assert_eq!(
        published.status,
        StatusCode::FORBIDDEN,
        "{}",
        published.text()
    );
    assert_eq!(
        published.json()["error"]["message"],
        json!(
            corlith_core::Text::from(corlith_core::msg!("kernel-access-publish-translation"))
                .current()
        ),
        "{}",
        published.text()
    );
    assert!(
        translation::translation_in(ctx, &draft, "fr")
            .await
            .expect("read")
            .is_none()
    );
    let unpublished = call(
        &site.app,
        Method::PUT,
        &draft_path,
        Some(&proofreader),
        Some(&json!({ "title": "Brouillon", "published": false })),
        &[],
    )
    .await;
    assert_eq!(
        unpublished.status,
        StatusCode::CREATED,
        "{}",
        unpublished.text()
    );
}

/// Request headers, by name and value.
type Headers<'a> = Vec<(&'a str, &'a str)>;

/// Two answers the caller cannot tell apart: status, every header (but the request's own id,
/// new for every request) and the body.
fn assert_alike(one: &TestResponse, other: &TestResponse, what: &str) {
    assert_eq!(
        one.status,
        other.status,
        "{what}: {} / {}",
        one.text(),
        other.text()
    );
    let headers = |response: &TestResponse| {
        let mut headers = response.headers.clone();
        headers.remove("x-request-id");
        headers
    };
    assert_eq!(headers(one), headers(other), "{what}");
    assert_eq!(
        one.body,
        other.body,
        "{what}: {} / {}",
        one.text(),
        other.text()
    );
}

/// Twenty-first review M1: a write cannot tell a translation the caller may not view from a
/// missing one. A French translator (who may not add German) sends the same `PUT`s and `DELETE`
/// for German to an item with an unpublished German translation and to one without: the
/// answers are identical — status, headers and body — whatever the body, with or without
/// `If-Match` or an `Idempotency-Key`; nothing is written.
#[corlith_db::test]
async fn attack_a_write_tells_no_hidden_translation_from_a_missing_one(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let hidden = story(&site, "Embargoed").await;
    let german = translation::add(
        ctx,
        &site.editor,
        hidden.id,
        "de",
        None,
        edit("Geheim", false, json!({ "summary": "Noch nicht" })),
    )
    .await
    .expect("unpublished German");
    let missing = story(&site, "Plain").await;
    let at = |item: Uuid| format!("/api/v1/types/story/items/{item}/translations/de");
    let revision = etag::of(german.revision_id);
    let bodies = [
        json!({ "title": "Hallo" }),
        json!({ "title": "Hallo", "published": true, "fields": { "summary": "x" } }),
        json!({ "fields": { "summary": "x" } }),
        json!({ "title": "Hallo", "source_language": "fr" }),
    ];
    for (index, body) in bodies.iter().enumerate() {
        let keys = [format!("probe-{index}-a"), format!("probe-{index}-b")];
        let cases: [(&str, Headers, Headers); 3] = [
            ("no headers", vec![], vec![]),
            (
                "If-Match",
                vec![("if-match", revision.as_str())],
                vec![("if-match", revision.as_str())],
            ),
            (
                "Idempotency-Key",
                vec![("idempotency-key", keys[0].as_str())],
                vec![("idempotency-key", keys[1].as_str())],
            ),
        ];
        for (what, on_hidden, on_missing) in cases {
            let one = call(
                &site.app,
                Method::PUT,
                &at(hidden.id),
                Some(&site.translator_token),
                Some(body),
                &on_hidden,
            )
            .await;
            let other = call(
                &site.app,
                Method::PUT,
                &at(missing.id),
                Some(&site.translator_token),
                Some(body),
                &on_missing,
            )
            .await;
            assert_alike(&one, &other, &format!("PUT {body} with {what}"));
            assert_eq!(one.status, StatusCode::FORBIDDEN, "{}", one.text());
        }
    }
    for headers in [vec![], vec![("if-match", revision.as_str())]] {
        let one = call(
            &site.app,
            Method::DELETE,
            &at(hidden.id),
            Some(&site.translator_token),
            None,
            &headers,
        )
        .await;
        let other = call(
            &site.app,
            Method::DELETE,
            &at(missing.id),
            Some(&site.translator_token),
            None,
            &headers,
        )
        .await;
        assert_alike(&one, &other, "DELETE");
        // Refused on the item alone before the slot is read (twenty-third review P1): one who
        // may not delete German versions is told so, whatever is there.
        assert_eq!(one.status, StatusCode::FORBIDDEN, "{}", one.text());
    }
    let kept = ctx.entities.get_raw(german.id).await.expect("still there");
    assert_eq!(kept.revision_id, german.revision_id, "nothing was written");
    // M5: a caller who may not write cannot tell a configured (disabled) language from an
    // unknown one either.
    let disabled = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/es", missing.id),
        Some(&site.reader_token),
        Some(&bodies[0]),
        &[],
    )
    .await;
    let unknown = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/zz", missing.id),
        Some(&site.reader_token),
        Some(&bodies[0]),
        &[],
    )
    .await;
    assert_alike(
        &disabled,
        &unknown,
        "a disabled language and an unknown one",
    );
    assert!(
        translation::translation_in(ctx, &missing, "de")
            .await
            .expect("read")
            .is_none(),
        "nothing was added"
    );
}

/// Twenty-third review P1: a caller who may not write into a language causes no decision on a
/// translation it cannot see — the slot is not read before its right is decided on the item
/// alone. A French translator's `PUT` and `DELETE` for German, to an item whose published German
/// translation an access rule hides and to one without, ask no access hook anything about the
/// German translation and cost the same statements; the answers are alike.
#[corlith_db::test]
async fn attack_a_refused_write_looks_at_no_hidden_translation(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    let site = site(db).await;
    let ctx = site.app.context();
    let asked = Arc::new(AtomicU64::new(0));
    {
        let asked = asked.clone();
        ctx.hooks.register(
            "entity.content.story.access",
            "embargo",
            0,
            handler_fn(move |payload: Value| {
                let asked = asked.clone();
                async move {
                    if payload["entity"]["language"] == json!("de") {
                        asked.fetch_add(1, Ordering::SeqCst);
                    }
                    let embargoed = payload["operation"] == json!("view")
                        && payload["entity"]["title"] == json!("Geheim");
                    Ok(json!({ "allowed": !embargoed }))
                }
            }),
        );
    }
    let hidden = story(&site, "Embargoed").await;
    translation::add(
        ctx,
        &site.editor,
        hidden.id,
        "de",
        None,
        edit("Geheim", true, json!({ "summary": "Noch nicht" })),
    )
    .await
    .expect("German, hidden by the rule");
    let missing = story(&site, "Plain").await;
    let at = |item: Uuid| format!("/api/v1/types/story/items/{item}/translations/de");
    let body = json!({ "title": "Hallo", "fields": { "summary": "x" } });
    for method in [Method::PUT, Method::DELETE] {
        let sent = if method == Method::PUT {
            Some(&body)
        } else {
            None
        };
        // Once each first: what is cached after a first request is cached for both.
        for item in [hidden.id, missing.id] {
            call(
                &site.app,
                method.clone(),
                &at(item),
                Some(&site.translator_token),
                sent,
                &[],
            )
            .await;
        }
        asked.store(0, Ordering::SeqCst);
        let (one, on_hidden) = corlith_db::testing::count(call(
            &site.app,
            method.clone(),
            &at(hidden.id),
            Some(&site.translator_token),
            sent,
            &[],
        ))
        .await;
        let (other, on_missing) = corlith_db::testing::count(call(
            &site.app,
            method.clone(),
            &at(missing.id),
            Some(&site.translator_token),
            sent,
            &[],
        ))
        .await;
        assert_alike(&one, &other, &format!("{method}"));
        assert_eq!(
            one.status,
            StatusCode::FORBIDDEN,
            "{method}: {}",
            one.text()
        );
        assert_eq!(
            asked.load(Ordering::SeqCst),
            0,
            "P1: {method} asked an access hook about the hidden German translation"
        );
        assert_eq!(
            on_hidden, on_missing,
            "P1: {method} did more work for the hidden German translation"
        );
    }
}

/// Twenty-third review, missing test 1: the batched decision `viewable_translations` is the
/// per-item `allows(View)`, translation by translation, for every kind of principal, over a
/// mixed page — published and unpublished originals and translations, items and translations
/// in review stages, a translation in a disabled language, a field hidden by field access, an
/// access hook and a `restrict_query` handler that each deny their own subset.
#[corlith_db::test]
async fn the_batched_translation_decision_is_the_per_item_one(db: Db) {
    use std::collections::BTreeSet;
    let site = site(db).await;
    let ctx = site.app.context();
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }
        ],
        "subtypes": ["brief"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    // Twenty-fourth review Q9: an owner-dependent grant over items of different owners (there
    // is no `view_own_unpublished`: an owner holding `edit_own` views her own unpublished
    // items, and only hers).
    role(
        ctx,
        "owner",
        &[
            "content.view_published",
            "content.story.create",
            "content.story.edit_own",
        ],
    )
    .await;
    let olga = user(ctx, "olga", &["owner"]).await;
    let olga = principal(ctx, &olga).await;
    let mut originals = Vec::new();
    for (index, published) in [true, false, true, true, false, true]
        .into_iter()
        .enumerate()
    {
        let subtype = if index % 3 == 2 { "brief" } else { "story" };
        let title = match index {
            3 => "Denied item".to_owned(),
            _ => format!("Item {index}"),
        };
        // Two unpublished stories are Olga's own.
        let author = if index == 1 || index == 4 {
            &olga
        } else {
            &site.editor
        };
        let original = ctx
            .entity_access
            .create(
                author,
                name("content"),
                name(subtype),
                // A staged item's publication follows its stage.
                edit(
                    &title,
                    published && subtype == "story",
                    json!({ "summary": "x" }),
                ),
            )
            .await
            .expect("original");
        for (code, translated) in [("fr", true), ("de", false), ("es", true)] {
            let title = if index == 0 && code == "de" {
                "Denied version".to_owned()
            } else {
                format!("{title} {code}")
            };
            translation::add(
                ctx,
                &site.editor,
                original.id,
                code,
                None,
                edit(
                    &title,
                    translated && published && subtype == "story",
                    json!({ "summary": "y" }),
                ),
            )
            .await
            .expect("translation");
        }
        originals.push(original.id);
    }
    // An access hook denies viewing what is titled "Denied …"; a restricted query hides the
    // French translation of the first item and the whole fifth item.
    ctx.hooks.register(
        "entity.content.access",
        "denier",
        0,
        handler_fn(|payload: Value| async move {
            let denied = payload["operation"] == json!("view")
                && payload["entity"]["title"]
                    .as_str()
                    .is_some_and(|title| title.starts_with("Denied"));
            Ok(json!({ "allowed": !denied }))
        }),
    );
    let first_french = translation::translation_in(
        ctx,
        &ctx.entities.get_raw(originals[0]).await.expect("first"),
        "fr",
    )
    .await
    .expect("read")
    .expect("French");
    let hidden = vec![first_french.id, originals[5]];
    ctx.hooks.register(
        "entity.content.restrict_query",
        "narrower",
        0,
        handler_fn(move |_: Value| {
            let hidden = hidden.clone();
            async move { Ok(json!({ "restrictions": [{ "not": { "ids": hidden } }] })) }
        }),
    );
    // A handler that narrows a query asking for one row differently from one asking for many
    // (twenty-fourth review Q9): it hides the Spanish translation of the first item only from
    // a query with a limit of one.
    let shaped = translation::translation_in(
        ctx,
        &ctx.entities.get_raw(originals[0]).await.expect("first"),
        "es",
    )
    .await
    .expect("read")
    .expect("Spanish")
    .id;
    ctx.hooks.register(
        "entity.content.restrict_query",
        "shaped",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(if payload["query"]["limit"] == json!(1) {
                json!({ "restrictions": [{ "not": { "ids": [shaped] } }] })
            } else {
                json!({ "restrictions": [] })
            })
        }),
    );
    let stored = ctx.entities.get_many_raw(&originals).await.expect("stored");
    let mut principals = vec![(
        "anonymous",
        ctx.access.principal_for(None).await.expect("anonymous"),
    )];
    for username in ["eddie", "tom", "rita", "olga"] {
        let account = ctx
            .users
            .find_by_username(username)
            .await
            .expect("read")
            .expect("account");
        principals.push((username, principal(ctx, &account).await));
    }
    let mut decided = 0;
    for (who, principal) in &principals {
        let batched: BTreeSet<Uuid> = ctx
            .entity_access
            .viewable_translations(principal, &stored)
            .await
            .expect("batched")
            .into_iter()
            .map(|translation| translation.id)
            .collect();
        let mut single = BTreeSet::new();
        for original in &stored {
            for version in translation::translations_of(ctx, original)
                .await
                .expect("translations")
            {
                decided += 1;
                if ctx
                    .entity_access
                    .allows(
                        principal,
                        corlith_kernel::Operation::View,
                        &corlith_kernel::Target::entity(&version),
                    )
                    .await
                    .expect("decided")
                {
                    single.insert(version.id);
                }
            }
        }
        assert_eq!(batched, single, "{who}");
        // The same for a list of rows, items and translations alike (`viewable_ids`), among
        // them a row its caller read before it changed (its copy says otherwise than the row).
        let mut rows = stored.clone();
        for original in &stored {
            rows.extend(
                translation::translations_of(ctx, original)
                    .await
                    .expect("translations"),
            );
        }
        if let Some(changed) = rows.iter_mut().rev().find(|row| row.status) {
            changed.status = false;
        }
        let mut single = BTreeSet::new();
        for row in &rows {
            if ctx
                .entity_access
                .allows(
                    principal,
                    corlith_kernel::Operation::View,
                    &corlith_kernel::Target::entity(row),
                )
                .await
                .expect("decided")
            {
                single.insert(row.id);
            }
        }
        let batched = ctx
            .entity_access
            .viewable_ids(principal, &rows)
            .await
            .expect("batched rows");
        assert_eq!(batched, single, "{who}: a list of rows");
        assert!(!batched.is_empty(), "{who} sees something");
    }
    assert_eq!(decided, principals.len() * originals.len() * 3);
}

/// Twenty-third review P10: the kernel's add decides who may add before it answers anything
/// about the item — a caller who may not view an unpublished item learns nothing of its
/// language by naming it — and a translation another request adds after the kernel's slot
/// check answers as a taken language (422 on `language`). The simulated race reaches the entity
/// layer's own check; the narrower window between that check and the insert (the unique
/// index, mapped to the same answer) is not reached by this test.
#[corlith_db::test]
async fn attack_the_kernels_add_tells_nothing_before_it_decides(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let site = site(db).await;
    let ctx = site.app.context();
    let draft = ctx
        .entity_access
        .create(
            &site.editor,
            name("content"),
            name("story"),
            edit("Draft", false, json!({ "summary": "x" })),
        )
        .await
        .expect("draft");
    let rita = ctx
        .users
        .find_by_username("rita")
        .await
        .expect("read")
        .expect("rita");
    let rita = principal(ctx, &rita).await;
    let mut answers = Vec::new();
    for code in ["en", "fr"] {
        let refused = translation::add(
            ctx,
            &rita,
            draft.id,
            code,
            None,
            edit("x", false, json!({})),
        )
        .await
        .expect_err("may not view the draft");
        answers.push(format!("{refused:?}"));
    }
    assert_eq!(
        answers[0], answers[1],
        "P10: the original's language was told before the decision"
    );
    // A concurrent add, simulated by a handler that adds the same language first.
    let armed = Arc::new(AtomicBool::new(true));
    {
        let (armed, weak) = (armed.clone(), ctx.downgrade());
        let editor = site.editor.clone();
        ctx.hooks.register(
            "entity.content.before_save",
            "racer",
            0,
            handler_fn(move |payload: Value| {
                let (armed, weak, editor) = (armed.clone(), weak.clone(), editor.clone());
                async move {
                    if payload["language"] == json!("de")
                        && !payload["translation_of"].is_null()
                        && armed.swap(false, Ordering::SeqCst)
                        && let Some(ctx) = weak.upgrade()
                    {
                        let original = uuid(&payload["translation_of"]);
                        ctx.entity_access
                            .create_translation(
                                &editor,
                                original,
                                "de",
                                edit("Zuerst", false, json!({})),
                            )
                            .await
                            .expect("the other request's add");
                    }
                    Ok(payload)
                }
            }),
        );
    }
    let item = story(&site, "Raced").await;
    let raced = translation::add(
        ctx,
        &site.editor,
        item.id,
        "de",
        None,
        edit("Zweiter", false, json!({})),
    )
    .await
    .expect_err("taken meanwhile");
    assert!(
        matches!(&raced, corlith_core::Error::Validation(problems) if !problems.get("language").is_empty()),
        "P10: a race answered {raced:?}"
    );
}

/// Twenty-first review test gap: `DELETE`'s own visibility check is the only one on its path (no
/// later read of the translation hides it). A caller who may delete German translations, but
/// whom an access rule keeps from viewing one, gets exactly the answer of a missing one, and
/// it stays.
#[corlith_db::test]
async fn attack_a_delete_of_a_translation_one_may_not_view_is_not_found(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    // An access rule hides every German translation titled "Geheim" from viewing, whoever asks.
    ctx.hooks.register(
        "entity.content.story.access",
        "embargo",
        0,
        handler_fn(|payload: Value| async move {
            let embargoed = payload["operation"] == json!("view")
                && payload["entity"]["language"] == json!("de")
                && payload["entity"]["title"] == json!("Geheim");
            Ok(if embargoed {
                json!({ "allowed": false })
            } else {
                json!({ "allowed": true })
            })
        }),
    );
    role(
        ctx,
        "german",
        &[
            "admin.access",
            "api.tokens.own",
            "content.view_published",
            "content.story.translate_any",
            "language.de.translate",
        ],
    )
    .await;
    let greta = user(ctx, "greta", &["german"]).await;
    let greta = token(ctx, greta.id, None).await;
    let hidden = story(&site, "Embargoed").await;
    let german = translation::add(
        ctx,
        &site.editor,
        hidden.id,
        "de",
        None,
        edit("Geheim", true, json!({})),
    )
    .await
    .expect("German");
    let missing = story(&site, "Plain").await;
    let at = |item: Uuid| format!("/api/v1/types/story/items/{item}/translations/de");
    let one = call(
        &site.app,
        Method::DELETE,
        &at(hidden.id),
        Some(&greta),
        None,
        &[],
    )
    .await;
    let other = call(
        &site.app,
        Method::DELETE,
        &at(missing.id),
        Some(&greta),
        None,
        &[],
    )
    .await;
    assert_alike(&one, &other, "DELETE");
    assert_eq!(one.status, StatusCode::NOT_FOUND, "{}", one.text());
    assert!(ctx.entities.get_raw(german.id).await.is_ok(), "not deleted");
}

/// Twenty-first review M1, the unavoidable case: a translator who may add a language learns
/// only that the slot is taken when a translation there is hidden from them — one answer
/// (422 on `language`), whether the hidden translation is published or not, and nothing is
/// written.
#[corlith_db::test]
async fn attack_a_hidden_translation_answers_only_that_the_language_is_taken(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    ctx.hooks.register(
        "entity.content.story.access",
        "embargo",
        0,
        handler_fn(|payload: Value| async move {
            let embargoed = payload["operation"] == json!("view")
                && payload["entity"]["language"] == json!("de")
                && payload["entity"]["title"]
                    .as_str()
                    .is_some_and(|title| title.starts_with("Geheim"));
            Ok(json!({ "allowed": !embargoed }))
        }),
    );
    role(
        ctx,
        "german",
        &[
            "admin.access",
            "api.tokens.own",
            "content.view_published",
            "content.story.translate_any",
            "language.de.translate",
        ],
    )
    .await;
    let greta = user(ctx, "greta", &["german"]).await;
    let greta = token(ctx, greta.id, None).await;
    let mut answers = Vec::new();
    for published in [false, true] {
        let item = story(&site, "Embargoed").await;
        let german = translation::add(
            ctx,
            &site.editor,
            item.id,
            "de",
            None,
            edit("Geheim", published, json!({})),
        )
        .await
        .expect("German");
        let path = format!("/api/v1/types/story/items/{}/translations/de", item.id);
        let answer = call(
            &site.app,
            Method::PUT,
            &path,
            Some(&greta),
            Some(&json!({ "title": "Hallo" })),
            &[],
        )
        .await;
        assert_eq!(answer.status.as_u16(), 422, "{}", answer.text());
        assert!(
            answer.json()["error"]["fields"].get("language").is_some(),
            "{}",
            answer.text()
        );
        let kept = ctx.entities.get_raw(german.id).await.expect("kept");
        assert_eq!(kept.revision_id, german.revision_id);
        answers.push(answer);
    }
    assert_alike(&answers[0], &answers[1], "published or not");
}

/// Twenty-first review M2: `source_language` is no existence probe. A French translator adds
/// French translations "from German" to an item with an unpublished German translation and to
/// one without: the same refusal for both (a source the caller may not view is no source), and
/// nothing is written.
#[corlith_db::test]
async fn attack_the_source_language_tells_no_hidden_translation_from_a_missing_one(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let hidden = story(&site, "Embargoed").await;
    translation::add(
        ctx,
        &site.editor,
        hidden.id,
        "de",
        None,
        edit("Geheim", false, json!({})),
    )
    .await
    .expect("unpublished German");
    let missing = story(&site, "Plain").await;
    let at = |item: Uuid| format!("/api/v1/types/story/items/{item}/translations/fr");
    let body = json!({ "title": "Bonjour", "source_language": "de" });
    let one = call(
        &site.app,
        Method::PUT,
        &at(hidden.id),
        Some(&site.translator_token),
        Some(&body),
        &[],
    )
    .await;
    let other = call(
        &site.app,
        Method::PUT,
        &at(missing.id),
        Some(&site.translator_token),
        Some(&body),
        &[],
    )
    .await;
    assert_alike(&one, &other, "source_language");
    assert_eq!(one.status.as_u16(), 422, "{}", one.text());
    for item in [&hidden, &missing] {
        assert!(
            translation::translation_in(ctx, item, "fr")
                .await
                .expect("read")
                .is_none(),
            "nothing was written"
        );
    }
    // The kernel's own entry point decides the same way.
    let tom = ctx
        .users
        .find_by_username("tom")
        .await
        .expect("read")
        .expect("tom");
    let tom = principal(ctx, &tom).await;
    for item in [&hidden, &missing] {
        let refused = translation::add(
            ctx,
            &tom,
            item.id,
            "fr",
            Some("de"),
            edit("Bonjour", false, json!({})),
        )
        .await
        .expect_err("no such source");
        assert!(
            matches!(&refused, corlith_core::Error::Validation(problems) if !problems.get("source").is_empty()),
            "{refused:?}"
        );
    }
    // Who may add is decided before the source is looked at: into a language the translator
    // may not add, any source is refused as the add itself is.
    for source in ["de", "xx"] {
        let refused = translation::add(
            ctx,
            &tom,
            hidden.id,
            "es",
            Some(source),
            edit("Hola", false, json!({})),
        )
        .await
        .expect_err("may not add Spanish");
        assert!(
            matches!(refused, corlith_core::Error::AccessDenied(_)),
            "{source}: {refused:?}"
        );
    }
}

/// A list's cursor belongs to its language: used with another, it is refused.
#[corlith_db::test]
async fn attack_a_cursor_is_bound_to_its_language(db: Db) {
    let site = site(db).await;
    for index in 0..3 {
        story(&site, &format!("Story {index}")).await;
    }
    let first = get(
        &site.app,
        "/api/v1/types/story/items?limit=1&language=fr",
        None,
    )
    .await;
    let cursor = first.json()["next_cursor"]
        .as_str()
        .expect("more")
        .to_owned();
    let same = get(
        &site.app,
        &format!("/api/v1/types/story/items?limit=1&language=fr&cursor={cursor}"),
        None,
    )
    .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.text());
    // By the header too: the language decided is what the cursor is bound to.
    let by_header = call(
        &site.app,
        Method::GET,
        &format!("/api/v1/types/story/items?limit=1&cursor={cursor}"),
        None,
        None,
        &[("accept-language", "fr")],
    )
    .await;
    assert_eq!(by_header.status, StatusCode::OK, "{}", by_header.text());
    for other in ["language=de&", ""] {
        let refused = get(
            &site.app,
            &format!("/api/v1/types/story/items?limit=1&{other}cursor={cursor}"),
            None,
        )
        .await;
        assert_eq!(
            code(&refused),
            "invalid_cursor",
            "{other}: {}",
            refused.text()
        );
    }
}

/// A translation's own id is not an item: reading, changing or deleting it through the item
/// operations is not found (its item's translation operations are the way).
#[corlith_db::test]
async fn attack_a_translations_own_id_is_not_an_item(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    let french = translation::add(
        ctx,
        &site.editor,
        item.id,
        "fr",
        None,
        edit("Bonjour", true, json!({})),
    )
    .await
    .expect("translated");
    let path = format!("/api/v1/types/story/items/{}", french.id);
    assert_eq!(
        get(&site.app, &path, None).await.status,
        StatusCode::NOT_FOUND
    );
    let deleted = call(
        &site.app,
        Method::DELETE,
        &path,
        Some(&site.editor_token),
        None,
        &[],
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NOT_FOUND, "{}", deleted.text());
    assert!(ctx.entities.get_raw(french.id).await.is_ok());
}

// -- behaviour ------------------------------------------------------------------------------

/// The French version of an item, its fallback for German, and the languages each caller may
/// read it in; lists, expansions and listings follow the language.
#[corlith_db::test]
async fn items_are_shown_in_the_request_language_with_its_fallbacks(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    translation::add(
        ctx,
        &site.editor,
        item.id,
        "fr",
        None,
        edit("Bonjour", true, json!({ "summary": "En français" })),
    )
    .await
    .expect("translated");
    let path = format!("/api/v1/types/story/items/{}", item.id);
    for (query, title, language) in [
        ("?language=fr", "Bonjour", "fr"),
        ("?language=de", "Bonjour", "fr"),
        ("", "Hello", "en"),
    ] {
        let read = get(&site.app, &format!("{path}{query}"), None).await;
        let shown = read.json()["item"].clone();
        assert_eq!(shown["title"], json!(title), "{query}");
        assert_eq!(shown["language"], json!(language), "{query}");
        // Twenty-first review M6: the header names the language shown, not the one asked for.
        assert_eq!(read.header("content-language"), Some(language), "{query}");
        assert_eq!(shown["languages"], json!(["en", "fr"]), "{query}");
        assert_eq!(shown["fields"]["code"], json!("S-1"));
        assert_eq!(shown["id"], json!(item.id));
    }
    let list = get(&site.app, "/api/v1/types/story/items?language=fr", None).await;
    assert_eq!(list.json()["items"][0]["title"], json!("Bonjour"));
    assert_eq!(list.header("content-language"), Some("fr"));
    let header = call(
        &site.app,
        Method::GET,
        "/api/v1/types/story/items",
        None,
        None,
        &[("accept-language", "fr-CH, en;q=0.5")],
    )
    .await;
    assert_eq!(header.json()["items"][0]["title"], json!("Bonjour"));
    assert_eq!(header.header("content-language"), Some("fr"));
    // The translation list.
    let translations = get(&site.app, &format!("{path}/translations"), None).await;
    let listed = translations.json();
    assert_eq!(listed["language"], json!("en"));
    assert_eq!(listed["items"][0]["language"], json!("fr"));
    assert_eq!(listed["items"][0]["published"], json!(true));
    assert_eq!(listed["items"][0]["outdated"], json!(false));
    assert_eq!(listed["items"][0]["source_language"], json!("en"));
    // The original changes: the translation is outdated.
    ctx.entity_access
        .update(
            &site.editor,
            item.id,
            item.revision_id,
            edit(
                "Hello again",
                true,
                json!({ "summary": "Changed", "code": "S-1" }),
            ),
        )
        .await
        .expect("changed");
    let translations = get(&site.app, &format!("{path}/translations"), None).await;
    assert_eq!(translations.json()["items"][0]["outdated"], json!(true));
    // A list in German: one item shown in French (its fallback), one as written.
    story(&site, "Untranslated").await;
    let mixed = get(&site.app, "/api/v1/types/story/items?language=de", None).await;
    assert_eq!(
        mixed.header("content-language"),
        Some("en, fr"),
        "{}",
        mixed.text()
    );
    let empty = get(&site.app, "/api/v1/types/brief/items?language=de", None).await;
    assert_eq!(
        empty.header("content-language"),
        Some("de"),
        "nothing shown"
    );
}

/// Translations through the API: added (201, `Location`, `ETag`, idempotent), changed with
/// `If-Match` (428 without, 412 stale; current again unless kept outdated), deleted — by a
/// translator who holds the translate permissions and nothing on the item itself.
#[corlith_db::test]
async fn translations_are_added_changed_and_deleted_through_the_admins_rules(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Hello").await;
    let path = format!("/api/v1/types/story/items/{}/translations/fr", item.id);
    let body = json!({ "title": "Bonjour", "published": true, "fields": { "summary": "Salut" } });
    let added = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&body),
        &[("idempotency-key", "fr-1")],
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    assert_eq!(added.header("location"), Some(path.as_str()));
    let shown = added.json()["translation"].clone();
    assert_eq!(shown["item"], json!(item.id));
    assert_eq!(shown["fields"], json!({ "summary": "Salut" }));
    let revision = etag::of(uuid(&shown["revision"]));
    assert_eq!(added.header("etag"), Some(revision.as_str()));
    let replayed = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&body),
        &[("idempotency-key", "fr-1")],
    )
    .await;
    assert_eq!(replayed.status, StatusCode::CREATED, "{}", replayed.text());
    assert_eq!(replayed.header("idempotent-replayed"), Some("true"));
    assert_eq!(replayed.json()["translation"]["id"], shown["id"]);
    let missing = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&json!({ "title": "Bonjour !" })),
        &[],
    )
    .await;
    assert_eq!(missing.status.as_u16(), 428, "{}", missing.text());
    let changed = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&json!({ "title": "Bonjour !" })),
        &[("if-match", &revision)],
    )
    .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text());
    assert_eq!(changed.json()["translation"]["title"], json!("Bonjour !"));
    assert_eq!(
        changed.json()["translation"]["fields"]["summary"],
        json!("Salut"),
        "fields not named keep their values"
    );
    let stale = call(
        &site.app,
        Method::PUT,
        &path,
        Some(&site.translator_token),
        Some(&json!({ "title": "Encore" })),
        &[("if-match", &revision)],
    )
    .await;
    assert_eq!(stale.status.as_u16(), 412, "{}", stale.text());
    // The original's editor deletes it; the item stays.
    let deleted = call(
        &site.app,
        Method::DELETE,
        &path,
        Some(&site.editor_token),
        None,
        &[],
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    assert!(
        translation::translation_in(ctx, &item, "fr")
            .await
            .expect("read")
            .is_none()
    );
    assert!(ctx.entities.get_raw(item.id).await.is_ok());
    // Into the item's own language, or a language the site does not have.
    let own = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/en", item.id),
        Some(&site.editor_token),
        Some(&json!({ "title": "Hello" })),
        &[],
    )
    .await;
    assert_eq!(own.status.as_u16(), 422, "{}", own.text());
    let unknown = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/zz", item.id),
        Some(&site.editor_token),
        Some(&json!({ "title": "Hello" })),
        &[],
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.text());
}

/// Messages follow the request's language; the codes never do.
#[corlith_db::test]
async fn messages_follow_the_language_and_codes_do_not(db: Db) {
    let site = site(db).await;
    let english = get(&site.app, "/api/v1/types/nope", None).await;
    let french = get(&site.app, "/api/v1/types/nope?language=fr", None).await;
    assert_eq!(code(&english), "not_found");
    assert_eq!(code(&french), "not_found");
    assert_eq!(english.json()["error"]["message"], json!("Not found."));
    assert_ne!(french.json()["error"]["message"], json!("Not found."));
    assert_eq!(french.header("content-language"), Some("fr"));
    let refused = call(
        &site.app,
        Method::GET,
        "/api/v1/types/story/items?nope=1",
        None,
        None,
        &[("accept-language", "fr")],
    )
    .await;
    assert_eq!(code(&refused), "invalid_query");
    assert!(
        refused.json()["error"]["message"]
            .as_str()
            .is_some_and(|text| text.contains("paramètre")),
        "{}",
        refused.text()
    );
}

/// Path resolution in a language: a translation's alias resolves in its language for callers
/// who may view the translation, and is an unknown path for everyone else (and in other
/// languages).
#[corlith_db::test]
async fn paths_resolve_per_language(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "story",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let item = story(&site, "About us").await;
    let french = translation::add(
        ctx,
        &site.editor,
        item.id,
        "fr",
        None,
        edit("A propos", true, json!({})),
    )
    .await
    .expect("translated");
    let alias = ctx
        .paths
        .alias_of_in("content", item.id, "fr")
        .await
        .expect("alias")
        .expect("a French alias");
    let resolve = |query: String| {
        let app = &site.app;
        async move { get(app, &format!("/api/v1/paths/resolve?{query}"), None).await }
    };
    let found = resolve(format!("path={alias}&language=fr")).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text());
    assert_eq!(found.json()["item"], json!(item.id));
    assert_eq!(found.json()["language"], json!("fr"));
    let english = resolve("path=/about-us".to_owned()).await;
    assert_eq!(
        english.json()["language"],
        json!("en"),
        "{}",
        english.text()
    );
    // Unpublished, the French alias is an unknown path to visitors.
    translation::save(
        ctx,
        &site.editor,
        french.id,
        french.revision_id,
        edit("A propos", false, json!({})),
        false,
    )
    .await
    .expect("unpublished");
    let hidden = resolve(format!("path={alias}&language=fr")).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{}", hidden.text());
    let editor = get(
        &site.app,
        &format!("/api/v1/paths/resolve?path={alias}&language=fr"),
        Some(&site.editor_token),
    )
    .await;
    assert_eq!(editor.status, StatusCode::OK, "{}", editor.text());
}

/// The description documents the language parameter on every operation and the translation
/// operations, and every listed route answers.
#[corlith_db::test]
async fn the_description_names_the_language_and_the_translation_operations(db: Db) {
    let site = site(db).await;
    let doc = get(&site.app, "/api/v1/openapi.json", None).await.json();
    let translations = &doc["paths"]["/api/v1/types/{type}/items/{id}/translations/{language}"];
    for method in ["get", "put", "delete"] {
        assert!(translations[method]["operationId"].is_string(), "{method}");
    }
    assert!(
        doc["paths"]["/api/v1/types"]["get"]["parameters"]
            .as_array()
            .expect("parameters")
            .iter()
            .any(|param| param["name"] == json!("language"))
    );
}

/// Twenty-first review M3: what one anonymous list costs in statements grows with its items by a
/// small constant each, and not with the site's languages (counted with
/// `corlith_db::testing::count`).
#[corlith_db::test]
async fn the_cost_of_a_list_in_a_language(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let measure = |query: &'static str| {
        let app = &site.app;
        async move {
            let (response, statements) = corlith_db::testing::count(get(
                app,
                &format!("/api/v1/types/story/items?limit=100&{query}"),
                None,
            ))
            .await;
            assert_eq!(response.status, StatusCode::OK, "{}", response.text());
            statements
        }
    };
    let mut items = Vec::new();
    let mut rows = Vec::new();
    for round in 0..2 {
        for index in 0..10 {
            let item = story(&site, &format!("Story {round}-{index}")).await;
            translation::add(
                ctx,
                &site.editor,
                item.id,
                "fr",
                None,
                edit("Bonjour", true, json!({})),
            )
            .await
            .expect("French");
            items.push(item);
        }
        rows.push((
            items.len(),
            measure("language=en").await,
            measure("language=fr").await,
            measure("language=de").await,
        ));
    }
    for code in ["de", "it", "nl"] {
        if code != "de" {
            let mut settings = ctx.languages.settings().await.expect("languages");
            settings.languages.push(language(code, code, true));
            language::save_settings(ctx, &Actor::testing_operator(), settings)
                .await
                .expect("another language");
        }
        for item in &items {
            translation::add(
                ctx,
                &site.editor,
                item.id,
                code,
                None,
                edit("Hallo", true, json!({})),
            )
            .await
            .expect("another translation");
        }
        rows.push((
            items.len(),
            measure("language=en").await,
            measure("language=fr").await,
            measure("language=de").await,
        ));
    }
    eprintln!("M3 cost (items, en, fr, de): {rows:?}");
    // Each item costs a small constant number of statements (measured before the fix: about
    // 34 for an item shown in French, 18 as written; after it, about 9 and 0)…
    let (fewer, more) = (rows[0], rows[1]);
    for (cost, of_fewer, of_more) in [
        ("en", fewer.1, more.1),
        ("fr", fewer.2, more.2),
        ("de", fewer.3, more.3),
    ] {
        assert!(
            of_more.saturating_sub(of_fewer) <= 10 * 15,
            "{cost}: ten more items cost {} statements",
            of_more.saturating_sub(of_fewer)
        );
    }
    // …and the same whatever the number of languages (before the fix, each language with a
    // translation added about 9 statements per item).
    let one = rows[1];
    for (languages, row) in rows.iter().enumerate().skip(2) {
        for (of_one, of_row) in [(one.1, row.1), (one.2, row.2), (one.3, row.3)] {
            assert!(
                of_row <= of_one + 20,
                "{languages}: {of_row} statements against {of_one} with one translation"
            );
        }
    }
}

/// Twenty-fourth review Q3: behind every door, not only HTTP's, the kernel answers a missing id
/// exactly as it answers an id the caller may not view — the page entity (`load_shown`), the
/// translation overview (`overview`) and a translation's save (`save_moving`) give one error.
#[corlith_db::test]
async fn a_missing_id_and_a_hidden_one_are_one_error_in_the_kernel(db: Db) {
    let site = site(db).await;
    let ctx = site.app.context();
    let draft = ctx
        .entity_access
        .create(
            &site.editor,
            name("content"),
            name("story"),
            edit("Draft", false, json!({ "summary": "x" })),
        )
        .await
        .expect("draft");
    let hidden = translation::add(
        ctx,
        &site.editor,
        draft.id,
        "fr",
        None,
        edit("Brouillon", false, json!({ "summary": "y" })),
    )
    .await
    .expect("translation");
    let rita = ctx
        .users
        .find_by_username("rita")
        .await
        .expect("read")
        .expect("rita");
    let rita = principal(ctx, &rita).await;
    let missing = Uuid::now_v7();
    let shown = |id: Uuid| {
        let (ctx, rita) = (ctx.clone(), rita.clone());
        async move {
            format!(
                "{:?}",
                translation::load_shown(&ctx, &rita, id)
                    .await
                    .expect_err("not shown")
            )
        }
    };
    assert_eq!(
        shown(draft.id).await,
        shown(missing).await,
        "Q3: load_shown"
    );
    let overview = |id: Uuid| {
        let (ctx, rita) = (ctx.clone(), rita.clone());
        async move {
            format!(
                "{:?}",
                translation::overview(&ctx, &rita, id)
                    .await
                    .expect_err("no overview")
            )
        }
    };
    assert_eq!(
        overview(draft.id).await,
        overview(missing).await,
        "Q3: overview"
    );
    let saved = |id: Uuid, revision: Uuid| {
        let (ctx, rita) = (ctx.clone(), rita.clone());
        async move {
            format!(
                "{:?}",
                translation::save_moving(
                    &ctx,
                    &rita,
                    id,
                    revision,
                    edit("Changé", false, json!({})),
                    false,
                    None,
                )
                .await
                .expect_err("not saved")
            )
        }
    };
    assert_eq!(
        saved(hidden.id, hidden.revision_id).await,
        saved(missing, Uuid::now_v7()).await,
        "Q3: save_moving"
    );
}

/// Twenty-fourth review Q8: an add through the web API asks each access hook once about the
/// item — its view, the consent of its `update` hooks to a change of its versions, and the
/// consent to a new version — not once per layer the add passes (the API, the kernel's add, the
/// entity layer's).
#[corlith_db::test]
async fn an_api_add_asks_each_hook_once(db: Db) {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    let site = site(db).await;
    let ctx = site.app.context();
    let item = story(&site, "Asked once").await;
    let asked: Arc<Mutex<BTreeMap<String, u32>>> = Arc::default();
    {
        let (asked, id) = (asked.clone(), json!(item.id.to_string()));
        ctx.hooks.register(
            "entity.content.story.access",
            "counter",
            0,
            handler_fn(move |payload: Value| {
                let (asked, id) = (asked.clone(), id.clone());
                async move {
                    let operation = payload["operation"].as_str().unwrap_or_default().to_owned();
                    if payload["entity"]["id"] == id || operation == "create" {
                        *asked.lock().expect("counts").entry(operation).or_default() += 1;
                    }
                    Ok(json!({ "allowed": true }))
                }
            }),
        );
    }
    let response = call(
        &site.app,
        Method::PUT,
        &format!("/api/v1/types/story/items/{}/translations/fr", item.id),
        Some(&site.editor_token),
        Some(&json!({ "title": "Demandé une fois", "fields": { "summary": "x" } })),
        &[],
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
    let asked = asked.lock().expect("counts").clone();
    for operation in ["view", "update", "create"] {
        assert_eq!(
            asked.get(operation).copied(),
            Some(1),
            "Q8: the {operation} hooks were asked {asked:?}"
        );
    }
}

/// Content types and their fields are described in the request's language, where the site has
/// translated them.
#[corlith_db::test]
async fn content_types_are_described_in_the_language_of_the_request(db: Db) {
    let site = site(db).await;
    corlith_kernel::language::configuration::save(
        site.app.context(),
        &Actor::testing_operator(),
        "fr",
        "subtype.content.story",
        std::collections::BTreeMap::from([
            ("label".to_owned(), "Histoire".to_owned()),
            ("fields.summary.label".to_owned(), "Resume".to_owned()),
        ]),
    )
    .await
    .expect("translated");
    let token = Some(site.reader_token.as_str());
    for (query, language, label, field) in [
        ("?language=fr", "fr", "Histoire", "Resume"),
        ("?language=en", "en", "Story", "Summary"),
    ] {
        let one = get(&site.app, &format!("/api/v1/types/story{query}"), token).await;
        assert_eq!(one.header("content-language"), Some(language));
        let all = get(&site.app, &format!("/api/v1/types{query}"), token).await;
        assert_eq!(all.header("content-language"), Some(language));
        let all = all.json()["items"]
            .as_array()
            .expect("types")
            .iter()
            .find(|item| item["name"] == "story")
            .expect("story")
            .clone();
        for story in [one.json(), all] {
            assert_eq!(story["label"], label, "{story}");
            let summary = story["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .find(|item| item["name"] == "summary")
                .expect("summary");
            assert_eq!(summary["label"], field, "{story}");
        }
    }
}
