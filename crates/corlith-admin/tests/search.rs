//! Site search through HTTP, on every backend: the public search page, the web API, the admin
//! content list and the search settings — and the security invariants each keeps (exploit
//! tests). Every result passes the item's own view decision (the database restriction, the
//! access hooks, published state, translations never more visible than their original); a
//! field a viewer may be refused can neither add, move nor quote a result; an index entry of
//! an older revision matches nothing; input cannot reach any database's query syntax;
//! searches are limited per client; anonymous pages are cached per query and language and
//! never shared with signed-in visitors; choosing what is searched needs the restricted
//! `search.administer`.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::AppContext;
use corlith_kernel::governance::{Actor, AuditQuery};
use corlith_kernel::search::{self, SEARCH_ADMINISTER};
use corlith_search::SearchSettings;
use serde_json::{Value, json};

/// The `story` content type (a body, a code only some may see, a per-language summary),
/// searched by all three.
async fn stories(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("story"), "Story")
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("long_text"),
                ))
                .with_field(FieldDefinition::new(name("code"), "Code", name("text")))
                .with_field(
                    FieldDefinition::new(name("summary"), "Summary", name("text"))
                        .per_language(true),
                ),
        )
        .await
        .expect("subtype");
    let settings: SearchSettings = serde_json::from_value(json!({
        "fields": { "content.story": ["body", "code", "summary"] },
    }))
    .expect("settings");
    search::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
    index(ctx).await;
}

/// Run the queued index updates (and every other due job).
async fn index(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs ran");
}

async fn story(ctx: &AppContext, title: &str, published: bool, fields: Value) -> Entity {
    let mut data = EntityData::new(title).published(published);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("story"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("created")
}

async fn roles(ctx: &AppContext) {
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
        ],
    )
    .await;
    role(ctx, "clerk", &["admin.access", "content.view_published"]).await;
}

async fn search_page(client: &mut TestClient, path: &str) -> corlith_http::inertia::Page {
    page(client, path, "Site/Search").await
}

/// The titles a search page shows, each as plain text.
fn titles(page: &corlith_http::inertia::Page) -> Vec<String> {
    page.props["found"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            item["title"]
                .as_array()
                .expect("segments")
                .iter()
                .map(|segment| segment["text"].as_str().expect("text"))
                .collect()
        })
        .collect()
}

fn total(page: &corlith_http::inertia::Page) -> u64 {
    page.props["found"]["total"].as_u64().expect("total")
}

// -- every result passes the item's own view decision -----------------------------------

#[corlith_db::test]
async fn results_pass_the_items_own_view_decision(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    story(
        ctx,
        "Garden tools",
        true,
        json!({ "body": "Rakes and spades." }),
    )
    .await;
    story(
        ctx,
        "Garden secrets",
        false,
        json!({ "body": "Orchids grow in the dark." }),
    )
    .await;
    story(
        ctx,
        "Embargoed garden",
        true,
        json!({ "body": "Orchids too." }),
    )
    .await;
    index(ctx).await;
    // An access hook denies one published item to everyone but administrators.
    ctx.hooks.register(
        "entity.content.story.access",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let embargoed = payload["entity"]["title"] == json!("Embargoed garden")
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !embargoed }))
        }),
    );
    let mut anonymous = visitor(&app).await;
    let found = search_page(&mut anonymous, "/search?q=garden").await;
    assert_props(&found, &["layout", "search", "found"]);
    assert_eq!(titles(&found), ["Garden tools"]);
    assert_eq!(
        total(&found),
        1,
        "only what the visitor may view is counted"
    );
    let everything = serde_json::to_string(&found.props).expect("json");
    assert!(!everything.contains("secrets"), "{everything}");
    assert!(!everything.contains("Embargoed"), "{everything}");
    let orchids = search_page(&mut anonymous, "/search?q=orchids").await;
    assert_eq!(
        total(&orchids),
        0,
        "an unpublished or denied item was found"
    );
    assert!(titles(&orchids).is_empty());
    // An editor may view drafts (the access hook still denies the embargoed one).
    let mut eddie = login(&app, "eddie").await;
    let drafts = search_page(&mut eddie, "/search?q=orchids").await;
    assert_eq!(titles(&drafts), ["Garden secrets"]);
    // After the editor's visit, the anonymous visitor still sees only what they may.
    let again = search_page(&mut anonymous, "/search?q=orchids").await;
    assert_eq!(total(&again), 0);
    // The results link to the item's address.
    let href = found.props["found"]["items"][0]["href"]
        .as_str()
        .expect("href");
    assert!(href.starts_with("/content/"), "{href}");
}

/// A field a viewer may be refused (field access handlers) neither adds a result, nor moves
/// one, nor is quoted in a snippet; and once such handlers exist, a rebuild stores no text of
/// that content type's fields at all.
#[corlith_db::test]
async fn hidden_fields_never_add_move_or_quote_a_result(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let older = story(
        ctx,
        "Garden plan",
        true,
        json!({ "code": "zebra garden garden garden", "body": "Beds and paths." }),
    )
    .await;
    story(ctx, "Garden diary", true, json!({ "body": "Notes." })).await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    // While every field is visible, the code is searched and counts.
    let open = search_page(&mut anonymous, "/search?q=zebra").await;
    assert_eq!(titles(&open), ["Garden plan"]);
    let ranked = search_page(&mut anonymous, "/search?q=garden").await;
    assert_eq!(titles(&ranked), ["Garden plan", "Garden diary"]);
    // Now the code is hidden from everyone but administrators.
    ctx.hooks.register(
        "entity.content.story.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(if payload["principal_class"] == json!("administrator") {
                json!({})
            } else {
                json!({ "hidden": ["code"] })
            })
        }),
    );
    let hidden = search_page(&mut anonymous, "/search?q=zebra").await;
    assert_eq!(
        total(&hidden),
        0,
        "a hidden field's text found an item: {:?}",
        titles(&hidden)
    );
    let reordered = search_page(&mut anonymous, "/search?q=garden").await;
    assert_eq!(
        titles(&reordered),
        ["Garden diary", "Garden plan"],
        "a hidden field's text moved a result (equal titles rank by last change)"
    );
    let everything = serde_json::to_string(&reordered.props).expect("json");
    assert!(!everything.contains("zebra"), "{everything}");
    // A rebuild under the handler stores the title only.
    search::rebuild(ctx, None).await.expect("rebuilt");
    let stored = corlith_search::index::documents(&ctx.db, &[older.id])
        .await
        .expect("documents");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].body, "", "a hidden field's text was stored");
    assert!(!stored[0].body_terms.contains("zebra"));
    let after = search_page(&mut anonymous, "/search?q=zebra").await;
    assert_eq!(total(&after), 0);
}

#[corlith_db::test]
async fn translations_are_never_more_visible_than_their_original(db: Db) {
    use corlith_kernel::language::{self, Direction, Language, LanguageSettings, translation};
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: Some("fr".into()),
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
    // A hidden original with a published translation; a public original whose translation is
    // a draft; a public original with a published translation.
    let hidden = ctx
        .entity_access
        .create(&root, name("content"), name("story"), edit("Hidden", false))
        .await
        .expect("hidden");
    translation::add(
        ctx,
        &root,
        hidden.id,
        "fr",
        None,
        edit("Jardin caché", true),
    )
    .await
    .expect("translated");
    let draft = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Public garden", true),
        )
        .await
        .expect("public");
    translation::add(
        ctx,
        &root,
        draft.id,
        "fr",
        None,
        edit("Brouillon jardin", false),
    )
    .await
    .expect("translated");
    let shown = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Shown garden", true),
        )
        .await
        .expect("shown");
    translation::add(
        ctx,
        &root,
        shown.id,
        "fr",
        None,
        edit("Jardin montré", true),
    )
    .await
    .expect("translated");
    // A published original an access hook denies (decided on single items only, never in the
    // database): its published translation must not be found either.
    let barred = ctx
        .entity_access
        .create(
            &root,
            name("content"),
            name("story"),
            edit("Barred garden", true),
        )
        .await
        .expect("barred");
    translation::add(
        ctx,
        &root,
        barred.id,
        "fr",
        None,
        edit("Jardin barré", true),
    )
    .await
    .expect("translated");
    let barred_id = barred.id;
    ctx.hooks.register(
        "entity.content.story.access",
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            let denied = payload["entity"]["id"] == json!(barred_id)
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !denied }))
        }),
    );
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    let french = search_page(&mut anonymous, "/fr/search?q=jardin").await;
    assert_eq!(
        titles(&french),
        ["Jardin montré"],
        "a translation was more visible than its original, or a draft was found"
    );
    let everything = serde_json::to_string(&french.props).expect("json");
    assert!(!everything.contains("caché"), "{everything}");
    assert!(!everything.contains("Brouillon"), "{everything}");
    assert!(
        !everything.contains("barré"),
        "D1: a translation of an original an access hook denies was found: {everything}"
    );
    assert!(
        french.props["found"]["items"][0]["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("/fr/")),
        "the result links to the item in the page's language"
    );
    let english = search_page(&mut anonymous, "/search?q=garden").await;
    let mut english_titles = titles(&english);
    english_titles.sort();
    assert_eq!(english_titles, ["Public garden", "Shown garden"]);
}

/// An index entry of an older revision matches nothing: text removed from an item is never
/// found, even before its index update ran.
#[corlith_db::test]
async fn text_removed_from_an_item_is_never_found(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let memo = story(
        ctx,
        "Garden memo",
        true,
        json!({ "body": "The password is hunter2." }),
    )
    .await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    assert_eq!(
        total(&search_page(&mut anonymous, "/search?q=hunter2").await),
        1
    );
    let mut data = EntityData::new("Garden memo").published(true);
    data.fields = json!({ "body": "Nothing to see." })
        .as_object()
        .cloned()
        .unwrap_or_default();
    ctx.entities
        .update(memo.id, memo.revision_id, data, RevisionMeta::default())
        .await
        .expect("updated");
    // The index update has not run yet.
    let stale = search_page(&mut anonymous, "/search?q=hunter2").await;
    assert_eq!(total(&stale), 0, "text of an older revision was found");
    assert!(
        !serde_json::to_string(&stale.props["found"]["items"])
            .expect("json")
            .contains("hunter2")
    );
    // The current text is found once the update ran.
    index(ctx).await;
    let fresh = search_page(&mut anonymous, "/search?q=nothing").await;
    assert_eq!(titles(&fresh), ["Garden memo"]);
}

/// What a visitor types is cut into plain words: no operator of any database's query language
/// reaches it, every word must match, and long input is bounded.
#[corlith_db::test]
async fn input_cannot_reach_any_query_syntax(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    story(ctx, "Garden tools", true, json!({ "body": "Rakes." })).await;
    story(ctx, "Orchid care", true, json!({ "body": "Water weekly." })).await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    for hostile in [
        "garden%20%7C%20orchid",
        "garden%20OR%20orchid",
        "garden%7Corchid",
        "garden%3A*%20%7C%20orchid%3A*",
        "%22garden%22*%20OR%20%22orchid%22*",
        "-orchid%20garden%20-tools",
        "garden%20%26%20!orchid",
        "x%27);%20DROP%20TABLE%20search_documents;%20--",
        "NEAR(garden%20orchid)",
        "%2Bgarden%20%2Borchid",
    ] {
        let response = anonymous.inertia_get(&format!("/search?q={hostile}")).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{hostile}: {}",
            response.text()
        );
        let page = corlith_http::testing::assert_inertia_component(&response, "Site/Search");
        let found = titles(&page);
        assert!(
            found.len() < 2,
            "{hostile}: an operator widened the search to {found:?}"
        );
    }
    // Every word must match.
    let both = search_page(&mut anonymous, "/search?q=garden%20orchid").await;
    assert_eq!(total(&both), 0);
    // Long input is read up to its bound, and echoed as typed up to that bound.
    let long = format!("garden{}", "%20x".repeat(5000));
    let bounded = search_page(&mut anonymous, &format!("/search?q={long}")).await;
    assert_eq!(titles(&bounded), ["Garden tools"]);
    let echoed = bounded.props["search"]["query"].as_str().expect("query");
    assert_eq!(
        echoed.chars().count(),
        corlith_search::text::MAX_QUERY_CHARS
    );
    // Markup typed by a visitor is echoed as text (never markup), and found nothing.
    let markup = search_page(&mut anonymous, "/search?q=%3Cscript%3Egarden").await;
    assert_eq!(markup.props["search"]["query"], json!("<script>garden"));
}

/// The budgets are token buckets that regain searches as the kernel's clock moves: it stands
/// still here, so a slow run regains none while it searches.
#[corlith_db::test]
async fn searches_are_limited_per_client_and_account(db: Db) {
    let clock = corlith_cache::ManualClock::new(chrono::Utc::now());
    let app = app_with(db, {
        let clock = clock.clone();
        move |builder| builder.clock(clock)
    })
    .await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "carla", &["clerk"]).await;
    story(ctx, "Garden tools", true, json!({})).await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    for _ in 0..search::SEARCHES_PER_MINUTE {
        let page = search_page(&mut anonymous, "/search?q=garden").await;
        assert_eq!(page.props["search"]["throttled"], Value::Null);
    }
    let response = anonymous.inertia_get("/search?q=garden").await;
    assert_eq!(response.status, StatusCode::TOO_MANY_REQUESTS);
    let page = corlith_http::testing::assert_inertia_component(&response, "Site/Search");
    assert!(
        page.props["search"]["throttled"]
            .as_u64()
            .is_some_and(|s| s >= 1)
    );
    assert_eq!(total(&page), 0, "a throttled search ran");
    // An empty search costs nothing.
    let empty = search_page(&mut anonymous, "/search").await;
    assert_eq!(empty.props["search"]["throttled"], Value::Null);
    // A signed-in account has its own budget.
    let mut carla = login(&app, "carla").await;
    let own = search_page(&mut carla, "/search?q=garden").await;
    assert_eq!(titles(&own), ["Garden tools"]);
    // The client's budget comes back as the clock moves: one search every two seconds.
    clock.advance(std::time::Duration::from_secs(2));
    let again = search_page(&mut anonymous, "/search?q=garden").await;
    assert_eq!(again.props["search"]["throttled"], Value::Null);
    let response = anonymous.inertia_get("/search?q=garden").await;
    assert_eq!(response.status, StatusCode::TOO_MANY_REQUESTS);
}

#[corlith_db::test]
async fn anonymous_results_follow_changes_and_vary_by_language(db: Db) {
    use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let mut settings = LanguageSettings::default();
    settings.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: Some("fr".into()),
        domain: None,
    });
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    let first = story(ctx, "Garden one", true, json!({})).await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    assert_eq!(
        titles(&search_page(&mut anonymous, "/search?q=garden").await),
        ["Garden one"]
    );
    // The same terms in French: another page (nothing is written in French).
    assert_eq!(
        total(&search_page(&mut anonymous, "/fr/search?q=garden").await),
        0
    );
    // A change shows at once: the cached page is keyed by the change counter.
    story(ctx, "Garden two", true, json!({})).await;
    index(ctx).await;
    let both = search_page(&mut anonymous, "/search?q=garden").await;
    assert_eq!(total(&both), 2);
    // Unpublishing takes an item out at once.
    let stored = ctx.entities.get_raw(first.id).await.expect("stored");
    ctx.entities
        .update(
            first.id,
            stored.revision_id,
            EntityData::new("Garden one").published(false),
            RevisionMeta::default(),
        )
        .await
        .expect("unpublished");
    let after = search_page(&mut anonymous, "/search?q=garden").await;
    assert_eq!(titles(&after), ["Garden two"]);
    // Spellings of the same terms are one page; the echo is the visitor's own.
    let spelled = search_page(&mut anonymous, "/search?q=GARDEN%20%20garden").await;
    assert_eq!(titles(&spelled), ["Garden two"]);
    assert_eq!(spelled.props["search"]["query"], json!("GARDEN  garden"));
}

// -- the web API ----------------------------------------------------------------------------

#[corlith_db::test]
async fn the_web_api_searches_as_the_caller_may_see(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    stories(ctx).await;
    story(
        ctx,
        "Garden tools",
        true,
        json!({ "body": "Rakes and spades." }),
    )
    .await;
    story(ctx, "Garden secrets", false, json!({ "body": "Rakes." })).await;
    index(ctx).await;
    let mut anonymous = visitor(&app).await;
    let response = anonymous.get("/api/v1/search?q=rakes").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let body = response.json();
    assert_eq!(body["total"], json!(1));
    assert_eq!(body["terms"], json!(["rakes"]));
    let item = &body["items"][0];
    assert_eq!(item["entity_type"], json!("content"));
    assert!(
        item["href"]
            .as_str()
            .is_some_and(|h| h.starts_with("/content/"))
    );
    assert!(
        item["snippet"]
            .as_array()
            .is_some_and(|segments| segments.iter().any(|s| s["mark"] == json!(true)))
    );
    assert!(!response.text().contains("secrets"));
    for (query, status) in [
        ("/api/v1/search", StatusCode::BAD_REQUEST),
        ("/api/v1/search?q=a&other=1", StatusCode::BAD_REQUEST),
        ("/api/v1/search?q=a&q=b", StatusCode::BAD_REQUEST),
        ("/api/v1/search?q=a&type=media", StatusCode::BAD_REQUEST),
        (
            "/api/v1/search?q=a&cursor=nonsense",
            StatusCode::BAD_REQUEST,
        ),
        ("/api/v1/search?q=rakes&type=term", StatusCode::OK),
    ] {
        let response = anonymous.get(query).await;
        assert_eq!(response.status, status, "{query}: {}", response.text());
    }
}

// -- the admin --------------------------------------------------------------------------------

#[corlith_db::test]
async fn the_content_list_searches_what_the_editor_may_view(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    user(ctx, "carla", &["clerk"]).await;
    story(ctx, "Garden tools", true, json!({ "body": "Rakes." })).await;
    story(
        ctx,
        "Kitchen",
        false,
        json!({ "body": "Garden herbs and rakes." }),
    )
    .await;
    story(ctx, "Unrelated", true, json!({})).await;
    index(ctx).await;
    let mut eddie = login(&app, "eddie").await;
    let list = page(
        &mut eddie,
        "/admin/content/content?text=garden",
        "Admin/Content/Index",
    )
    .await;
    let titles: Vec<&str> = list.props["items"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title"))
        .collect();
    assert_eq!(titles.len(), 2, "{titles:?}");
    assert_eq!(titles[0], "Garden tools", "a title hit ranks first");
    assert_eq!(list.props["filters"]["text"], json!("garden"));
    assert_eq!(list.props["items"]["total"], json!(2));
    // Someone who may not view drafts does not find one.
    let mut carla = login(&app, "carla").await;
    let theirs = page(
        &mut carla,
        "/admin/content/content?text=garden",
        "Admin/Content/Index",
    )
    .await;
    assert_eq!(theirs.props["items"]["total"], json!(1));
    assert!(
        !serde_json::to_string(&theirs.props)
            .expect("json")
            .contains("Kitchen")
    );
}

#[corlith_db::test]
async fn choosing_what_is_searched_needs_the_restricted_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    roles(ctx).await;
    user(ctx, "eddie", &["editor"]).await;
    admin(ctx).await;
    let permission = ctx.permissions.get(SEARCH_ADMINISTER).expect("declared");
    assert!(permission.restricted);
    let mut eddie = login(&app, "eddie").await;
    assert_eq!(
        eddie.inertia_get(search_page_path()).await.status,
        StatusCode::FORBIDDEN
    );
    let response = eddie
        .inertia_json(Method::PUT, search_page_path(), &json!({ "fields": {} }))
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = eddie
        .inertia_json(Method::POST, "/admin/search/rebuild", &json!({}))
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let mut root = login(&app, "root").await;
    let settings = page(&mut root, search_page_path(), "Admin/Search/Index").await;
    assert_props(&settings, &["settings", "options", "status"]);
    assert!(
        settings.props["options"]["subtypes"]
            .as_array()
            .expect("subtypes")
            .iter()
            .any(|subtype| subtype["key"] == json!("content.story"))
    );
    // A field that is not text is refused; a good change is saved, audited and rebuilt.
    let bad = root
        .inertia_json(
            Method::PUT,
            search_page_path(),
            &json!({ "fields": { "content.story": ["missing"] } }),
        )
        .await;
    let errors = errors_after(&mut root, &bad, "/").await;
    assert!(errors.to_string().contains("missing"), "{errors}");
    let good = root
        .inertia_json(
            Method::PUT,
            search_page_path(),
            &json!({ "fields": { "content.story": ["body"] }, "page_size": 5 }),
        )
        .await;
    assert_eq!(good.status, StatusCode::SEE_OTHER, "{}", good.text());
    assert_eq!(search::settings(ctx).await.expect("settings").page_size, 5);
    let rebuild = root
        .inertia_json(Method::POST, "/admin/search/rebuild", &json!({}))
        .await;
    assert_eq!(rebuild.status, StatusCode::FOUND);
    index(ctx).await;
    let status = root.get("/admin/search/status").await;
    assert_eq!(status.json()["rebuild"]["state"], json!("done"));
    for action in [search::SETTINGS_UPDATE, search::REBUILD] {
        let records = corlith_kernel::governance::audit_log(
            ctx,
            &AuditQuery {
                action: Some(action.name().to_owned()),
                source: None,
                search: None,
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("audit");
        assert!(records.total >= 1, "{action} not audited");
    }
}

fn search_page_path() -> &'static str {
    "/admin/search"
}

/// The search page is a page kind of its own, with the layout and pieces of that kind, and
/// never indexed by search engines.
#[corlith_db::test]
async fn the_search_page_has_its_own_page_kind_and_layout(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    stories(ctx).await;
    let mut anonymous = visitor(&app).await;
    let page = search_page(&mut anonymous, "/search").await;
    assert_eq!(page.props["layout"]["meta"]["noindex"], json!(true));
    assert_eq!(page.props["search"]["action"], json!("/search"));
    assert_eq!(page.props["found"]["items"], json!([]));
}
