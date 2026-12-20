//! Review stages through the web API, on every backend: an item's stage and moves, a pending
//! version only for those who may view the item unpublished, writes that cannot publish
//! without a move, and the move operation under the same checks as the admin.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use corlith_api::etag;
use corlith_auth::{NewRole, NewUser, User};
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::stages::{self, StageSet};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .settings(|settings| settings.api.enabled = true)
        .build()
        .await
        .expect("builds")
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: role.to_owned(),
                label: role.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            role,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn token(ctx: &AppContext, owner: Uuid) -> String {
    api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner,
            name: "test".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token")
    .token
    .expose()
    .to_owned()
}

async fn call(
    app: &App,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
    revision: Option<Uuid>,
) -> TestResponse {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    if let Some(revision) = revision {
        builder = builder.header("if-match", etag::of(revision));
    }
    let request = builder
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

fn uuid(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().expect("an id")).expect("a uuid")
}

/// The `report` content type in a stage set; a writer (submit), a publisher (every move) and a
/// reader (published content); their tokens.
async fn site(ctx: &AppContext) -> (String, String, String) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("report"), "Report")
                .with_field(FieldDefinition::new(name("body"), "Body", name("text"))),
        )
        .await
        .expect("subtype");
    let set: StageSet = serde_json::from_value(json!({
        "name": "editorial",
        "label": "Editorial review",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "in_review", "label": "In review" },
            { "name": "published", "label": "Published", "live": true }
        ],
        "start": "draft",
        "moves": [
            { "name": "submit", "label": "Submit", "from": ["draft"], "to": "in_review" },
            { "name": "publish", "label": "Publish", "from": ["in_review"], "to": "published",
              "not_by_author": true }
        ],
        "subtypes": ["report"]
    }))
    .expect("set");
    stages::config::save(ctx, &Actor::testing_operator(), set, true)
        .await
        .expect("stage set");
    let base = [
        "admin.access",
        "content.report.create",
        "content.report.edit_any",
        "content.view_published",
        "content.view_unpublished",
    ];
    let mut writer = base.to_vec();
    writer.push("stage_move.editorial.submit");
    role(ctx, "writer", &writer).await;
    let mut publisher = base.to_vec();
    publisher.extend([
        "stage_move.editorial.submit",
        "stage_move.editorial.publish",
    ]);
    role(ctx, "publisher", &publisher).await;
    role(ctx, "reader", &["content.view_published"]).await;
    let writer = user(ctx, "wanda", &["writer"]).await;
    let publisher = user(ctx, "pete", &["publisher"]).await;
    let reader = user(ctx, "rita", &["reader"]).await;
    (
        token(ctx, writer.id).await,
        token(ctx, publisher.id).await,
        token(ctx, reader.id).await,
    )
}

#[corlith_db::test]
async fn the_web_api_cannot_publish_without_a_move_and_hides_pending_versions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let (wanda, pete, rita) = site(ctx).await;
    let items = "/api/v1/types/report/items";
    // Created published without a move: refused. Created plainly: in the starting stage.
    let refused = call(
        &app,
        Method::POST,
        items,
        Some(&wanda),
        Some(&json!({ "title": "R", "published": true })),
        None,
    )
    .await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
    let created = call(
        &app,
        Method::POST,
        items,
        Some(&wanda),
        Some(&json!({ "title": "Report", "fields": { "body": "one" } })),
        None,
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let item = created.json()["item"].clone();
    assert_eq!(item["stage"]["stage"]["name"], json!("draft"));
    let id = uuid(&item["id"]);
    let path = format!("{items}/{id}");
    let revision = uuid(&item["revision"]);
    // `published: true` in a change: refused (the stage decides).
    let refused = call(
        &app,
        Method::PATCH,
        &path,
        Some(&wanda),
        Some(&json!({ "published": true })),
        Some(revision),
    )
    .await;
    assert_eq!(refused.status.as_u16(), 422, "{}", refused.text());
    // A move the writer may not make; one she may; the own-work rule for the publisher.
    let moves = format!("{path}/moves");
    let denied = call(
        &app,
        Method::POST,
        &moves,
        Some(&wanda),
        Some(&json!({ "move": "publish" })),
        Some(revision),
    )
    .await;
    assert!(
        matches!(denied.status.as_u16(), 403 | 422),
        "{}",
        denied.text()
    );
    let missing = call(
        &app,
        Method::POST,
        &moves,
        Some(&wanda),
        Some(&json!({ "move": "submit" })),
        None,
    )
    .await;
    assert_eq!(missing.status.as_u16(), 428, "{}", missing.text());
    let submitted = call(
        &app,
        Method::POST,
        &moves,
        Some(&wanda),
        Some(&json!({ "move": "submit" })),
        Some(revision),
    )
    .await;
    assert_eq!(submitted.status, StatusCode::OK, "{}", submitted.text());
    let latest = uuid(&submitted.json()["item"]["stage"]["latest_revision_id"]);
    let published = call(
        &app,
        Method::POST,
        &moves,
        Some(&pete),
        Some(&json!({ "move": "publish" })),
        Some(latest),
    )
    .await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.text());
    let item = published.json()["item"].clone();
    assert_eq!(item["published"], json!(true));
    let live_revision = uuid(&item["revision"]);
    // Wanda changes the published report: a pending version, the published one unchanged.
    let changed = call(
        &app,
        Method::PATCH,
        &path,
        Some(&wanda),
        Some(&json!({ "title": "Secret rewrite" })),
        Some(live_revision),
    )
    .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text());
    let read = call(&app, Method::GET, &path, Some(&rita), None, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    let shown = read.json()["item"].clone();
    assert_eq!(shown["title"], json!("Report"));
    assert!(shown["stage"]["pending"].is_null(), "{shown}");
    assert_eq!(shown["stage"]["moves"], json!([]));
    assert!(!read.text().contains("Secret rewrite"));
    // Anonymous visitors neither.
    let anonymous = call(&app, Method::GET, &path, None, None, None).await;
    assert!(!anonymous.text().contains("Secret rewrite"));
    // Lists and title searches read the published version.
    let search = call(
        &app,
        Method::GET,
        &format!("{items}?where.title.contains=Secret"),
        Some(&rita),
        None,
        None,
    )
    .await;
    assert_eq!(search.json()["total"], json!(0), "{}", search.text());
    // The writer sees the pending version in the item's stage and its revisions.
    let mine = call(&app, Method::GET, &path, Some(&wanda), None, None).await;
    let stage = mine.json()["item"]["stage"].clone();
    assert_eq!(stage["pending"]["stage"]["name"], json!("draft"));
    let revisions = call(
        &app,
        Method::GET,
        &format!("{path}/revisions"),
        Some(&wanda),
        None,
        None,
    )
    .await;
    assert_eq!(revisions.json()["items"][0]["pending"], json!(true));
    // A change that names the published revision instead of the pending one is stale.
    let stale = call(
        &app,
        Method::PATCH,
        &path,
        Some(&wanda),
        Some(&json!({ "title": "Again" })),
        Some(live_revision),
    )
    .await;
    assert_eq!(stale.status.as_u16(), 412, "{}", stale.text());
}

/// Thirty-eighth review AE6 (exploit): a stage move made through the content API with a token
/// was recorded as the account alone — no token, no address — although the token's tool calls
/// named it. Every actor of an API request is now built in one place, from the caller: the
/// move's record names the token it was made with and the web API it came through.
#[corlith_db::test]
async fn ae6_a_tokens_stage_move_names_the_token(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    site(ctx).await;
    let wanda = ctx
        .users
        .find_by_username("wanda")
        .await
        .expect("read")
        .expect("wanda");
    let created = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner: wanda.id,
            name: "mover".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token");
    let secret = created.token.expose().to_owned();
    let items = "/api/v1/types/report/items";
    let made = call(
        &app,
        Method::POST,
        items,
        Some(&secret),
        Some(&json!({ "title": "Report", "fields": { "body": "one" } })),
        None,
    )
    .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let item = made.json()["item"].clone();
    let moved = call(
        &app,
        Method::POST,
        &format!("{items}/{}/moves", uuid(&item["id"])),
        Some(&secret),
        Some(&json!({ "move": "submit" })),
        Some(uuid(&item["revision"])),
    )
    .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.text());
    let records = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some("content.stage.move".to_owned()),
            limit: 10,
            ..corlith_kernel::governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries;
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    assert_eq!(record.actor_id, Some(wanda.id.to_string()));
    assert_eq!(
        record.token,
        Some(created.record.id.to_string()),
        "{record:?}"
    );
    assert_eq!(record.source, "api", "{record:?}");
}
