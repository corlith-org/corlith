//! What a design keeps back never reaches a visitor (docs/design/page-designer.md, section 9,
//! "Conditions bypassed"; section 12, the first condition of WP3): for every condition, with the
//! design on, off, followed by a translation and written by a newer Corlith (then nothing at all is
//! shown but a sentence that says so), the words of a
//! part with a condition, of the parts inside it, and the design's own words (names, anchors,
//! labels, roles) are looked for as a visitor who fails the condition in the page and its data,
//! the front page, a listing, its feed, the web API (items, a translation, a listing, search)
//! and the search page, and are not there. Through HTTP, on every backend.

mod common;
mod common_card;
#[allow(dead_code)]
mod common_picture;

use axum::http::StatusCode;
use common::*;
use corlith_auth::Principal;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::TestClient;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
use corlith_kernel::{AppContext, EntityEdit, listings, search};
use serde_json::{Value, json};
use uuid::Uuid;

/// Every word that must not be seen starts with this.
const HIDDEN: &str = "zebra";

async fn features(ctx: &AppContext) {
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
            Subtype::new(name("content"), name("feature"), "Feature")
                .with_field(
                    FieldDefinition::new(name("body"), "Body", name("composition"))
                        .settings(json!({ "design": true, "format": "rich" }))
                        .per_language(true),
                )
                // Many, and shared by the languages.
                .with_field(
                    FieldDefinition::new(name("more"), "More", name("composition"))
                        .settings(json!({ "design": true, "format": "rich" }))
                        .cardinality(corlith_entity::Cardinality::Unlimited),
                ),
        )
        .await
        .expect("subtype");
    search::save_settings(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({ "fields": { "content.feature": ["body", "more"] } }))
            .expect("settings"),
    )
    .await
    .expect("searched");
    listings::save(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({
            "name": "features",
            "label": "Features",
            "entity_type": "content",
            "subtypes": ["feature"],
            "show": { "style": "fields", "fields": ["body", "more"] },
            "sort": [{ "by": "title" }],
            "page": { "path": "/features", "title": "Features", "feed": "atom" },
            "api": true,
        }))
        .expect("a listing"),
        true,
    )
    .await
    .expect("listed");
}

fn runs(text: &str) -> Value {
    json!([{ "text": text }])
}

/// A page with an open part and, kept back by `conditions`, a paragraph on its own and a box
/// with parts inside. `seen` is a word everyone may see.
fn parts(seen: &str) -> Value {
    json!([
        { "kind": "paragraph", "id": "open", "text": runs(&format!("Everyone reads {seen}.")) },
        { "kind": "paragraph", "id": "kept", "text": runs("Members read zebraalone.") },
        { "kind": "box", "id": "kept_box", "parts": [
            { "kind": "heading", "id": "inner", "level": 2, "text": runs("A zebrachild") },
            { "kind": "tabs", "id": "inner_tabs", "label": "zebratabs", "items": [
                { "id": "one", "title": "zebratab", "parts": [
                    { "kind": "button", "id": "inner_button", "text": "zebrabutton",
                      "link": { "path": "/zebra-target" } },
                ] },
            ] },
        ] },
        { "kind": "group", "id": "holder", "parts": [
            { "kind": "quote", "id": "kept_deep", "text": runs("A zebradeep quote"), "citation": "zebracitation" },
        ] },
    ])
}

fn design(version: u32, conditions: &Value) -> Value {
    json!({
        "version": version,
        "parts": {
            // Of a part everyone sees: its name in the structure list is the author's own.
            "open": { "name": "zebrastructure", "styles": { "self": { "base": { "order": 3 } } } },
            "kept": { "name": "zebraname", "label": "zebralabel", "conditions": conditions },
            "kept_box": { "anchor": "zebraanchor", "conditions": conditions },
            "kept_deep": { "conditions": conditions },
        },
    })
}

fn edit(title: &str, fields: Value) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published: true,
        fields: fields.as_object().cloned().expect("fields"),
    }
}

/// Put `fields` into item `id` past every check: what a newer Corlith stored.
async fn stored_by_a_newer(db: &Db, id: Uuid, fields: &Value) {
    db.execute(
        &Query::update()
            .table("entities")
            .value("fields", fields.clone())
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("stored");
}

async fn index(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs ran");
}

/// The body at `path`, in full and as page data: nothing in it that is kept back, no design, and
/// `seen` when it should show the item.
async fn nothing_kept_back(client: &mut TestClient, path: &str, seen: Option<&str>, case: &str) {
    let page = client.get(path).await;
    assert_eq!(
        page.status,
        StatusCode::OK,
        "{case}: {path}: {}",
        page.text()
    );
    let mut bodies = vec![page.text()];
    if !path.starts_with("/api/") && !path.ends_with("/feed") {
        let data = client.inertia_get(path).await;
        assert_eq!(data.status, StatusCode::OK, "{case}: {path}");
        bodies.push(data.text());
    }
    for body in bodies {
        for word in [
            HIDDEN,
            "\"conditions\"",
            // Not the field's own setting, `"design":true`.
            "\"design\":{",
        ] {
            assert!(
                !body.to_lowercase().contains(word),
                "{case}: {path} holds {word}: {body}"
            );
        }
        if let Some(seen) = seen {
            assert!(body.contains(seen), "{case}: {path} shows the rest: {body}");
        }
    }
}

/// Every way a visitor may come by item `id`, whose open word is `seen`.
async fn withheld_everywhere(
    client: &mut TestClient,
    id: Uuid,
    seen: &str,
    french: bool,
    case: &str,
) {
    let mut paths = vec![
        (format!("/content/{id}"), true),
        ("/features".to_owned(), true),
        ("/features/feed".to_owned(), false),
        ("/".to_owned(), false),
        (format!("/api/v1/types/feature/items/{id}"), true),
        ("/api/v1/types/feature/items".to_owned(), true),
        ("/api/v1/listings/features/items".to_owned(), true),
        (format!("/search?q={seen}"), true),
        (format!("/api/v1/search?q={seen}"), true),
    ];
    if french {
        paths = vec![
            (format!("/fr/content/{id}"), true),
            ("/fr/features".to_owned(), true),
            ("/fr/features/feed".to_owned(), false),
            ("/fr".to_owned(), false),
            (
                format!("/api/v1/types/feature/items/{id}/translations/fr"),
                true,
            ),
            (
                format!("/api/v1/types/feature/items/{id}?language=fr"),
                true,
            ),
            (format!("/fr/search?q={seen}"), true),
        ];
    }
    for (path, shows) in paths {
        nothing_kept_back(client, &path, shows.then_some(seen), case).await;
    }
}

/// Of item `id`, which a newer Corlith designed, a visitor gets nothing, its open word `seen`
/// neither; its page says why.
async fn nothing_of_a_newer(client: &mut TestClient, id: Uuid, seen: &str, case: &str) {
    for path in [
        format!("/content/{id}"),
        "/features".to_owned(),
        "/features/feed".to_owned(),
        "/".to_owned(),
        format!("/api/v1/types/feature/items/{id}"),
        "/api/v1/types/feature/items".to_owned(),
        "/api/v1/listings/features/items".to_owned(),
        "/search?q=zebraalone".to_owned(),
    ] {
        if !path.starts_with("/search") {
            nothing_kept_back(client, &path, None, case).await;
        }
        let page = client.get(&path).await.text();
        assert!(!page.contains(seen), "{case}: {path} shows a part: {page}");
    }
    let page = client.get(&format!("/content/{id}")).await.text();
    assert!(page.contains("newer version of Corlith"), "{case}: {page}");
}

/// Searching for a word that is kept back finds nothing, in any language.
async fn never_found(ctx: &AppContext, case: &str) {
    let anonymous = ctx.access.principal_for(None).await.expect("principal");
    for word in [
        "zebraalone",
        "zebrachild",
        "zebratabs",
        "zebrabutton",
        "zebradeep",
        "zebraname",
    ] {
        for language in ["en", "fr"] {
            let found = search::run(
                ctx,
                &anonymous,
                &search::Request {
                    text: word,
                    page: 0,
                    page_size: None,
                    languages: search::Languages::One(language),
                    entity_type: None,
                    subtype: None,
                    status: None,
                    restriction: None,
                },
            )
            .await
            .expect("searched");
            assert_eq!(found.total, 0, "{case}: {word} in {language}");
        }
    }
}

async fn root(ctx: &AppContext) -> Principal {
    let root = ctx
        .users
        .find_by_username("root")
        .await
        .expect("found")
        .expect("root");
    ctx.access
        .principal_for(Some(root.id))
        .await
        .expect("principal")
}

async fn nothing_reaches_a_visitor(db: Db, condition: &str, conditions: Value) {
    let raw = db.clone();
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.api.enabled = true;
            // This test alone asks more often than a visitor may.
            settings.api.requests_per_minute = 10_000;
        })
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    features(ctx).await;
    let root = root(ctx).await;
    for state in ["on", "off", "followed", "newer"] {
        let case = format!("{condition}, {state}");
        let seen = format!("open{state}");
        let mut value = json!({ "parts": parts(&seen), "design": design(1, &conditions) });
        if state == "off" {
            value["design"]["off"] = json!(true);
        }
        let item = ctx
            .entity_access
            .create(
                &root,
                name("content"),
                name("feature"),
                edit("A feature", json!({ "body": value, "more": [value] })),
            )
            .await
            .expect("created");
        if state == "followed" {
            let own = json!({
                "parts": parts("ouvert"),
                "design": { "version": 1, "follow": true },
            });
            translation::add(
                ctx,
                &root,
                item.id,
                "fr",
                None,
                edit("Une page", json!({ "body": own })),
            )
            .await
            .expect("translated");
        }
        if state == "newer" {
            let mut newer = json!({ "parts": parts(&seen), "design": design(9, &conditions) });
            newer["parts"]
                .as_array_mut()
                .expect("parts")
                .push(json!({ "kind": "hologram", "id": "kept_new", "words": "zebraunknown" }));
            stored_by_a_newer(&raw, item.id, &json!({ "body": newer, "more": [newer] })).await;
            search::rebuild(ctx, None).await.expect("rebuilt");
        }
        index(ctx).await;
        ctx.cache.invalidate_all().await.expect("cleared");
        ctx.pages.settle().await;
        let mut anonymous = visitor(&app).await;
        if state == "newer" {
            nothing_of_a_newer(&mut anonymous, item.id, &seen, &case).await;
        } else {
            withheld_everywhere(&mut anonymous, item.id, &seen, false, &case).await;
        }
        if state == "followed" {
            withheld_everywhere(&mut anonymous, item.id, "ouvert", true, &case).await;
        }
        never_found(ctx, &case).await;
        ctx.entity_access
            .delete(&root, item.id)
            .await
            .expect("deleted");
    }
}

#[corlith_db::test]
async fn parts_for_signed_in_people_never_reach_a_visitor(db: Db) {
    nothing_reaches_a_visitor(db, "signed_in", json!({ "signed_in": true })).await;
}

#[corlith_db::test]
async fn parts_for_a_role_never_reach_a_visitor(db: Db) {
    nothing_reaches_a_visitor(db, "roles", json!({ "roles": ["zebrarole"] })).await;
}

#[corlith_db::test]
async fn parts_in_another_language_never_reach_a_visitor(db: Db) {
    nothing_reaches_a_visitor(db, "languages", json!({ "languages": ["ar"] })).await;
}

#[corlith_db::test]
async fn parts_of_the_future_never_reach_a_visitor(db: Db) {
    let from = json!({ "from": "2999-01-01T00:00:00Z" });
    nothing_reaches_a_visitor(db, "from", from).await;
}

#[corlith_db::test]
async fn parts_of_the_past_never_reach_a_visitor(db: Db) {
    let until = json!({ "until": "2001-01-01T00:00:00Z" });
    nothing_reaches_a_visitor(db, "until", until).await;
}

/// A picture on an account card, in a part its design keeps back, is kept back as a file as well:
/// at every address, from everyone but the people the part is for.
#[corlith_db::test]
async fn a_file_in_a_kept_part_of_a_card_reaches_no_visitor(db: Db) {
    use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
    let common_card::Portrait {
        app,
        ada,
        client: mut owner,
        ..
    } = common_card::portrait(db.clone()).await;
    let ctx = app.context();
    let about = FieldDefinition::new(name("about"), "About", name("composition"))
        .settings(json!({ "design": true }));
    let subtype = cards::subtype(ctx).await.expect("the type");
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype.with_field(about))
        .await
        .expect("a field more");
    let settings = CardSettings {
        pages: Pages::Chosen,
        bylines: false,
        fields: [("about".to_owned(), Audience::Public)].into(),
    };
    cards::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("card settings");
    let sent = common_card::upload(&mut owner, common_card::OWN_FILES, 9, None).await;
    let file = common_card::file_of(&sent)["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let body = json!({ "parts": [{ "kind": "image", "id": "kept", "file": file, "alt": "Ada" }] });
    let form = page(&mut owner, common_card::FORM, "Admin/People/Card").await;
    let saved = json!({
        "title": "Ada Lovelace",
        "published": true,
        "fields": { "about": body },
        "agreed": form.props["card_settings"]["terms"],
        "revision_id": form.props["entity"]["revision_id"],
    });
    let (path, method) = (common_card::FORM, axum::http::Method::PUT);
    let response = send(&mut owner, method, path, saved, path).await;
    let next = owner.follow(&response, true).await.page();
    assert_eq!(next.props["errors"], json!({}), "the card is saved");
    let mut visitor = visitor(&app).await;
    assert_eq!(
        common_card::answer(&mut visitor, &file).await,
        StatusCode::OK
    );
    let card = cards::card_id(ctx, ada.id).await.expect("reads");
    let card = card.expect("a card");
    let mut kept = body.clone();
    kept["design"] = design(1, &json!({ "signed_in": true }));
    kept["design"]["parts"] = json!({ "kept": kept["design"]["parts"]["kept"] });
    stored_by_a_newer(&db, card, &json!({ "about": kept })).await;
    ctx.cache.invalidate_all().await.expect("cleared");
    let shown = visitor.inertia_get(&cards::page_path(card)).await.text();
    assert!(!shown.contains(&file), "{shown}");
    assert_eq!(
        common_card::answer(&mut visitor, &file).await,
        StatusCode::NOT_FOUND
    );
}
