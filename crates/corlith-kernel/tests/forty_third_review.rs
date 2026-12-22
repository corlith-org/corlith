//! The forty-third review's findings (`docs/security/reviews/2026-12-27-forty-third-review.md`)
//! that the kernel answers alone: every anchor checked (AJ1, AJ12), a trim or a waiting row
//! excusing only what it should (AJ2), a record the runner cannot carry carried as what it is
//! (AJ4), a deletion's conflict masked (AJ7), a revert and a deletion held to the revision read
//! (AJ8), a menu save held to the menu read (AJ10), and one revision per place (AJ15).

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::chain::Problem;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::{App, AppBuilder, AppContext};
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

/// An article made by `author`, published or not.
async fn article(ctx: &AppContext, author: &User, published: bool) -> corlith_entity::Entity {
    ctx.entity_access
        .create(
            &principal(ctx, author).await,
            name("content"),
            name("article"),
            corlith_kernel::EntityEdit {
                title: "An article".to_owned(),
                published,
                fields: serde_json::Map::new(),
            },
        )
        .await
        .expect("created")
}

fn edit(title: &str, published: bool) -> corlith_kernel::EntityEdit {
    corlith_kernel::EntityEdit {
        title: title.to_owned(),
        published,
        fields: serde_json::Map::new(),
    }
}

async fn report(ctx: &AppContext) -> corlith_kernel::revisions::ContentReport {
    corlith_kernel::revisions::verify(ctx)
        .await
        .expect("verified")
}

fn breaks_of(report: &corlith_kernel::revisions::ContentReport) -> Vec<(Uuid, Problem)> {
    report
        .breaks
        .iter()
        .map(|found| (found.item, found.problem))
        .collect()
}

/// Rewrite every revision of `item` with recomputed hashes, as an attacker with the database.
async fn rewrite(db: &Db, ctx: &AppContext, item: Uuid) {
    let mut revisions = ctx.entities.revisions(item).await.expect("revisions");
    revisions.sort_by_key(|revision| revision.seq);
    let mut previous: Option<String> = None;
    for mut revision in revisions {
        revision.title = "Rewritten".to_owned();
        revision.previous_hash = previous.clone();
        let hash = revision.hashed().expect("hashed").expect("a hash");
        db.execute(
            &Query::update()
                .table("entity_revisions")
                .value("title", revision.title.clone())
                .value("previous_hash", revision.previous_hash.clone())
                .value("hash", hash.clone())
                .and_where(Expr::col("id").eq(revision.id))
                .to_owned(),
        )
        .await
        .expect("rewritten");
        previous = Some(hash);
    }
}

/// AJ1 (exploit): the check read the latest record of the chain heads only, so a history rewritten
/// with recomputed hashes and then anchored again by the daily job verified for good. Every
/// record is checked: the rewrite still contradicts the anchor taken before it. The other
/// direction: an untouched item anchored twice verifies.
#[corlith_db::test]
async fn aj1_a_rewrite_anchored_again_still_breaks(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let honest = article(ctx, &root, false).await;
    let rewritten = article(ctx, &root, false).await;
    let at_start = report(ctx).await.anchors;
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored again");
    let found = report(ctx).await;
    assert!(found.breaks.is_empty(), "{:?}", found.breaks);
    assert_eq!(
        found.anchors,
        at_start + 2,
        "every record of the heads is read"
    );
    rewrite(&raw, ctx, rewritten.id).await;
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("the daily job anchors the rewrite");
    let found = breaks_of(&report(ctx).await);
    assert!(
        found.contains(&(rewritten.id, Problem::Unanchored)),
        "{found:?}"
    );
    assert!(
        !found.iter().any(|(item, _)| *item == honest.id),
        "{found:?}"
    );
}

/// AJ12 (exploit): only the latest record of the heads was held to its digest, so once a second
/// one existed the baseline's rows could be raised (more revisions "written before the chain")
/// and the hashes nulled unseen. Every record is held to its digest. The other direction: an
/// untouched baseline is not reported changed.
#[corlith_db::test]
async fn aj12_the_baseline_is_held_to_its_digest_after_a_later_anchor(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    let baseline = corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("baseline");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("a later anchor");
    assert!(!report(ctx).await.heads_changed);
    raw.execute(
        &Query::update()
            .table(corlith_kernel::revisions::HEADS_TABLE)
            .value("unhashed", 5_i64)
            .and_where(Expr::col("anchor_id").eq(baseline))
            .and_where(Expr::col("item").eq(item.id))
            .to_owned(),
    )
    .await
    .expect("raised");
    assert!(
        report(ctx).await.heads_changed,
        "the baseline's rows no longer give its digest"
    );
}

/// A content record written into the waiting table by hand, `age` seconds old.
async fn waiting_row(db: &Db, action: &str, item: Uuid, summary: serde_json::Value, age: i64) {
    waiting_row_by(
        db,
        (action, item),
        summary,
        json!({ "kind": "system", "source": "system" }),
        age,
    )
    .await;
}

/// [`waiting_row`] naming `by` as who made the change.
async fn waiting_row_by(
    db: &Db,
    (action, item): (&str, Uuid),
    summary: serde_json::Value,
    by: serde_json::Value,
    age: i64,
) {
    let at =
        corlith_db::Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::seconds(age))
            .expect("a time");
    db.execute(
        &Query::insert()
            .into_table(corlith_kernel::revisions::RECORDS_TABLE)
            .columns(["id", "action", "item", "summary", "created_at"])
            .values([
                Uuid::now_v7().into(),
                action.into(),
                item.into(),
                json!({ "summary": summary, "by": by }).into(),
                at.into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("written");
}

/// Make waiting row `row` eleven minutes old.
async fn age(db: &Db, row: Uuid) {
    let at =
        corlith_db::Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::minutes(11))
            .expect("a time");
    db.execute(
        &Query::update()
            .table(corlith_kernel::revisions::RECORDS_TABLE)
            .value("created_at", at)
            .and_where(Expr::col("id").eq(row))
            .to_owned(),
    )
    .await
    .expect("aged");
}

/// Forty-seventh review AN10 (exploit): a waiting record of an unknown action was carried cut to
/// its first 8 KiB, and removed, without a word: what lay beyond was gone. It is refused, nothing
/// recorded or removed, unless the operator allows the cut, having been told of it; and no one but
/// the operator is shown it.
#[corlith_db::test]
async fn an10_a_record_that_would_be_cut_is_carried_only_when_allowed(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let item = Uuid::now_v7();
    let long = "x".repeat(9 * 1024);
    waiting_row(
        &raw,
        "content.from_a_newer_release",
        item,
        json!({ "said": long }),
        660,
    )
    .await;
    let waiting = || async {
        raw.fetch_all::<(Uuid,)>(
            &Query::select()
                .column("id")
                .from(corlith_kernel::revisions::RECORDS_TABLE)
                .and_where(Expr::col("item").eq(item))
                .to_owned(),
        )
        .await
        .expect("read")
    };
    let row = waiting().await[0].0;
    let operator = Actor::testing_operator();
    let hidden =
        corlith_kernel::revisions::unknown_record(ctx, &Actor::testing_system(), row).await;
    assert!(matches!(hidden, Err(Error::AccessDenied(_))), "{hidden:?}");
    let shown = corlith_kernel::revisions::unknown_record(ctx, &operator, row)
        .await
        .expect("shown");
    assert!(shown.stuck);
    assert_eq!(shown.cut.len(), 1, "{:?}", shown.cut);
    assert_eq!(shown.cut[0].0, "summary");
    let refused = corlith_kernel::revisions::carry_unknown(ctx, &operator, row, false).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(waiting().await.len(), 1, "it still waits");
    corlith_kernel::revisions::carry_unknown(ctx, &operator, row, true)
        .await
        .expect("allowed to be cut");
    assert!(waiting().await.is_empty());
}

/// AJ2 (exploit): one trim record of an item — which a writer to the database could insert as a
/// waiting row, naming a hash of their choosing — switched off every anchor of the item for ever.
/// A trim excuses only the revisions it cut, only for a type that trims (cards); an article's
/// forged trim excuses nothing; a waiting row older than the follow-ups' bound excuses nothing and
/// fails the check. The other direction: a young row of a real kind still counts as recorded.
#[corlith_db::test]
async fn aj2_a_trim_excuses_only_what_it_cut(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    let head = item.revision_id;
    rewrite(&raw, ctx, item.id).await;
    waiting_row(
        &raw,
        governance::actions::CONTENT_REVISIONS_TRIM.name(),
        item.id,
        json!({ "item": item.id, "revisions": 1, "newest_hash": "x", "destroyed": [head] }),
        1,
    )
    .await;
    let found = report(ctx).await;
    assert!(
        breaks_of(&found).contains(&(item.id, Problem::Unanchored)),
        "an article's trim excuses nothing: {:?}",
        found.breaks
    );
    assert_eq!(found.stuck_records, 0);
    // A row past the bound excuses nothing and is reported.
    waiting_row(
        &raw,
        governance::actions::CONTENT_DELETE.name(),
        Uuid::now_v7(),
        json!({ "item": Uuid::now_v7(), "revisions": 1, "newest_hash": "x" }),
        3600,
    )
    .await;
    assert_eq!(report(ctx).await.stuck_records, 1);
    let stuck = corlith_kernel::paths::stuck_follow_ups(&ctx.db)
        .await
        .expect("read");
    assert!(
        stuck.listed.iter().any(|waiting| waiting.kind == "record"),
        "listed by `db check-paths`"
    );
}

/// AJ4 (exploit): a waiting row the runner could not read failed its batch, and the same row was
/// read first every time: no later record reached the log, silently. Forty-fourth review AK4
/// (exploit): the fix then carried such a row as a `content.record_invalid` record that kept
/// neither its actor nor its summary, and removed it — a newer release's record, read by an older
/// instance, was lost. Now a row of an action this version does not know is left waiting for a
/// release that knows it (listed as stuck once old), a row whose actor cannot be read is carried
/// with what it said, bounded and marked as unverified, and the records behind either are carried.
#[corlith_db::test]
async fn aj4_an_unreadable_record_is_carried_as_what_it_is(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let newer = Uuid::now_v7();
    waiting_row(
        &raw,
        "content.from_a_newer_release",
        newer,
        json!({ "kept": true }),
        1,
    )
    .await;
    let garbled = Uuid::now_v7();
    waiting_row_by(
        &raw,
        (governance::actions::CONTENT_DELETE.name(), garbled),
        json!({ "item": garbled, "revisions": 2, "newest_hash": "abc" }),
        json!({ "kind": 7, "who": "someone" }),
        1,
    )
    .await;
    let later = article(ctx, &root, false).await;
    ctx.entity_access
        .delete(&principal(ctx, &root).await, later.id)
        .await
        .expect("deleted");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out despite the bad rows");
    let of = |action: governance::AuditAction| async move {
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
    };
    let invalid = of(governance::actions::CONTENT_RECORD_INVALID).await;
    assert_eq!(invalid.len(), 1, "only the garbled row: {invalid:?}");
    let invalid = &invalid[0];
    assert_eq!(invalid.summary["item"], garbled.to_string());
    assert_eq!(invalid.summary["action"], "content.delete");
    assert_eq!(
        invalid.summary["unverified"]["summary"]["newest_hash"], "abc",
        "what the row said is kept"
    );
    assert_eq!(invalid.summary["unverified"]["by"]["who"], "someone");
    assert!(
        of(governance::actions::CONTENT_DELETE)
            .await
            .iter()
            .any(|entry| entry.summary["item"] == later.id.to_string()),
        "the record behind them is carried"
    );
    let left: Vec<(Uuid, String)> = raw
        .fetch_all(
            &Query::select()
                .columns(["item", "action"])
                .from(corlith_kernel::revisions::RECORDS_TABLE)
                .to_owned(),
        )
        .await
        .expect("read");
    assert_eq!(
        left,
        [(newer, "content.from_a_newer_release".to_owned())],
        "the newer release's row waits for a release that knows it"
    );
}

/// Forty-fifth review AL10: a row of an action this version does not know waited for ever and
/// failed the content check for ever, with no way out. The operator carries it as invalid — made
/// by the operator, with what it said — and it is gone; refused for anyone but the operator and
/// for a row of a known action (the runner carries those). And a batch's worth of such rows does
/// not hold back a known one behind them.
#[corlith_db::test]
async fn al10_the_operator_carries_a_stuck_unknown_record(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    // More unknown rows than one batch, then a known one: the known one is carried.
    for _ in 0..201 {
        waiting_row(
            &raw,
            "content.from_a_newer_release",
            Uuid::now_v7(),
            json!({}),
            1,
        )
        .await;
    }
    let known = Uuid::now_v7();
    waiting_row(
        &raw,
        governance::actions::CONTENT_DELETE.name(),
        known,
        json!({ "item": known, "revisions": 1, "newest_hash": "abc" }),
        0,
    )
    .await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let left = |action: &'static str| {
        let raw = raw.clone();
        async move {
            raw.fetch_all::<(Uuid,)>(
                &Query::select()
                    .column("id")
                    .from(corlith_kernel::revisions::RECORDS_TABLE)
                    .and_where(Expr::col("action").eq(action))
                    .to_owned(),
            )
            .await
            .expect("read")
            .into_iter()
            .map(|(id,)| id)
            .collect::<Vec<_>>()
        }
    };
    assert!(
        left(governance::actions::CONTENT_DELETE.name())
            .await
            .is_empty(),
        "the known record behind them is carried"
    );
    let stuck = left("content.from_a_newer_release").await;
    assert_eq!(stuck.len(), 201);
    let row = stuck[0];
    let invalid = || async {
        governance::audit_log(
            ctx,
            &governance::AuditQuery {
                action: Some(
                    governance::actions::CONTENT_RECORD_INVALID
                        .name()
                        .to_owned(),
                ),
                limit: 10,
                ..governance::AuditQuery::default()
            },
        )
        .await
        .expect("log")
        .entries
    };
    let before = invalid().await.len();
    let refused =
        corlith_kernel::revisions::carry_unknown(ctx, &Actor::testing_system(), row, false).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    // Forty-seventh review AN10: a row written a moment ago may be a newer release's, about to be
    // carried properly: refused while young, and said to be.
    let shown = corlith_kernel::revisions::unknown_record(ctx, &Actor::testing_operator(), row)
        .await
        .expect("shown");
    assert_eq!(
        (shown.action.as_str(), shown.stuck, shown.cut.len()),
        ("content.from_a_newer_release", false, 0)
    );
    let young =
        corlith_kernel::revisions::carry_unknown(ctx, &Actor::testing_operator(), row, true).await;
    assert!(matches!(young, Err(Error::Conflict(_))), "{young:?}");
    assert_eq!(invalid().await.len(), before, "nothing recorded");
    age(&raw, row).await;
    corlith_kernel::revisions::carry_unknown(ctx, &Actor::testing_operator(), row, false)
        .await
        .expect("carried by the operator");
    let records = invalid().await;
    assert_eq!(records.len(), before + 1);
    assert_eq!(records[0].summary["row"], row.to_string());
    assert_eq!(records[0].summary["action"], "content.from_a_newer_release");
    assert_eq!(records[0].actor_kind, "operator", "{:?}", records[0]);
    assert!(!left("content.from_a_newer_release").await.contains(&row));
    let again =
        corlith_kernel::revisions::carry_unknown(ctx, &Actor::testing_operator(), row, false).await;
    assert!(matches!(again, Err(Error::NotFound(_))), "{again:?}");
    let known_row = Uuid::now_v7();
    waiting_row(
        &raw,
        governance::actions::CONTENT_DELETE.name(),
        known_row,
        json!({ "item": known_row, "revisions": 1, "newest_hash": "abc" }),
        0,
    )
    .await;
    let known_id = left(governance::actions::CONTENT_DELETE.name()).await[0];
    let refused =
        corlith_kernel::revisions::carry_unknown(ctx, &Actor::testing_operator(), known_id, false)
            .await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
}

/// AJ7 (exploit): a deletion refused for a reference answered the entity crate's message, which
/// names the referring item and its field, though the caller may not view it. `items::delete`
/// masks it, for the web API and the tools alike.
#[corlith_db::test]
async fn aj7_a_refused_deletion_names_no_referrer(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    corlith_kernel::terms::create_set(ctx, &Actor::testing_operator(), name("tags"), "Tags", "")
        .await
        .expect("a term set");
    let root_principal = principal(ctx, &root).await;
    let parent = ctx
        .entity_access
        .create(
            &root_principal,
            name("term"),
            name("tags"),
            edit("Parent", true),
        )
        .await
        .expect("a term");
    // A reference that refuses the deletion: an article field naming the term, restrict.
    let mut subtype = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    subtype.fields.push(
        corlith_entity::FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .settings(json!({ "target_type": "term", "on_delete": "restrict" })),
    );
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("a field");
    let mut fields = serde_json::Map::new();
    fields.insert("topic".to_owned(), json!(parent.id));
    let referrer = ctx
        .entity_access
        .create(
            &root_principal,
            name("content"),
            name("article"),
            corlith_kernel::EntityEdit {
                title: "Refers".to_owned(),
                published: false,
                fields,
            },
        )
        .await
        .expect("a referrer");
    let error = corlith_kernel::items::delete(ctx, &root_principal, parent.id, None)
        .await
        .expect_err("refused");
    let Error::Conflict(message) = error else {
        panic!("a conflict: {error}");
    };
    assert!(
        !message.contains(&referrer.id.to_string()) && !message.contains("topic"),
        "{message}"
    );
}

/// AJ8 (exploit): a revert carried no revision, so an edit made between a tool's plan and its
/// commit was overwritten, and the published state was restored from the revision though the
/// check before said it would not change. Held to the revision read: a change made since is a
/// conflict; the published state the item has when the restore is written is kept. A deletion is
/// held the same way. The other direction: against the current revision both go through.
#[corlith_db::test]
async fn aj8_a_revert_and_a_deletion_are_held_to_the_revision_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let by = principal(ctx, &root).await;
    let first = article(ctx, &root, false).await;
    let second = ctx
        .entity_access
        .update(&by, first.id, first.revision_id, edit("Second", false))
        .await
        .expect("saved");
    // Read at `second`; someone publishes meanwhile.
    let third = ctx
        .entity_access
        .update(&by, second.id, second.revision_id, edit("Third", true))
        .await
        .expect("published meanwhile");
    let stale = ctx
        .entity_access
        .revert_against(
            &by,
            first.id,
            first.revision_id,
            Some(second.revision_id),
            true,
        )
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
    let reverted = ctx
        .entity_access
        .revert_against(
            &by,
            first.id,
            first.revision_id,
            Some(third.revision_id),
            true,
        )
        .await
        .expect("reverted against the current revision");
    assert!(reverted.status, "the published state is kept");
    assert_eq!(reverted.title, "An article");
    let stale = corlith_kernel::items::delete(ctx, &by, first.id, Some(third.revision_id)).await;
    assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
    corlith_kernel::items::delete(ctx, &by, first.id, Some(reverted.revision_id))
        .await
        .expect("deleted");
}

/// AJ10 (exploit): two menu changes made at once each read the menu and saved the whole tree, so
/// the later one removed the other's link. A save computed from a menu is refused when the
/// stored menu is no longer it. The other direction: from the menu as stored, it is saved.
#[corlith_db::test]
async fn aj10_a_menu_save_is_held_to_the_menu_read(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let read = ctx.paths.menu("main").await.expect("the main menu");
    let link = |id: &str| corlith_paths::menu::MenuLink {
        id: id.to_owned(),
        title: id.to_owned(),
        target: corlith_paths::menu::LinkTarget::Path {
            path: format!("/{id}"),
        },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    let operator = Actor::testing_operator();
    corlith_kernel::paths::save_menu_over(ctx, &operator, read.clone(), vec![link("first")])
        .await
        .expect("saved from the menu as stored");
    let lost =
        corlith_kernel::paths::save_menu_over(ctx, &operator, read, vec![link("second")]).await;
    assert!(matches!(lost, Err(Error::Conflict(_))), "{lost:?}");
    let stored = ctx.paths.menu("main").await.expect("the main menu");
    assert_eq!(stored.links.len(), 1);
    assert_eq!(stored.links[0].id, "first", "the first change is kept");
}

/// AJ15 (exploit): nothing in the schema stopped two revisions of an item taking one place in its
/// chain. A second revision at a place taken is refused by the database.
#[corlith_db::test]
async fn aj15_a_place_in_a_chain_is_taken_once(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    let by = principal(ctx, &root).await;
    let second = ctx
        .entity_access
        .update(&by, item.id, item.revision_id, edit("Second", false))
        .await
        .expect("saved");
    let revisions = ctx.entities.revisions(item.id).await.expect("revisions");
    let first_place = revisions
        .iter()
        .find(|revision| revision.id == item.revision_id)
        .and_then(|revision| revision.seq)
        .expect("a place");
    let forked = raw
        .execute(
            &Query::update()
                .table("entity_revisions")
                .value("seq", first_place)
                .and_where(Expr::col("id").eq(second.revision_id))
                .to_owned(),
        )
        .await;
    assert!(forked.is_err(), "two revisions at one place");
}
