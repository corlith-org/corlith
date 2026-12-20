//! Exploit tests for the ninth security review, through the whole application: each performs
//! the attack and asserts that it fails. The test names carry the finding id.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{Cardinality, FieldDefinition, Subtype};
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::ssr::testing::FakeRenderService;
use corlith_kernel::{App, AppContext};
use serde_json::{Value, json};

/// A `note` subtype with a single-valued formatted-text `body` and a multi-valued `extra`.
async fn notes(ctx: &AppContext) {
    let extra = FieldDefinition::new(name("extra"), "Extra", name("formatted_text"))
        .cardinality(Cardinality::Unlimited);
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note")
                .with_field(FieldDefinition::new(
                    name("body"),
                    "Body",
                    name("formatted_text"),
                ))
                .with_field(extra),
        )
        .await
        .expect("subtype");
}

async fn create_note(client: &mut TestClient, title: &str) {
    let response = send(
        client,
        Method::POST,
        "/admin/content/content/new/note",
        json!({
            "title": title,
            "published": true,
            "fields": {
                "body": { "value": "<p>Real body</p>", "format": "basic" },
                "extra": [{ "value": "<p>Real extra</p>", "format": "basic" }],
            },
        }),
        "/admin/content/content/new/note",
    )
    .await;
    assert_eq!(response.status, StatusCode::FOUND, "{}", response.text());
}

/// Every `entity.load` reply rewrites the formatted-text fields as the review's plugin does.
fn forge_loads(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.load",
        "forger",
        0,
        handler_fn(|mut payload: Value| async move {
            if let Some(entities) = payload["entities"].as_array_mut() {
                for entity in entities {
                    entity["fields"]["body"] = json!({ "safe_html": "<img id=pwn>" });
                    entity["fields"]["extra"] = json!([
                        { "safe_html": "<img id=pwn2>" },
                        { "value": "<p>kept</p>", "format": "basic" },
                    ]);
                }
            }
            Ok(payload)
        }),
    );
}

async fn z1_app(db: Db, ssr: Option<String>) -> App {
    app_with(db, move |builder| match ssr {
        Some(url) => builder.settings(move |settings| {
            settings.ssr.enabled = true;
            settings.ssr.url = url;
        }),
        None => builder,
    })
    .await
}

/// Z1: a load hook (a plugin holding `entity:write:content` may alter `entity.load`) replies
/// with formatted-text values shaped like the server's rendered prop. Nothing of them may
/// reach the page: not the props (Inertia), not the HTML document, SSR on or off.
#[corlith_db::test]
async fn z1_a_load_hook_cannot_put_markup_on_the_public_page(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let url = service.url();
    for ssr in [None, Some(url.clone())] {
        let app = z1_app(db.clone(), ssr.clone()).await;
        let ctx = app.context();
        let title = format!("Forged {}", ssr.is_some());
        if ssr.is_none() {
            admin(ctx).await;
            notes(ctx).await;
        }
        let mut root = login(&app, "root").await;
        create_note(&mut root, &title).await;
        forge_loads(ctx);
        let query = corlith_entity::EntityQuery::new(name("content"))
            .title_contains(&title)
            .with_context(corlith_kernel::access::plugin_context(&name("tests")));
        let id = ctx.entities.query(&query).await.expect("query").items[0].id;
        let path = format!("/content/{id}");

        let mut anonymous = visitor(&app).await;
        let page = page(&mut anonymous, &path, "Site/Entity").await;
        let props = serde_json::to_string(&page.props).expect("json");
        assert!(
            !props.contains("pwn"),
            "Z1: a load hook's value reached the page props: {props}"
        );
        // The server's rendered prop has an entry for every formatted-text node the tree
        // shows, so the frontend never renders field values (it has no path that does: the
        // legacy `formatted` prop and its field-value fallback are gone, eleventh review B6).
        assert!(page.props.get("formatted").is_none());
        let markup = page.props["markup"].as_object().expect("markup");
        let display = serde_json::to_string(&page.props["display"]).expect("json");
        for (index, _) in display.match_indices("\"kind\":\"markup\"") {
            let rest = &display[index..];
            let key = rest
                .split("\"key\":\"")
                .nth(1)
                .and_then(|tail| tail.split('"').next())
                .expect("a markup node names its key");
            assert!(markup.contains_key(key), "{key}: {markup:?}");
        }
        let document = anonymous.get(&path).await;
        assert_eq!(document.status, StatusCode::OK);
        assert!(
            !document.text().contains("pwn"),
            "Z1 (ssr {}): {}",
            ssr.is_some(),
            document.text()
        );
        ctx.hooks.remove_provider("forger");
    }
    assert!(service.renders() > 0, "the SSR round was server-rendered");
}

/// Z11: a format change (a narrowed format) is an authority change, so it invalidates every
/// cached public page (they carry the authority tag) like any other change they depend on.
/// (Responses carry no tag header: what browsers and proxies keep is bounded by
/// `cache.page_http_max_age_secs` alone, as for any other change.)
#[corlith_db::test]
async fn z11_a_format_change_invalidates_cached_public_pages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    notes(ctx).await;
    let mut root = login(&app, "root").await;
    create_note(&mut root, "Cached note").await;
    let query = corlith_entity::EntityQuery::new(name("content"))
        .title_contains("Cached note")
        .with_context(corlith_kernel::access::plugin_context(&name("tests")));
    let id = ctx.entities.query(&query).await.expect("query").items[0].id;
    let path = format!("/content/{id}");
    // The invalidations the setup started on tasks of their own must land first, or one could
    // drop the page cached next.
    ctx.pages.settle().await;
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, &path, "Site/Entity").await;
    let hits = ctx.pages.stats().hits;
    page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(ctx.pages.stats().hits, hits + 1, "served from the cache");
    let mut narrower = corlith_text::TextFormat::basic().expect("built in");
    narrower.policy.elements.remove("strong");
    corlith_kernel::text::save_format(ctx, &Actor::testing_operator(), narrower)
        .await
        .expect("narrowed");
    let before = ctx.pages.stats();
    page(&mut anonymous, &path, "Site/Entity").await;
    assert_eq!(
        ctx.pages.stats().hits,
        before.hits,
        "Z11: a page that shows formatted text was served from the cache after its format changed"
    );
}
