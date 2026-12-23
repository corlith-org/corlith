//! The media library and content metadata as plugins reach them (interface 0.3), through a real
//! guest: private files, limits and shares per package; addresses and redirects that are never
//! taken from another item; and nothing past review.

use corlith_core::Identifier;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::uninstall;
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

async fn library(db: Db, share: u64) -> App {
    let app = app_with(db, move |builder| {
        builder.settings(move |settings| {
            settings.media = serde_json::from_value(json!({
                "upload": { "max_bytes": 1024, "allowed_types": ["text/plain"] },
            }))
            .expect("media settings");
            settings.plugins.quotas.max_media_bytes = share;
        })
    })
    .await;
    for name in ["clerk", "rival"] {
        hire(app.context(), name).await;
    }
    app
}

fn save(name: &str, text: &str, private: bool) -> Value {
    json!({"do": "media_save", "bytes": text.as_bytes(),
        "file": {"name": name, "alt": "A list", "private": private}})
}

fn get(id: &Value) -> Value {
    json!({"do": "media_get", "id": id})
}

#[corlith_db::test]
async fn a_private_file_exists_only_for_the_package_that_saved_it(db: Db) {
    let app = library(db, 10_000).await;
    let ctx = app.context();
    let open = done(ctx, "clerk", save("prices.txt", "one, two", false)).await;
    let shut = done(ctx, "clerk", save("orders.txt", "three", true)).await;
    assert_eq!(open["mime"], "text/plain");
    assert_eq!(open["kind"], "document");
    assert_eq!(open["alt"], "A list");
    assert!(
        open["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("/files/"))
    );
    assert_eq!(
        (&shut["url"], &shut["private"]),
        (&Value::Null, &json!(true))
    );

    assert_eq!(done(ctx, "clerk", get(&shut["id"])).await, shut);
    assert_eq!(done(ctx, "rival", get(&shut["id"])).await, Value::Null);
    let seen = done(ctx, "rival", get(&open["id"])).await;
    assert_eq!(seen["name"], "prices.txt");
    assert_eq!(
        seen["alt"], "",
        "what another package says of it is its own"
    );
    let list = |query: Value| json!({"do": "media_query", "query": query});
    let names = |page: Value| -> Vec<String> {
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["name"].as_str().expect("name").to_owned())
            .collect()
    };
    let mine = done(ctx, "clerk", list(json!({}))).await;
    assert_eq!(names(mine), ["orders.txt", "prices.txt"]);
    let theirs = done(ctx, "rival", list(json!({}))).await;
    assert_eq!(names(theirs), ["prices.txt"]);
    for (query, found) in [
        (json!({"search": "PRICE"}), 1),
        (json!({"search": "%"}), 0),
        (json!({"kind": "document"}), 2),
        (json!({"kind": "image"}), 0),
    ] {
        let page = done(ctx, "clerk", list(query.clone())).await;
        assert_eq!(names(page).len(), found, "{query}");
    }
    let first = done(ctx, "clerk", list(json!({"limit": 1}))).await;
    let next = list(json!({"limit": 1, "cursor": first["next"]}));
    let second = done(ctx, "clerk", next).await;
    assert_eq!(names(second.clone()), ["prices.txt"]);
    assert_eq!(second["next"], Value::Null);

    // Only its own files are renamed, and they stay what they are.
    let rename = |id: &Value, patch: Value| json!({"do": "media_update", "id": id, "patch": patch});
    let named = done(
        ctx,
        "clerk",
        rename(&open["id"], json!({"name": "list.txt"})),
    )
    .await;
    assert_eq!(
        (&named["name"], &named["alt"]),
        (&json!("list.txt"), &json!("A list"))
    );
    for (who, id, patch, code) in [
        (
            "clerk",
            &open["id"],
            json!({"name": "list.html"}),
            "invalid",
        ),
        (
            "rival",
            &open["id"],
            json!({"name": "mine.txt"}),
            "capability_denied",
        ),
        ("rival", &shut["id"], json!({"alt": "x"}), "not_found"),
    ] {
        assert_eq!(refused(ctx, who, rename(id, patch)).await, code);
    }
    done(
        ctx,
        "rival",
        rename(&open["id"], json!({"alt": "Their prices"})),
    )
    .await;
    assert_eq!(done(ctx, "clerk", get(&open["id"])).await["alt"], "A list");
}

#[corlith_db::test]
async fn the_librarys_checks_and_each_packages_share_hold(db: Db) {
    let app = library(db, 1_000).await;
    let ctx = app.context();
    for (name, text) in [
        ("page.html", "<html><script>alert(1)</script></html>"),
        ("photo.png", "not a picture"),
        ("long.txt", &"x".repeat(2_000)),
    ] {
        let answer = tell(ctx, "clerk", save(name, text, false)).await;
        assert!(answer["error"].is_string(), "{name}: {answer}");
    }
    // Five at once, each of 300 bytes: three fit.
    let text = "y".repeat(300);
    let calls: Vec<_> = (0..5)
        .map(|n| save(&format!("n{n}.txt"), &text, true))
        .collect();
    let answers = together(calls.into_iter().map(|call| tell(ctx, "clerk", call))).await;
    let kept = answers.iter().filter(|a| a["ok"].is_object()).count();
    let full = answers.iter().filter(|a| a["error"] == "limit").count();
    assert_eq!((kept, full), (3, 2), "{answers:?}");
    done(ctx, "rival", save("r.txt", &text, true)).await;

    // Held while the package is here, and let go with it.
    let id = answers.iter().find_map(|a| a["ok"]["id"].as_str());
    let id = uuid::Uuid::parse_str(id.expect("one")).expect("id");
    let uses = || async { ctx.media.files().references(id).await.expect("reads").len() };
    assert_eq!(uses().await, 1);
    uninstall(
        ctx,
        &Actor::testing_operator(),
        None,
        &common_clerk::id("clerk"),
        None,
    )
    .await
    .expect("uninstalls");
    assert_eq!(uses().await, 0);
}

fn name(text: &str) -> Identifier {
    Identifier::new(text).expect("a name")
}

async fn item(ctx: &AppContext, subtype: &str, title: &str) -> String {
    ctx.entities
        .create(
            NewEntity::new(
                name("content"),
                name(subtype),
                EntityData::new(title).published(true),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created")
        .id
        .to_string()
}

async fn subtype(ctx: &AppContext, subtype: &str) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name(subtype), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
}

fn set(id: &str, patch: Value) -> Value {
    json!({"do": "meta_set", "type": "content", "id": id, "patch": patch})
}

#[corlith_db::test]
async fn metadata_is_changed_whole_and_never_at_anothers_cost(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    subtype(ctx, "report").await;
    let (one, two) = (
        item(ctx, "report", "One").await,
        item(ctx, "report", "Two").await,
    );
    let get = |id: &str| json!({"do": "meta_get", "type": "content", "id": id});
    let whole = json!({"address": "/first", "title": "The first", "description": "Of two",
        "noindex": true, "redirects": ["/old", "/older"]});
    let changed = done(ctx, "clerk", set(&one, whole)).await;
    assert_eq!(changed["address"], "/first");
    assert_eq!(changed["noindex"], json!(true));
    assert_eq!(changed["redirects"], json!(["/old", "/older"]));
    assert_eq!(done(ctx, "clerk", get(&one)).await, changed);

    // Refused whole: the title is not changed either.
    for patch in [
        json!({"title": "Taken", "address": "/first"}),
        json!({"title": "Taken", "address": "/plugins/x"}),
        json!({"title": "Taken", "redirects": ["/old"]}),
        json!({"title": "Taken", "redirects": ["/new", "/first"]}),
    ] {
        let code = refused(ctx, "clerk", set(&two, patch.clone())).await;
        assert_eq!(code, "conflict", "{patch}");
    }
    let untouched = done(ctx, "clerk", get(&two)).await;
    assert_eq!(untouched["title"], Value::Null);
    assert_eq!(untouched["redirects"], json!([]));

    // What is left out stays; an empty title goes back to the site's; the list is whole.
    let less = json!({"title": "", "redirects": ["/older"]});
    let changed = done(ctx, "clerk", set(&one, less)).await;
    assert_eq!(changed["title"], Value::Null);
    assert_eq!(changed["description"], "Of two");
    assert_eq!(changed["redirects"], json!(["/older"]));
    // Freed, another item may have it.
    done(ctx, "clerk", set(&two, json!({"redirects": ["/old"]}))).await;
    // Moved, the item is still found where it was.
    let moved = done(ctx, "clerk", set(&one, json!({"address": "/primary"}))).await;
    assert_eq!(moved["redirects"], json!(["/first", "/older"]));

    assert_eq!(done(ctx, "clerk", get("no-such-id")).await, Value::Null);
    let nobody = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        refused(ctx, "clerk", set(&nobody, json!({}))).await,
        "not_found"
    );
}

/// What a plugin set here would be public at once, without the review the item is under.
#[corlith_db::test]
async fn an_item_under_review_is_not_changed_past_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    subtype(ctx, "report").await;
    let id = item(ctx, "report", "Public").await;
    let set_: StageSet = serde_json::from_value(json!({
        "name": "editorial", "label": "Review", "start": "draft",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
        "subtypes": ["report"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set_, true)
        .await
        .expect("stage set");
    let patch = json!({"title": "Unreviewed"});
    assert_eq!(refused(ctx, "clerk", set(&id, patch)).await, "conflict");
}
