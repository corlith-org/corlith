//! Listings that look at the items their references name, and listings of groups with figures,
//! through HTTP on every backend: that they answer rightly, and that no way of asking tells a
//! visitor of an item or a field they may not see. An item they may not view must be as good as
//! not named by anything, so most tests here compare what a visitor is sent while a hidden item
//! is named with what they are sent once it is not.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{
    Cardinality, Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype,
};
use corlith_http::testing::TestClient;
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::listings;
use corlith_listing::Listing;
use serde_json::{Value, json};
use uuid::Uuid;

fn field(called: &str, kind: &str) -> FieldDefinition {
    FieldDefinition::new(name(called), called, name(kind))
}

/// People (with a biography, a birthday and a place) and the stories they wrote (rated, on
/// topics).
async fn types(ctx: &AppContext) {
    let operator = Actor::testing_operator();
    for set in ["topics", "places"] {
        corlith_kernel::terms::create_set(ctx, &operator, name(set), set, "")
            .await
            .expect("set");
    }
    let to_terms = |called: &str, set: &str| {
        field(called, "entity_reference").settings(
            json!({ "target_type": "term", "target_subtypes": [set], "on_delete": "set_null" }),
        )
    };
    let person = Subtype::new(name("content"), name("person"), "Person")
        .with_field(field("bio", "text"))
        .with_field(field("about", "formatted_text"))
        .with_field(field("born", "datetime"))
        .with_field(to_terms("place", "places"));
    let story = Subtype::new(name("content"), name("story"), "Story")
        .with_field(field("rating", "integer"))
        .with_field(field("kind", "text"))
        .with_field(
            field("author", "entity_reference").settings(
                json!({ "target_type": "content", "target_subtypes": ["person"], "on_delete": "set_null" }),
            ),
        )
        .with_field(to_terms("topic", "topics").cardinality(Cardinality::Unlimited));
    for subtype in [person, story] {
        ctx.entity_access
            .create_subtype(&operator, subtype)
            .await
            .expect("subtype");
    }
}

async fn create(
    ctx: &AppContext,
    of: (&str, &str),
    title: &str,
    published: bool,
    fields: Value,
) -> Entity {
    let mut data = EntityData::new(title).published(published);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name(of.0), name(of.1), data),
        RevisionMeta::default(),
    ))
    .await
    .expect("created")
}

const PERSON: (&str, &str) = ("content", "person");
const STORY: (&str, &str) = ("content", "story");
const TOPIC: (&str, &str) = ("term", "topics");

/// Change `item` to be `published` with `fields` on top of what it has (`null` takes one away).
async fn change(ctx: &AppContext, item: &Entity, title: &str, published: bool, fields: Value) {
    let stored = ctx.entities.get_raw(item.id).await.expect("stored");
    let mut data = EntityData::new(title).published(published);
    data.fields = stored.fields.clone();
    for (key, value) in fields.as_object().expect("fields") {
        if value.is_null() {
            data.fields.remove(key);
        } else {
            data.fields.insert(key.clone(), value.clone());
        }
    }
    corlith_kernel::text::as_site(ctx.entities.update(
        item.id,
        stored.revision_id,
        data,
        RevisionMeta::default(),
    ))
    .await
    .expect("changed");
}

fn listing(called: &str, extra: Value) -> Listing {
    let mut document = json!({
        "name": called, "label": called, "entity_type": "content", "subtypes": ["story"],
        "sort": [{ "by": "title" }],
        "page": { "path": format!("/{}", called.replace('_', "-")), "title": called },
    });
    for (key, value) in extra.as_object().expect("an object") {
        document[key] = value.clone();
    }
    serde_json::from_value(document).expect("a listing")
}

async fn define(ctx: &AppContext, called: &str, extra: Value) {
    listings::save(
        ctx,
        &Actor::testing_operator(),
        listing(called, extra),
        true,
    )
    .await
    .expect("saved");
}

/// What `client` is sent of a listing's results, without the times and revisions of saves.
async fn sent(client: &mut TestClient, path: &str) -> Value {
    fn scrub(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("updated_at");
                map.remove("revision_id");
                map.values_mut().for_each(scrub);
            }
            Value::Array(values) => values.iter_mut().for_each(scrub),
            _ => {}
        }
    }
    let page = page(client, path, "Site/Listing").await;
    let mut sent = json!({});
    for key in [
        "listing",
        "results",
        "displays",
        "markup",
        "media",
        "urls",
        "parameter",
    ] {
        sent[key] = page.props[key].clone();
    }
    scrub(&mut sent);
    sent
}

fn titles(sent: &Value) -> Vec<&str> {
    let items = sent["results"]["items"].as_array().expect("items");
    items
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect()
}

/// `(name, totals)` of every group.
fn groups(sent: &Value) -> Vec<(Value, Value)> {
    let groups = sent["results"]["groups"]["items"].as_array();
    groups
        .expect("groups")
        .iter()
        .map(|group| (group["name"].clone(), group["totals"].clone()))
        .collect()
}

fn condition(extra: Value) -> Value {
    let mut condition = json!({ "kind": "condition", "through": "author" });
    for (key, value) in extra.as_object().expect("an object") {
        condition[key] = value.clone();
    }
    json!({ "criteria": { "items": [condition] } })
}

/// Every way a listing can ask of the author of a story; `true` where a hidden author, asked
/// about, would change the answer.
async fn every_way(ctx: &AppContext, hidden: Uuid) -> Vec<(String, bool)> {
    let bio = |op: &str, value: Value| {
        condition(json!({ "on": "field", "field": "bio", "op": op, "value": value }))
    };
    let sorted = |by: Value| json!({ "sort": [by, { "by": "title" }] });
    let totals = json!([{ "of": "count" }, { "of": "sum", "field": "rating" }, { "of": "average", "field": "rating" },
        { "of": "minimum", "field": "rating" }, { "of": "maximum", "field": "rating" }]);
    let filters = json!({ "visitor_filters": [
        { "key": "who", "label": "Who", "through": "author", "on": "title", "op": "contains" },
        { "key": "bio", "label": "Bio", "through": "author", "on": "field", "field": "bio", "op": "eq" },
        { "key": "author", "label": "Author", "on": "field", "field": "author", "op": "eq" },
    ], "visitor_sorts": [
        { "key": "name", "label": "Name", "sort": [{ "through": "author", "by": "title", "descending": true }] },
    ] });
    let mut paths = Vec::new();
    for (called, extra, told) in [
        ("bio_is", bio("eq", json!("zebra")), true),
        ("bio_is_not", bio("ne", json!("poet")), true),
        ("bio_empty", bio("is_null", Value::Null), false),
        ("bio_given", bio("is_not_null", Value::Null), true),
        (
            "name_has",
            condition(json!({ "on": "title", "op": "contains", "value": "zora" })),
            true,
        ),
        (
            "place_given",
            condition(json!({ "on": "field", "field": "place", "op": "is_not_null" })),
            true,
        ),
        (
            "live",
            condition(json!({ "on": "created", "op": "within_days", "value": 30 })),
            true,
        ),
        (
            "by_name",
            sorted(json!({ "through": "author", "by": "title" })),
            true,
        ),
        (
            "by_name_down",
            sorted(json!({ "through": "author", "by": "title", "descending": true })),
            true,
        ),
        (
            "by_birth",
            sorted(json!({ "through": "author", "by": "field", "field": "born" })),
            true,
        ),
        (
            "columns",
            json!({ "show": { "style": "fields", "fields": ["author", { "through": "author" },
                { "through": "author", "field": "bio" }, { "through": "author", "field": "about" },
                { "through": "author", "field": "place" }] } }),
            true,
        ),
        (
            "grouped",
            json!({ "groups": { "field": "author", "totals": totals } }),
            true,
        ),
        (
            "grouped_most",
            json!({ "groups": { "field": "author", "order": "count", "descending": true, "layout": "list" } }),
            true,
        ),
    ] {
        define(ctx, called, extra).await;
        paths.push((format!("/{}", called.replace('_', "-")), told));
    }
    define(ctx, "chosen", filters).await;
    for (query, told) in [
        ("who=zora".to_owned(), true),
        ("bio=zebra".to_owned(), true),
        ("bio=nothing".to_owned(), false),
        (format!("author={hidden}"), true),
        ("sort=name".to_owned(), true),
    ] {
        paths.push((format!("/chosen?{query}"), told));
    }
    paths
}

/// Compare what a visitor and the administrator are sent while Zora is named by a story with what
/// they are sent once she is not.
async fn tells_nothing_of(app: &corlith_kernel::App, story: &Entity, zora: &Entity) {
    let ctx = app.context();
    let paths = every_way(ctx, zora.id).await;
    let mut anyone = visitor(app).await;
    let mut root = login(app, "root").await;
    let mut before = Vec::new();
    for (path, _) in &paths {
        let seen = sent(&mut anyone, path).await;
        let text = seen.to_string().to_lowercase();
        for secret in ["zebra", "zora", "1901", "zanzibar", "zinnia"] {
            assert!(!text.contains(secret), "{path} says {secret}: {seen}");
        }
        assert!(!text.contains(&zora.id.to_string()), "{path}: {seen}");
        before.push((seen, sent(&mut root, path).await));
    }
    change(ctx, story, &story.title, true, json!({ "author": null })).await;
    for ((path, told), (seen, full)) in paths.iter().zip(before) {
        assert_eq!(seen, sent(&mut anyone, path).await, "{path} tells of her");
        // The question has an answer, which whoever may see her gets.
        assert_eq!(*told, full != sent(&mut root, path).await, "{path}");
    }
}

/// Ada, whom everybody may see, with two stories; and Zora, with one between them.
async fn library(ctx: &AppContext, zora_published: bool) -> (Entity, Entity, Entity) {
    let ada = ada(ctx).await;
    zora(ctx, ada, zora_published).await
}

/// Only what is not yet public goes through stages.
async fn stages(ctx: &AppContext) {
    let set = serde_json::from_value(json!({
        "name": "editorial", "label": "Editorial",
        "stages": [{ "name": "draft", "label": "Draft" }, { "name": "published", "label": "Published", "live": true }],
        "start": "draft",
        "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
        "subtypes": ["person"],
    }))
    .expect("set");
    corlith_kernel::stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stages");
}

async fn ada(ctx: &AppContext) -> Entity {
    create(
        ctx,
        PERSON,
        "Ada",
        true,
        json!({ "bio": "poet", "born": "1815-12-10T00:00:00Z",
            "about": { "value": "An *early* one", "format": "plain" } }),
    )
    .await
}

async fn zora(ctx: &AppContext, ada: Entity, zora_published: bool) -> (Entity, Entity, Entity) {
    let place = create(ctx, ("term", "places"), "Zanzibar", true, json!({})).await;
    let zora = create(
        ctx,
        PERSON,
        "Zora",
        zora_published,
        json!({ "bio": "zebra", "born": "1901-01-07T00:00:00Z", "place": place.id,
            "about": { "value": "zinnia", "format": "plain" } }),
    )
    .await;
    for (title, rating) in [("Alpha", 2), ("Gamma", 4)] {
        create(
            ctx,
            STORY,
            title,
            true,
            json!({ "author": ada.id, "rating": rating }),
        )
        .await;
    }
    let beta = create(
        ctx,
        STORY,
        "Beta",
        true,
        json!({ "author": zora.id, "rating": 9 }),
    )
    .await;
    create(ctx, STORY, "Aardvark", true, json!({})).await;
    (ada, zora, beta)
}

#[corlith_db::test]
async fn an_unpublished_item_is_as_good_as_not_named(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, beta) = library(ctx, false).await;
    tells_nothing_of(&app, &beta, &zora).await;
}

#[corlith_db::test]
async fn an_item_held_in_a_stage_is_as_good_as_not_named(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (ada, zora, beta) = {
        let ada = ada(ctx).await;
        stages(ctx).await;
        zora(ctx, ada, false).await
    };
    let edit = |published: bool, fields: Value| corlith_kernel::EntityEdit {
        title: "Ada".to_owned(),
        published,
        fields: fields.as_object().cloned().unwrap_or_default(),
    };
    // A published item's next version waits: what it will say is not asked, nor shown.
    let ada = ctx.entities.get_raw(ada.id).await.expect("stored");
    let key = corlith_kernel::tools::OperatorKey::testing();
    let operator = corlith_kernel::tools::Invoker::operator(&key);
    ctx.entity_access
        .update(
            operator.principal(),
            ada.id,
            ada.revision_id,
            edit(true, json!({ "bio": "zebra" })),
        )
        .await
        .expect("a next version");
    let stored = ctx.entities.get_raw(ada.id).await.expect("stored");
    assert_eq!(
        (stored.status, &stored.fields["bio"]),
        (true, &json!("poet"))
    );
    tells_nothing_of(&app, &beta, &zora).await;
    let shown = sent(&mut visitor(&app).await, "/bio-is").await;
    assert!(titles(&shown).is_empty(), "{shown}");
}

/// Published like any other: only the access hook knows. The database cannot say it.
#[corlith_db::test]
async fn an_item_an_access_hook_hides_is_as_good_as_not_named(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, beta) = library(ctx, true).await;
    hide(ctx, "person", "Zora");
    tells_nothing_of(&app, &beta, &zora).await;
}

/// An access hook that hides the items of `subtype` titled like `title` from everybody but
/// administrators.
fn hide(ctx: &AppContext, subtype: &str, title: &'static str) {
    ctx.hooks.register(
        format!("entity.content.{subtype}.access"),
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            let hidden = payload["entity"]["title"]
                .as_str()
                .is_some_and(|it| it.starts_with(title))
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !hidden }))
        }),
    );
}

#[corlith_db::test]
async fn columns_filters_and_orders_are_of_the_items_named(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    let (ada, zora, _) = library(ctx, true).await;
    define(
        ctx,
        "stories",
        json!({
            "sort": [{ "through": "author", "by": "title", "descending": true }, { "by": "title" }],
            "show": { "style": "fields", "fields": ["rating", { "through": "author" },
                { "through": "author", "field": "bio" }, { "through": "author", "field": "about" }] },
            "visitor_filters": [{ "key": "bio", "label": "Bio", "through": "author", "on": "field", "field": "bio", "op": "eq" }],
        }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, "/stories").await;
    assert_eq!(titles(&shown), ["Beta", "Alpha", "Gamma", "Aardvark"]);
    let names: Vec<&str> = shown["listing"]["show"]["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["name"].as_str())
        .collect();
    assert_eq!(names, ["rating", "author.", "author.bio", "author.about"]);
    let beta = shown["results"]["items"][0]["id"].as_str().expect("id");
    let tree = &shown["displays"][beta]["items"];
    let order: Vec<&str> = tree
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["field"].as_str())
        .collect();
    assert_eq!(order, names, "in the listing's order");
    assert_eq!(tree[1]["values"][0]["title"], json!("Zora"));
    assert_eq!(tree[2]["values"][0]["text"], json!("zebra"));
    // Formatted text of the named item is rendered with the page, and her address is known.
    let key = tree[3]["values"][0]["key"].as_str().expect("a key");
    assert!(
        shown["markup"][key].to_string().contains("zinnia"),
        "{shown}"
    );
    assert!(shown["urls"][zora.id.to_string()].is_string(), "{shown}");
    let chosen = sent(&mut anyone, "/stories?bio=poet").await;
    assert_eq!(titles(&chosen), ["Alpha", "Gamma"]);
    // A change to a named item is a change to the listing: its words, its order, its being there.
    change(ctx, &ada, "Zuleika", true, json!({ "bio": "critic" })).await;
    let renewed = sent(&mut anyone, "/stories").await;
    assert_eq!(titles(&renewed), ["Alpha", "Gamma", "Beta", "Aardvark"]);
    assert!(renewed.to_string().contains("critic"));
    change(ctx, &ada, "Zuleika", false, json!({})).await;
    let without = sent(&mut anyone, "/stories").await;
    assert_eq!(titles(&without), ["Beta", "Aardvark", "Alpha", "Gamma"]);
    assert!(!without.to_string().contains("Zuleika"), "{without}");
}

#[corlith_db::test]
async fn groups_count_and_lead_to_their_items(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    let (ada, _, beta) = library(ctx, true).await;
    let rust = create(ctx, TOPIC, "Rust", true, json!({})).await;
    let music = create(ctx, TOPIC, "Music", true, json!({})).await;
    change(
        ctx,
        &beta,
        "Beta",
        true,
        json!({ "topic": [rust.id, music.id], "kind": "essay" }),
    )
    .await;
    define(
        ctx,
        "authors",
        json!({
            "groups": { "field": "author", "totals": [{ "of": "count" }, { "of": "sum", "field": "rating" }, { "of": "average", "field": "rating" }] },
            "visitor_filters": [
                { "key": "by", "label": "By", "on": "field", "field": "author", "op": "eq" },
                { "key": "min", "label": "Least", "on": "field", "field": "rating", "op": "gte" },
            ],
        }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, "/authors").await;
    assert_eq!(
        groups(&shown),
        [
            (json!("Ada"), json!([2, 6, 3])),
            (json!("Zora"), json!([1, 9, 9])),
            (Value::Null, json!([1, null, null])),
        ]
    );
    assert!(titles(&shown).is_empty());
    assert_eq!(shown["results"]["total"], Value::Null);
    assert_eq!(
        shown["listing"]["groups"]["link"],
        json!({ "kind": "filter", "key": "by" })
    );
    let first = &shown["results"]["groups"]["items"][0];
    assert_eq!(first["value"], json!(ada.id));
    assert_eq!(shown["results"]["groups"]["items"][2]["value"], Value::Null);
    // The link's address shows the items it counted; another filter narrows the groups.
    let chosen = sent(&mut anyone, &format!("/authors?by={}", ada.id)).await;
    assert_eq!(titles(&chosen), ["Alpha", "Gamma"]);
    assert_eq!(chosen["results"]["groups"], Value::Null);
    let narrowed = sent(&mut anyone, "/authors?min=4").await;
    assert_eq!(
        groups(&narrowed),
        [
            (json!("Ada"), json!([1, 4, 4])),
            (json!("Zora"), json!([1, 9, 9]))
        ]
    );
    // By a term, through the page's address; an item counts for each of its terms.
    define(
        ctx,
        "topics",
        json!({ "groups": { "field": "topic" }, "parameter": { "kind": "term", "field": "topic" } }),
    )
    .await;
    let shown = sent(&mut anyone, "/topics").await;
    assert_eq!(
        groups(&shown),
        [
            (json!("Music"), json!([1])),
            (json!("Rust"), json!([1])),
            (Value::Null, json!([3])),
        ]
    );
    assert_eq!(
        shown["listing"]["groups"]["link"],
        json!({ "kind": "address" })
    );
    let chosen = sent(&mut anyone, &format!("/topics/{}", rust.id)).await;
    assert_eq!(titles(&chosen), ["Beta"]);
    // By a value; one the filter does not offer has no link.
    define(
        ctx,
        "kinds",
        json!({
            "groups": { "field": "kind", "totals": [{ "of": "count" }] },
            "visitor_filters": [{ "key": "kind", "label": "Kind", "on": "field", "field": "kind", "op": "in",
                "choices": [{ "value": "novel", "label": "Novel" }] }],
        }),
    )
    .await;
    let shown = sent(&mut anyone, "/kinds").await;
    assert_eq!(
        groups(&shown),
        [(json!("essay"), json!([1])), (Value::Null, json!([3]))]
    );
    assert_eq!(shown["results"]["groups"]["items"][0]["value"], Value::Null);
    // The renamed and the unpublished author, from the same cached page.
    change(ctx, &ada, "Bea", true, json!({})).await;
    assert_eq!(
        groups(&sent(&mut anyone, "/authors").await)[0].0,
        json!("Bea")
    );
    change(ctx, &ada, "Bea", false, json!({})).await;
    assert_eq!(
        groups(&sent(&mut anyone, "/authors").await),
        [
            (json!("Zora"), json!([1, 9, 9])),
            (Value::Null, json!([3, 6, 3])),
        ]
    );
}

/// Items of the listing itself: a figure never holds one the visitor may not view.
#[corlith_db::test]
async fn figures_never_hold_a_hidden_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (ada, _, _) = library(ctx, true).await;
    let draft = json!({ "author": ada.id, "rating": 100 });
    create(ctx, STORY, "Draft", false, draft.clone()).await;
    let figures = json!([{ "of": "count" }, { "of": "sum", "field": "rating" }, { "of": "maximum", "field": "rating" }]);
    define(
        ctx,
        "authors",
        json!({ "groups": { "field": "author", "order": "count", "totals": figures } }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let public = [
        (json!("Zora"), json!([1, 9, 9])),
        (json!("Ada"), json!([2, 6, 4])),
        (Value::Null, json!([1, null, null])),
    ];
    assert_eq!(groups(&sent(&mut anyone, "/authors").await), public);
    assert_eq!(
        groups(&sent(&mut root, "/authors").await)[1],
        (json!("Ada"), json!([3, 106, 100]))
    );
    // One an access hook hides: decided on item by item, and then left out of the figures.
    hide(ctx, "story", "Embargoed");
    create(ctx, STORY, "Embargoed", true, draft).await;
    assert_eq!(groups(&sent(&mut anyone, "/authors").await), public);
    // More than are looked at: the groups are named, by name, and nothing is said of numbers.
    for number in 0..listings::MAX_SCANNED {
        create(
            ctx,
            STORY,
            &format!("More {number}"),
            true,
            json!({ "author": ada.id }),
        )
        .await;
    }
    let shown = sent(&mut anyone, "/authors").await;
    assert_eq!(shown["results"]["groups"]["withheld"], json!(true));
    for (_, totals) in groups(&shown) {
        assert_eq!(totals, json!([null, null, null]));
    }
    assert_eq!(groups(&shown)[0].0, json!("Ada"), "by name, not by number");
}

/// More named items than are decided on one by one: those not looked at count as not named, and
/// no figure is given.
#[corlith_db::test]
async fn figures_are_withheld_while_not_every_named_item_was_looked_at(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    library(ctx, true).await;
    hide(ctx, "person", "Zora");
    define(ctx, "authors", json!({ "groups": { "field": "author" } })).await;
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, "/authors").await;
    assert_eq!(
        groups(&shown),
        [(json!("Ada"), json!([2])), (Value::Null, json!([2]))]
    );
    for number in 0..corlith_kernel::access::MAX_REACHED {
        create(ctx, PERSON, &format!("P {number}"), true, json!({})).await;
    }
    let shown = sent(&mut anyone, "/authors").await;
    assert_eq!(shown["results"]["groups"]["withheld"], json!(true));
    assert!(
        groups(&shown)
            .iter()
            .all(|(_, totals)| *totals == json!([null]))
    );
    assert!(!shown.to_string().contains("Zora"), "{shown}");
}

/// A handler that hides field `hidden` of `subtype` from everybody but administrators.
fn hide_field(ctx: &AppContext, subtype: &str, hidden: &'static str) {
    ctx.hooks.register(
        format!("entity.content.{subtype}.view_fields"),
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": [hidden] })
            })
        }),
    );
}

#[corlith_db::test]
async fn a_hidden_field_of_a_named_item_is_never_asked_nor_shown(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    library(ctx, true).await;
    hide_field(ctx, "person", "bio");
    define(
        ctx,
        "fixed",
        condition(json!({ "on": "field", "field": "bio", "op": "eq", "value": "zebra" })),
    )
    .await;
    define(
        ctx,
        "sorted",
        json!({ "sort": [{ "through": "author", "by": "field", "field": "bio" }] }),
    )
    .await;
    define(
        ctx,
        "chosen",
        json!({
            "show": { "style": "fields", "fields": [{ "through": "author", "field": "bio" }, { "through": "author" }] },
            "visitor_filters": [{ "key": "bio", "label": "Bio", "through": "author", "on": "field", "field": "bio", "op": "eq" }],
            "visitor_sorts": [{ "key": "bio", "label": "Bio", "sort": [{ "through": "author", "by": "field", "field": "bio", "descending": true }] }],
        }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    for path in ["/fixed", "/sorted"] {
        let shown = sent(&mut anyone, path).await;
        assert!(titles(&shown).is_empty(), "{path}: {shown}");
        assert_eq!(shown["results"]["total"], json!(0));
    }
    let shown = sent(&mut anyone, "/chosen").await;
    assert_eq!(titles(&shown), ["Aardvark", "Alpha", "Beta", "Gamma"]);
    assert_eq!(shown["listing"]["visitor_filters"], json!([]));
    assert_eq!(shown["listing"]["visitor_sorts"], json!([]));
    assert!(shown.to_string().contains("Zora"));
    assert!(!shown.to_string().contains("zebra"), "{shown}");
    assert_eq!(
        shown["results"],
        sent(&mut anyone, "/chosen?bio=zebra&sort=bio").await["results"]
    );
}

/// The reference itself, and what groups and figures read of the listed items.
#[corlith_db::test]
async fn a_hidden_field_is_never_followed_grouped_by_or_summed_up(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    library(ctx, true).await;
    for (called, extra) in [
        (
            "through",
            condition(json!({ "on": "title", "op": "contains", "value": "zora" })),
        ),
        (
            "sorted",
            json!({ "sort": [{ "through": "author", "by": "title" }] }),
        ),
        ("grouped", json!({ "groups": { "field": "author" } })),
        (
            "columns",
            json!({ "show": { "style": "fields", "fields": ["author", { "through": "author" }, { "through": "author", "field": "bio" }] } }),
        ),
        (
            "chosen",
            json!({ "visitor_filters": [{ "key": "who", "label": "Who", "through": "author", "on": "title", "op": "contains" }] }),
        ),
        (
            "summed",
            json!({ "groups": { "field": "kind", "totals": [{ "of": "sum", "field": "rating" }] } }),
        ),
    ] {
        define(ctx, called, extra).await;
    }
    let mut anyone = visitor(&app).await;
    assert_eq!(groups(&sent(&mut anyone, "/summed").await).len(), 1);
    hide_field(ctx, "story", "author");
    for path in ["/through", "/sorted", "/grouped"] {
        let shown = sent(&mut anyone, path).await;
        assert!(titles(&shown).is_empty(), "{path}: {shown}");
        assert_eq!(shown["results"]["groups"], Value::Null, "{path}");
    }
    let shown = sent(&mut anyone, "/columns").await;
    assert_eq!(titles(&shown).len(), 4);
    assert!(
        !shown.to_string().contains("Zora") && !shown.to_string().contains("zebra"),
        "{shown}"
    );
    let shown = sent(&mut anyone, "/chosen?who=zora").await;
    assert_eq!(titles(&shown).len(), 4, "the filter is withdrawn");
    // Which field is hidden is only known of one viewer at a time: none of the type is used.
    let shown = sent(&mut anyone, "/summed").await;
    assert_eq!(shown["results"]["groups"], Value::Null, "{shown}");
}

#[corlith_db::test]
async fn pieces_and_the_preview_show_groups_for_who_looks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (ada, _, _) = library(ctx, false).await;
    define(ctx, "authors", json!({ "groups": { "field": "author" } })).await;
    let placements = serde_json::from_value(json!({ "placements": [
        { "id": "by", "zone": "footer", "piece": { "kind": "listing", "listing": "authors", "limit": 1 } },
    ] }))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), placements)
        .await
        .expect("placed");
    let piece = |page: &corlith_http::inertia::Page| {
        page.props["layout"]["zones"]["footer"]
            .as_array()
            .and_then(|pieces| {
                pieces
                    .iter()
                    .find(|piece| piece["kind"] == json!("listing"))
            })
            .cloned()
            .expect("the piece")
    };
    let mut anyone = visitor(&app).await;
    let shown = piece(&page(&mut anyone, "/", "Site/Home").await);
    assert_eq!(shown["groups"]["items"][0]["name"], json!("Ada"));
    assert_eq!(shown["groups"]["more"], json!(true));
    change(ctx, &ada, "Bea", true, json!({})).await;
    let shown = piece(&page(&mut anyone, "/", "Site/Home").await);
    assert_eq!(
        shown["groups"]["items"][0]["name"],
        json!("Bea"),
        "the piece is renewed"
    );
    let mut root = login(&app, "root").await;
    let document = serde_json::to_value(listing(
        "authors",
        json!({ "groups": { "field": "author" } }),
    ))
    .expect("json");
    let request =
        corlith_http::testing::json_request(Method::POST, "/admin/listings/preview", &document);
    let answer = root.send(request).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let answer = answer.json();
    let names: Vec<&Value> = answer["results"]["groups"]["items"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| &group["name"])
        .collect();
    assert_eq!(names, [&json!("Bea"), &json!("Zora"), &Value::Null]);
    assert_eq!(answer["results"]["total"], json!(4));
    assert_eq!(answer["results"]["partial"], json!(false));
}

#[corlith_db::test]
async fn configuration_names_terms_of_named_items_by_key_and_is_checked(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    library(ctx, true).await;
    let rome = create(ctx, ("term", "places"), "Rome", true, json!({})).await;
    let operator_key = corlith_kernel::tools::OperatorKey::testing();
    corlith_kernel::tools::run(
        ctx,
        &corlith_kernel::tools::Invoker::operator(&operator_key),
        "term.rekey",
        json!({ "type": "places", "id": rome.id, "key": "rome" }),
        corlith_kernel::tools::Flags {
            confirmed: true,
            dry_run: false,
        },
    )
    .await
    .expect("keyed");
    let key = rome.id.to_string();
    define(
        ctx,
        "romans",
        condition(json!({ "on": "field", "field": "place", "op": "eq", "value": key })),
    )
    .await;
    let operator = Actor::testing_operator();
    let exported = tempfile::tempdir().expect("dir");
    corlith_kernel::config_transfer::export_to_dir(ctx, &operator, exported.path())
        .await
        .expect("exported");
    let file = exported.path().join("listing.romans.yml");
    let written = std::fs::read_to_string(&file).expect("written");
    assert!(written.contains("key:places/rome"), "{written}");
    assert!(!written.contains(&key), "{written}");
    let import = || async {
        let documents = corlith_kernel::config_transfer::Documents::from_dir(exported.path())
            .expect("documents");
        corlith_kernel::governance::import_config(ctx, &operator, documents, false).await
    };
    import().await.expect("imported");
    // A field the named items do not have, and one that leads nowhere, are refused on import.
    for (from, to) in [
        ("field: place", "field: nowhere"),
        ("through: author", "through: rating"),
    ] {
        assert!(written.contains(from), "{written}");
        std::fs::write(&file, written.replace(from, to)).expect("written");
        assert!(import().await.is_err(), "{to}");
    }
}

/// What is cached of a listing that looks at named items goes with a change of any of them, or
/// of their type, by its tags alone.
#[corlith_db::test]
async fn a_change_of_named_items_takes_away_what_was_cached(db: Db) {
    let app = app(db).await;
    types(app.context()).await;
    let terms = corlith_cache::Tag::entity_list(&name("term"));
    for (extra, looks) in [
        (json!({}), false),
        (json!({ "groups": { "field": "topic" } }), true),
        (
            json!({ "sort": [{ "through": "topic", "by": "title" }] }),
            true,
        ),
        (
            json!({ "show": { "style": "fields", "fields": [{ "through": "topic" }] } }),
            true,
        ),
        (
            json!({ "visitor_filters": [{ "key": "t", "label": "T", "through": "topic", "on": "title", "op": "contains" }] }),
            true,
        ),
    ] {
        let tags = listings::tags(&listing("tagged", extra.clone()), &[]).expect("tags");
        assert_eq!(tags.contains(&terms), looks, "{extra}");
    }
}

/// The tools of the command line and of agents say the same as the form, and refuse the same.
#[corlith_db::test]
async fn the_tools_make_and_change_such_listings(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    library(ctx, true).await;
    let key = corlith_kernel::tools::OperatorKey::testing();
    let run = |tool: &'static str, input: Value| {
        let operator = corlith_kernel::tools::Invoker::operator(&key);
        async move {
            let flags = corlith_kernel::tools::Flags {
                confirmed: false,
                dry_run: false,
            };
            corlith_kernel::tools::run(ctx, &operator, tool, input, flags).await
        }
    };
    let input = |fields: Value| {
        json!({
            "name": "made", "label": "Made", "types": ["story"], "path": "/made",
            "conditions": [{ "through": "author", "on": "field", "field": "bio", "op": "ne", "value": "poet" }],
            "sort": [{ "through": "author", "by": "title" }],
            "show_fields": fields,
        })
    };
    for wrong in ["author.nothing", "nothing.bio", "rating.bio"] {
        let refused = run("listing.create", input(json!([wrong]))).await;
        assert!(refused.is_err(), "{wrong}");
    }
    run(
        "listing.create",
        input(json!(["rating", "author.", "author.bio"])),
    )
    .await
    .expect("made");
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, "/made").await;
    assert_eq!(titles(&shown), ["Beta"]);
    assert!(shown.to_string().contains("zebra"), "{shown}");
    let grouped = |by: &str| {
        json!({ "name": "made", "conditions": [],
            "groups": { "field": by, "totals": [{ "of": "sum", "field": "rating" }] } })
    };
    assert!(run("listing.update", grouped("about")).await.is_err());
    run("listing.update", grouped("author"))
        .await
        .expect("changed");
    assert_eq!(
        groups(&sent(&mut anyone, "/made").await),
        [
            (json!("Ada"), json!([6])),
            (json!("Zora"), json!([9])),
            (Value::Null, json!([null])),
        ]
    );
    run(
        "listing.update",
        json!({ "name": "made", "no_groups": true }),
    )
    .await
    .expect("changed");
    assert_eq!(titles(&sent(&mut anyone, "/made").await).len(), 4);
}
