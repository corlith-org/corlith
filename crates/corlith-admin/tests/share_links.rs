//! Links that share a preview of an item, through the whole HTTP stack. Attacks first: reading
//! by a link what its maker or a visitor may not, keeping a link alive after it should have
//! ended, guessing one, learning from a refusal, and finding an address where it is not told.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{User, UserStatus};
use corlith_cache::ManualClock;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::inertia::Page;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::editorial::PUBLISHING_ADMINISTER;
use corlith_kernel::editorial::share::{
    self, FAILURES_PER_MINUTE, LINKS, MAX_PER_ITEM, PUBLISHING_SHARE_PREVIEWS,
};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor, AuditQuery, audit_log};
use corlith_kernel::media::NewUpload;
use corlith_kernel::stages::items::{MoveRequest, Version};
use corlith_kernel::{App, AppContext, EntityEdit};
use corlith_media::Visibility;
use serde_json::{Map, Value, json};
use uuid::Uuid;

const EDITOR: [&str; 7] = [
    "admin.access",
    "content.story.create",
    "content.story.edit_any",
    "content.story.delete_any",
    "content.view_published",
    "content.view_unpublished",
    PUBLISHING_SHARE_PREVIEWS,
];

struct Site {
    app: App,
    ctx: AppContext,
    clock: Arc<ManualClock>,
    /// Holds [`EDITOR`].
    ada: User,
    root: User,
}

impl Site {
    async fn new(db: Db) -> Self {
        let clock = ManualClock::new(chrono::Utc::now());
        let kept = clock.clone();
        let app = app_with(db, |builder| {
            builder
                .clock(kept)
                .settings(|settings| settings.api.enabled = true)
        })
        .await;
        let ctx = app.context().clone();
        let story = Subtype::new(name("content"), name("story"), "Story")
            .with_field(FieldDefinition::new(name("body"), "Body", name("text")))
            .with_field(FieldDefinition::new(name("secret"), "Secret", name("text")))
            .with_field(FieldDefinition::new(name("odd"), "Odd", name("text")))
            .with_field(FieldDefinition::new(name("paper"), "Paper", name("file")))
            .with_field(
                FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                    .settings(json!({ "target_type": "content", "on_delete": "set_null" })),
            );
        ctx.entity_access
            .create_subtype(&Actor::testing_operator(), story)
            .await
            .expect("subtype");
        role(&ctx, "sharer", &EDITOR).await;
        let root = admin(&ctx).await;
        let ada = user(&ctx, "ada", &["sharer"]).await;
        Self {
            app,
            ctx,
            clock,
            ada,
            root,
        }
    }

    async fn item(&self, title: &str, published: bool, fields: Value) -> Entity {
        let root = self.ctx.access.principal_for(Some(self.root.id)).await;
        let edit = edit(title, published, fields);
        self.ctx
            .entity_access
            .create(&root.expect("root"), name("content"), name("story"), edit)
            .await
            .expect("item")
    }

    async fn save(&self, id: Uuid, title: &str, published: bool) {
        let root = self.ctx.access.principal_for(Some(self.root.id)).await;
        let stored = self.ctx.entities.get_raw(id).await.expect("stored");
        let edit = edit(title, published, json!({ "body": "words" }));
        self.ctx
            .entity_access
            .update(&root.expect("root"), id, stored.revision_id, edit)
            .await
            .expect("saved");
    }

    /// A link to `item` that `client` makes on its page, for `days`.
    async fn link(&self, client: &mut TestClient, item: Uuid, days: i64) -> String {
        let page = made(client, item, days).await;
        page.props["created"]["address"]
            .as_str()
            .unwrap_or_else(|| panic!("{:?}", page.props["created"]))
            .to_owned()
    }

    async fn stored(&self) -> i64 {
        let (count,): (i64,) = self
            .ctx
            .db
            .fetch_one(
                &Query::select()
                    .expr(corlith_db::sea_query::Func::count(Expr::col("id")))
                    .from(LINKS)
                    .to_owned(),
            )
            .await
            .expect("counted");
        count
    }

    async fn audited(&self) -> Vec<Value> {
        let query = AuditQuery {
            action: Some("content.preview_link".into()),
            limit: 200,
            ..AuditQuery::default()
        };
        let log = audit_log(&self.ctx, &query).await.expect("log");
        let details = log.entries.iter().map(|record| record.summary.clone());
        details.collect()
    }
}

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("fields are an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

fn links_url(item: Uuid) -> String {
    format!("/admin/content/content/{item}/share-links")
}

/// The page [`ask`] asks from.
const FROM: &str = "/admin/scheduled";

async fn ask(client: &mut TestClient, method: Method, url: &str, body: Value) -> TestResponse {
    send(client, method, url, body, FROM).await
}

async fn made(client: &mut TestClient, item: Uuid, days: i64) -> Page {
    let response = client
        .inertia_json(Method::POST, &links_url(item), &json!({ "days": days }))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.page()
}

/// The path and query of `address`.
fn local(address: &str) -> &str {
    let start = address.find("/shared-preview/").expect("a preview address");
    &address[start..]
}

async fn opened(address: &str, client: &mut TestClient) -> TestResponse {
    client.inertia_get(local(address)).await
}

async fn title(site: &Site, address: &str) -> Option<String> {
    let mut visitor = TestClient::new(site.app.router());
    let response = opened(address, &mut visitor).await;
    match response.status {
        StatusCode::OK => response.page().props["entity"]["title"]
            .as_str()
            .map(str::to_owned),
        StatusCode::NOT_FOUND => None,
        other => panic!("{other}: {}", response.text()),
    }
}

/// `field` is hidden from whoever `from` says so of: the holders of a permission, or the others.
fn hide(ctx: &AppContext, field: &'static str, permission: &'static str, from_holders: bool) {
    ctx.hooks.register(
        "entity.content.view_fields",
        "probe",
        0,
        handler_fn(move |payload: Value| async move {
            let context = &payload["context"];
            let holds = context["permissions"]
                .as_array()
                .is_some_and(|held| held.iter().any(|one| one == permission));
            let hidden = context["admin"] != json!(true) && holds == from_holders;
            Ok(if hidden {
                json!({ "hidden": [field] })
            } else {
                json!({ "hidden": [] })
            })
        }),
    );
}

#[corlith_db::test]
async fn a_link_shows_the_draft_as_a_visitor_has_it_and_follows_its_saves(db: Db) {
    let site = Site::new(db).await;
    let draft = site
        .item("Not out", false, json!({ "body": "words" }))
        .await;
    let mut ada = login(&site.app, "ada").await;
    let page = made(&mut ada, draft.id, 3).await;
    assert_eq!(page.component, "Admin/Content/ShareLinks");
    let address = page.props["created"]["address"].as_str().expect("told");
    let token = address.split_once("token=").expect("a token").1;
    assert_eq!(token.len(), 64);

    // Told once: neither the list nor the form, the store nor the log has it again.
    let again = page_of(&mut ada, draft.id).await;
    assert_eq!(again.props["created"], Value::Null);
    let links = again.props["links"].as_array().expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["made_by"], "ada");
    assert_eq!(links[0]["first_opened_at"], Value::Null);
    assert!(!json!(again.props).to_string().contains(token));
    let (digest,): (String,) = site
        .ctx
        .db
        .fetch_one(&Query::select().column("digest").from(LINKS).to_owned())
        .await
        .expect("stored");
    assert_ne!(digest, token);

    let mut visitor = TestClient::new(site.app.router());
    let direct = visitor.get(&format!("/content/{}", draft.id)).await;
    assert_eq!(direct.status, StatusCode::NOT_FOUND);
    let mut visitor = TestClient::new(site.app.router());
    let shown = opened(address, &mut visitor).await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    for (header, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-robots-tag", "noindex, nofollow"),
    ] {
        assert_eq!(shown.header(header), Some(value), "{header}");
    }
    assert!(shown.header_all("set-cookie").is_empty());
    let page = shown.page();
    assert_eq!(page.component, "Site/Entity");
    assert_eq!(page.props["entity"]["title"], "Not out");
    let until = page.props["shared_preview"]["until"].as_str();
    let until = chrono::DateTime::parse_from_rfc3339(until.expect("until")).expect("a time");
    let left = until.signed_duration_since(corlith_cache::Clock::now(&*site.clock));
    // The store keeps whole microseconds.
    let left = left + chrono::TimeDelta::seconds(1);
    assert_eq!(left.num_days(), 3, "{left}");
    // No part of the page repeats the address but its own.
    assert!(!json!(page.props).to_string().contains(token));

    // Whoever is signed in sees what everybody does: nothing of theirs.
    let mut root = login(&site.app, "root").await;
    let signed_in = opened(address, &mut root).await.page();
    assert_eq!(signed_in.props["entity"], page.props["entity"]);

    site.save(draft.id, "Corrected", false).await;
    assert_eq!(title(&site, address).await.as_deref(), Some("Corrected"));

    // The record: made, and opened once however often it was; no address in it.
    let audited = site.audited().await;
    let count = |what: &str| audited.iter().filter(|one| one["what"] == what).count();
    assert_eq!(
        (count("made"), count("first_opened")),
        (1, 1),
        "{audited:?}"
    );
    assert!(!json!(audited).to_string().contains(token));
    let opened_at = &page_of(&mut ada, draft.id).await.props["links"][0]["first_opened_at"];
    assert!(opened_at.is_string());
}

async fn page_of(client: &mut TestClient, item: Uuid) -> Page {
    page(client, &links_url(item), "Admin/Content/ShareLinks").await
}

#[corlith_db::test]
async fn attack_a_link_shows_no_field_its_maker_or_a_visitor_may_not_see(db: Db) {
    let site = Site::new(db).await;
    // Hidden from every visitor; and one only the maker's own role may not see.
    hide(&site.ctx, "secret", "content.story.edit_any", false);
    hide(&site.ctx, "odd", "content.story.edit_any", true);
    let hidden = site.item("Hidden draft", false, json!({})).await;
    let public = site.item("Public one", true, json!({})).await;
    let fields = |related: Uuid| {
        json!({
            "body": "for all",
            "secret": "kept from visitors",
            "odd": "kept from the maker",
            "related": related,
        })
    };
    let first = site.item("First", false, fields(hidden.id)).await;
    let second = site.item("Second", false, fields(public.id)).await;
    let mut ada = login(&site.app, "ada").await;
    for (item, referred, told) in [
        (&first, "Hidden draft", false),
        (&second, "Public one", true),
    ] {
        let address = site.link(&mut ada, item.id, 7).await;
        let mut visitor = TestClient::new(site.app.router());
        let shown = opened(&address, &mut visitor).await;
        let text = json!(shown.page().props).to_string();
        assert!(text.contains("for all"), "{text}");
        assert!(!text.contains("kept from visitors"), "{text}");
        assert!(!text.contains("kept from the maker"), "{text}");
        assert_eq!(text.contains(referred), told, "{referred}: {text}");
    }
}

#[corlith_db::test]
async fn attack_a_link_opens_only_the_private_files_its_page_shows(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let mut files = Vec::new();
    for words in ["the plan", "another"] {
        let upload = NewUpload {
            filename: "secret.txt".into(),
            declared_type: None,
            visibility: Visibility::Private,
        };
        let actor = Actor::unattended(site.root.id);
        let stored = ctx
            .media
            .upload(ctx, &root, &actor, None, upload, words.as_bytes())
            .await;
        files.push(stored.expect("uploads").id);
    }
    let fields = json!({ "paper": { "file_id": files[0] } });
    let draft = site.item("With a paper", false, fields).await;
    let mut admin = login(&site.app, "root").await;
    let address = site.link(&mut admin, draft.id, 7).await;
    let mut visitor = TestClient::new(site.app.router());
    let page = opened(&address, &mut visitor).await.page();
    let own = page.props["media"][files[0].to_string()]["url"]
        .as_str()
        .expect("an address")
        .to_owned();
    assert!(own.starts_with("/shared-preview/item/files/"), "{own}");
    let served = visitor.get(&own).await;
    assert_eq!(served.text(), "the plan");
    assert_eq!(served.header("cache-control"), Some("no-store"));
    assert_eq!(served.header("referrer-policy"), Some("no-referrer"));
    let (path, _) = own.split_once('?').expect("a token");
    for refused in [
        path.to_owned(),
        format!("/files/{}", files[0]),
        own.replace(&files[0].to_string(), &files[1].to_string()),
        own.replace(&files[0].to_string(), "nothing"),
    ] {
        let status = visitor.get(&refused).await.status;
        assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    }
    let mut ada = login(&site.app, "ada").await;
    let gone = ask(&mut ada, Method::DELETE, &links_url(draft.id), json!({})).await;
    assert!(gone.status.is_redirection(), "{}", gone.text());
    assert_eq!(visitor.get(&own).await.status, StatusCode::NOT_FOUND);
}

/// Each way a link ends, and that the answer never says which.
#[corlith_db::test]
async fn attack_an_ended_link_shows_nothing_and_never_says_why(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let mut ada = login(&site.app, "ada").await;
    let mut ended = vec![
        "/shared-preview/item".to_owned(),
        "/shared-preview/item?token=".to_owned(),
        "/shared-preview/item?token=%ff".to_owned(),
        format!("/shared-preview/item?token={}", "ab".repeat(32)),
    ];

    // One withdrawn, the other of the same item not.
    let draft = site.item("Withdrawn", false, json!({})).await;
    let (first, second) = (
        site.link(&mut ada, draft.id, 7).await,
        site.link(&mut ada, draft.id, 7).await,
    );
    let listed = page_of(&mut ada, draft.id).await;
    let older = listed.props["links"][1]["id"].as_str().expect("an id");
    let one = format!("{}/{older}", links_url(draft.id));
    let done = ask(&mut ada, Method::DELETE, &one, json!({})).await;
    assert_redirect(&done, 303, &links_url(draft.id));
    let shown = [title(&site, &first).await, title(&site, &second).await];
    assert_eq!(shown.iter().flatten().count(), 1, "one of them is left");
    ask(&mut ada, Method::DELETE, &links_url(draft.id), json!({})).await;
    ended.extend([first, second]);

    // The item published: also a later draft of it is not shown.
    let draft = site.item("Published", false, json!({})).await;
    let link = site.link(&mut ada, draft.id, 7).await;
    site.save(draft.id, "Published", true).await;
    assert_eq!(title(&site, &link).await, None);
    site.save(draft.id, "Taken back", false).await;
    assert_eq!(title(&site, &link).await, None);
    // Should its row be left behind, what is public is not shown by it either.
    let public = site.item("Public", true, json!({})).await;
    let other = site.item("Other", false, json!({})).await;
    let left = site.link(&mut ada, other.id, 7).await;
    let moved = Query::update()
        .table(LINKS)
        .value("item", public.id)
        .and_where(Expr::col("item").eq(other.id))
        .to_owned();
    ctx.db.execute(&moved).await.expect("moved");
    assert_eq!(title(&site, &left).await, None);
    ended.push(link);

    // The item deleted.
    let draft = site.item("Deleted", false, json!({})).await;
    let link = site.link(&mut ada, draft.id, 7).await;
    let row = ctx.entities.get_raw(draft.id).await.expect("row");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    ctx.entity_access
        .delete(&root.expect("root"), row.id)
        .await
        .expect("deleted");
    assert_eq!(title(&site, &link).await, None);
    ended.push(link);

    // Its time over.
    let draft = site.item("Over", false, json!({})).await;
    let link = site.link(&mut ada, draft.id, 1).await;
    site.clock.advance(Duration::from_secs(23 * 60 * 60));
    assert!(title(&site, &link).await.is_some());
    site.clock.advance(Duration::from_secs(60 * 60));
    assert_eq!(title(&site, &link).await, None);
    ended.push(link);

    // The API token it was made with revoked.
    let kind = name("content");
    let ada_now = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada_now = ada_now.expect("ada");
    let ada_actor = Actor::unattended(site.ada.id);
    let new = NewToken {
        owner: site.ada.id,
        name: "own".into(),
        scopes: Some(EDITOR.map(str::to_owned).to_vec()),
        expires_in_days: None,
    };
    let token = api_tokens::create(ctx, &operator, new)
        .await
        .expect("token");
    let by_token = call_tool(
        &site.app,
        token.token.expose(),
        "content.share_preview",
        &json!({ "type": "story", "id": draft.id }),
    )
    .await;
    let answer = by_token.json();
    let link = found(&answer, "address").unwrap_or_else(|| panic!("{answer}"));
    assert!(title(&site, &link).await.is_some());
    api_tokens::revoke(ctx, &operator, token.record.id)
        .await
        .expect("revoked");
    assert_eq!(title(&site, &link).await, None);
    ended.push(link);

    // Its maker may not see the item for a time; the permission taken, and given back.
    let link = share::make(
        ctx,
        &ada_now,
        &Actor::unattended(site.ada.id),
        &kind,
        draft.id,
        None,
    )
    .await;
    let link = link.expect("made").address().to_owned();
    assert!(title(&site, &link).await.is_some());
    let without = |left_out: &str| {
        let held = EDITOR.into_iter().filter(|one| *one != left_out);
        held.collect::<Vec<_>>()
    };
    let gate = corlith_auth::testing::authorized();
    let grant = |held: Vec<&'static str>| {
        let gate = &gate;
        async move {
            let set = ctx.roles.set_permissions(gate, "sharer", held).await;
            set.expect("grants");
        }
    };
    // Who may edit or delete an item may see it: all three go.
    let mut blind = without("content.view_unpublished");
    blind.retain(|one| !one.starts_with("content.story."));
    grant(blind).await;
    assert_eq!(title(&site, &link).await, None);
    grant(EDITOR.to_vec()).await;
    assert!(title(&site, &link).await.is_some());
    grant(without(PUBLISHING_SHARE_PREVIEWS)).await;
    assert_eq!(title(&site, &link).await, None);
    // Nor does whoever was let in before, on what was decided then.
    let stale = share::make(ctx, &ada_now, &ada_actor, &kind, draft.id, None).await;
    assert!(matches!(stale, Err(corlith_core::Error::AccessDenied(_))));
    let stale = share::withdraw(ctx, &ada_now, &ada_actor, &kind, draft.id, None).await;
    assert!(matches!(stale, Err(corlith_core::Error::AccessDenied(_))));
    grant(EDITOR.to_vec()).await;
    assert_eq!(title(&site, &link).await, None, "not again");
    ended.push(link);

    // Its maker's account blocked, and unblocked.
    let link = share::make(
        ctx,
        &ada_now,
        &Actor::unattended(site.ada.id),
        &kind,
        draft.id,
        None,
    )
    .await;
    let link = link.expect("made").address().to_owned();
    for status in [UserStatus::Blocked, UserStatus::Active] {
        governance::set_user_status(ctx, &operator, site.ada.id, status)
            .await
            .expect("changed");
    }
    assert_eq!(title(&site, &link).await, None);
    ended.push(link);
    let link = share::make(
        ctx,
        &ada_now,
        &Actor::unattended(site.ada.id),
        &kind,
        draft.id,
        None,
    )
    .await;
    let link = link.expect("made").address().to_owned();
    governance::delete_user(ctx, &operator, site.ada.id)
        .await
        .expect("deleted");
    ended.push(link);
    assert_eq!(site.stored().await, 0, "nothing is left of her links");

    let mut answers = Vec::new();
    for address in &ended {
        let mut visitor = TestClient::new(site.app.router());
        let response = opened(address, &mut visitor).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{address}");
        assert_eq!(response.header("cache-control"), Some("no-store"));
        assert!(response.header_all("set-cookie").is_empty());
        let page = response.page();
        answers.push((page.component, json!(page.props)));
    }
    for (address, answer) in ended.iter().zip(&answers) {
        assert_eq!(answer, &answers[0], "{address}");
    }
}

/// The text under `key` anywhere in `value`.
fn found(value: &Value, key: &str) -> Option<String> {
    match value {
        Value::Object(map) => map
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| map.values().find_map(|inner| found(inner, key))),
        Value::Array(all) => all.iter().find_map(|inner| found(inner, key)),
        _ => None,
    }
}

async fn call_tool(app: &App, token: &str, tool: &str, input: &Value) -> TestResponse {
    let request = corlith_http::testing::request(Method::POST, &format!("/api/v1/tools/{tool}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from(input.to_string()))
        .expect("request");
    TestClient::new(app.router()).send(request).await
}

#[corlith_db::test]
async fn attack_guesses_are_throttled_and_a_good_link_answers_no_differently(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let good = site.link(&mut ada, draft.id, 7).await;
    let from = |address: String, peer: &'static str| {
        let router = site.app.router();
        async move {
            let mut request = corlith_http::testing::inertia_get(&address, None)
                .body(axum::body::Body::empty())
                .expect("request");
            let peer: SocketAddr = peer.parse().expect("an address");
            request.extensions_mut().insert(ConnectInfo(peer));
            TestClient::new(router).send(request).await.status
        }
    };
    // Opening a good one is no guess, however often.
    for _ in 0..FAILURES_PER_MINUTE + 5 {
        let status = from(local(&good).to_owned(), "192.0.2.7:4000").await;
        assert_eq!(status, StatusCode::OK);
    }
    for guess in 0..FAILURES_PER_MINUTE {
        let address = format!("/shared-preview/item?token={guess:064x}");
        let status = from(address, "192.0.2.7:4000").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "guess {guess}");
    }
    let guess = format!("/shared-preview/item?token={}", "cd".repeat(32));
    for address in [guess, local(&good).to_owned()] {
        let status = from(address, "192.0.2.7:4000").await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }
    // Somebody elsewhere is not held up; and the client is let in again after a while.
    let elsewhere = from(local(&good).to_owned(), "198.51.100.4:4000").await;
    assert_eq!(elsewhere, StatusCode::OK);
    site.clock.advance(Duration::from_secs(60));
    let later = from(local(&good).to_owned(), "192.0.2.7:4000").await;
    assert_eq!(later, StatusCode::OK);
}

#[corlith_db::test]
async fn attack_only_the_permission_and_the_right_to_edit_make_list_or_withdraw(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let public = site.item("Public", true, json!({})).await;
    let without = |left_out: &str| {
        let held = EDITOR.into_iter().filter(|one| *one != left_out);
        held.collect::<Vec<_>>()
    };
    role(ctx, "editor", &without(PUBLISHING_SHARE_PREVIEWS)).await;
    role(ctx, "looker", &without("content.story.edit_any")).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    let id = page_of(&mut ada, draft.id).await.props["links"][0]["id"].clone();
    let one = format!("{}/{}", links_url(draft.id), id.as_str().expect("an id"));
    for (who, role) in [("edith", "editor"), ("louis", "looker")] {
        let account = user(ctx, who, &[role]).await;
        // The kernel refuses by itself, whatever front asks.
        let asker = ctx.access.principal_for(Some(account.id)).await;
        let listed = share::list(ctx, &asker.expect(who), &name("content"), draft.id).await;
        assert!(listed.is_err(), "{who}");
        let mut client = login(&site.app, who).await;
        let url = links_url(draft.id);
        for (method, url) in [
            (Method::GET, &url),
            (Method::POST, &url),
            (Method::DELETE, &url),
            (Method::DELETE, &one),
        ] {
            let body = json!({ "days": 7 });
            let response = client.inertia_json(method.clone(), url, &body).await;
            let status = response.status;
            assert!(
                status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
                "{who} {method} {url}: {status}"
            );
        }
        let form = client
            .inertia_get(&format!("/admin/content/content/{}/edit", draft.id))
            .await;
        if form.status == StatusCode::OK {
            assert_eq!(form.page().props["may_share"], false, "{who}");
        }
    }
    assert!(title(&site, &link).await.is_some(), "still there");
    let form = ada
        .inertia_get(&format!("/admin/content/content/{}/edit", draft.id))
        .await;
    assert_eq!(form.page().props["may_share"], true);

    // A link of another item is not withdrawn by this one's page.
    let other = site.item("Other", false, json!({})).await;
    let stray = format!("{}/{}", links_url(other.id), id.as_str().expect("an id"));
    ask(&mut ada, Method::DELETE, &stray, json!({})).await;
    assert!(title(&site, &link).await.is_some(), "still there");

    // Nothing to share of what is public; and only days within the bounds.
    let shown = page_of(&mut ada, public.id).await;
    assert_eq!(shown.props["shareable"], false);
    for (item, days, field) in [
        (public.id, json!(7), "item"),
        (draft.id, json!(0), "days"),
        (draft.id, json!(31), "days"),
        (draft.id, Value::Null, "days"),
    ] {
        let url = links_url(item);
        let body = json!({ "days": days });
        let response = send(&mut ada, Method::POST, &url, body, &url).await;
        let errors = errors_after(&mut ada, &response, &url).await;
        assert!(errors.to_string().contains(field), "{days}: {errors}");
    }
    let ada_now = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada_now = ada_now.expect("ada");
    let kind = name("content");
    for _ in 1..MAX_PER_ITEM {
        share::make(
            ctx,
            &ada_now,
            &Actor::unattended(site.ada.id),
            &kind,
            draft.id,
            None,
        )
        .await
        .expect("made");
    }
    let full = share::make(
        ctx,
        &ada_now,
        &Actor::unattended(site.ada.id),
        &kind,
        draft.id,
        None,
    )
    .await;
    assert!(matches!(full, Err(corlith_core::Error::Validation(_))));
}

#[corlith_db::test]
async fn attack_a_token_makes_links_only_with_the_permission_in_its_scope(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let input = json!({ "type": "story", "id": draft.id });
    let mut answers = Vec::new();
    for with in [false, true] {
        let scopes = EDITOR
            .into_iter()
            .filter(|one| with || *one != PUBLISHING_SHARE_PREVIEWS);
        let new = NewToken {
            owner: site.ada.id,
            name: "own".into(),
            scopes: Some(scopes.map(str::to_owned).collect()),
            expires_in_days: None,
        };
        let operator = Actor::testing_operator();
        let token = api_tokens::create(ctx, &operator, new)
            .await
            .expect("token");
        for tool in [
            "content.share_preview",
            "content.preview_links",
            "content.withdraw_preview_links",
        ] {
            let answer = call_tool(&site.app, token.token.expose(), tool, &input).await;
            answers.push(answer.status.as_u16());
        }
    }
    assert_eq!(answers, [403, 403, 403, 200, 200, 200]);
    assert_eq!(site.stored().await, 0, "withdrawn again");
}

#[corlith_db::test]
async fn the_hourly_job_deletes_what_has_ended(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let mut ada = login(&site.app, "ada").await;
    let (short, long) = (
        site.item("Short", false, json!({})).await,
        site.item("Long", false, json!({})).await,
    );
    site.link(&mut ada, short.id, 1).await;
    let kept = site.link(&mut ada, long.id, 7).await;
    assert_eq!(share::prune(ctx).await.expect("pruned"), 0);
    site.clock.advance(Duration::from_secs(25 * 60 * 60));
    assert_eq!(share::prune(ctx).await.expect("pruned"), 1);
    assert!(title(&site, &kept).await.is_some());
    let gate = corlith_auth::testing::authorized();
    let none = ctx.roles.set_permissions(&gate, "sharer", ["admin.access"]);
    none.await.expect("grants");
    assert_eq!(share::prune(ctx).await.expect("pruned"), 1);
    assert_eq!(site.stored().await, 0);
}

#[corlith_db::test]
async fn the_longest_time_is_the_publishing_administrators_to_set(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    role(ctx, "publisher", &["admin.access", PUBLISHING_ADMINISTER]).await;
    user(ctx, "pat", &["publisher"]).await;
    let url = "/admin/scheduled/preview-links";
    let mut ada = login(&site.app, "ada").await;
    let refused = ask(&mut ada, Method::PUT, url, json!({ "max_days": 90 })).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let mut pat = login(&site.app, "pat").await;
    let wrong = ask(&mut pat, Method::PUT, url, json!({ "max_days": 91 })).await;
    let errors = errors_after(&mut pat, &wrong, FROM).await;
    assert!(errors.to_string().contains("max_days"), "{errors}");
    let done = ask(&mut pat, Method::PUT, url, json!({ "max_days": 3 })).await;
    assert_redirect(&done, 303, "/admin/scheduled");
    let draft = site.item("Draft", false, json!({})).await;
    let lifetime = &page_of(&mut ada, draft.id).await.props["lifetime"];
    assert_eq!(lifetime, &json!({ "default_days": 3, "max_days": 3 }));
}

/// A version that waits in a stage while another is public, and a translation.
#[corlith_db::test]
async fn a_link_shows_the_waiting_version_of_a_public_item_and_ends_when_it_goes_live(db: Db) {
    use corlith_kernel::language::{Direction, Language, LanguageSettings, save_settings};
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let hidden = Arc::new(AtomicBool::new(false));
    let hiding = hidden.clone();
    ctx.hooks.register(
        "entity.content.story.access",
        "test",
        0,
        handler_fn(move |payload: Value| {
            let hide = hiding.load(Ordering::Relaxed)
                && payload["operation"] == json!("view")
                && payload["entity"]["status"] == json!(false)
                && payload["principal_class"] != json!("administrator");
            async move {
                Ok(if hide {
                    json!({ "allowed": false })
                } else {
                    Value::Null
                })
            }
        }),
    );
    let set = serde_json::from_value(json!({
        "name": "review", "label": "Review",
        "stages": [
            { "name": "draft", "label": "Draft", "live": false },
            { "name": "live", "label": "Live", "live": true },
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": "Publish", "from": ["draft"], "to": "live" },
        ],
        "subtypes": ["story"],
    }));
    corlith_kernel::stages::config::save(ctx, &operator, set.expect("a stage set"), true)
        .await
        .expect("stages");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let publish = |id: Uuid, version: Version| {
        let root = &root;
        async move {
            let row = ctx.entities.get_raw(id).await.expect("row");
            let latest = row.pending.as_ref().map(|pending| pending.revision_id);
            let revision = latest.unwrap_or(row.revision_id);
            let wanted = MoveRequest::new("publish", "");
            ctx.entity_access
                .make_move(root, id, revision, version, &wanted)
                .await
                .expect("published");
        }
    };
    let item = site.item("Public words", false, json!({})).await;
    publish(item.id, Version::Latest).await;
    let (_, latest) = ctx
        .entity_access
        .load_latest(&root, item.id)
        .await
        .expect("latest");
    ctx.entity_access
        .update(
            &root,
            item.id,
            latest.revision_id,
            edit("Waiting words", false, json!({})),
        )
        .await
        .expect("a waiting version");
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, item.id, 7).await;
    assert_eq!(title(&site, &link).await.as_deref(), Some("Waiting words"));
    let mut visitor = TestClient::new(site.app.router());
    let public = visitor.inertia_get(&format!("/content/{}", item.id)).await;
    assert_eq!(public.page().props["entity"]["title"], "Public words");
    // While its maker may not see what is unpublished, they show it to nobody either.
    hidden.store(true, Ordering::Relaxed);
    assert_eq!(title(&site, &link).await, None);
    let refused = ada
        .inertia_json(Method::POST, &links_url(item.id), &json!({ "days": 7 }))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    hidden.store(false, Ordering::Relaxed);
    assert_eq!(title(&site, &link).await.as_deref(), Some("Waiting words"));
    publish(item.id, Version::Latest).await;
    assert_eq!(site.stored().await, 0, "ended with the publication");
    assert_eq!(title(&site, &link).await, None);

    let mut languages = LanguageSettings::default();
    languages.languages.push(Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    save_settings(ctx, &operator, languages)
        .await
        .expect("languages");
    let words = EntityEdit {
        title: "Les mots".into(),
        published: false,
        fields: Map::new(),
    };
    let french = ctx
        .entity_access
        .create_translation(&root, item.id, "fr", words)
        .await
        .expect("translation");
    let mut admin = login(&site.app, "root").await;
    let link = site.link(&mut admin, french.id, 7).await;
    assert_eq!(title(&site, &link).await.as_deref(), Some("Les mots"));
    publish(french.id, Version::Latest).await;
    assert_eq!(title(&site, &link).await, None);
}

/// Nothing the server says while a link is opened, well or not, has its token.
#[corlith_db::test]
async fn attack_the_log_never_has_a_token(db: Db) {
    use corlith_kernel::events::{CaptureLayer, EventQuery, drain_captured};
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::layer::SubscriberExt;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    // A page that cannot be drawn: the failure is logged.
    ctx.hooks.register(
        "entity.content.view_fields",
        "broken",
        0,
        handler_fn(|payload: Value| async move {
            if payload["context"]["permissions"]
                .as_array()
                .is_some_and(|held| held.iter().any(|one| one == "admin.access"))
            {
                Ok(json!({ "hidden": [] }))
            } else {
                Err(corlith_core::Error::internal("broken for visitors"))
            }
        }),
    );
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let subscriber = tracing_subscriber::registry().with(CaptureLayer);
    let token = async {
        let address = site.link(&mut ada, draft.id, 7).await;
        let mut visitor = TestClient::new(site.app.router());
        opened(&address, &mut visitor).await;
        visitor.get(local(&address)).await;
        tracing::warn!(target: "corlith_kernel::probe", "the capture works");
        address.split_once("token=").expect("a token").1.to_owned()
    }
    .with_subscriber(subscriber)
    .await;
    drain_captured(&ctx.events).await;
    let events = ctx
        .events
        .list(&EventQuery {
            limit: 1000,
            ..EventQuery::default()
        })
        .await
        .expect("read");
    let text = format!("{:?}", events.items);
    assert!(text.contains("the capture works"), "{text}");
    assert!(!text.contains(&token), "{text}");
}
