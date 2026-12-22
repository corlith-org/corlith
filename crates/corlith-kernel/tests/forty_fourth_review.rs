//! The forty-fourth review's findings (`docs/security/reviews/2026-12-28-forty-fourth-review.md`)
//! that the kernel answers alone, and the tests it found missing for earlier fixes (AK10): a
//! deletion held to its revision inside its transaction (AK9), the card branch of a trim's excuse
//! and a young record counting as recorded (AJ2), the card trim choosing by place (AJ14) and a
//! plugin's publication with no id recorded as the system's (AJ17).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::chain::Problem;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::json;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn account(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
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

fn name(value: &str) -> corlith_core::Identifier {
    corlith_core::Identifier::new(value).expect("an identifier")
}

async fn principal(ctx: &AppContext, user: &User) -> corlith_auth::Principal {
    ctx.access
        .principal_for(Some(user.id))
        .await
        .expect("principal")
}

fn edit(title: &str) -> EntityEdit {
    EntityEdit {
        title: title.to_owned(),
        published: false,
        fields: serde_json::Map::new(),
    }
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

/// The audit records of `action`, newest first (what waits carried out first).
async fn records(ctx: &AppContext, action: governance::AuditAction) -> Vec<governance::AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    governance::audit_log(
        ctx,
        &governance::AuditQuery {
            action: Some(action.name().to_owned()),
            limit: 100,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
}

/// AK9 (exploit): a deletion held to the revision a tool's plan read compared it before the
/// deletion, outside its transaction: a save landing between that check and the deletion — here
/// made by a `before_delete` handler, which runs in exactly that gap — was deleted unseen. The
/// revision is compared inside the deletion's transaction, with the rows locked: a conflict, and
/// nothing deleted. The other direction: with no save in between, the deletion goes through.
#[corlith_db::test]
async fn ak9_a_deletion_is_held_to_its_revision_inside_its_transaction(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let by = principal(ctx, &root).await;
    let create = || {
        ctx.entity_access
            .create(&by, name("content"), name("article"), edit("Read"))
    };
    let item = create().await.expect("an item");
    let target = Arc::new(std::sync::Mutex::new(Some(item.id)));
    let saving = Arc::clone(&target);
    let entities = ctx.entities.clone();
    let done = Arc::new(AtomicBool::new(false));
    let saved = Arc::clone(&done);
    ctx.hooks.register(
        corlith_entity::EntityHook::BeforeDelete.name(),
        "meanwhile",
        0,
        corlith_core::hooks::handler_fn(move |payload: serde_json::Value| {
            let id = *saving.lock().expect("lock");
            let entities = entities.clone();
            let saved = Arc::clone(&saved);
            async move {
                if let Some(id) = id
                    && payload["id"] == json!(id)
                    && !saved.swap(true, Ordering::SeqCst)
                {
                    let current = entities.get_raw(id).await?;
                    entities
                        .update(
                            id,
                            current.revision_id,
                            corlith_entity::EntityData::new("Changed meanwhile"),
                            corlith_entity::RevisionMeta::new(None, "Updated"),
                        )
                        .await?;
                }
                Ok(payload)
            }
        }),
    );
    let refused = corlith_kernel::items::delete(ctx, &by, item.id, Some(item.revision_id)).await;
    assert!(done.load(Ordering::SeqCst), "the save landed in the gap");
    assert!(
        matches!(refused, Err(Error::Conflict(_))),
        "a conflict: {refused:?}"
    );
    let kept = ctx.entities.get_raw(item.id).await.expect("not deleted");
    assert_eq!(kept.title, "Changed meanwhile");
    // Held to the revision it has now, it goes.
    *target.lock().expect("lock") = None;
    corlith_kernel::items::delete(ctx, &by, item.id, Some(kept.revision_id))
        .await
        .expect("deleted");
    assert!(ctx.entities.get_raw(item.id).await.is_err());
}

/// A card of `account` saved `times` times by the operator: its id and each revision saved.
async fn card_saved(ctx: &AppContext, account: Uuid, times: usize) -> (Uuid, Vec<Uuid>) {
    let operator_principal = corlith_auth::Principal {
        is_admin: true,
        ..corlith_auth::Principal::default()
    };
    let mut revision = corlith_kernel::cards::card_of(ctx, account)
        .await
        .expect("read")
        .map(|card| card.revision_id);
    let mut saved = Vec::new();
    let mut id = None;
    for at in 0..times {
        let card = corlith_kernel::cards::save(
            ctx,
            &operator_principal,
            &Actor::testing_operator(),
            account,
            revision,
            edit(&format!("Card {at} {}", Uuid::now_v7())),
            None,
        )
        .await
        .expect("saved");
        revision = Some(card.revision_id);
        saved.push(card.revision_id);
        id = Some(card.id);
    }
    (id.expect("a card"), saved)
}

/// AJ2's card branch (AK10): a card's revision that a heads record names and a later trim cut is
/// excused — the trim of a type that trims lists it — and the card verifies. The other direction
/// (AJ2's own doc): a young waiting record of a real kind still counts as recorded — a deletion
/// whose record has not reached the audit log yet is no break.
#[corlith_db::test]
async fn aj2_a_card_trim_excuses_what_it_cut_and_a_young_record_counts(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = account(ctx, "ada", &[]).await;
    let (card, first) = card_saved(ctx, ada.id, 1).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    // Enough saves to cut the anchored head.
    card_saved(ctx, ada.id, corlith_kernel::cards::KEPT_REVISIONS + 1).await;
    assert!(
        ctx.entities
            .revisions(card)
            .await
            .expect("revisions")
            .iter()
            .all(|revision| revision.id != first[0]),
        "the anchored revision was cut"
    );
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    assert_eq!(
        breaks(ctx, card).await,
        [],
        "excused by the trim that lists it"
    );
    // A deletion whose record still waits (young): counted as recorded.
    let root = account(ctx, "root", &["administrator"]).await;
    let by = principal(ctx, &root).await;
    let item = ctx
        .entity_access
        .create(&by, name("content"), name("article"), edit("Gone soon"))
        .await
        .expect("an item");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    let rows = ctx.db.clone();
    ctx.entity_access
        .delete(&by, item.id)
        .await
        .expect("deleted");
    let waiting: Vec<(Uuid,)> = rows
        .fetch_all(
            &Query::select()
                .column("id")
                .from(corlith_kernel::revisions::RECORDS_TABLE)
                .and_where(Expr::col("item").eq(item.id))
                .to_owned(),
        )
        .await
        .expect("read");
    if !waiting.is_empty() {
        assert_eq!(
            breaks(ctx, item.id).await,
            [],
            "a young waiting record counts as recorded"
        );
    }
    assert_eq!(breaks(ctx, item.id).await, [], "and once carried");
}

/// AJ14 (AK10): the card trim chose "old" by id, which an instance's clock makes; it chooses by
/// place in the chain. Here the oldest revision by id is given the newest place: the trim keeps
/// it and cuts the oldest by place instead.
#[corlith_db::test]
async fn aj14_the_card_trim_chooses_by_place_not_by_id(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let ada = account(ctx, "ada", &[]).await;
    let (card, saved) = card_saved(ctx, ada.id, corlith_kernel::cards::KEPT_REVISIONS).await;
    let (oldest_by_id, second) = (saved[0], saved[1]);
    raw.execute(
        &Query::update()
            .table("entity_revisions")
            .value("seq", 1_000_i64)
            .and_where(Expr::col("id").eq(oldest_by_id))
            .to_owned(),
    )
    .await
    .expect("placed last");
    card_saved(ctx, ada.id, 1).await;
    let kept: Vec<Uuid> = ctx
        .entities
        .revisions(card)
        .await
        .expect("revisions")
        .into_iter()
        .map(|revision| revision.id)
        .collect();
    assert!(
        kept.contains(&oldest_by_id),
        "newest by place: kept {kept:?}"
    );
    assert!(!kept.contains(&second), "oldest by place: cut");
}

/// A content record written into the waiting table by hand, naming `by`.
async fn waiting_row_by(db: &Db, action: &str, item: Uuid, by: serde_json::Value) {
    db.execute(
        &Query::insert()
            .into_table(corlith_kernel::revisions::RECORDS_TABLE)
            .columns(["id", "action", "item", "summary", "created_at"])
            .values([
                Uuid::now_v7().into(),
                action.into(),
                item.into(),
                json!({ "summary": { "item": item, "revision": Uuid::now_v7(), "hash": "x" }, "by": by })
                    .into(),
                corlith_db::Timestamp::now().into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("written");
}

/// AJ17 (AK10): a plugin's publication whose attribution carries no plugin id was recorded as a
/// made-up plugin named `plugin`, which a real plugin could be called. It is recorded as the
/// system's, through the source `plugin`; the other direction: with its id, as that plugin.
#[corlith_db::test]
async fn aj17_a_plugin_publication_without_an_id_names_no_plugin(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let (nameless, named) = (Uuid::now_v7(), Uuid::now_v7());
    waiting_row_by(
        &raw,
        governance::actions::CONTENT_PUBLISH.name(),
        nameless,
        json!({ "kind": "plugin", "source": "plugin" }),
    )
    .await;
    waiting_row_by(
        &raw,
        governance::actions::CONTENT_PUBLISH.name(),
        named,
        json!({ "kind": "plugin", "id": "hello", "source": "plugin" }),
    )
    .await;
    let published = records(ctx, governance::actions::CONTENT_PUBLISH).await;
    let of = |item: Uuid| {
        published
            .iter()
            .find(|entry| entry.summary["item"] == json!(item))
            .unwrap_or_else(|| panic!("a record of {item}: {published:?}"))
    };
    let without = of(nameless);
    assert_eq!(
        (without.actor_kind.as_str(), without.source.as_str()),
        ("system", "plugin")
    );
    assert_ne!(without.actor_id.as_deref(), Some("plugin"));
    let with = of(named);
    assert_eq!(with.actor_kind, "plugin");
    assert_eq!(with.actor_id.as_deref(), Some("hello"));
}

/// AK6 (exploit): a menu save held to the menu it was computed from compared the stored document
/// with the menu read from it, re-serialised: a document stored without a member its reading
/// defaults (here every link's `position` and `enabled`) never equalled it, and every change
/// answered "changed meanwhile". They are compared as menus. The other direction stays AJ10's:
/// a menu really changed meanwhile is a conflict.
#[corlith_db::test]
async fn ak6_a_menu_stored_without_defaulted_members_takes_a_change(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.config
        .set(
            "menu.main",
            &json!({
                "name": "main",
                "label": "Main navigation",
                "links": [{ "id": "home", "title": "Home", "target": { "kind": "path", "path": "/" } }],
            }),
        )
        .await
        .expect("stored as written by hand");
    // The menu as the tools read it: the stored document, parsed.
    let read: corlith_paths::menu::Menu = serde_json::from_value(
        ctx.config
            .get("menu.main")
            .await
            .expect("read")
            .expect("stored"),
    )
    .expect("a menu");
    let mut links = read.links.clone();
    links.push(corlith_paths::menu::MenuLink {
        id: "more".to_owned(),
        title: "More".to_owned(),
        target: corlith_paths::menu::LinkTarget::Path {
            path: "/more".to_owned(),
        },
        position: 1,
        enabled: true,
        children: Vec::new(),
    });
    corlith_kernel::paths::save_menu_over(ctx, &Actor::testing_operator(), read, links)
        .await
        .expect("the menu as stored takes the change");
}
