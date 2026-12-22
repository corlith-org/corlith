//! The record of content saves (forty-first review, content tools, conditions 1–4), on every
//! backend: each revision says who made it — set by the save pipeline, never by the input —,
//! each item's revisions form a hash chain that tampering breaks, whatever destroys revisions is
//! in the audit log, and publishing or unpublishing other than by a stage move is too.

use axum::body::Body;
use axum::http::{Method, Request};
use corlith_auth::{NewRole, NewUser, User};
use corlith_core::Identifier;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::chain::Problem;
use corlith_entity::{FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{self, Actor, AuditQuery, actions};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Map, Value, json};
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

/// The `note` content type, and a `writer` role that may write notes and use the web API.
async fn notes(ctx: &AppContext) {
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            Subtype::new(name("content"), name("note"), "Note").with_field(FieldDefinition::new(
                name("body"),
                "Body",
                name("text"),
            )),
        )
        .await
        .expect("subtype");
    role(
        ctx,
        "writer",
        &[
            "admin.access",
            "content.view_published",
            "content.view_unpublished",
            "content.note.create",
            "content.note.edit_any",
            "content.note.delete_any",
            "api.tokens.own",
        ],
    )
    .await;
}

fn edit(title: &str, published: bool) -> EntityEdit {
    let mut fields = Map::new();
    fields.insert("body".to_owned(), json!(title));
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

async fn principal(ctx: &AppContext, user: &User) -> corlith_auth::Principal {
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

async fn api(app: &App, method: Method, path: &str, token: &str, body: Value) -> TestResponse {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request");
    TestClient::new(app.router())
        .send_without_xsrf(request)
        .await
}

/// The audit records of `action`, once every content record waiting in its change's transaction
/// was carried into the log (forty-second review AI3).
async fn records(ctx: &AppContext, action: &str) -> Vec<governance::AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
}

/// Condition 1 (exploit): a revision named an account at most, so a change by the operator or
/// by a token was "nobody" or indistinguishable from its owner's session. Each revision now
/// records the actor's kind, its token, its front and source — from who saved, through the web
/// API with a token here — and the database's time; and the input cannot set any of it.
#[corlith_db::test]
async fn a_revision_records_who_made_it_and_never_from_input(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let created = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        NewToken {
            owner: writer.id,
            name: "script".to_owned(),
            scopes: None,
            expires_in_days: None,
        },
    )
    .await
    .expect("token");
    let token = created.token.expose().to_owned();
    // The body tries to say who made it: the web API refuses what it does not know.
    let forged = api(
        &app,
        Method::POST,
        "/api/v1/types/note/items",
        &token,
        json!({ "title": "A", "fields": { "body": "a" }, "attribution": { "kind": "operator" } }),
    )
    .await;
    assert_eq!(forged.status.as_u16(), 400, "{}", forged.text());
    assert!(forged.text().contains("unknown field `attribution`"));
    let response = api(
        &app,
        Method::POST,
        "/api/v1/types/note/items",
        &token,
        json!({ "title": "A", "fields": { "body": "a" } }),
    )
    .await;
    assert_eq!(response.status.as_u16(), 201, "{}", response.text());
    let body: Value = serde_json::from_slice(&response.body).expect("json");
    let id = Uuid::try_parse(body["item"]["id"].as_str().expect("id")).expect("uuid");
    let revisions = ctx.entities.revisions(id).await.expect("revisions");
    let revision = &revisions[0];
    let by = revision.attribution.as_ref().expect("recorded");
    assert_eq!(by.kind, "account");
    assert_eq!(by.token, Some(created.record.id));
    assert_eq!(by.front.as_deref(), Some("api"));
    assert_eq!(by.source, "api");
    assert_eq!(by.tool, None);
    assert_eq!(revision.author_id, Some(writer.id));
    assert!(revision.recorded_at.is_some(), "the database's time");
    assert!(revision.hash.is_some() && revision.previous_hash.is_none());
    // A save with no request in progress is recorded as such: the account, no one present.
    let writer_principal = principal(ctx, &writer).await;
    let saved = ctx
        .entity_access
        .update(&writer_principal, id, revision.id, edit("B", false))
        .await
        .expect("saved");
    let revisions = ctx.entities.revisions(saved.id).await.expect("revisions");
    let newest = revisions
        .iter()
        .find(|r| r.id == saved.revision_id)
        .expect("newest");
    let by = newest.attribution.as_ref().expect("recorded");
    assert_eq!(by.kind, "unattended");
    assert_eq!(by.token, None);
    assert_eq!(
        newest.previous_hash, revision.hash,
        "chained to the one before"
    );
}

/// The revisions of `item`, oldest first.
async fn chain_of(ctx: &AppContext, item: Uuid) -> Vec<corlith_entity::Revision> {
    let mut revisions = ctx.entities.revisions(item).await.expect("revisions");
    revisions.sort_by_key(|revision| revision.id);
    revisions
}

/// The breaks `corlith audit verify --content` reports for `item`.
async fn breaks(ctx: &AppContext, item: Uuid) -> Vec<Problem> {
    corlith_kernel::revisions::verify(ctx)
        .await
        .expect("verified")
        .breaks
        .into_iter()
        .filter(|found| found.item == item)
        .map(|found| found.problem)
        .collect()
}

/// An item of four revisions.
async fn history(ctx: &AppContext, writer: &User) -> Uuid {
    let principal = principal(ctx, writer).await;
    let mut item = ctx
        .entity_access
        .create(&principal, name("content"), name("note"), edit("v1", false))
        .await
        .expect("created");
    for title in ["v2", "v3", "v4"] {
        item = ctx
            .entity_access
            .update(&principal, item.id, item.revision_id, edit(title, false))
            .await
            .expect("saved");
    }
    assert_eq!(chain_of(ctx, item.id).await.len(), 4);
    item.id
}

/// Condition 3 (exploit): a revision could be changed, removed, reordered or slipped in with
/// nothing to show it. Each is a break of the item's chain, at the revision where it is; an
/// intact history is not.
#[corlith_db::test]
async fn tampering_with_a_history_breaks_its_chain(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    // Intact.
    let intact = history(ctx, &writer).await;
    assert!(breaks(ctx, intact).await.is_empty());
    // Altered: a revision's title rewritten.
    let altered = history(ctx, &writer).await;
    let second = chain_of(ctx, altered).await[1].id;
    raw.execute(
        &Query::update()
            .table("entity_revisions")
            .value("title", "forged")
            .and_where(Expr::col("id").eq(second))
            .to_owned(),
    )
    .await
    .expect("altered");
    assert_eq!(breaks(ctx, altered).await, [Problem::Changed]);
    // Stripped: a revision in the middle removed.
    let stripped = history(ctx, &writer).await;
    let second = chain_of(ctx, stripped).await[1].id;
    raw.execute(
        &Query::delete()
            .from_table("entity_revisions")
            .and_where(Expr::col("id").eq(second))
            .to_owned(),
    )
    .await
    .expect("stripped");
    assert_eq!(breaks(ctx, stripped).await, [Problem::NotLinked]);
    // Reordered: two revisions' places swapped (each names the other's predecessor).
    let reordered = history(ctx, &writer).await;
    let revisions = chain_of(ctx, reordered).await;
    for (one, other) in [(1, 2), (2, 1)] {
        raw.execute(
            &Query::update()
                .table("entity_revisions")
                .value("previous_hash", revisions[other].previous_hash.clone())
                .and_where(Expr::col("id").eq(revisions[one].id))
                .to_owned(),
        )
        .await
        .expect("reordered");
    }
    assert!(!breaks(ctx, reordered).await.is_empty(), "reordered");
    // Inserted: a forged revision slipped in between, with its own consistent hash.
    let inserted = history(ctx, &writer).await;
    let revisions = chain_of(ctx, inserted).await;
    let forged = Uuid::from_u128(revisions[0].id.as_u128() + 1);
    raw.execute(
        &Query::insert()
            .into_table("entity_revisions")
            .columns([
                "id",
                "entity_id",
                "title",
                "status",
                "fields",
                "log",
                "created_at",
                "hash",
                "previous_hash",
            ])
            .values([
                forged.into(),
                inserted.into(),
                "slipped in".into(),
                false.into(),
                json!({}).into(),
                "".into(),
                corlith_db::Timestamp::now().into(),
                "0".repeat(64).into(),
                revisions[0].hash.clone().into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("inserted");
    assert!(breaks(ctx, inserted).await.contains(&Problem::NotLinked));
    // A revision with no hash after one that has one: forms never go back.
    let back = history(ctx, &writer).await;
    let last = chain_of(ctx, back).await[3].id;
    raw.execute(
        &Query::update()
            .table("entity_revisions")
            .value("hash", Option::<String>::None)
            .and_where(Expr::col("id").eq(last))
            .to_owned(),
    )
    .await
    .expect("unhashed");
    // With no baseline counting it, it is a downgrade too (forty-second review AI7).
    assert_eq!(
        breaks(ctx, back).await,
        [Problem::Unhashed, Problem::Downgraded]
    );
    // And the intact one is still intact beside them.
    assert!(breaks(ctx, intact).await.is_empty());
}

/// Condition 2 (exploit): deleting an item was the cheapest way to erase what a token did to
/// it — the revisions went and nothing said so. The deletion writes one audit record naming the
/// item, how many revisions went and the newest one's hash.
#[corlith_db::test]
async fn deleting_an_item_records_what_it_destroyed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let item = history(ctx, &writer).await;
    let newest = chain_of(ctx, item).await.pop().expect("newest");
    let before = records(ctx, actions::CONTENT_DELETE.name()).await.len();
    ctx.entity_access
        .delete(&principal(ctx, &writer).await, item)
        .await
        .expect("deleted");
    let recorded = records(ctx, actions::CONTENT_DELETE.name()).await;
    assert_eq!(recorded.len(), before + 1, "one record");
    let record = &recorded[0];
    assert_eq!(record.summary["item"], json!(item));
    assert_eq!(record.summary["revisions"], json!(4));
    assert_eq!(record.summary["newest_hash"], json!(newest.hash));
    // Compact: nothing of the item's content.
    let text = record.summary.to_string();
    assert!(!text.contains("v4") && !text.contains("title"), "{text}");
}

/// Condition 4 (exploit): taking a page down — or putting one up — was a content change with no
/// chained record. Publishing or unpublishing other than by a stage move writes a compact
/// record (the item, the revision, its hash); a save that changes neither writes none.
#[corlith_db::test]
async fn publishing_and_unpublishing_are_recorded(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    notes(ctx).await;
    let writer = user(ctx, "writer", &["writer"]).await;
    let principal = principal(ctx, &writer).await;
    let published = records(ctx, actions::CONTENT_PUBLISH.name()).await.len();
    let unpublished = records(ctx, actions::CONTENT_UNPUBLISH.name()).await.len();
    let item = ctx
        .entity_access
        .create(&principal, name("content"), name("note"), edit("up", true))
        .await
        .expect("created published");
    let after = records(ctx, actions::CONTENT_PUBLISH.name()).await;
    assert_eq!(after.len(), published + 1);
    let revision = ctx
        .entities
        .get_revision(item.revision_id)
        .await
        .expect("revision");
    assert_eq!(after[0].summary["item"], json!(item.id));
    assert_eq!(after[0].summary["revision"], json!(item.revision_id));
    assert_eq!(after[0].summary["hash"], json!(revision.hash));
    // A save that leaves it published: nothing.
    let item = ctx
        .entity_access
        .update(
            &principal,
            item.id,
            item.revision_id,
            edit("still up", true),
        )
        .await
        .expect("saved");
    assert_eq!(
        records(ctx, actions::CONTENT_PUBLISH.name()).await.len(),
        published + 1
    );
    // Taken down.
    ctx.entity_access
        .update(&principal, item.id, item.revision_id, edit("down", false))
        .await
        .expect("unpublished");
    let down = records(ctx, actions::CONTENT_UNPUBLISH.name()).await;
    assert_eq!(down.len(), unpublished + 1);
    assert_eq!(down[0].summary["item"], json!(item.id));
    assert!(!down[0].summary.to_string().contains("down"), "no title");
}

/// Condition 2 (exploit), the card revision trim: an account card keeps only its newest
/// revisions, and the ones it dropped went with no record. Each trim writes one record naming
/// the card, how many went and the newest one's hash — which is where the card's remaining
/// history may start, so its chain still verifies. The saves are the operator's, handed to the
/// pipeline by the code that holds the actor, and recorded as such.
#[corlith_db::test]
async fn the_card_trim_records_what_it_destroyed_and_the_history_still_verifies(db: Db) {
    use corlith_kernel::cards;
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let operator_principal = corlith_auth::Principal {
        is_admin: true,
        ..corlith_auth::Principal::default()
    };
    let operator = Actor::testing_operator();
    let before = records(ctx, actions::CONTENT_REVISIONS_TRIM.name())
        .await
        .len();
    let mut revision = None;
    let mut card = None;
    for at in 0..(cards::KEPT_REVISIONS + 2) {
        let saved = cards::save(
            ctx,
            &operator_principal,
            &operator,
            ada.id,
            revision,
            EntityEdit {
                title: format!("Ada {at}"),
                published: false,
                fields: Map::new(),
            },
            None,
        )
        .await
        .expect("saved");
        revision = Some(saved.revision_id);
        card = Some(saved.id);
    }
    let card = card.expect("a card");
    let kept = chain_of(ctx, card).await;
    assert_eq!(kept.len(), cards::KEPT_REVISIONS);
    let by = kept[0].attribution.as_ref().expect("recorded");
    assert_eq!(
        (by.kind.as_str(), by.front.as_deref(), by.source.as_str()),
        ("operator", Some("cli"), "cli"),
        "the operator, as the code that held its actor handed it over"
    );
    let trims: Vec<governance::AuditEntry> = records(ctx, actions::CONTENT_REVISIONS_TRIM.name())
        .await
        .into_iter()
        .filter(|entry| entry.summary["item"] == json!(card))
        .collect();
    assert_eq!(trims.len(), before + 2, "one record per trim");
    assert!(
        trims
            .iter()
            .all(|entry| entry.summary["revisions"] == json!(1))
    );
    assert!(trims.iter().all(|entry| entry.actor_kind == "operator"));
    // The newest trim's hash is what the oldest kept revision follows.
    assert_eq!(
        trims[0].summary["newest_hash"],
        json!(kept[0].previous_hash),
        "the history starts where the trim recorded it ended"
    );
    assert!(
        breaks(ctx, card).await.is_empty(),
        "anchored by the records"
    );
}
