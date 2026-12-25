//! What the site puts on designed pages (`corlith_kernel::design::live`), through HTTP on every
//! backend: every live part shows each viewer what they may see and nobody else's; what cannot be
//! shown is out of the page whole; a change of what a part was made of reaches the next visitor
//! although pages are cached; a listing's later pages; and the designer's canvas gets what a
//! visitor gets, whoever asks.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::{AppContext, SiteConfig, listings, paths};
use corlith_paths::menu::{LinkTarget, MenuLink};
use serde_json::{Value, json};

async fn create(
    ctx: &AppContext,
    kind: (&str, &str),
    title: &str,
    published: bool,
    fields: Value,
) -> Entity {
    let mut data = EntityData::new(title).published(published);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name(kind.0), name(kind.1), data),
        RevisionMeta::default(),
    ))
    .await
    .expect("created")
}

async fn story(ctx: &AppContext, title: &str, published: bool, fields: Value) -> Entity {
    create(ctx, ("content", "story"), title, published, fields).await
}

fn news(extra: Value) -> corlith_listing::Listing {
    let mut listing = json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
        "page_size": 10, "sort": [{ "by": "title" }], "empty_text": "No news",
        "show": { "style": "fields", "layout": "list", "fields": ["summary"] },
        "page": { "path": "/news", "title": "News" },
    });
    if let (Value::Object(all), Value::Object(extra)) = (&mut listing, extra) {
        all.extend(extra);
    }
    serde_json::from_value(listing).expect("a listing")
}

/// Stories filed under topics, a listing of them, a menu, and pages that can be designed.
async fn site(ctx: &AppContext) {
    let operator = Actor::testing_operator();
    corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
        .await
        .expect("set");
    let text = |field: &str| FieldDefinition::new(name(field), field, name("text"));
    for subtype in [
        Subtype::new(name("content"), name("story"), "Story")
            .with_field(text("summary"))
            .with_field(
                FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
                    .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
            ),
        Subtype::new(name("content"), name("landing"), "Landing")
            .with_field(text("motto"))
            .with_field(text("secret"))
            .with_field(
                FieldDefinition::new(name("body"), "Body", name("composition"))
                    .settings(json!({ "design": true })),
            ),
    ] {
        ctx.entity_access
            .create_subtype(&operator, subtype)
            .await
            .expect("subtype");
    }
    listings::save(ctx, &operator, news(json!({})), true)
        .await
        .expect("listing");
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "design.use",
            "content.landing.edit_any",
            "content.view_published",
            "content.view_unpublished",
        ],
    )
    .await;
}

async fn landing(ctx: &AppContext, parts: Value) -> Entity {
    let fields = json!({
        "motto": "Bread since 1904",
        "secret": "zebra",
        "body": { "parts": parts, "design": { "version": 1 } },
    });
    create(ctx, ("content", "landing"), "Bakery", true, fields).await
}

/// The parts of the page of `item` as `client` gets them.
async fn parts_at(client: &mut TestClient, address: &str) -> Vec<Value> {
    let page = page(client, address, "Site/Entity").await;
    // Whatever the server fills in, it can read back.
    let read = corlith_kernel::presented::trees_of(page.props.get("display"));
    assert_eq!(read.len(), 1, "{}", page.props["display"]);
    page.props["display"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["field"] == "body")
        .map(|item| {
            item["values"][0]["parts"]
                .as_array()
                .expect("parts")
                .clone()
        })
        .unwrap_or_default()
}

async fn parts(client: &mut TestClient, item: &Entity) -> Vec<Value> {
    parts_at(client, &format!("/content/{}", item.id)).await
}

fn titles(part: &Value) -> Vec<&str> {
    part["found"]["items"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect()
}

#[corlith_db::test]
async fn an_entry_without_a_summary_shows_the_first_words_of_its_page(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    listings::save(
        ctx,
        &Actor::testing_operator(),
        news(json!({
            "name": "loaves", "page": { "path": "/loaves", "title": "Loaves" },
            "subtypes": ["landing"], "show": { "style": "presentation" },
        })),
        true,
    )
    .await
    .expect("listing");
    let long = "Rye rises slowly. ".repeat(20);
    let shows = |shows: Value| {
        json!([
            { "kind": "heading", "id": "h", "level": 2, "text": [{ "text": "Our bread" }] },
            { "kind": "paragraph", "id": "p", "text": [{ "text": long }] },
            { "kind": "listing", "id": "l", "listing": "loaves", "layout": "list", "shows": shows },
        ])
    };
    let with = landing(ctx, shows(json!(["title", "text"]))).await;
    let without = landing(ctx, shows(json!(["title"]))).await;
    let mut anonymous = visitor(&app).await;
    let listing = parts(&mut anonymous, &with).await[2].clone();
    for entry in listing["found"]["items"].as_array().expect("entries") {
        let words = entry["words"].as_str().expect("words");
        assert!(words.starts_with("Rye rises slowly. Rye"), "{words}");
        assert!(
            words.ends_with('…') && words.chars().count() <= 181,
            "{words}"
        );
    }
    // No other field came with them, and none are sent where no text is asked for.
    assert!(!listing.to_string().contains("1904"));
    let listing = parts(&mut anonymous, &without).await[2].clone();
    assert!(listing["found"]["items"][0].get("words").is_none());
}

#[corlith_db::test]
async fn a_listing_shows_each_viewer_what_they_may_see_and_is_never_stale(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    story(ctx, "Alpha", true, json!({ "summary": "First" })).await;
    let draft = story(ctx, "Draft", false, json!({ "summary": "zebra" })).await;
    let item = landing(
        ctx,
        json!([{ "kind": "box", "id": "b", "parts": [
            { "kind": "listing", "id": "l", "listing": "news", "layout": "cards", "across": 2,
              "shows": ["title", "text"], "empty": "Nothing yet" },
        ] }]),
    )
    .await;
    user(ctx, "eddie", &["editor"]).await;
    let mut anonymous = visitor(&app).await;
    let mut eddie = login(&app, "eddie").await;

    // The editor first, so that nothing of theirs could be kept for the visitor.
    let theirs = parts(&mut eddie, &item).await;
    assert_eq!(titles(&theirs[0]["parts"][0]), ["Alpha", "Draft"]);
    let shown = parts(&mut anonymous, &item).await;
    let listing = &shown[0]["parts"][0];
    assert_eq!(listing["part"], "listing");
    assert_eq!(
        (&listing["layout"], &listing["across"]),
        (&json!("cards"), &json!(2))
    );
    assert_eq!(listing["empty"], "Nothing yet");
    assert_eq!(titles(listing), ["Alpha"]);
    assert!(!json!(shown).to_string().contains("zebra"));
    let first = &listing["found"]["items"][0];
    assert!(first.get("datetime").is_none() && first.get("author").is_none());
    assert_eq!(
        listing["found"]["urls"][first["id"].as_str().expect("id")],
        json!(format!("/content/{}", first["id"].as_str().expect("id")))
    );

    // Published: the visitor's cached page is not what they get.
    let mut edit = EntityData::new("Draft").published(true);
    edit.fields = draft.fields.clone();
    ctx.entities
        .update(draft.id, draft.revision_id, edit, RevisionMeta::default())
        .await
        .expect("published");
    let now = parts(&mut anonymous, &item).await;
    assert_eq!(titles(&now[0]["parts"][0]), ["Alpha", "Draft"]);
    // The listing's definition, and then the listing itself, go.
    listings::save(
        ctx,
        &Actor::testing_operator(),
        news(json!({ "sort": [{ "by": "title", "descending": true }] })),
        false,
    )
    .await
    .expect("saved");
    let turned = parts(&mut anonymous, &item).await;
    assert_eq!(titles(&turned[0]["parts"][0]), ["Draft", "Alpha"]);
    listings::delete(ctx, &Actor::testing_operator(), "news")
        .await
        .expect("deleted");
    assert_eq!(parts(&mut anonymous, &item).await[0]["parts"], json!([]));
}

#[corlith_db::test]
async fn later_pages_of_a_listing_are_asked_for_in_the_address(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for at in 1..=5 {
        story(ctx, &format!("Story {at}"), true, json!({})).await;
    }
    let item = landing(
        ctx,
        json!([
            { "kind": "listing", "id": "l", "listing": "news", "limit": 2, "pages": "numbered" },
            { "kind": "listing", "id": "m", "listing": "news", "limit": 2, "pages": "more" },
            { "kind": "listing", "id": "n", "listing": "news", "limit": 2 },
        ]),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    let first = parts(&mut anonymous, &item).await;
    assert_eq!(
        first[0]["found"]["paging"],
        json!({ "number": 1, "of": 3, "next": "?list=1.2#corlith-list-1" })
    );
    assert_eq!(first[0]["found"]["place"], "corlith-list-1");
    assert_eq!(first[2]["found"].get("paging"), None);
    assert_eq!(first[2]["found"]["rest"], "/news");

    let at = |query: &str| format!("/content/{}?{query}", item.id);
    let second = parts_at(&mut anonymous, &at("list=1.2")).await;
    assert_eq!(titles(&second[0]), ["Story 3", "Story 4"]);
    assert_eq!(
        second[0]["found"]["paging"]["previous"],
        "?list=1.1#corlith-list-1"
    );
    assert_eq!(
        titles(&second[1]),
        ["Story 1", "Story 2"],
        "the other stays"
    );
    let more = parts_at(&mut anonymous, &at("list=2.2")).await;
    assert_eq!(
        titles(&more[1]),
        ["Story 1", "Story 2", "Story 3", "Story 4"]
    );
    assert_eq!(
        more[1]["found"]["paging"]["next"],
        "?list=2.3#corlith-list-2"
    );
    let last = parts_at(&mut anonymous, &at("list=1.3")).await;
    assert_eq!(titles(&last[0]), ["Story 5"]);
    assert_eq!(last[0]["found"]["paging"]["number"], 3);
    // A page there is not, and anything else, is the page itself.
    for odd in [
        "list=1.4",
        "list=1.50",
        "list=1.0",
        "list=3.2",
        "list=9.2",
        "list=x",
        "list=1.02",
        "list=-1.2",
        "other=1",
    ] {
        assert_eq!(parts_at(&mut anonymous, &at(odd)).await, first, "{odd}");
    }
    // At its alias the page keeps what was asked for.
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    let pattern = json!({ "alias": "{title}", "title": "", "description": "" });
    let saved = send(
        &mut root,
        Method::PUT,
        "/admin/paths/patterns/content/landing",
        pattern,
        "/admin/paths/patterns",
    )
    .await;
    assert!(saved.status.is_redirection(), "{}", saved.text());
    let item = landing(
        ctx,
        json!([{ "kind": "listing", "id": "l", "listing": "news", "limit": 2, "pages": "numbered" }]),
    )
    .await;
    let moved = anonymous
        .get(&format!("/content/{}?list=1.2", item.id))
        .await;
    assert_eq!(moved.location(), Some("/bakery?list=1.2"));
    let there = parts_at(&mut anonymous, "/bakery?list=1.2").await;
    assert_eq!(titles(&there[0]), ["Story 3", "Story 4"]);
}

#[corlith_db::test]
async fn a_listing_of_the_page_it_is_on_ends(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    listings::save(
        ctx,
        &Actor::testing_operator(),
        news(json!({ "subtypes": ["landing"], "show": { "style": "presentation", "presentation": "full" } })),
        false,
    )
    .await
    .expect("saved");
    let item = landing(
        ctx,
        json!([
            { "kind": "listing", "id": "l", "listing": "news" },
            { "kind": "item", "id": "i", "field": "body" },
        ]),
    )
    .await;
    let shown = parts(&mut visitor(&app).await, &item).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(titles(&shown[0]), ["Bakery"]);
    let inner = shown[0]["found"]["displays"].to_string();
    assert!(!inner.contains("\"found\""), "{inner}");
}

#[corlith_db::test]
async fn menus_terms_search_and_the_site_are_the_viewers_own(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let operator = Actor::testing_operator();
    let bread = create(ctx, ("term", "topics"), "Bread", true, json!({})).await;
    let rye = create(
        ctx,
        ("term", "topics"),
        "Rye",
        true,
        json!({ "parent": bread.id }),
    )
    .await;
    create(ctx, ("term", "topics"), "zebra", false, json!({})).await;
    story(ctx, "Alpha", true, json!({ "topic": rye.id })).await;
    story(ctx, "Draft", false, json!({ "topic": rye.id })).await;
    let link = MenuLink {
        id: "a".into(),
        title: "About".into(),
        target: LinkTarget::Path {
            path: "/about".into(),
        },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    paths::save_menu(ctx, &operator, "main", "Main menu", vec![link])
        .await
        .expect("menu");
    let item = landing(
        ctx,
        json!([
            { "kind": "menu", "id": "a", "menu": "main", "button_on": "phone", "marked": "line" },
            { "kind": "menu", "id": "b", "menu": "gone" },
            { "kind": "terms", "id": "c", "vocabulary": "topics", "counts": true },
            { "kind": "terms", "id": "d", "vocabulary": "gone" },
            { "kind": "search", "id": "e", "label": "Find", "behind_icon": true },
            { "kind": "trail", "id": "f", "icon": { "name": "home" } },
            { "kind": "site", "id": "g", "shows": "name", "links_home": true },
            { "kind": "site", "id": "h", "shows": "slogan" },
        ]),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    let shown = parts(&mut anonymous, &item).await;
    let kinds: Vec<&str> = shown
        .iter()
        .filter_map(|part| part["part"].as_str())
        .collect();
    assert_eq!(
        kinds,
        ["menu", "terms", "search", "trail", "site"],
        "{shown:?}"
    );
    assert_eq!(
        shown[0],
        json!({ "part": "menu", "menu": "main", "label": "Main menu", "button_on": "phone", "marked": "line" })
    );
    assert_eq!(
        shown[1]["terms"],
        json!([{ "title": "Bread", "href": format!("/term/{}", bread.id), "count": 0, "terms": [
            { "title": "Rye", "href": format!("/term/{}", rye.id), "count": 1 },
        ] }])
    );
    assert_eq!(shown[2]["action"], "/search");
    assert_eq!(shown[4]["link"], json!({ "href": "/" }));
    assert!(!json!(shown).to_string().contains("zebra"));
    user(ctx, "eddie", &["editor"]).await;
    let theirs = parts(&mut login(&app, "eddie").await, &item).await;
    // As many as the term's page lists: published ones, for an editor too.
    assert_eq!(theirs[1]["terms"][0]["terms"][0]["count"], 1);

    // The name and the slogan are settings: a change reaches a page that was kept.
    let before = ctx.site().await.expect("site");
    ctx.save_site(SiteConfig {
        name: "Old Mill".into(),
        slogan: " Bread since 1904 ".into(),
        ..before
    })
    .await
    .expect("saved");
    paths::save_menu(ctx, &operator, "main", "Ways", Vec::new())
        .await
        .expect("menu");
    let now = parts(&mut anonymous, &item).await;
    let site: Vec<&Value> = now.iter().filter(|part| part["part"] == "site").collect();
    assert_eq!(site[0]["text"], "Old Mill");
    assert_eq!(site[1]["text"], "Bread since 1904");
    assert_eq!(now[0]["label"], "Ways");
    let long = SiteConfig {
        slogan: "x".repeat(201),
        ..ctx.site().await.expect("site")
    };
    assert!(ctx.save_site(long).await.is_err());
}

#[corlith_db::test]
async fn a_field_of_the_item_is_shown_to_who_may_see_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    // `secret` is for the editor alone.
    ctx.hooks.register(
        "entity.content.landing.view_fields",
        "test",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("anonymous") {
                json!({ "hidden": ["secret"] })
            } else {
                json!({})
            })
        }),
    );
    let item = landing(
        ctx,
        json!([
            { "kind": "item", "id": "a", "field": "title", "level": 1 },
            { "kind": "item", "id": "b", "field": "motto" },
            { "kind": "item", "id": "c", "field": "secret" },
            { "kind": "item", "id": "d", "field": "date" },
            { "kind": "item", "id": "e", "field": "author" },
            { "kind": "item", "id": "f", "field": "nothing" },
        ]),
    )
    .await;
    user(ctx, "eddie", &["editor"]).await;
    let mut eddie = login(&app, "eddie").await;
    let mut anonymous = visitor(&app).await;
    assert!(
        json!(parts(&mut eddie, &item).await)
            .to_string()
            .contains("zebra")
    );
    let shown = parts(&mut anonymous, &item).await;
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert_eq!(
        (&shown[0]["text"], &shown[0]["level"]),
        (&json!("Bakery"), &json!(1))
    );
    assert!(shown[1].to_string().contains("Bread since 1904"));
    assert!(shown[2]["datetime"].is_string());
    let page = anonymous
        .inertia_get(&format!("/content/{}", item.id))
        .await;
    assert!(!page.text().contains("zebra"));

    // The canvas: the editor asks, and is told what a visitor gets.
    let address = format!("/admin/content/content/{}/design/render", item.id);
    let body = json!({ "field": "body", "parts": [
        { "kind": "item", "id": "p0", "field": "secret" },
        { "kind": "item", "id": "p1", "field": "motto" },
        { "kind": "listing", "id": "p2", "listing": "news", "pages": "numbered" },
        { "kind": "paragraph", "id": "p3", "text": [{ "text": "x" }] },
        { "kind": "nonsense" },
    ] });
    story(ctx, "Alpha", true, json!({})).await;
    story(ctx, "Draft", false, json!({})).await;
    let answer = send(&mut eddie, Method::POST, &address, body.clone(), "/admin").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let answer: Value = serde_json::from_str(&answer.text()).expect("json");
    let got: Vec<&String> = answer["parts"].as_object().expect("parts").keys().collect();
    assert_eq!(got, ["p1", "p2"]);
    assert_eq!(answer["parts"]["p2"]["part"], "listing");
    assert_eq!(titles(&answer["parts"]["p2"]), ["Alpha"]);
    assert_eq!(answer["sheets"], json!([]));
    // Not for who may not edit the item.
    role(ctx, "guest", &["admin.access"]).await;
    user(ctx, "gina", &["guest"]).await;
    let refused = send(
        &mut login(&app, "gina").await,
        Method::POST,
        &address,
        body,
        "/admin",
    )
    .await;
    assert!(refused.status.is_client_error(), "{}", refused.status);
}

/// Count what `hook` is asked.
fn counted(ctx: &AppContext, hook: &str) -> Arc<AtomicUsize> {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    ctx.hooks.register(
        hook,
        "test",
        0,
        handler_fn(move |_: Value| {
            seen.fetch_add(1, Ordering::SeqCst);
            async move { Ok(json!({})) }
        }),
    );
    calls
}

/// Proof for the budget of a page: without it sixty listings of fifty entries each were three
/// thousand entries, each drawn for every visitor whose page is not kept.
#[corlith_db::test]
async fn all_listings_of_a_page_show_no_more_than_its_budget(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for at in 0..45 {
        story(ctx, &format!("Story {at:02}"), true, json!({})).await;
    }
    let many: Vec<Value> = (0..8)
        .map(|at| json!({ "kind": "listing", "id": format!("l{at}"), "listing": "news", "limit": 50 - at, "pages": "numbered" }))
        .collect();
    let item = landing(ctx, json!(many)).await;
    let shown = parts(&mut visitor(&app).await, &item).await;
    let sizes: Vec<usize> = shown.iter().map(|part| titles(part).len()).collect();
    // Those nothing is left for are still there, and lead to the listing's own page.
    assert_eq!(sizes, [45, 45, 45, 45, 20, 0, 0, 0]);
    for part in &shown[5..] {
        assert_eq!(part["found"]["rest"], "/news");
        assert_eq!(part["found"]["listing"]["title"], "News");
    }
    // The one that was cut leads to the listing's own page, and has no pages of its own here.
    assert_eq!(shown[4]["found"]["rest"], "/news");
    assert_eq!(shown[4]["found"].get("paging"), None);
}

/// With `every_setting_of_every_part_is_drawn_and_read_back` of the kernel: a page with every
/// setting a part has that the server fills in can be read back ([`parts_at`]), and has them all.
#[corlith_db::test]
async fn every_setting_of_a_part_that_is_filled_in_is_read_back(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let all = json!([
        { "kind": "listing", "id": "a", "listing": "news", "limit": 1, "layout": "cards", "across": 2,
          "shows": ["picture", "title", "date", "author", "text", "more"], "pages": "numbered", "empty": "None" },
        { "kind": "listing", "id": "b", "listing": "news", "limit": 1, "layout": "timeline", "pages": "more" },
        { "kind": "menu", "id": "c", "menu": "main", "down": true, "button_on": "phone", "marked": "filled" },
        { "kind": "terms", "id": "d", "vocabulary": "topics", "counts": true },
        { "kind": "search", "id": "e", "label": "Find", "behind_icon": true },
        { "kind": "trail", "id": "f", "icon": { "name": "home" }, "between": { "name": "star" } },
        { "kind": "site", "id": "g", "shows": "name", "links_home": true },
        { "kind": "item", "id": "h", "field": "title", "level": 2 },
    ]);
    let bread = create(ctx, ("term", "topics"), "Bread", true, json!({})).await;
    for at in 0..3 {
        story(
            ctx,
            &format!("Story {at}"),
            true,
            json!({ "topic": bread.id }),
        )
        .await;
    }
    let link = MenuLink {
        id: "a".into(),
        title: "About".into(),
        target: LinkTarget::Path {
            path: "/about".into(),
        },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    let operator = Actor::testing_operator();
    paths::save_menu(ctx, &operator, "main", "Main menu", vec![link])
        .await
        .expect("menu");
    let source = include_str!("../../corlith-composition/src/model.rs");
    let (_, kinds) = source.split_once("pub enum Part {").expect("the parts");
    for part in all.as_array().expect("parts") {
        let kind = part["kind"].as_str().expect("a kind");
        let name = kind[..1].to_uppercase() + &kind[1..];
        let (_, fields) = kinds.split_once(&format!("\n    {name} {{")).expect(kind);
        let (fields, _) = fields.split_once("\n    }").expect("its end");
        for line in fields.lines().map(str::trim) {
            let Some((field, _)) = line
                .split_once(": ")
                .filter(|_| !line.starts_with(['/', '#']))
            else {
                continue;
            };
            let used = all
                .as_array()
                .expect("parts")
                .iter()
                .any(|other| other["kind"] == kind && other.get(field).is_some());
            assert!(used, "`{field}` of `{kind}` is in no example here");
        }
    }
    let item = landing(ctx, all).await;
    let mut anonymous = visitor(&app).await;
    let kinds: Vec<Value> = parts(&mut anonymous, &item)
        .await
        .iter()
        .map(|part| part["part"].clone())
        .collect();
    assert_eq!(
        json!(kinds),
        json!([
            "listing", "listing", "menu", "terms", "search", "trail", "site", "item"
        ])
    );
}

/// Proof for "More": a listing that showed more on request took it from the listings after it,
/// which had fewer entries, or were gone, once it was pressed.
#[corlith_db::test]
async fn more_of_one_listing_takes_nothing_from_the_others(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for at in 0..48 {
        story(ctx, &format!("Story {at:02}"), true, json!({})).await;
    }
    let mut anonymous = visitor(&app).await;
    let page_of = async |last: u32| {
        let mut all = vec![
            json!({ "kind": "listing", "id": "more", "listing": "news", "limit": 10, "pages": "more" }),
        ];
        all.extend((0..4).map(|at| {
            let limit = if at == 3 { last } else { 48 };
            json!({ "kind": "listing", "id": format!("l{at}"), "listing": "news", "limit": limit })
        }));
        landing(ctx, json!(all)).await
    };
    let sizes =
        |shown: &[Value]| -> Vec<usize> { shown.iter().map(|part| titles(part).len()).collect() };
    let item = page_of(31).await;
    let first = parts(&mut anonymous, &item).await;
    assert_eq!(sizes(&first), [10, 48, 48, 48, 31]);
    // 185 are shown: 15 more are left for it, and then its own page.
    let pressed = parts_at(&mut anonymous, &format!("/content/{}?list=1.2", item.id)).await;
    assert_eq!(sizes(&pressed), [20, 48, 48, 48, 31]);
    assert_eq!(pressed[1..], first[1..]);
    let pressed = parts_at(&mut anonymous, &format!("/content/{}?list=1.3", item.id)).await;
    assert_eq!(sizes(&pressed), [25, 48, 48, 48, 31]);
    assert_eq!(pressed[0]["found"].get("paging"), None);
    assert_eq!(pressed[0]["found"]["rest"], "/news");
    // Nothing is left: no button that would do nothing.
    let item = page_of(48).await;
    let first = parts(&mut anonymous, &item).await;
    assert_eq!(sizes(&first), [10, 48, 48, 48, 46]);
    assert_eq!(first[0]["found"].get("paging"), None);
    assert_eq!(first[0]["found"]["rest"], "/news");
    assert!(!json!(first).to_string().contains("own_page"));
}

/// Proof for one budget: it began anew for every item of a response, so that a front page of ten
/// designed pages, or a page with blocks round it, showed as many times two hundred entries.
#[corlith_db::test]
async fn one_response_has_one_budget_and_entries_have_no_live_parts(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let body = || {
        FieldDefinition::new(name("body"), "Body", name("composition"))
            .settings(json!({ "design": true }))
    };
    let operator = Actor::testing_operator();
    ctx.entity_access
        .create_subtype(
            &operator,
            Subtype::new(name("block"), name("basic"), "Basic piece").with_field(body()),
        )
        .await
        .expect("subtype");
    for at in 0..48 {
        story(ctx, &format!("Story {at:02}"), true, json!({})).await;
    }
    let many = |count: usize, pages: &str| -> Vec<Value> {
        (0..count)
            .map(|at| json!({ "kind": "listing", "id": format!("l{at}"), "listing": "news", "limit": 48, "pages": pages }))
            .collect()
    };
    let designed =
        |parts: Vec<Value>| json!({ "body": { "parts": parts, "design": { "version": 1 } } });
    let mut placed = Vec::new();
    for at in 0..2 {
        let block = create(
            ctx,
            ("block", "basic"),
            "Round",
            true,
            designed(many(3, "numbered")),
        )
        .await;
        placed.push(json!({ "id": format!("b{at}"), "zone": "footer", "piece": { "kind": "content", "item": block.id } }));
    }
    let placements = serde_json::from_value(json!({ "placements": placed })).expect("placements");
    corlith_kernel::themes::placements::save(ctx, &operator, placements)
        .await
        .expect("placed");
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
    /// How many entries all listings in `value` show.
    fn entries(value: &Value) -> usize {
        match value {
            Value::Object(map) => map
                .get("found")
                .and_then(|found| found["items"].as_array())
                .map_or_else(|| map.values().map(entries).sum(), Vec::len),
            Value::Array(values) => values.iter().map(entries).sum(),
            _ => 0,
        }
    }
    let mut anonymous = visitor(&app).await;
    let few = landing(ctx, json!(many(1, "more"))).await;
    let heavy = landing(ctx, json!(many(3, "numbered"))).await;
    // From the cache too, and in either order.
    for _ in 0..2 {
        for (item, own) in [(&heavy, 144), (&few, 48)] {
            let shown = page(
                &mut anonymous,
                &format!("/content/{}", item.id),
                "Site/Entity",
            )
            .await;
            assert_eq!(entries(&shown.props["display"]), own);
            assert_eq!(entries(&shown.props["layout"]["zones"]), 200 - own);
        }
    }
    // The blocks alone share it as well; the pages listed there bring nothing of their own.
    let home = page(&mut anonymous, "/", "Site/Home").await;
    assert!(
        home.props["displays"]
            .to_string()
            .contains(&few.id.to_string())
    );
    assert_eq!(entries(&home.props["displays"]), 0);
    assert_eq!(entries(&home.props["layout"]["zones"]), 200);
    let all = news(json!({
        "name": "all", "subtypes": ["landing"], "page": { "path": "/all", "title": "All" },
        "show": { "style": "presentation", "presentation": "full" },
    }));
    listings::save(ctx, &operator, all, true)
        .await
        .expect("listing");
    let listed = page(&mut anonymous, "/all", "Site/Listing").await;
    assert!(
        listed.props["displays"]
            .to_string()
            .contains(&few.id.to_string())
    );
    assert_eq!(entries(&listed.props["displays"]), 0);
    assert_eq!(entries(&listed.props["layout"]["zones"]), 200);
}

/// Proof for resolving once: the same choice in several places is one piece of work.
#[corlith_db::test]
async fn what_is_chosen_twice_is_looked_up_once(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for at in 1..=3 {
        story(ctx, &format!("Story {at}"), true, json!({})).await;
    }
    let calls = counted(ctx, "entity.content.story.load");
    let mut work = Vec::new();
    let mut anonymous = visitor(&app).await;
    for times in [1, 6] {
        let same: Vec<Value> = (0..times)
            .map(|at| json!({ "kind": "listing", "id": format!("l{at}"), "listing": "news", "limit": 2, "pages": "numbered" }))
            .collect();
        let item = landing(ctx, json!(same)).await;
        calls.store(0, Ordering::SeqCst);
        let shown = parts(&mut anonymous, &item).await;
        work.push(calls.load(Ordering::SeqCst));
        assert_eq!(shown.len(), times);
        for (at, part) in shown.iter().enumerate() {
            assert_eq!(titles(part), ["Story 1", "Story 2"]);
            // Each has a place of its own.
            let place = format!("corlith-list-{}", at + 1);
            assert_eq!(part["found"]["place"], json!(place));
            let next = format!("?list={}.2#{place}", at + 1);
            assert_eq!(part["found"]["paging"]["next"], json!(next));
        }
    }
    assert!(work[0] > 0);
    assert_eq!(work[0], work[1]);
}

/// Proof for the counts: one question for all terms of a list, with the answers of the terms' own
/// pages.
#[corlith_db::test]
async fn terms_are_counted_with_one_question(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let mut terms = Vec::new();
    for at in 0..4 {
        terms.push(
            create(
                ctx,
                ("term", "topics"),
                &format!("Topic {at}"),
                true,
                json!({}),
            )
            .await,
        );
    }
    for (at, published) in [(0, true), (0, true), (0, false), (2, true)] {
        story(ctx, "A story", published, json!({ "topic": terms[at].id })).await;
    }
    let item = landing(
        ctx,
        json!([
            { "kind": "terms", "id": "a", "vocabulary": "topics", "counts": true },
            { "kind": "terms", "id": "b", "vocabulary": "topics", "counts": true },
        ]),
    )
    .await;
    let plain = landing(
        ctx,
        json!([{ "kind": "terms", "id": "a", "vocabulary": "topics" }]),
    )
    .await;
    let calls = counted(ctx, "entity.content.restrict_query");
    // What the page asks of content without counting.
    parts(&mut visitor(&app).await, &plain).await;
    let without = calls.swap(0, Ordering::SeqCst);
    let shown = parts(&mut visitor(&app).await, &item).await;
    for part in &shown {
        let counts: Vec<&Value> = part["terms"]
            .as_array()
            .expect("terms")
            .iter()
            .map(|term| &term["count"])
            .collect();
        assert_eq!(counts, [2, 0, 1, 0]);
    }
    assert_eq!(calls.load(Ordering::SeqCst), without + 1);
}

async fn kept_pages(ctx: &AppContext) -> i64 {
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("cache_entries")
                .and_where(Expr::col("bin").eq("pages"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// Proof for the address: `?list=` is part of what a page is kept under, so only pages there are
/// may be asked for; otherwise one page of a site fills its cache with thousands of copies.
#[corlith_db::test]
async fn only_pages_a_listing_has_are_pages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    for at in 1..=5 {
        story(ctx, &format!("Story {at}"), true, json!({})).await;
    }
    let item = landing(
        ctx,
        json!([
            { "kind": "listing", "id": "l", "listing": "news", "limit": 2, "pages": "numbered" },
            { "kind": "listing", "id": "m", "listing": "news", "limit": 2 },
            { "kind": "listing", "id": "n", "listing": "news", "limit": 40, "pages": "more" },
        ]),
    )
    .await;
    let plain = landing(ctx, json!([])).await;
    let mut anonymous = visitor(&app).await;
    let first = parts(&mut anonymous, &item).await;
    parts(&mut anonymous, &plain).await;
    let before = kept_pages(ctx).await;
    for which in [1, 2, 3, 4, 60] {
        for page in [4, 9, 50] {
            let query = format!("list={which}.{page}");
            let at = format!("/content/{}?{query}", item.id);
            assert_eq!(parts_at(&mut anonymous, &at).await, first, "{query}");
            parts_at(&mut anonymous, &format!("/content/{}?{query}", plain.id)).await;
        }
    }
    assert_eq!(kept_pages(ctx).await, before);
    // The ones there are are kept.
    let last = parts_at(&mut anonymous, &format!("/content/{}?list=1.3", item.id)).await;
    assert_eq!(titles(&last[0]), ["Story 5"]);
    assert_eq!(kept_pages(ctx).await, before + 1);
}

/// A page with a countdown is kept for the next visitor, but not past the moment it counts to:
/// whoever comes then gets what comes afterwards from the server, without scripts too.
#[corlith_db::test]
async fn a_countdown_that_ends_is_over_for_the_next_visitor(db: Db) {
    let clock = corlith_cache::ManualClock::new(chrono::Utc::now());
    let app = app_with(db, |builder| builder.clock(clock.clone())).await;
    let ctx = app.context();
    site(ctx).await;
    let until = ctx.clock.now() + chrono::TimeDelta::seconds(60);
    let item = landing(
        ctx,
        json!([{ "kind": "countdown", "id": "c", "until": until.to_rfc3339(), "units": ["minutes"],
            "then": { "text": [{ "text": "The doors are open" }] } }]),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    let before = ctx.pages.stats();
    assert_eq!(
        parts(&mut anonymous, &item).await[0].get("over"),
        None,
        "a minute before"
    );
    clock.set(until - chrono::TimeDelta::seconds(30));
    assert_eq!(parts(&mut anonymous, &item).await[0].get("over"), None);
    let kept = ctx.pages.stats();
    assert_eq!(
        (kept.hits - before.hits, kept.misses - before.misses),
        (1, 1),
        "the second visitor gets the page that was kept"
    );
    clock.set(until + chrono::TimeDelta::seconds(1));
    assert_eq!(parts(&mut anonymous, &item).await[0]["over"], json!(true));
}
