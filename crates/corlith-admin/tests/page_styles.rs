//! Every public page that shows a designed part links the sheets of its design, through HTTP on
//! every backend: the front page, a listing, a term's page, an item's page and the pieces in the
//! zones of a page that has no layout (an address that does not exist).

mod common;

use axum::http::Method;
use common::*;
use corlith_db::Db;
use corlith_display::{Component, LabelPlacement, Presentation};
use corlith_entity::{Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::inertia::Page;
use corlith_http::testing::TestClient;
use corlith_kernel::governance::Actor;
use corlith_kernel::{App, AppContext, listings};
use serde_json::{Value, json};

fn designed(words: &str) -> Value {
    json!({
        "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": words }] }],
        "design": { "version": 1, "parts": { "p": { "styles": { "self": { "base": {
            "text_colour": { "hex": "#aa0000" },
        } } } } } },
    })
}

async fn create(ctx: &AppContext, kind: (&str, &str), title: &str, fields: Value) -> Entity {
    let mut data = EntityData::new(title).published(true);
    data.fields = fields.as_object().cloned().unwrap_or_default();
    corlith_kernel::text::as_site(ctx.entities.create(
        NewEntity::new(name(kind.0), name(kind.1), data),
        RevisionMeta::default(),
    ))
    .await
    .expect("created")
}

/// Subtype `subtype` of `entity_type` with a `body` that can be designed, shown in `shown`.
async fn designable(ctx: &AppContext, entity_type: &str, subtype: &str, shown: &str, topics: bool) {
    let operator = Actor::testing_operator();
    let mut kind = Subtype::new(name(entity_type), name(subtype), subtype).with_field(
        FieldDefinition::new(name("body"), "Body", name("composition"))
            .settings(json!({ "design": true })),
    );
    if topics {
        kind = kind.with_field(
            FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
                .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
        );
    }
    ctx.entity_access
        .create_subtype(&operator, kind.clone())
        .await
        .expect("subtype");
    let mut presentation = Presentation::default_for(&kind, &name(shown), ctx.display.registry());
    presentation
        .hidden
        .retain(|hidden| hidden.as_str() != "body");
    presentation.components = vec![Component {
        field: name("body"),
        presenter: name("composition"),
        settings: json!({}),
        label: LabelPlacement::None,
        section: None,
    }];
    corlith_kernel::display::save_presentation(ctx, &operator, presentation)
        .await
        .expect("presentation");
}

async fn view_blocks(ctx: &AppContext) {
    ctx.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "block.view_published",
        )
        .await
        .expect("granted");
}

struct Site {
    term: Entity,
    story: Entity,
}

async fn site(app: &App) -> Site {
    let ctx = app.context();
    let operator = Actor::testing_operator();
    admin(ctx).await;
    corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
        .await
        .expect("set");
    designable(ctx, "content", "story", "summary", true).await;
    let term = create(ctx, ("term", "topics"), "Bread", json!({})).await;
    let story = create(
        ctx,
        ("content", "story"),
        "Bakery",
        json!({ "topic": term.id, "body": designed("Fresh bread") }),
    )
    .await;
    let listing = serde_json::from_value(json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["story"],
        "page_size": 10, "sort": [{ "by": "title" }], "empty_text": "No news",
        "show": { "style": "presentation" },
        "page": { "path": "/news", "title": "News" },
    }))
    .expect("a listing");
    listings::save(ctx, &operator, listing, true)
        .await
        .expect("listing");
    Site { term, story }
}

/// The page at `path`, having seen that it names its designs' sheets and that the document a
/// browser loads links them.
async fn styled(client: &mut TestClient, path: &str, component: &str, status: u16) -> Page {
    let response = client.inertia_get(path).await;
    assert_eq!(response.status.as_u16(), status, "{path}");
    let page = response.page();
    assert_eq!(page.component, component, "{path}");
    let sheets = page
        .props
        .get("page_styles")
        .and_then(|styles| styles["sheets"].as_array())
        .unwrap_or_else(|| panic!("{path} names no sheet: {:?}", page.props));
    // The part's own sheet, not the site's alone.
    let own = sheets
        .iter()
        .filter_map(Value::as_str)
        .find(|sheet| !sheet.starts_with("/design-styles/site/"))
        .unwrap_or_else(|| panic!("{path} names no design's sheet: {sheets:?}"));
    let document = client.get(path).await;
    let html = document.text();
    assert!(
        html.contains(&format!("<link rel=\"stylesheet\" href=\"{own}\"")),
        "{path} does not link {own}"
    );
    page
}

#[corlith_db::test]
async fn every_page_that_shows_a_summary_links_its_designs(db: Db) {
    let app = app(db).await;
    let site = site(&app).await;
    let mut visitor = visitor(&app).await;
    styled(&mut visitor, "/", "Site/Home", 200).await;
    styled(&mut visitor, "/news", "Site/Listing", 200).await;
    styled(
        &mut visitor,
        &format!("/term/{}", site.term.id),
        "Site/Term",
        200,
    )
    .await;
    styled(
        &mut visitor,
        &format!("/content/{}", site.story.id),
        "Site/Entity",
        200,
    )
    .await;
    // Signed in as well: nothing is taken from a kept page there.
    let mut root = login(&app, "root").await;
    styled(&mut root, "/news", "Site/Listing", 200).await;
}

#[corlith_db::test]
async fn a_designed_piece_has_its_sheet_on_a_page_without_a_layout(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    designable(ctx, "block", "basic", "full", false).await;
    let piece = create(
        ctx,
        ("block", "basic"),
        "Notice",
        json!({ "body": designed("Closed on Mondays") }),
    )
    .await;
    view_blocks(ctx).await;
    let mut root = login(&app, "root").await;
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/placements",
        json!({ "placements": [
            { "id": "notice", "zone": "feature", "piece": { "kind": "content", "item": piece.id } },
        ] }),
        "/admin/placements",
    )
    .await;
    assert_redirect(&response, 303, "/admin/placements");
    let mut visitor = visitor(&app).await;
    styled(&mut visitor, "/", "Site/Home", 200).await;
    styled(&mut visitor, "/nowhere", "Error", 404).await;
    // A page that takes credentials shows the piece and takes no design's sheet.
    let sign_in = page(&mut visitor, "/login", "Auth/Login").await;
    assert_eq!(
        sign_in.props["theme"]["pieces"]["feature"][0]["id"],
        "notice"
    );
    assert_eq!(sign_in.props.get("page_styles"), None);
}
