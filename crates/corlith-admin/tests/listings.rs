//! Listings through HTTP, on every backend: the public page, its feed, the listing piece, the
//! web API read and the admin pages — and the security invariants each one keeps. Every result
//! passes the same view decision as the item's own page (the database restriction, the access
//! hooks, published state, translations never more visible than their original), fields a
//! viewer may be refused are never selected, sorted or counted on, totals never count what a
//! viewer may not see, visitor input is held to the allow-list, caching varies on everything
//! that changes the result, feeds show only what anonymous visitors may view, and defining a
//! listing needs the restricted `listings.administer`.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::Actor;
use corlith_kernel::listings::{self, LISTINGS_ADMINISTER};
use corlith_kernel::{App, AppContext};
use corlith_listing::Listing;
use serde_json::{Value, json};
use uuid::Uuid;

/// The `story` content type: a rating, a code only some may see, topics, a per-language
/// summary.
async fn stories(ctx: &AppContext) {
    corlith_kernel::terms::create_set(
        ctx,
        &Actor::testing_operator(),
        name("topics"),
        "Topics",
        "",
    )
    .await
    .expect("set");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(FieldDefinition::new(
                    name("rating"),
                    "Rating",
                    name("integer"),
                ))
                .with_field(FieldDefinition::new(name("code"), "Code", name("text")))
                .with_field(
                    FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
                        .cardinality(corlith_entity::Cardinality::Unlimited)
                        .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
                )
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                ),
        )
        .await
        .expect("subtype");
}

async fn create(
    ctx: &AppContext,
    entity_type: &str,
    subtype: &str,
    title: &str,
    published: bool,
    owner: Option<Uuid>,
    fields: Value,
) -> Entity {
    let mut data = EntityData::new(title).published(published).owner(owner);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    ctx.entities
        .create(
            NewEntity::new(name(entity_type), name(subtype), data),
            RevisionMeta::default(),
        )
        .await
        .expect("created")
}

async fn story(ctx: &AppContext, title: &str, published: bool, fields: Value) -> Entity {
    create(ctx, "content", "story", title, published, None, fields).await
}

fn merged(mut base: Value, extra: Value) -> Value {
    if let (Value::Object(target), Value::Object(extra)) = (&mut base, extra) {
        target.extend(extra);
    }
    base
}

/// The `news` listing of stories at `/news`, two a page, with `extra` keys.
fn news(extra: Value) -> Listing {
    serde_json::from_value(merged(
        json!({
            "name": "news",
            "label": "News",
            "entity_type": "content",
            "subtypes": ["story"],
            "page_size": 2,
            "sort": [{ "by": "title" }],
            "page": { "path": "/news", "title": "News" },
        }),
        extra,
    ))
    .expect("a listing")
}

async fn define(ctx: &AppContext, listing: Listing) {
    listings::save(ctx, &Actor::testing_operator(), listing, true)
        .await
        .expect("saved");
}

async fn redefine(ctx: &AppContext, listing: Listing) {
    listings::save(ctx, &Actor::testing_operator(), listing, false)
        .await
        .expect("saved");
}

/// The titles a listing page shows.
fn titles(page: &corlith_http::inertia::Page) -> Vec<String> {
    page.props["results"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect()
}

async fn listing_page(client: &mut TestClient, path: &str) -> corlith_http::inertia::Page {
    page(client, path, "Site/Listing").await
}

/// Editors see everything; writers their own stories too (anonymous visitors, published
/// content and terms, as installed).
async fn roles(ctx: &AppContext) {
    for (role_name, permissions) in [
        (
            "editor",
            &[
                "admin.access",
                "content.view_published",
                "content.view_unpublished",
                "term.view_published",
            ][..],
        ),
        (
            "writer",
            &[
                "admin.access",
                "content.view_published",
                "content.story.edit_own",
                "term.view_published",
            ][..],
        ),
    ] {
        role(ctx, role_name, permissions).await;
    }
}

// -- results pass the item's own view decision ------------------------------------------

#[corlith_db::test]
async fn results_are_restricted_and_counted_in_the_query(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    let writer = user(ctx, "wendy", &["writer"]).await;
    user(ctx, "eddie", &["editor"]).await;
    for title in ["Alpha", "Bravo", "Charlie"] {
        story(ctx, title, true, json!({})).await;
    }
    story(ctx, "Draft one", false, json!({})).await;
    create(
        ctx,
        "content",
        "story",
        "Draft of Wendy",
        false,
        Some(writer.id),
        json!({}),
    )
    .await;
    define(ctx, news(json!({}))).await;

    let mut anonymous = visitor(&app).await;
    let first = listing_page(&mut anonymous, "/news").await;
    assert_props(
        &first,
        &[
            "listing",
            "parameter",
            "chosen",
            "results",
            "displays",
            "markup",
            "media",
            "urls",
            "layout",
        ],
    );
    assert_eq!(titles(&first), ["Alpha", "Bravo"]);
    // Only what the visitor may view is counted.
    assert_eq!(first.props["results"]["total"], json!(3));
    assert_eq!(first.props["results"]["pages"], json!(2));
    assert_eq!(first.props["results"]["more"], json!(true));
    let everything = serde_json::to_string(&first.props).expect("json");
    assert!(!everything.contains("Draft"), "{everything}");
    let second = listing_page(&mut anonymous, "/news?page=2").await;
    assert_eq!(titles(&second), ["Charlie"]);
    assert_eq!(second.props["results"]["more"], json!(false));
    // Past the last page is the last page (one cache entry, never an empty page).
    let beyond = listing_page(&mut anonymous, "/news?page=40").await;
    assert_eq!(titles(&beyond), ["Charlie"]);
    assert_eq!(beyond.props["results"]["page"], json!(2));
    // The page's layout is the listing's own.
    assert_eq!(first.props["layout"]["meta"]["title"], json!("News"));
    assert!(
        first.props["layout"]["canonical_url"]
            .as_str()
            .is_some_and(|url| url.ends_with("/news"))
    );

    let mut eddie = login(&app, "eddie").await;
    let all = listing_page(&mut eddie, "/news").await;
    assert_eq!(all.props["results"]["total"], json!(5));
    let mut wendy = login(&app, "wendy").await;
    let own = listing_page(&mut wendy, "/news").await;
    assert_eq!(own.props["results"]["total"], json!(4));
    let page_two = listing_page(&mut wendy, "/news?page=2").await;
    assert!(titles(&page_two).contains(&"Draft of Wendy".to_owned()));
    // After the editor's visit, the anonymous visitor still sees only what they may.
    let again = listing_page(&mut anonymous, "/news").await;
    assert_eq!(again.props["results"]["total"], json!(3));
}

/// Access hooks decide on single items; a listing must not show what they deny, and while
/// any is subscribed, no total (which the database would count without them) is given.
#[corlith_db::test]
async fn access_hooks_decide_every_row_and_withhold_the_total(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    for title in ["Alpha", "Bravo", "Embargoed", "Delta"] {
        story(ctx, title, true, json!({})).await;
    }
    ctx.hooks.register(
        "entity.content.story.access",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let embargoed = payload["entity"]["title"] == json!("Embargoed")
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !embargoed }))
        }),
    );
    define(ctx, news(json!({ "page_size": 2, "api": true }))).await;
    let mut anonymous = visitor(&app).await;
    let first = listing_page(&mut anonymous, "/news").await;
    assert_eq!(titles(&first), ["Alpha", "Bravo"]);
    assert_eq!(
        first.props["results"]["total"],
        Value::Null,
        "a total would count an item an access hook denies"
    );
    assert_eq!(first.props["results"]["pages"], Value::Null);
    assert_eq!(first.props["results"]["more"], json!(true));
    // While access hooks decide, a later page is reached through the continuation the page
    // before it gives (fifteenth review F1), not by number.
    let next = first.props["results"]["next"]
        .as_str()
        .expect("a continuation")
        .to_owned();
    let second = listing_page(&mut anonymous, &format!("/news?after={next}")).await;
    assert_eq!(
        titles(&second),
        ["Delta"],
        "the denied item is skipped, not shown"
    );
    assert_eq!(second.props["results"]["more"], json!(false));
    let everything = serde_json::to_string(&second.props).expect("json");
    assert!(!everything.contains("Embargoed"));
}

#[corlith_db::test]
async fn translations_are_never_more_visible_than_their_original(db: Db) {
    use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    let root_user = admin(ctx).await;
    let root = ctx
        .access
        .principal_for(Some(root_user.id))
        .await
        .expect("principal");
    let edit = |title: &str, published: bool| corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    };
    // A hidden original with a published translation, and a public original whose
    // translation is still a draft.
    let hidden = ctx
        .entity_access
        .create(&root, name("content"), name("story"), edit("Hidden", false))
        .await
        .expect("hidden");
    translation::add(ctx, &root, hidden.id, "fr", None, edit("Caché", true))
        .await
        .expect("translated");
    let public = ctx
        .entity_access
        .create(&root, name("content"), name("story"), edit("Public", true))
        .await
        .expect("public");
    translation::add(ctx, &root, public.id, "fr", None, edit("Brouillon", false))
        .await
        .expect("translated");
    let shown = ctx
        .entity_access
        .create(&root, name("content"), name("story"), edit("Shown", true))
        .await
        .expect("shown");
    translation::add(ctx, &root, shown.id, "fr", None, edit("Montré", true))
        .await
        .expect("translated");
    define(ctx, news(json!({ "page_size": 10 }))).await;
    let mut anonymous = visitor(&app).await;
    let french = listing_page(&mut anonymous, "/fr/news").await;
    // Ordered by the original's title (the query reads originals), each in the version the
    // visitor sees in French.
    assert_eq!(titles(&french), ["Public", "Montré"]);
    assert_eq!(french.props["results"]["total"], json!(2));
    let everything = serde_json::to_string(&french.props).expect("json");
    assert!(!everything.contains("Caché") && !everything.contains("Brouillon"));
    let english = listing_page(&mut anonymous, "/news").await;
    assert_eq!(titles(&english), ["Public", "Shown"]);
}

/// Fourteenth review E3, applied to listings: an item's address in a language names its alias
/// there only for a viewer who may view that translation. A listing's results, its feed and
/// its piece link each item in the page's language — never through the alias of a
/// translation the viewer may not see (its slug comes from a title under embargo). And a
/// per-language field hidden on the original (fourteenth review E1) is shown in no row.
#[corlith_db::test]
async fn item_addresses_never_name_a_hidden_translations_alias(db: Db) {
    use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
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
    let root_user = admin(ctx).await;
    let root = ctx
        .access
        .principal_for(Some(root_user.id))
        .await
        .expect("principal");
    let edit = |title: &str, published: bool, fields: Value| corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published,
        fields: fields.as_object().cloned().unwrap_or_default(),
    };
    let public = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Public", true, json!({})),
        )
        .await
        .expect("public");
    let fr = translation::add(
        ctx,
        &root,
        public.id,
        "fr",
        None,
        edit(
            "Fusion secrete",
            false,
            json!({ "summary": "resume secret" }),
        ),
    )
    .await
    .expect("translated");
    // Published once and unpublished again, it keeps its alias, hidden (a translation never
    // published has none since the fifteenth review's F20 fix).
    for published in [true, false] {
        let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
        translation::save(
            ctx,
            &root,
            fr.id,
            stored.revision_id,
            edit(
                "Fusion secrete",
                published,
                json!({ "summary": "resume secret" }),
            ),
            false,
        )
        .await
        .expect("saved");
    }
    assert_eq!(
        ctx.paths
            .alias_of_in("content", public.id, "fr")
            .await
            .expect("alias")
            .as_deref(),
        Some("/fusion-secrete"),
        "the draft translation has its own alias in its language"
    );
    define(
        ctx,
        news(json!({
            "page_size": 10,
            "page": { "path": "/news", "title": "News", "feed": "atom" },
        })),
    )
    .await;
    let placements: corlith_theme::Placements = serde_json::from_value(json!({ "placements": [
        { "id": "latest", "zone": "footer", "title": "Latest", "piece": { "kind": "listing", "listing": "news", "limit": 5 } },
    ]}))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), placements)
        .await
        .expect("placed");

    let mut anonymous = visitor(&app).await;
    for path in ["/fr/news", "/fr/news/feed", "/fr"] {
        let response = anonymous.get(path).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{path}: {}",
            response.text()
        );
        assert!(
            !response.text().contains("fusion-secrete"),
            "E3: {path} links an item through its unpublished translation's alias"
        );
    }
    let french = listing_page(&mut anonymous, "/fr/news").await;
    assert_eq!(titles(&french), ["Public"]);
    assert_eq!(
        french.props["urls"][public.id.hyphenated().to_string()],
        json!("/fr/public"),
        "the item is linked at its site-wide alias in French"
    );

    // Published, the translation is linked at its own alias for everyone.
    let stored = ctx.entities.get_raw(fr.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        fr.id,
        stored.revision_id,
        edit(
            "Fusion secrete",
            true,
            json!({ "summary": "resume secret" }),
        ),
        false,
    )
    .await
    .expect("published");
    redefine(
        ctx,
        news(json!({
            "page_size": 10,
            "page": { "path": "/news", "title": "News", "feed": "atom" },
            "show": { "style": "fields", "fields": ["summary"] },
        })),
    )
    .await;
    let french = listing_page(&mut anonymous, "/fr/news").await;
    assert_eq!(titles(&french), ["Fusion secrete"]);
    assert_eq!(
        french.props["urls"][public.id.hyphenated().to_string()],
        json!("/fr/fusion-secrete")
    );
    assert!(
        serde_json::to_string(&french.props)
            .expect("json")
            .contains("resume secret"),
        "the row shows the translation's summary while no field access hides it"
    );
    // A per-language field hidden on the original is hidden in its translation's row.
    let original = public.id;
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            // An unaware module keys on the item's id, which a translation does not carry.
            Ok(if payload["id"] == json!(original) {
                json!({ "hidden": ["summary"] })
            } else {
                json!({})
            })
        }),
    );
    let french = listing_page(&mut anonymous, "/fr/news").await;
    assert_eq!(titles(&french), ["Fusion secrete"]);
    let everything = serde_json::to_string(&french.props).expect("json");
    assert!(
        !everything.contains("resume secret"),
        "E1: a listing row shows a per-language field hidden on the original: {everything}"
    );
}

/// Field access (eleventh review B3, applied to listings): which items match a condition, in
/// which order and how many would reveal a hidden value.
#[corlith_db::test]
async fn fields_some_viewers_may_not_see_are_never_selected_sorted_or_counted(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    for (title, rating) in [("Low", 1), ("High", 9), ("Mid", 5)] {
        story(
            ctx,
            title,
            true,
            json!({ "rating": rating, "code": "SECRET" }),
        )
        .await;
    }
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": ["rating", "code"] })
            })
        }),
    );
    // Criteria on a hidden field: the listing does not run at all.
    define(
        ctx,
        news(json!({
            "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "rating", "op": "gte", "value": 5 }] },
        })),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    let page = listing_page(&mut anonymous, "/news").await;
    assert_eq!(
        titles(&page),
        Vec::<String>::new(),
        "the criteria selected on a hidden field"
    );
    assert_eq!(page.props["results"]["total"], json!(0));
    // Visitor filters and sorts on a hidden field are withdrawn; shown fields are cut.
    define(
        ctx,
        serde_json::from_value(json!({
            "name": "picks",
            "label": "Picks",
            "entity_type": "content",
            "subtypes": ["story"],
            "sort": [{ "by": "title" }],
            "api": true,
            "visitor_filters": [
                { "key": "min", "label": "At least", "on": "field", "field": "rating", "op": "gte" },
                { "key": "q", "label": "Search", "on": "title", "op": "contains" },
            ],
            "visitor_sorts": [
                { "key": "best", "label": "Best", "sort": [{ "by": "field", "field": "rating", "descending": true }] },
            ],
            "show": { "style": "fields", "fields": ["rating", "code"] },
            "page": { "path": "/picks", "title": "Picks" },
        }))
        .expect("listing"),
    )
    .await;
    let unfiltered = listing_page(&mut anonymous, "/picks").await;
    assert_eq!(titles(&unfiltered), ["High", "Low", "Mid"]);
    let filtered = listing_page(&mut anonymous, "/picks?min=9&sort=best").await;
    assert_eq!(
        titles(&filtered),
        ["High", "Low", "Mid"],
        "a visitor filtered or sorted on a hidden field"
    );
    assert_eq!(
        filtered.props["listing"]["visitor_filters"],
        json!([{ "key": "q", "label": "Search", "input": "text", "multiple": false, "choices": [] }])
    );
    assert_eq!(filtered.props["listing"]["visitor_sorts"], json!([]));
    let everything = serde_json::to_string(&filtered.props).expect("json");
    assert!(!everything.contains("SECRET"), "{everything}");
    // The title filter still works.
    let searched = listing_page(&mut anonymous, "/picks?q=hig").await;
    assert_eq!(titles(&searched), ["High"]);
    // The API refuses what was withdrawn.
    let api = anonymous.get("/api/v1/listings/picks/items?min=9").await;
    assert_eq!(api.status, StatusCode::BAD_REQUEST, "{}", api.text());
    let api = anonymous.get("/api/v1/listings/picks/items?q=hig").await;
    assert_eq!(api.status, StatusCode::OK, "{}", api.text());
    assert_eq!(api.json()["items"].as_array().map(Vec::len), Some(1));
    assert!(!api.text().contains("SECRET"));
}

/// Nothing a visitor sends changes the query beyond the declared filters and sorts.
#[corlith_db::test]
async fn visitor_input_cannot_change_the_query(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    story(ctx, "Alpha", true, json!({ "code": "a" })).await;
    story(ctx, "Bravo", true, json!({ "code": "b" })).await;
    define(
        ctx,
        news(json!({
            "page_size": 10,
            "api": true,
            "visitor_filters": [{ "key": "q", "label": "Search", "on": "title", "op": "contains" }],
        })),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    // Undeclared conditions and sorts are not read; a value is a value, never syntax.
    let page = listing_page(
        &mut anonymous,
        "/news?where.code.eq=a&sort=code&code=a&page=-3&q=%27)%20OR%201%3D1%20--",
    )
    .await;
    assert_eq!(titles(&page), Vec::<String>::new());
    assert_eq!(page.props["chosen"]["filters"]["q"], json!("') OR 1=1 --"));
    let page = listing_page(&mut anonymous, "/news?where.code.eq=a&utm_source=x").await;
    assert_eq!(titles(&page), ["Alpha", "Bravo"]);
    // The API is strict.
    for query in [
        "where.code.eq=a",
        "sort=code",
        "page=2",
        "limit=100",
        "q=a&q=b",
        "cursor=c1.forged",
        "param=x",
    ] {
        let response = anonymous
            .get(&format!("/api/v1/listings/news/items?{query}"))
            .await;
        assert_eq!(
            response.status.as_u16(),
            400,
            "{query}: {}",
            response.text()
        );
    }
    let long = "x".repeat(corlith_listing::MAX_VISITOR_VALUE_CHARS + 1);
    let response = anonymous
        .get(&format!("/api/v1/listings/news/items?q={long}"))
        .await;
    assert_eq!(response.status.as_u16(), 400);
    // Paging through the API with its cursor.
    redefine(
        ctx,
        news(json!({
            "page_size": 1,
            "api": true,
            "visitor_filters": [{ "key": "q", "label": "Search", "on": "title", "op": "contains" }],
        })),
    )
    .await;
    let first = anonymous.get("/api/v1/listings/news/items").await.json();
    assert_eq!(first["total"], json!(2));
    assert_eq!(first["items"][0]["title"], json!("Alpha"));
    let cursor = first["next_cursor"].as_str().expect("more").to_owned();
    let second = anonymous
        .get(&format!("/api/v1/listings/news/items?cursor={cursor}"))
        .await
        .json();
    assert_eq!(second["items"][0]["title"], json!("Bravo"));
    assert_eq!(second["next_cursor"], Value::Null);
    // A cursor belongs to its query.
    let other = anonymous
        .get(&format!("/api/v1/listings/news/items?q=a&cursor={cursor}"))
        .await;
    assert_eq!(other.status.as_u16(), 400);
}

// -- caching ---------------------------------------------------------------------------

#[corlith_db::test]
async fn pages_are_cached_per_choice_and_invalidated_by_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    story(ctx, "Alpha", true, json!({})).await;
    story(ctx, "Bravo", true, json!({})).await;
    story(ctx, "Draft", false, json!({})).await;
    define(
        ctx,
        news(json!({
            "page_size": 10,
            "visitor_filters": [{ "key": "q", "label": "Search", "on": "title", "op": "contains" }],
        })),
    )
    .await;
    // The invalidations the setup started on tasks of their own (the type's and the listing's
    // definitions) land first: one landing while the first page renders keeps that render out
    // of the cache (a render overlapping an invalidation is never stored), and the second read
    // was then not served from the cache — on SQLite 6 runs in 30, the waiting content records
    // and the decision epoch unchanged throughout.
    ctx.pages.settle().await;
    let mut anonymous = visitor(&app).await;
    let first = listing_page(&mut anonymous, "/news").await;
    assert_eq!(titles(&first), ["Alpha", "Bravo"]);
    let hits = ctx.pages.stats().hits;
    let again = listing_page(&mut anonymous, "/news").await;
    assert_eq!(titles(&again), ["Alpha", "Bravo"]);
    assert_eq!(ctx.pages.stats().hits, hits + 1, "served from the cache");
    // Another choice is another entry.
    let searched = listing_page(&mut anonymous, "/news?q=bra").await;
    assert_eq!(titles(&searched), ["Bravo"]);
    // A signed-in editor is never served the anonymous entry, nor the reverse.
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(
        titles(&listing_page(&mut eddie, "/news").await),
        ["Alpha", "Bravo", "Draft"]
    );
    assert_eq!(
        titles(&listing_page(&mut anonymous, "/news").await),
        ["Alpha", "Bravo"]
    );
    // A new item shows at once.
    story(ctx, "Charlie", true, json!({})).await;
    assert_eq!(
        titles(&listing_page(&mut anonymous, "/news").await),
        ["Alpha", "Bravo", "Charlie"]
    );
    // So does a changed listing.
    redefine(
        ctx,
        news(json!({
            "page_size": 10,
            "criteria": { "items": [{ "kind": "condition", "on": "title", "op": "contains", "value": "a" }] },
            "sort": [{ "by": "title", "descending": true }],
        })),
    )
    .await;
    assert_eq!(
        titles(&listing_page(&mut anonymous, "/news").await),
        ["Charlie", "Bravo", "Alpha"]
    );
    // Response headers come from the page's metadata: never public.
    let response = anonymous.get("/news").await;
    assert_eq!(response.status, StatusCode::OK);
    let control = response.header("cache-control").unwrap_or_default();
    assert!(!control.contains("public"), "{control}");
}

// -- defining listings -------------------------------------------------------------------

#[corlith_db::test]
async fn defining_listings_needs_the_restricted_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    admin(ctx).await;
    let eddie = user(ctx, "eddie", &["editor"]).await;
    let restricted = ctx
        .permissions
        .all()
        .into_iter()
        .find(|permission| permission.id == LISTINGS_ADMINISTER)
        .expect("declared");
    assert!(restricted.restricted);
    let mut client = login(&app, "eddie").await;
    for (method, path) in [
        (Method::GET, "/admin/listings"),
        (Method::GET, "/admin/listings/new"),
    ] {
        let response = client
            .send(
                corlith_http::testing::inertia(method, path, client.version())
                    .body(Body::empty())
                    .expect("request"),
            )
            .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    for (method, path) in [
        (Method::POST, "/admin/listings"),
        (Method::POST, "/admin/listings/preview"),
        (Method::PUT, "/admin/listings/news"),
        (Method::DELETE, "/admin/listings/news"),
    ] {
        let response = send(
            &mut client,
            method,
            path,
            serde_json::to_value(news(json!({}))).expect("json"),
            "/admin",
        )
        .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    // The gate itself refuses, whatever route reaches it.
    let error = listings::save(
        &ctx.clone(),
        &Actor::unattended(eddie.id),
        news(json!({})),
        true,
    )
    .await
    .expect_err("refused");
    assert!(
        matches!(error, corlith_core::Error::AccessDenied(_)),
        "{error}"
    );
    assert!(listings::stored(ctx).await.expect("stored").is_empty());

    // An administrator defines, changes and deletes one through the admin pages.
    let mut root = login(&app, "root").await;
    let index = page(&mut root, "/admin/listings", "Admin/Listings/Index").await;
    assert_props(&index, &["listings", "max_listings"]);
    let form = page(&mut root, "/admin/listings/new", "Admin/Listings/Form").await;
    assert_props(&form, &["listing", "options"]);
    let story_type = &form.props["options"]["entity_types"][0]["subtypes"]
        .as_array()
        .expect("subtypes")
        .iter()
        .find(|subtype| subtype["name"] == json!("story"))
        .cloned()
        .expect("story");
    let rating = story_type["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == json!("rating"))
        .expect("rating");
    assert_eq!(rating["kind"], json!("integer"));
    assert_eq!(rating["sortable"], json!(true));
    let body = serde_json::to_value(news(json!({}))).expect("json");
    let response = send(
        &mut root,
        Method::POST,
        "/admin/listings",
        body.clone(),
        "/admin/listings/new",
    )
    .await;
    assert_redirect(&response, 302, "/admin/listings/news");
    let edit = page(&mut root, "/admin/listings/news", "Admin/Listings/Form").await;
    assert_eq!(edit.props["listing"]["name"], json!("news"));
    // A taken name, an invalid definition: the form's errors.
    let response = send(
        &mut root,
        Method::POST,
        "/admin/listings",
        body.clone(),
        "/admin/listings/new",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/listings/new").await;
    assert!(errors.get("name").is_some(), "{errors}");
    let mut bad = body.clone();
    bad["criteria"] = json!({ "items": [{ "kind": "condition", "on": "field", "field": "code", "op": "gt", "value": "x" }] });
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/listings/news",
        bad,
        "/admin/listings/news",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/listings/news").await;
    assert!(errors.get("criteria.items.0.value").is_some(), "{errors}");
    // The name cannot change.
    let mut renamed = body.clone();
    renamed["name"] = json!("other");
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/listings/news",
        renamed,
        "/admin/listings/news",
    )
    .await;
    let errors = errors_after(&mut root, &response, "/admin/listings/news").await;
    assert!(errors.get("name").is_some(), "{errors}");
    // Audited.
    let audit = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some(listings::LISTING_UPDATE.name().to_owned()),
            limit: 10,
            ..corlith_kernel::governance::AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(audit.total, 1, "the change is audited");
    let response = send(
        &mut root,
        Method::DELETE,
        "/admin/listings/news",
        json!({}),
        "/admin/listings",
    )
    .await;
    assert_redirect(&response, 303, "/admin/listings");
    assert!(listings::stored(ctx).await.expect("stored").is_empty());
}

async fn preview(client: &mut TestClient, body: Value) -> TestResponse {
    client
        .send(corlith_http::testing::json_request(
            Method::POST,
            "/admin/listings/preview",
            &body,
        ))
        .await
}

#[corlith_db::test]
async fn the_preview_shows_what_the_editing_account_sees(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    role(
        ctx,
        "builder",
        &[
            "admin.access",
            LISTINGS_ADMINISTER,
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "bea", &["builder"]).await;
    story(ctx, "Alpha", true, json!({})).await;
    story(ctx, "Draft", false, json!({})).await;
    let mut bea = login(&app, "bea").await;

    let answer = preview(
        &mut bea,
        serde_json::to_value(news(json!({}))).expect("json"),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let answer = answer.json();
    assert_eq!(answer["results"]["total"], json!(1));
    assert_eq!(answer["results"]["items"][0]["title"], json!("Alpha"));
    assert!(!answer.to_string().contains("Draft"));
    // Problems instead of results for an invalid definition.
    let mut bad = serde_json::to_value(news(json!({}))).expect("json");
    bad["page_size"] = json!(0);
    let answer = preview(&mut bea, bad).await.json();
    assert!(answer["problems"]["page_size"].is_string(), "{answer}");
    assert_eq!(answer["results"], Value::Null);
}

// -- the page address, the parameter and the feed ----------------------------------------

#[corlith_db::test]
async fn paths_are_checked_and_resolved(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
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
    let aliased = story(ctx, "About", true, json!({})).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", aliased.id)
            .await
            .expect("read")
            .as_deref(),
        Some("/about")
    );
    for (path, problem) in [
        ("/about", "is the address of an item"),
        ("/admin/news", "starts with"),
        ("/listing/news", "starts with"),
        ("/News", "write it as"),
    ] {
        let error = listings::save(
            ctx,
            &Actor::testing_operator(),
            news(json!({ "page": { "path": path, "title": "News" } })),
            true,
        )
        .await
        .expect_err("refused");
        let corlith_core::Error::Validation(errors) = error else {
            panic!("a validation error for {path}");
        };
        assert!(
            errors
                .get("page.path")
                .iter()
                .any(|message| message.contains(problem)),
            "{path}: {errors:?}"
        );
    }
    define(ctx, news(json!({}))).await;
    let other: Listing = serde_json::from_value(json!({
        "name": "other", "label": "Other", "entity_type": "content", "subtypes": ["story"],
        "page": { "path": "/news", "title": "Other" },
    }))
    .expect("listing");
    assert!(
        listings::save(ctx, &Actor::testing_operator(), other, true)
            .await
            .is_err()
    );
    let mut anonymous = visitor(&app).await;
    // The internal address and other spellings answer with the page's own address.
    let internal = anonymous.get("/listing/news").await;
    assert_redirect(&internal, 301, "/news");
    let upper = anonymous.get("/NEWS").await;
    assert_redirect(&upper, 301, "/news");
    assert_eq!(anonymous.get("/news").await.status, StatusCode::OK);
    // Nothing else below the path is a page (no parameter, no feed).
    assert_eq!(
        anonymous.get("/news/more").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        anonymous.get("/news/feed").await.status,
        StatusCode::NOT_FOUND
    );
    // A listing without a page has none.
    define(
        ctx,
        serde_json::from_value(json!({
            "name": "quiet", "label": "Quiet", "entity_type": "content", "subtypes": ["story"],
        }))
        .expect("listing"),
    )
    .await;
    assert_eq!(
        anonymous.get("/listing/quiet").await.status,
        StatusCode::NOT_FOUND
    );
}

#[corlith_db::test]
async fn address_parameters_name_only_terms_the_visitor_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    let rust = create(ctx, "term", "topics", "Rust", true, None, json!({})).await;
    let secret = create(
        ctx,
        "term",
        "topics",
        "Secret topic",
        false,
        None,
        json!({}),
    )
    .await;
    story(
        ctx,
        "Fast code",
        true,
        json!({ "topic": [rust.id.to_string()] }),
    )
    .await;
    story(
        ctx,
        "Hidden plans",
        true,
        json!({ "topic": [secret.id.to_string()] }),
    )
    .await;
    story(ctx, "Other", true, json!({})).await;
    define(
        ctx,
        news(json!({
            "page": { "path": "/topics", "title": "Topics" },
            "parameter": { "kind": "term", "field": "topic", "required": true },
        })),
    )
    .await;
    let mut anonymous = visitor(&app).await;
    let page = listing_page(&mut anonymous, &format!("/topics/{}", rust.id)).await;
    assert_eq!(titles(&page), ["Fast code"]);
    assert_eq!(page.props["parameter"]["title"], json!("Rust"));
    assert_eq!(page.props["layout"]["meta"]["title"], json!("Topics: Rust"));
    // A term the visitor may not view is not found, like its own page.
    for path in [
        format!("/topics/{}", secret.id),
        format!("/topics/{}", Uuid::now_v7()),
        "/topics/not-an-id".to_owned(),
        "/topics".to_owned(),
    ] {
        let response = anonymous.get(&path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        assert!(!response.text().contains("Hidden plans"));
    }
    // An author parameter selects their items.
    let owner = user(ctx, "olga", &[]).await;
    create(
        ctx,
        "content",
        "story",
        "By Olga",
        true,
        Some(owner.id),
        json!({}),
    )
    .await;
    define(
        ctx,
        serde_json::from_value(json!({
            "name": "authors", "label": "Authors", "entity_type": "content", "subtypes": ["story"],
            "page": { "path": "/by", "title": "By" },
            "parameter": { "kind": "author" },
        }))
        .expect("listing"),
    )
    .await;
    let by = listing_page(&mut anonymous, &format!("/by/{}", owner.id)).await;
    assert_eq!(titles(&by), ["By Olga"]);
    let nobody = listing_page(&mut anonymous, &format!("/by/{}", Uuid::now_v7())).await;
    assert_eq!(titles(&nobody), Vec::<String>::new());
}

/// Feeds are built for a visitor who is not signed in, whoever asks.
#[corlith_db::test]
async fn feeds_carry_only_what_anonymous_visitors_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    story(ctx, "Alpha & <Omega>", true, json!({ "code": "SECRET" })).await;
    story(ctx, "Draft", false, json!({})).await;
    define(
        ctx,
        news(json!({ "page": { "path": "/news", "title": "News", "feed": "atom" } })),
    )
    .await;
    let mut eddie = login(&app, "eddie").await;
    for client in [&mut eddie, &mut visitor(&app).await] {
        let feed = client.get("/news/feed").await;
        assert_eq!(feed.status, StatusCode::OK, "{}", feed.text());
        assert_eq!(
            feed.header("content-type"),
            Some("application/atom+xml; charset=utf-8")
        );
        let text = feed.text();
        assert!(text.contains("Alpha &amp; &lt;Omega&gt;"), "{text}");
        assert!(
            !text.contains("Draft"),
            "a feed showed an unpublished item: {text}"
        );
        assert!(
            !text.contains("SECRET"),
            "a feed carried a field value: {text}"
        );
    }
    redefine(
        ctx,
        news(json!({ "page": { "path": "/news", "title": "News", "feed": "rss" } })),
    )
    .await;
    let rss = visitor(&app).await.get("/news/feed").await;
    assert_eq!(
        rss.header("content-type"),
        Some("application/rss+xml; charset=utf-8")
    );
    assert!(rss.text().contains("<rss version=\"2.0\""));
}

// -- the piece ---------------------------------------------------------------------------

#[corlith_db::test]
async fn listing_pieces_show_each_viewer_what_they_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    story(ctx, "Alpha", true, json!({})).await;
    story(ctx, "Draft", false, json!({})).await;
    define(ctx, news(json!({ "page_size": 10 }))).await;
    let placements: corlith_theme::Placements = serde_json::from_value(json!({ "placements": [
        { "id": "latest", "zone": "footer", "title": "Latest", "piece": { "kind": "listing", "listing": "news", "limit": 5 } },
    ]}))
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
    };
    let mut anonymous = visitor(&app).await;
    let home = page(&mut anonymous, "/", "Site/Home").await;
    let shown = piece(&home).expect("the piece");
    let titles: Vec<&str> = shown["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect();
    assert_eq!(titles, ["Alpha"]);
    assert_eq!(shown["listing"]["path"], json!("/news"));
    let mut eddie = login(&app, "eddie").await;
    let theirs = piece(&page(&mut eddie, "/", "Site/Home").await).expect("the piece");
    assert_eq!(theirs["items"].as_array().map(Vec::len), Some(2));
    // Back to the anonymous visitor: the editor's view never reaches them.
    let again = piece(&page(&mut anonymous, "/", "Site/Home").await).expect("the piece");
    assert_eq!(again["items"].as_array().map(Vec::len), Some(1));
    // A placement must name a listing; a deleted listing's piece is left out.
    let unknown: corlith_theme::Placements = serde_json::from_value(json!({ "placements": [
        { "id": "x", "zone": "footer", "piece": { "kind": "listing", "listing": "nope" } },
    ]}))
    .expect("placements");
    assert!(
        corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), unknown)
            .await
            .is_err()
    );
    listings::delete(ctx, &Actor::testing_operator(), "news")
        .await
        .expect("deleted");
    assert!(piece(&page(&mut anonymous, "/", "Site/Home").await).is_none());
}

// -- the web API -------------------------------------------------------------------------

async fn bearer(app: &App, path: &str, token: &str) -> TestResponse {
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

#[corlith_db::test]
async fn the_web_api_reads_only_listings_that_offer_it(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    role(ctx, "tokens", &["api.tokens.own"]).await;
    let eddie = user(ctx, "eddie", &["editor", "tokens"]).await;
    story(ctx, "Alpha", true, json!({})).await;
    story(ctx, "Draft", false, json!({})).await;
    define(ctx, news(json!({ "page_size": 10 }))).await;
    let mut anonymous = visitor(&app).await;
    let closed = anonymous.get("/api/v1/listings/news/items").await;
    assert_eq!(closed.status, StatusCode::NOT_FOUND);
    assert_eq!(
        anonymous.get("/api/v1/listings/nope/items").await.status,
        StatusCode::NOT_FOUND
    );
    redefine(ctx, news(json!({ "page_size": 10, "api": true }))).await;
    let open = anonymous.get("/api/v1/listings/news/items").await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.text());
    let body = open.json();
    assert_eq!(body["listing"], json!("news"));
    assert_eq!(body["total"], json!(1));
    assert!(!body.to_string().contains("Draft"));
    let token = corlith_kernel::governance::api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::governance::api_tokens::NewToken {
            owner: eddie.id,
            name: "test".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let theirs = bearer(&app, "/api/v1/listings/news/items", &token)
        .await
        .json();
    assert_eq!(theirs["total"], json!(2));
    // A token scoped without the unpublished permission reads what its scope allows.
    let narrow = corlith_kernel::governance::api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        corlith_kernel::governance::api_tokens::NewToken {
            owner: eddie.id,
            name: "narrow".to_owned(),
            scopes: Some(vec!["content.view_published".to_owned()]),
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned();
    let scoped = bearer(&app, "/api/v1/listings/news/items", &narrow)
        .await
        .json();
    assert_eq!(scoped["total"], json!(1));
}

// -- configuration import --------------------------------------------------------------

#[corlith_db::test]
async fn imports_check_listings_against_subtypes_and_paths(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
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
    let aliased = story(ctx, "About", true, json!({})).await;
    assert_eq!(
        ctx.paths
            .alias_of("content", aliased.id)
            .await
            .expect("read")
            .as_deref(),
        Some("/about")
    );
    let import = |listing: Value| async move {
        let dir = tempfile::tempdir().expect("dir");
        corlith_kernel::config_transfer::export_to_dir(ctx, &Actor::testing_operator(), dir.path())
            .await
            .expect("exports");
        let name = listing["name"].as_str().expect("name").to_owned();
        std::fs::write(
            dir.path().join(format!("listing.{name}.yml")),
            // JSON is YAML.
            listing.to_string(),
        )
        .expect("written");
        let documents =
            corlith_kernel::config_transfer::Documents::from_dir(dir.path()).expect("documents");
        corlith_kernel::governance::import_config(ctx, &Actor::testing_operator(), documents, false)
            .await
    };
    let good = serde_json::to_value(news(json!({}))).expect("json");
    for (bad, why) in [
        (
            merged(good.clone(), json!({ "subtypes": ["nope"] })),
            "not a content type",
        ),
        (
            merged(
                good.clone(),
                json!({ "page": { "path": "/about", "title": "About" } }),
            ),
            "address of an item",
        ),
        (
            merged(
                good.clone(),
                json!({ "show": { "style": "presentation", "presentation": "teaser" } }),
            ),
            "no presentation",
        ),
        (
            merged(good.clone(), json!({ "page_size": 500 })),
            "page_size",
        ),
        (
            merged(good.clone(), json!({ "sql": "1=1" })),
            "not a listing",
        ),
    ] {
        let error = import(bad.clone()).await.expect_err("refused");
        assert!(
            error.to_string().contains(why) || format!("{error:?}").contains(why),
            "{why}: {error:?}"
        );
    }
    import(good).await.expect("imported");
    assert_eq!(
        listings::get(ctx, "news").await.expect("listing").label,
        "News"
    );
    let mut anonymous = visitor(&app).await;
    assert_eq!(
        titles(&listing_page(&mut anonymous, "/news").await),
        ["About"]
    );
}

/// A listing names a term by its key as by its id. Exploit: a key whose term the visitor may not
/// view is answered as one that no term has — nothing for "is", "is one of" and "is not" alike, on
/// the page and in its count —, and the page follows the term as it is published.
#[corlith_db::test]
async fn a_term_named_by_its_key_is_found_only_for_who_may_view_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    stories(ctx).await;
    let mut made = Vec::new();
    for (key, live) in [("rust", true), ("secret", false)] {
        let term = create(ctx, "term", "topics", key, live, None, json!({})).await;
        corlith_kernel::tools::run(
            ctx,
            &corlith_kernel::tools::Invoker::operator(
                &corlith_kernel::tools::OperatorKey::testing(),
            ),
            "term.rekey",
            json!({ "type": "topics", "id": term.id, "key": key }),
            corlith_kernel::tools::Flags {
                confirmed: true,
                dry_run: false,
            },
        )
        .await
        .expect("keyed");
        story(
            ctx,
            &format!("About {key}"),
            true,
            json!({ "topic": [term.id] }),
        )
        .await;
        made.push(term);
    }
    let about = |op: &str, value: Value| {
        news(json!({ "criteria": { "items": [
            { "kind": "condition", "on": "field", "field": "topic", "op": op, "value": value }
        ] } }))
    };
    let is = |key: &str| about("eq", json!(format!("key:topics/{key}")));
    define(ctx, is("rust")).await;
    let mut anyone = visitor(&app).await;
    assert_eq!(
        titles(&listing_page(&mut anyone, "/news").await),
        ["About rust"]
    );
    let either = json!(["key:topics/rust", "key:topics/secret"]);
    redefine(ctx, about("in", either)).await;
    assert_eq!(
        titles(&listing_page(&mut anyone, "/news").await),
        ["About rust"],
        "only the term they may view counts"
    );
    for (op, list) in [("eq", false), ("ne", false), ("in", true)] {
        let mut answers = Vec::new();
        for key in ["secret", "absent"] {
            let value = json!(format!("key:topics/{key}"));
            let value = if list { json!([value]) } else { value };
            redefine(ctx, about(op, value)).await;
            let shown = listing_page(&mut anyone, "/news").await;
            answers.push(shown.props["results"].to_string());
            assert_eq!(titles(&shown), Vec::<String>::new(), "{op} {key}");
        }
        assert_eq!(answers[0], answers[1], "{op}");
    }
    // Who may view it finds it; and so does everybody once it is published.
    redefine(ctx, is("secret")).await;
    let mut root = login(&app, "root").await;
    assert_eq!(
        titles(&listing_page(&mut root, "/news").await),
        ["About secret"]
    );
    assert!(titles(&listing_page(&mut anyone, "/news").await).is_empty());
    let secret = &made[1];
    ctx.entity_access
        .update(
            corlith_kernel::tools::Invoker::operator(
                &corlith_kernel::tools::OperatorKey::testing(),
            )
            .principal(),
            secret.id,
            ctx.entities
                .get_raw(secret.id)
                .await
                .expect("stored")
                .revision_id,
            corlith_kernel::EntityEdit {
                title: "secret".to_owned(),
                published: true,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("published");
    assert_eq!(
        titles(&listing_page(&mut anyone, "/news").await),
        ["About secret"]
    );
    // Only a term is named so.
    let wrong = news(json!({ "criteria": { "items": [
        { "kind": "condition", "on": "field", "field": "code", "op": "eq", "value": "key:topics/rust" }
    ] } }));
    redefine(ctx, wrong).await;
    assert!(titles(&listing_page(&mut anyone, "/news").await).is_empty());
}
