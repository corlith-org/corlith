//! Eighty-fourth review, part 2 (listings, renditions, addresses): the exploits of BZ2 to BZ5,
//! and the attacks that held and ask what no other test does.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{
    Cardinality, Entity, EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype,
};
use corlith_http::testing::TestClient;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{Actor, AuditEntry, AuditQuery, audit_log};
use corlith_kernel::language::{self, Direction, Language, translation};
use corlith_kernel::{AppContext, EntityEdit, listings};
use corlith_listing::Listing;
use serde_json::{Value, json};
use uuid::Uuid;

async fn pattern(ctx: &AppContext, alias: &str) {
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        alias,
        "",
        "",
    )
    .await
    .expect("pattern");
}

async fn records(ctx: &AppContext, action: &str) -> Vec<AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 500,
        ..AuditQuery::default()
    };
    let mut entries = audit_log(ctx, &query).await.expect("audit").entries;
    entries.sort_by_key(|entry| entry.seq);
    entries
}

async fn form_edit(client: &mut TestClient, ctx: &AppContext, id: Uuid, title: &str, more: Value) {
    let entity = ctx.entities.get_raw(id).await.expect("stored");
    let mut body = json!({
        "title": title, "published": entity.status, "fields": entity.fields,
        "revision_id": entity.revision_id,
    });
    if let (Value::Object(body), Value::Object(more)) = (&mut body, more) {
        body.extend(more);
    }
    let answered = send(
        client,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        body,
        &format!("/admin/content/content/{id}/edit"),
    )
    .await;
    assert_eq!(answered.status.as_u16(), 303, "{}", answered.text());
}

/// Articles titled `Embargoed` are refused to everybody but administrators, one by one.
fn embargo(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.content.article.access".to_owned(),
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let hidden = payload["entity"]["title"] == json!("Embargoed")
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !hidden }))
        }),
    );
}

/// BZ2: the audit record of a save repeats the page title and description of an item to people
/// who may not view it.
#[corlith_db::test]
async fn bz2_page_metadata_is_not_told_to_who_may_not_view_the_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "{title}").await;
    role(
        ctx,
        "redirector",
        &[
            "admin.access",
            "audit.view",
            "paths.administer",
            "redirects.administer",
        ],
    )
    .await;
    user(ctx, "redirector", &["redirector"]).await;
    let plan = article(ctx, "Plan", false, None).await;
    let mut root = login(&app, "root").await;
    let meta = json!({ "meta": { "title": "Merger with Acme", "description": "Announced on Friday the ninth", "noindex": true } });
    form_edit(&mut root, ctx, plan.id, "Plan", meta).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");

    let mut reader = login(&app, "redirector").await;
    // They may not view the item, and the page of addresses names no title of it.
    let refused = reader
        .inertia_get(&format!("/admin/content/content/{}/edit", plan.id))
        .await;
    assert_ne!(refused.status, StatusCode::OK, "{}", refused.text());
    let addresses = page(&mut reader, "/admin/paths", "Admin/Paths/Aliases").await;
    let shown = addresses.props["aliases"].to_string();
    assert!(
        !shown.contains("Plan") && !shown.contains("Merger"),
        "{shown}"
    );
    let listed = page(
        &mut reader,
        "/admin/audit?action=paths.alias.",
        "Admin/Audit/Index",
    )
    .await;
    let told = listed.props["entries"].to_string();
    assert!(
        !told.contains("Merger with Acme") && !told.contains("Friday the ninth"),
        "the audit log tells them its page title and description: {told}"
    );
}

/// BZ3: the page of addresses names an item an access hook hides.
#[corlith_db::test]
async fn bz3_the_page_of_addresses_names_no_item_an_access_hook_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pattern(ctx, "at-{title}").await;
    let may = ["admin.access", "paths.administer", "content.view_published"];
    role(ctx, "aliaser", &may).await;
    user(ctx, "aliaser", &["aliaser"]).await;
    let held = article(ctx, "Embargoed", true, None).await;
    embargo(ctx);
    let mut reader = login(&app, "aliaser").await;
    let addresses = page(&mut reader, "/admin/paths", "Admin/Paths/Aliases").await;
    let rows = addresses.props["aliases"]["items"]
        .as_array()
        .expect("rows")
        .clone();
    let row = rows
        .iter()
        .find(|row| row["entity_id"] == json!(held.id))
        .expect("its row");
    assert_eq!(
        row["title"],
        Value::Null,
        "named to somebody its own page refuses: {row}"
    );
}

/// BZ3, for visitors: so do the breadcrumbs of a page below its address.
#[corlith_db::test]
async fn bz3_breadcrumbs_name_no_item_an_access_hook_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "{title}").await;
    let mut root = login(&app, "root").await;
    let held = article(ctx, "Embargoed", true, None).await;
    let guide = article(ctx, "Guide", true, None).await;
    let typed = |path: &str| json!({ "path": { "manual": true, "alias": path } });
    form_edit(&mut root, ctx, held.id, "Embargoed", typed("/docs")).await;
    form_edit(&mut root, ctx, guide.id, "Guide", typed("/docs/guide")).await;
    embargo(ctx);
    let mut anyone = visitor(&app).await;
    let refused = anyone.get("/docs").await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "her own page");
    let shown = anyone.get("/docs/guide").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let trail = shown.page().props["layout"]["breadcrumbs"].clone();
    assert!(
        !trail.to_string().contains("Embargoed") && !trail.to_string().contains("\"/docs\""),
        "the breadcrumbs name an item its own page refuses the visitor: {trail}"
    );
}

/// BZ4: a listing's web API tells which items name an item the caller may not view.
#[corlith_db::test]
async fn bz4_the_web_api_does_not_say_which_items_name_a_hidden_one(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let person = Subtype::new(name("content"), name("person"), "Person");
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("author"), "Author", name("entity_reference")).settings(
            json!({ "target_type": "content", "target_subtypes": ["person"], "on_delete": "set_null" }),
        ),
    );
    for subtype in [person, story] {
        ctx.entity_access
            .create_subtype(&operator, subtype)
            .await
            .expect("subtype");
    }
    let create = async |kind: &str, title: &str, published: bool, author: Option<Uuid>| {
        let mut data = EntityData::new(title).published(published);
        if let Some(author) = author {
            data.fields.insert("author".to_owned(), json!(author));
        }
        corlith_kernel::text::as_site(ctx.entities.create(
            NewEntity::new(name("content"), name(kind), data),
            RevisionMeta::default(),
        ))
        .await
        .expect("created")
    };
    let zora = create("person", "Zora", false, None).await;
    let ada = create("person", "Ada", true, None).await;
    for title in ["Beta", "Delta"] {
        create("story", title, true, Some(zora.id)).await;
    }
    create("story", "Alpha", true, Some(ada.id)).await;
    let listing = serde_json::from_value(json!({
        "name": "stories", "label": "Stories", "entity_type": "content", "subtypes": ["story"],
        "api": true, "page": { "path": "/stories", "title": "Stories" },
    }))
    .expect("a listing");
    listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let mut anyone = visitor(&app).await;
    let hers = anyone.get(&format!("/api/v1/content/{}", zora.id)).await;
    assert_eq!(hers.status, StatusCode::NOT_FOUND, "{}", hers.text());
    let answer = anyone.get("/api/v1/listings/stories/items").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let named: Vec<(Value, Value)> = answer.json()["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| (item["title"].clone(), item["fields"]["author"].clone()))
        .collect();
    assert!(
        !format!("{named:?}").contains(&zora.id.to_string()),
        "hers are told: {named:?}"
    );
}

/// BZ5: what a regeneration changed before its attempt was stopped is in no record.
#[corlith_db::test]
async fn bz5_a_regeneration_that_is_stopped_leaves_no_change_without_a_record(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.jobs.timeout_secs = 2)
    })
    .await;
    let ctx = app.context();
    pattern(ctx, "posts/{title}").await;
    let first = article(ctx, "Apple", true, None).await;
    let second = article(ctx, "Pear", true, None).await;
    pattern(ctx, "news/{title}").await;
    let stuck = Arc::new(AtomicBool::new(true));
    let held = Arc::clone(&stuck);
    ctx.hooks.register(
        "path_alias.content.generate".to_owned(),
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let held = Arc::clone(&held);
            async move {
                if payload["title"] == json!("Pear") && held.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                Ok(payload)
            }
        }),
    );
    corlith_kernel::paths::enqueue_regenerate(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
    )
    .await
    .expect("queued");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let report = runner.run_due().await.expect("runs");
    assert_eq!(report.timed_out, 1, "the attempt was stopped: {report:?}");
    let alias = async |id| ctx.paths.alias_of("content", id).await.expect("read");
    assert_eq!(alias(first.id).await.as_deref(), Some("/news/apple"));
    assert_eq!(alias(second.id).await.as_deref(), Some("/posts/pear"));
    stuck.store(false, Ordering::SeqCst);
    for _ in 0..240 {
        runner.run_due().await.expect("runs");
        if alias(second.id).await.as_deref() == Some("/news/pear") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(alias(second.id).await.as_deref(), Some("/news/pear"));
    let runs: Vec<Value> = records(ctx, "paths.alias.regenerate")
        .await
        .into_iter()
        .map(|entry| entry.summary)
        .collect();
    let counted: u64 = runs.iter().filter_map(|run| run["changed"].as_u64()).sum();
    let single = records(ctx, "paths.alias.update").await;
    let named = single
        .iter()
        .filter(|entry| entry.summary["after"] == json!("/news/apple"))
        .count();
    assert_eq!(
        counted + named as u64,
        2,
        "two addresses changed; the records of the runs: {runs:?}"
    );
}

/// A visitor who names a hidden item in the filter that leads from a group to its items is shown
/// what an id nobody has shows; and one who combines it with another filter likewise.
#[corlith_db::test]
async fn choosing_the_group_of_a_hidden_item_is_choosing_nobodys(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let person = Subtype::new(name("content"), name("person"), "Person");
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("author"), "Author", name("entity_reference")).settings(
            json!({ "target_type": "content", "target_subtypes": ["person"], "on_delete": "set_null" }),
        ),
    );
    for subtype in [person, story] {
        ctx.entity_access
            .create_subtype(&operator, subtype)
            .await
            .expect("subtype");
    }
    let create = async |kind: &str, title: &str, published: bool, author: Option<Uuid>| {
        let mut data = EntityData::new(title).published(published);
        if let Some(author) = author {
            data.fields.insert("author".to_owned(), json!(author));
        }
        corlith_kernel::text::as_site(ctx.entities.create(
            NewEntity::new(name("content"), name(kind), data),
            RevisionMeta::default(),
        ))
        .await
        .expect("created")
    };
    let zora = create("person", "Zora", false, None).await;
    let ada = create("person", "Ada", true, None).await;
    create("story", "Beta", true, Some(zora.id)).await;
    create("story", "Alpha", true, Some(ada.id)).await;
    let listing = serde_json::from_value(json!({
        "name": "stories", "label": "Stories", "entity_type": "content", "subtypes": ["story"],
        "groups": { "field": "author" },
        "visitor_filters": [
            { "key": "one", "label": "One", "on": "field", "field": "author", "op": "eq" },
            { "key": "some", "label": "Some", "on": "field", "field": "author", "op": "in" },
            { "key": "called", "label": "Called", "through": "author", "on": "title", "op": "contains" },
        ],
        "page": { "path": "/stories", "title": "Stories" },
    }))
    .expect("a listing");
    listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let mut anyone = visitor(&app).await;
    let nobody = Uuid::now_v7();
    let mut results = async |query: String| {
        page(&mut anyone, &format!("/stories?{query}"), "Site/Listing")
            .await
            .props["results"]
            .clone()
    };
    for (hidden, unknown) in [
        (format!("one={}", zora.id), format!("one={nobody}")),
        (format!("some={}", zora.id), format!("some={nobody}")),
        (
            format!("some={},{}", ada.id, zora.id),
            format!("some={},{nobody}", ada.id),
        ),
        ("called=zora".to_owned(), "called=nobody".to_owned()),
        (
            format!("one={}&called=zora", zora.id),
            format!("one={nobody}&called=nobody"),
        ),
    ] {
        let (told, control) = (results(hidden.clone()).await, results(unknown).await);
        assert_eq!(told, control, "{hidden}");
        assert!(!told.to_string().contains("Beta"), "{hidden}: {told}");
    }
    assert_eq!(results(format!("one={}", ada.id)).await["total"], json!(1));
}

fn field(called: &str, kind: &str) -> FieldDefinition {
    FieldDefinition::new(name(called), called, name(kind))
}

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
    serde_json::from_value(document).unwrap_or_else(|error| panic!("{called}: {error}"))
}

async fn define(ctx: &AppContext, called: &str, extra: Value) {
    listings::save(
        ctx,
        &Actor::testing_operator(),
        listing(called, extra),
        true,
    )
    .await
    .unwrap_or_else(|error| panic!("{called}: {error:?}"));
}

fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("updated_at");
            map.remove("revision_id");
            map.remove("updated");
            map.remove("revision");
            map.values_mut().for_each(scrub);
        }
        Value::Array(values) => values.iter_mut().for_each(scrub),
        _ => {}
    }
}

/// What `client` is sent of a listing's results, without the times and revisions of saves.
async fn sent(client: &mut TestClient, path: &str) -> Value {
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

fn through(extra: Value) -> Value {
    let mut condition = json!({ "kind": "condition", "through": "author" });
    for (key, value) in extra.as_object().expect("an object") {
        condition[key] = value.clone();
    }
    condition
}

fn only(condition: Value) -> Value {
    json!({ "criteria": { "items": [condition] } })
}

/// Ways of asking of a story's author that `listings_related.rs` does not use.
async fn more_ways(ctx: &AppContext, place: Uuid) -> Vec<String> {
    let bio = |op: &str, value: Value| {
        through(json!({ "on": "field", "field": "bio", "op": op, "value": value }))
    };
    let gamma = json!({ "kind": "condition", "on": "title", "op": "contains", "value": "gamma" });
    let totals = json!([{ "of": "count" }, { "of": "minimum", "field": "rating" }, { "of": "maximum", "field": "rating" }]);
    let mut paths = Vec::new();
    for (called, extra) in [
        (
            "w_any",
            only(
                json!({ "kind": "group", "match": "any", "items": [bio("eq", json!("zebra")), gamma] }),
            ),
        ),
        (
            "w_unpublished",
            only(through(
                json!({ "on": "published", "op": "eq", "value": false }),
            )),
        ),
        (
            "w_published",
            only(through(
                json!({ "on": "published", "op": "ne", "value": false }),
            )),
        ),
        ("w_in", only(bio("in", json!(["zebra", "nothing"])))),
        ("w_ne", only(bio("ne", json!("nothing at all")))),
        ("w_contains", only(bio("contains", json!("zeb")))),
        (
            "w_born",
            only(through(
                json!({ "on": "field", "field": "born", "op": "gt", "value": "1900-01-01T00:00:00Z" }),
            )),
        ),
        (
            "w_updated",
            only(through(
                json!({ "on": "updated", "op": "within_days", "value": 30 }),
            )),
        ),
        (
            "w_place",
            only(through(
                json!({ "on": "field", "field": "place", "op": "eq", "value": place }),
            )),
        ),
        (
            "w_place_in",
            only(through(
                json!({ "on": "field", "field": "place", "op": "in", "value": [place] }),
            )),
        ),
        (
            "w_created",
            json!({ "sort": [{ "through": "author", "by": "created", "descending": true }, { "by": "title" }] }),
        ),
        (
            "w_changed",
            json!({ "sort": [{ "through": "author", "by": "updated" }, { "by": "title" }] }),
        ),
        (
            "w_bio_down",
            json!({ "sort": [{ "through": "author", "by": "field", "field": "bio", "descending": true }, { "by": "title" }] }),
        ),
        (
            "w_paged",
            json!({ "page_size": 1, "sort": [{ "through": "author", "by": "title", "descending": true }, { "by": "title" }] }),
        ),
        (
            "w_one_group",
            json!({ "groups": { "field": "author", "limit": 1, "order": "count", "descending": true, "totals": totals } }),
        ),
        (
            "w_one_group_up",
            json!({ "groups": { "field": "author", "limit": 1, "order": "count", "totals": totals } }),
        ),
        (
            "w_groups_of",
            json!({ "groups": { "field": "author", "descending": true, "totals": totals },
                "criteria": { "items": [bio("ne", json!("poet"))] } }),
        ),
        (
            "w_kinds_of",
            json!({ "groups": { "field": "kind", "totals": totals },
                "criteria": { "items": [through(json!({ "on": "title", "op": "contains", "value": "zora" }))] } }),
        ),
        (
            "w_list",
            json!({ "show": { "style": "fields", "layout": "list", "fields": [{ "through": "author", "field": "born" },
                { "through": "author" }, { "through": "author", "field": "place" }] } }),
        ),
        (
            "w_api",
            json!({ "api": true, "sort": [{ "through": "author", "by": "title", "descending": true }, { "by": "title" }],
                "criteria": { "items": [bio("ne", json!("poet"))] } }),
        ),
        (
            "w_fed",
            json!({ "page": { "path": "/w-fed", "title": "Fed", "feed": "atom" },
                "sort": [{ "through": "author", "by": "title", "descending": true }, { "by": "title" }] }),
        ),
        (
            "w_fed_of",
            json!({ "page": { "path": "/w-fed-of", "title": "Fed", "feed": "rss" },
                "criteria": { "items": [bio("eq", json!("zebra"))] } }),
        ),
    ] {
        define(ctx, called, extra).await;
        paths.push(format!("/{}", called.replace('_', "-")));
    }
    paths.extend(
        [
            "/w-paged?page=2",
            "/w-paged?page=3",
            "/w-paged?page=4",
            "/w-paged?page=99",
        ]
        .map(str::to_owned),
    );
    define(
        ctx,
        "w_chosen",
        json!({
            "groups": { "field": "author", "totals": totals },
            "visitor_filters": [
                { "key": "p", "label": "P", "through": "author", "on": "field", "field": "place", "op": "eq" },
                { "key": "b", "label": "B", "through": "author", "on": "field", "field": "bio", "op": "in" },
                { "key": "c", "label": "C", "through": "author", "on": "field", "field": "bio", "op": "contains" },
                { "key": "by", "label": "By", "on": "field", "field": "author", "op": "in" },
            ],
            "visitor_sorts": [
                { "key": "new", "label": "New", "sort": [{ "through": "author", "by": "created", "descending": true }] },
            ],
        }),
    )
    .await;
    for query in [
        format!("p={place}"),
        "b=zebra,poet".to_owned(),
        "c=zeb".to_owned(),
        "sort=new".to_owned(),
    ] {
        paths.push(format!("/w-chosen?{query}"));
    }
    paths
}

const SECRETS: [&str; 5] = ["zebra", "zora", "1901", "zanzibar", "zinnia"];

fn says_nothing(of: &Entity, path: &str, text: &str) {
    let text = text.to_lowercase();
    for secret in SECRETS {
        assert!(!text.contains(secret), "{path} says {secret}: {text}");
    }
    assert!(!text.contains(&of.id.to_string()), "{path}: {text}");
}

/// The titles of a feed's entries, in order.
fn fed(document: &str) -> Vec<String> {
    document
        .split("<title>")
        .skip(1)
        .filter_map(|rest| rest.split("</title>").next())
        .map(str::to_owned)
        .collect()
}

async fn outside(client: &mut TestClient, zora: &Entity) -> Vec<Value> {
    let mut seen = Vec::new();
    for path in ["/api/v1/listings/w_api/items"] {
        let answer = client.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.text());
        says_nothing(zora, path, &answer.text());
        let mut answer = answer.json();
        scrub(&mut answer);
        seen.push(answer);
    }
    for path in ["/w-fed/feed", "/w-fed-of/feed"] {
        let answer = client.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.text());
        says_nothing(zora, path, &answer.text());
        seen.push(json!(fed(&answer.text())));
    }
    seen
}

/// What a listing's author who may view no more than a visitor is shown by the preview of every
/// listing of `names`.
async fn previews(ctx: &AppContext, author: &mut TestClient, zora: &Entity) -> Vec<Value> {
    let mut seen = Vec::new();
    for listing in listings::stored(ctx).await.expect("stored") {
        let document = serde_json::to_value(&listing).expect("json");
        let request =
            corlith_http::testing::json_request(Method::POST, "/admin/listings/preview", &document);
        let answer = author.send(request).await;
        assert_eq!(
            answer.status,
            StatusCode::OK,
            "{}: {}",
            listing.name,
            answer.text()
        );
        says_nothing(zora, listing.name.as_str(), &answer.text());
        let mut answer = answer.json();
        scrub(&mut answer);
        seen.push(answer);
    }
    seen
}

async fn more_tells_nothing(
    app: &corlith_kernel::App,
    story: &Entity,
    zora: &Entity,
    place: &Entity,
) {
    let ctx = app.context();
    let paths = more_ways(ctx, place.id).await;
    role(ctx, "lister", &["admin.access", "listings.administer"]).await;
    user(ctx, "lister", &["lister"]).await;
    let mut anyone = visitor(app).await;
    let mut lister = login(app, "lister").await;
    let mut root = login(app, "root").await;
    let mut before = Vec::new();
    for path in &paths {
        let seen = sent(&mut anyone, path).await;
        says_nothing(zora, path, &seen.to_string());
        before.push((seen, sent(&mut root, path).await));
    }
    let outside_before = outside(&mut anyone, zora).await;
    let previews_before = previews(ctx, &mut lister, zora).await;
    change(ctx, story, &story.title, true, json!({ "author": null })).await;
    let mut told = 0;
    for (path, (seen, full)) in paths.iter().zip(before) {
        assert_eq!(seen, sent(&mut anyone, path).await, "{path} tells of her");
        told += usize::from(full != sent(&mut root, path).await);
    }
    // Most of the questions have an answer, which whoever may see her gets.
    assert!(told * 2 > paths.len(), "{told} of {}", paths.len());
    assert_eq!(outside_before, outside(&mut anyone, zora).await, "outside");
    let after = previews(ctx, &mut lister, zora).await;
    for (before, after) in previews_before.iter().zip(&after) {
        assert_eq!(before, after, "a preview tells its author of her");
    }
}

async fn library(ctx: &AppContext, zora_published: bool) -> (Entity, Entity, Entity, Entity) {
    let ada = create(
        ctx,
        PERSON,
        "Ada",
        true,
        json!({ "bio": "poet", "born": "1815-12-10T00:00:00Z",
            "about": { "value": "An *early* one", "format": "plain" } }),
    )
    .await;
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
            json!({ "author": ada.id, "rating": rating, "kind": "essay" }),
        )
        .await;
    }
    let beta = create(
        ctx,
        STORY,
        "Beta",
        true,
        json!({ "author": zora.id, "rating": 9, "kind": "novel" }),
    )
    .await;
    create(ctx, STORY, "Aardvark", true, json!({})).await;
    (ada, zora, beta, place)
}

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
async fn more_ways_tell_nothing_of_an_unpublished_item(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, beta, place) = library(ctx, false).await;
    more_tells_nothing(&app, &beta, &zora, &place).await;
}

#[corlith_db::test]
async fn more_ways_tell_nothing_of_an_item_an_access_hook_hides(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, beta, place) = library(ctx, true).await;
    hide(ctx, "person", "Zora");
    more_tells_nothing(&app, &beta, &zora, &place).await;
}

/// The term a named item names is hidden, not the item: its place is asked of nobody.
#[corlith_db::test]
async fn a_hidden_term_of_a_named_item_is_not_chosen_by(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, _, place) = library(ctx, true).await;
    define(
        ctx,
        "placed",
        json!({ "visitor_filters": [
            { "key": "p", "label": "P", "through": "author", "on": "field", "field": "place", "op": "eq" },
            { "key": "ps", "label": "Ps", "through": "author", "on": "field", "field": "place", "op": "in" },
        ], "show": { "style": "fields", "fields": [{ "through": "author", "field": "place" }] } }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, &format!("/placed?p={}", place.id)).await;
    assert_eq!(shown["results"]["total"], json!(1), "{shown}");
    change(ctx, &place, "Zanzibar", false, json!({})).await;
    let all = sent(&mut anyone, "/placed").await;
    assert!(
        !all.to_string().to_lowercase().contains("zanzibar"),
        "{all}"
    );
    assert!(!all.to_string().contains(&place.id.to_string()), "{all}");
    for query in [format!("p={}", place.id), format!("ps={}", place.id)] {
        let chosen = sent(&mut anyone, &format!("/placed?{query}")).await;
        assert_eq!(chosen["results"]["total"], json!(0), "{query}: {chosen}");
        // As an id nobody has.
        let nobody = sent(
            &mut anyone,
            &format!(
                "/placed?{}={}",
                query.split('=').next().expect("key"),
                Uuid::now_v7()
            ),
        )
        .await;
        assert_eq!(chosen["results"], nobody["results"], "{query}");
    }
    // And it is no longer a place of hers that anything shows.
    change(ctx, &zora, "Zora", true, json!({ "place": null })).await;
    let without = sent(&mut anyone, "/placed").await;
    assert_eq!(all, without);
}

async fn french(ctx: &AppContext) {
    let mut settings = ctx.languages.settings().await.expect("languages");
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
}

/// A translation of a named item that the visitor may not view is neither a group's name, nor a
/// column, nor what a list is ordered by, in its language.
#[corlith_db::test]
async fn a_hidden_translation_of_a_named_item_is_not_shown(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    french(ctx).await;
    types(ctx).await;
    let (_, zora, _, _) = library(ctx, true).await;
    let root = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let version = |published: bool| EntityEdit {
        title: "Aaron le cache".to_owned(),
        published,
        fields: serde_json::Map::new(),
    };
    let secret = translation::add(ctx, &root, zora.id, "fr", None, version(false))
        .await
        .expect("translated");
    for (called, extra) in [
        ("t_groups", json!({ "groups": { "field": "author" } })),
        (
            "t_columns",
            json!({ "sort": [{ "through": "author", "by": "title" }, { "by": "title" }],
                "show": { "style": "fields", "fields": [{ "through": "author" }, { "through": "author", "field": "bio" }] } }),
        ),
        (
            "t_named",
            only(through(
                json!({ "on": "title", "op": "contains", "value": "aaron" }),
            )),
        ),
    ] {
        define(ctx, called, extra).await;
    }
    let paths = ["/fr/t-groups", "/fr/t-columns", "/fr/t-named"];
    let mut anyone = visitor(&app).await;
    let mut before = Vec::new();
    for path in paths {
        let shown = sent(&mut anyone, path).await;
        let text = shown.to_string().to_lowercase();
        assert!(
            !text.contains("aaron") && !text.contains("xylophone"),
            "{path}: {shown}"
        );
        assert!(!text.contains(&secret.id.to_string()), "{path}: {shown}");
        before.push(shown);
    }
    // The order is the one of what the visitor reads: Ada before Zora.
    let titles: Vec<&str> = before[1]["results"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect();
    assert_eq!(titles, ["Alpha", "Gamma", "Beta", "Aardvark"]);
    // Once it is public it is what the French pages show: the test would see it.
    let stored = ctx.entities.get_raw(secret.id).await.expect("stored");
    translation::save(
        ctx,
        &root,
        secret.id,
        stored.revision_id,
        version(true),
        false,
    )
    .await
    .expect("published");
    let shown = sent(&mut anyone, "/fr/t-groups").await;
    assert!(shown.to_string().contains("Aaron le cache"), "{shown}");
}

fn png() -> Vec<u8> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        let typed = [&kind[..], data].concat();
        let mut crc = flate2::Crc::new();
        crc.update(&typed);
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut rows = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    for _ in 0..8 {
        let mut row = vec![0_u8];
        row.extend(std::iter::repeat_n(0x80_u8, 16 * 3));
        rows.write_all(&row).expect("written");
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [16_u32.to_be_bytes(), 8_u32.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &rows.finish().expect("packed"));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The sample of the renditions page is never a private picture, and a private picture's
/// renditions are served to nobody who may not read the file, whatever the renditions become.
#[corlith_db::test]
async fn a_private_picture_is_neither_the_sample_nor_served_in_a_rendition(db: Db) {
    use corlith_kernel::media::{MEDIA_ADMINISTER, MEDIA_UPLOAD, NewUpload};
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "librarian", &["admin.access", MEDIA_ADMINISTER]).await;
    role(ctx, "uploader", &["admin.access", MEDIA_UPLOAD]).await;
    user(ctx, "librarian", &["librarian"]).await;
    let owner = user(ctx, "uploader", &["uploader"]).await;
    let who = ctx.access.principal_for(Some(owner.id)).await.expect("who");
    let private = ctx
        .media
        .upload(
            ctx,
            &who,
            &Actor::principal(&who),
            None,
            NewUpload {
                filename: "payroll-secret.png".to_owned(),
                declared_type: None,
                visibility: corlith_media::Visibility::Private,
            },
            png().as_slice(),
        )
        .await
        .expect("uploaded");
    let mut librarian = login(&app, "librarian").await;
    let card = json!({ "name": "card", "label": "Card",
        "operations": [{ "op": "scale", "width": 4 }], "format": null, "quality": 70 });
    let made = send(
        &mut librarian,
        Method::POST,
        "/admin/media/renditions",
        card,
        "/admin/media/new-rendition",
    )
    .await;
    assert_redirect(&made, 302, "/admin/media/renditions");
    for path in [
        "/admin/media/renditions",
        "/admin/media/renditions/card",
        "/admin/media/new-rendition",
    ] {
        let shown = librarian.inertia_get(path).await;
        assert_eq!(shown.status, StatusCode::OK, "{path}");
        let text = shown.text();
        assert!(
            !text.contains("payroll-secret") && !text.contains(&private.id.to_string()),
            "{path}: {text}"
        );
    }
    let view = ctx.media.view_now(&private).await.expect("view");
    let mut anyone = visitor(&app).await;
    for (name, url) in &view.renditions {
        let path = url.as_str();
        let path = path
            .find("//")
            .and_then(|at| {
                path[at + 2..]
                    .find('/')
                    .map(|slash| &path[at + 2 + slash..])
            })
            .unwrap_or(path);
        // The address is a signed one that ends: whoever was shown the page has it for a while.
        assert!(path.contains("expires=") && path.contains("sig="), "{url}");
        // With the expiry and signature cut off, with a later expiry, and for another rendition.
        let bare = path.split('?').next().expect("a path");
        let answer = anyone.get(bare).await;
        assert_ne!(
            answer.status,
            StatusCode::OK,
            "{name} at {bare} is served to a visitor"
        );
        let later = path.replace("expires=1", "expires=2");
        assert_ne!(anyone.get(&later).await.status, StatusCode::OK, "{later}");
        let other = if name == "card" { "medium" } else { "card" };
        let swapped = path.replace(&format!("/{name}/"), &format!("/{other}/"));
        assert_ne!(
            anyone.get(&swapped).await.status,
            StatusCode::OK,
            "{swapped}"
        );
    }
}

/// What somebody who may view a hidden named item was sent is never what the next reader gets:
/// pages, the piece of a zone, the feed and the web API, asked for by the administrator first.
#[corlith_db::test]
async fn what_one_reader_was_sent_is_not_sent_to_the_next(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    admin(ctx).await;
    types(ctx).await;
    let (_, zora, _, _) = library(ctx, false).await;
    role(ctx, "lister", &["admin.access", "listings.administer"]).await;
    user(ctx, "lister", &["lister"]).await;
    let by_author =
        json!([{ "through": "author", "by": "title", "descending": true }, { "by": "title" }]);
    for (called, extra) in [
        (
            "c_groups",
            json!({ "groups": { "field": "author", "order": "count" } }),
        ),
        (
            "c_columns",
            json!({ "api": true, "sort": by_author, "page": { "path": "/c-columns", "title": "C", "feed": "atom" },
                "show": { "style": "fields", "fields": [{ "through": "author" }, { "through": "author", "field": "bio" }] } }),
        ),
        (
            "c_of",
            only(through(
                json!({ "on": "field", "field": "bio", "op": "eq", "value": "zebra" }),
            )),
        ),
    ] {
        define(ctx, called, extra).await;
    }
    let placements = serde_json::from_value(json!({ "placements": [
        { "id": "by", "zone": "footer", "piece": { "kind": "listing", "listing": "c_groups", "limit": 5 } },
    ] }))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::testing_operator(), placements)
        .await
        .expect("placed");
    let paths = [
        "/c-groups",
        "/c-columns",
        "/c-of",
        "/",
        "/c-columns/feed",
        "/api/v1/listings/c_columns/items",
    ];
    let mut root = login(&app, "root").await;
    let mut lister = login(&app, "lister").await;
    let mut anyone = visitor(&app).await;
    let mut other = visitor(&app).await;
    for round in 0..2 {
        for path in paths {
            let full = root.get(path).await;
            assert_eq!(full.status, StatusCode::OK, "{path}");
            // The feed is a visitor's whoever asks; everything else shows the administrator more.
            let feed = path.ends_with("/feed");
            let more = full.text().contains("Zora")
                || full.text().contains(&zora.id.to_string())
                || full.text().contains("Beta") && path == "/c-of";
            assert_eq!(more, !feed, "{path}: {}", full.text());
            for (who, client) in [
                ("lister", &mut lister),
                ("anyone", &mut anyone),
                ("other", &mut other),
            ] {
                let seen = client.get(path).await;
                assert_eq!(seen.status, StatusCode::OK, "{path}");
                let text = seen.text();
                says_nothing(&zora, &format!("{path} to {who} in round {round}"), &text);
                if path.starts_with("/api") {
                    assert!(text.contains("\"editable\":false"), "{who}: {text}");
                }
            }
        }
    }
}

/// A setting no presenter or input declares, and a rendition that is not there, are stored by
/// neither the page nor an import.
#[corlith_db::test]
async fn a_setting_nobody_declares_is_not_stored(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")))
        .with_field(FieldDefinition::new(name("note"), "Note", name("text")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
    let mut root = login(&app, "root").await;
    let document = "presentation.content.album.full";
    let page_path = "/admin/structure/content/album/presentations/full";
    let component = |field: &str, presenter: &str, settings: Value| json!({ "field": field, "presenter": presenter, "settings": settings, "label": "none" });
    for (what, components) in [
        (
            "an undeclared setting",
            json!([component(
                "cover",
                "image",
                json!({ "rendition": "medium", "onerror": "alert(1)" })
            )]),
        ),
        (
            "a rendition that is not there",
            json!([component(
                "cover",
                "image",
                json!({ "rendition": "nowhere" })
            )]),
        ),
        (
            "a rendition that is no name",
            json!([component(
                "cover",
                "image",
                json!({ "rendition": "../../etc/passwd" })
            )]),
        ),
        (
            "a rendition that is no text",
            json!([component(
                "cover",
                "image",
                json!({ "rendition": { "name": "medium" } })
            )]),
        ),
        (
            "a setting of another presenter",
            json!([component("note", "plain", json!({ "rendition": "medium" }))]),
        ),
        (
            "a number out of bounds",
            json!([component(
                "note",
                "plain",
                json!({ "max_chars": 4_000_000_000_u64 })
            )]),
        ),
    ] {
        let body = json!({ "label": "Full", "components": components });
        let answer = send(&mut root, Method::PUT, page_path, body.clone(), page_path).await;
        let stored = ctx.config.get(document).await.expect("read");
        assert!(
            stored.is_none(),
            "{what} was stored by the page ({}): {stored:?}",
            answer.status
        );
        // The same by an import.
        let dir = tempfile::tempdir().expect("dir");
        let mut imported = body;
        imported["entity_type"] = json!("content");
        imported["subtype"] = json!("album");
        imported["name"] = json!("full");
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            imported.to_string(),
        )
        .expect("written");
        let documents = corlith_kernel::config_transfer::Documents::from_dir(dir.path());
        let answer = match documents {
            Ok(documents) => corlith_kernel::governance::import_config_in(
                ctx,
                &Actor::testing_operator(),
                documents,
                false,
                &corlith_kernel::governance::ImportScope::Only([document.to_owned()].into()),
            )
            .await
            .map(|summary| format!("{summary:?}")),
            Err(error) => Err(error),
        };
        let stored = ctx.config.get(document).await.expect("read");
        assert!(
            stored.is_none(),
            "{what} was stored by an import ({answer:?}): {stored:?}"
        );
    }
    // What is declared is taken.
    let fine = json!({ "label": "Full", "components": [component("cover", "image", json!({ "rendition": "medium" }))] });
    let answer = send(&mut root, Method::PUT, page_path, fine, page_path).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.text());
    assert!(ctx.config.get(document).await.expect("read").is_some());
}

/// BZ3, the menus and the sitemap: neither leads to an item an access hook hides.
#[corlith_db::test]
async fn bz3_menus_and_the_sitemap_name_no_item_an_access_hook_hides(db: Db) {
    use corlith_paths::menu::{LinkTarget, MenuLink};
    let app = app(db).await;
    let ctx = app.context();
    pattern(ctx, "at-{title}").await;
    let open = article(ctx, "Open", true, None).await;
    let held = article(ctx, "Embargoed", true, None).await;
    let link = |id: &str, item: Uuid| MenuLink {
        id: id.into(),
        title: String::new(),
        target: LinkTarget::Item { id: item },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main navigation",
        vec![link("open", open.id), link("held", held.id)],
    )
    .await
    .expect("menu");
    let mut anyone = visitor(&app).await;
    let mut told = async || {
        let shown = anyone.get("/at-open").await;
        assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
        let menu = shown.page().props["layout"]["menus"]["main"].to_string();
        let sitemap = anyone.get("/sitemap/1.xml").await;
        assert_eq!(sitemap.status, StatusCode::OK, "{}", sitemap.text());
        (menu, sitemap.text())
    };
    let (menu, sitemap) = told().await;
    assert!(menu.contains("Embargoed") && sitemap.contains("/at-embargoed"));
    embargo(ctx);
    let (menu, sitemap) = told().await;
    assert!(menu.contains("Open") && sitemap.contains("/at-open"));
    assert!(!menu.contains("mbargoed"), "{menu}");
    assert!(!sitemap.contains("mbargoed"), "{sitemap}");
}

/// The counts in the records of a regeneration of three addresses, during which the waiting
/// records are carried into the log: by the process that runs it, or by `another`.
async fn counts_of_a_run_carried_meanwhile(db: Db, another: bool) -> Vec<u64> {
    let other = app(db.clone()).await;
    let app = app(db).await;
    let ctx = app.context();
    pattern(ctx, "posts/{title}").await;
    for title in ["Apple", "Pear", "Plum"] {
        article(ctx, title, true, None).await;
    }
    pattern(ctx, "news/{title}").await;
    let carrier = if another { other.context() } else { ctx }.downgrade();
    ctx.hooks.register(
        "path_alias.content.generate".to_owned(),
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let carrier = carrier.clone();
            async move {
                if payload["title"] == json!("Pear")
                    && let Some(carrier) = carrier.upgrade()
                {
                    corlith_kernel::revisions::carry_out(&carrier).await?;
                }
                Ok(payload)
            }
        }),
    );
    let operator = Actor::testing_operator();
    corlith_kernel::paths::enqueue_regenerate(ctx, &operator, "content", "article")
        .await
        .expect("queued");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    records(ctx, "paths.alias.regenerate")
        .await
        .iter()
        .filter_map(|entry| entry.summary["changed"].as_u64())
        .collect()
}

/// BZ5: another instance carries the waiting records into the log while a run goes on. What the
/// run changes afterwards is counted in another record: the counts add up.
#[corlith_db::test]
async fn bz5_a_record_carried_while_its_run_goes_on_loses_no_count(db: Db) {
    let counts = counts_of_a_run_carried_meanwhile(db, true).await;
    assert_eq!(counts.iter().sum::<u64>(), 3, "{counts:?}");
    assert!(
        counts.len() > 1,
        "one before the carry, one after: {counts:?}"
    );
}

/// BZ5: the process that runs it leaves the run's record alone until it ended: it is one.
#[corlith_db::test]
async fn bz5_a_run_is_one_record_though_others_are_carried_meanwhile(db: Db) {
    let counts = counts_of_a_run_carried_meanwhile(db, false).await;
    assert_eq!(counts, [3]);
}

/// BZ5, the job that follows a term: stopped half-way, what it changed is recorded.
#[corlith_db::test]
async fn bz5_a_follow_job_that_is_stopped_has_recorded_what_it_changed(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.jobs.timeout_secs = 2)
    })
    .await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    corlith_kernel::terms::create_set(ctx, &operator, name("topics"), "Topics", "")
        .await
        .expect("set");
    corlith_kernel::paths::save_pattern(
        ctx,
        &operator,
        "term",
        "topics",
        "{parents}/{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner.run_due().await.expect("runs");
    let top = create(ctx, ("term", "topics"), "Fruit", true, json!({})).await;
    for title in ["Apple", "Pear"] {
        let below = json!({ corlith_kernel::terms::PARENT_FIELD: top.id });
        create(ctx, ("term", "topics"), title, true, below).await;
    }
    runner.run_due().await.expect("runs");
    let before = records(ctx, "paths.alias.follow").await.len();
    // The second of the two never ends.
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    ctx.hooks.register(
        "path_alias.term.generate".to_owned(),
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let counted = Arc::clone(&counted);
            async move {
                if payload["title"] != json!("Plants") && counted.fetch_add(1, Ordering::SeqCst) > 0
                {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                Ok(payload)
            }
        }),
    );
    change(ctx, &top, "Plants", true, json!({})).await;
    let report = runner.run_due().await.expect("runs");
    assert_eq!(report.timed_out, 1, "{report:?}");
    let follows = records(ctx, "paths.alias.follow").await;
    let told: Vec<&Value> = follows[before..]
        .iter()
        .map(|entry| &entry.summary["changed"])
        .collect();
    assert_eq!(
        told,
        [&json!(1)],
        "one address was changed before it was stopped"
    );
}

/// BZ6: an address that is pinned where it is, or let go to follow the pattern again, is recorded.
#[corlith_db::test]
async fn bz6_who_decides_about_an_address_is_recorded_though_the_path_stays(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root_id = admin(ctx).await.id.to_string();
    pattern(ctx, "{title}").await;
    let item = article(ctx, "Apple", true, None).await;
    let mut root = login(&app, "root").await;
    for (manual, path) in [(true, "/apple"), (true, "/apple"), (false, ""), (false, "")] {
        let typed = json!({ "path": { "manual": manual, "alias": path } });
        form_edit(&mut root, ctx, item.id, "Apple", typed).await;
    }
    let made = records(ctx, "paths.alias.update").await;
    let told: Vec<Value> = made
        .iter()
        .map(|entry| {
            let of = &entry.summary;
            assert_eq!(of["after"], json!("/apple"), "{of}");
            json!([of["before"], of["manual_before"], of["manual"]])
        })
        .collect();
    assert_eq!(
        told,
        [
            json!([null, null, false]),
            json!(["/apple", false, true]),
            json!(["/apple", true, false]),
        ],
        "a save that leaves both as they are is no record"
    );
    assert_eq!(made[1].actor_id.as_deref(), Some(root_id.as_str()));
}

/// BZ7: the record of a deletion says that redirects and page metadata went with it.
#[corlith_db::test]
async fn bz7_the_record_of_a_deletion_says_what_went_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "{title}").await;
    let mut root = login(&app, "root").await;
    let item = article(ctx, "Apple", true, None).await;
    for path in ["/pear", "/plum"] {
        let more = json!({ "path": { "manual": true, "alias": path },
            "meta": { "title": "Kept quiet", "description": "", "noindex": false } });
        form_edit(&mut root, ctx, item.id, "Apple", more).await;
    }
    let plain = article(ctx, "Plain", true, None).await;
    // No address of its own, but metadata.
    let bare = article(ctx, "Bare", false, None).await;
    let meta = json!({ "meta": { "title": "", "description": "", "noindex": true } });
    form_edit(&mut root, ctx, bare.id, "Bare", meta).await;
    let nothing = article(ctx, "Nothing", false, None).await;
    for id in [item.id, plain.id, bare.id, nothing.id] {
        ctx.entities.delete(id).await.expect("deleted");
    }
    let told: Vec<Value> = records(ctx, "paths.alias.delete")
        .await
        .iter()
        .map(|entry| {
            let of = &entry.summary;
            assert!(!of.to_string().contains("Kept quiet"), "{of}");
            json!([entry.target, of["path"], of["redirects"], of["metadata"]])
        })
        .collect();
    assert_eq!(
        told,
        [
            json!([item.id, "/plum", 2, true]),
            json!([plain.id, "/plain", 0, false]),
            json!([bare.id, null, 0, true]),
        ]
    );
}

/// BZ9: items the viewer may not view take no place among the five a column shows.
#[corlith_db::test]
async fn bz9_hidden_items_take_no_place_in_a_column(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    types(ctx).await;
    let mut topics = Vec::new();
    for number in 0..12 {
        let title = format!("Topic {number:02}");
        let open = number >= 5;
        topics.push(
            create(ctx, ("term", "topics"), &title, open, json!({}))
                .await
                .id,
        );
    }
    create(ctx, STORY, "Alpha", true, json!({ "topic": topics })).await;
    define(
        ctx,
        "topical",
        json!({ "show": { "style": "fields", "fields": [{ "through": "topic" }] } }),
    )
    .await;
    let mut anyone = visitor(&app).await;
    let shown = sent(&mut anyone, "/topical").await.to_string();
    let named: Vec<usize> = (0..12)
        .filter(|number| shown.contains(&format!("Topic {number:02}")))
        .collect();
    assert_eq!(named, [5, 6, 7, 8, 9], "{shown}");
}
