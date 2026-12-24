//! The forty-second review's findings (`docs/security/reviews/2026-12-20-forty-second-review.md`):
//! the token tree's sweep (AI10), the record of content saves — destructions and publications
//! recorded at the sink and in the change's own transaction (AI2, AI3, AI9), the chain anchored
//! where the check looks (AI1, AI7), ordered by the chain and not a clock (AI4) — and the
//! executor and a password proof (AI5).

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::chain::Problem;
use corlith_kernel::governance::{self, Actor, Bearer, Origin};
use corlith_kernel::{App, AppBuilder, AppContext};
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

// ---------------------------------------------------------------------------------------
// AI10: the token tree's sweep
// ---------------------------------------------------------------------------------------

/// A token of `owner` made by `actor`.
async fn mint(
    ctx: &AppContext,
    actor: &Actor,
    owner: &User,
    name: &str,
) -> Result<governance::api_tokens::Created, Error> {
    governance::api_tokens::create(
        ctx,
        actor,
        governance::api_tokens::NewToken {
            owner: owner.id,
            name: name.to_owned(),
            scopes: Some(vec!["api.tokens.own".to_owned()]),
            expires_in_days: Some(7),
        },
    )
    .await
}

/// Account `owner` acting with token `token`, narrowed to its scope.
fn with_token(owner: &User, token: Uuid) -> Actor {
    Actor::unattended(owner.id)
        .within(&["api.tokens.own".to_owned()].into_iter().collect())
        .from_origin(Origin::testing(Bearer::Unattended, false).with_token(token))
}

async fn revoked(ctx: &AppContext, id: Uuid) -> bool {
    let (at,): (Option<corlith_db::Timestamp>,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .column("revoked_at")
                .from(governance::api_tokens::TOKENS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("the token");
    at.is_some()
}

/// Set token `id` unrevoked, as a restore from a backup writes it.
async fn restore(db: &Db, id: Uuid) {
    db.execute(
        &Query::update()
            .table(governance::api_tokens::TOKENS_TABLE)
            .value("revoked_at", Option::<corlith_db::Timestamp>::None)
            .value("revoked_by", Option::<Uuid>::None)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("restored");
}

/// AI10 (exploit): the sweep descended only through the children it had just revoked, so under a
/// revoked child a grandchild restored unrevoked stayed usable when the root was revoked again.
/// The whole tree is walked, whatever each entry's state; the other direction, a token outside
/// the tree is left alone.
#[corlith_db::test]
async fn ai10_the_sweep_reaches_a_grandchild_under_a_revoked_child(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let grand = mint(ctx, &Actor::testing_operator(), &root, "g")
        .await
        .expect("g");
    let child = mint(ctx, &with_token(&root, grand.record.id), &root, "c")
        .await
        .expect("c");
    let grandchild = mint(ctx, &with_token(&root, child.record.id), &root, "d")
        .await
        .expect("d");
    let other = mint(ctx, &Actor::testing_operator(), &root, "other")
        .await
        .expect("other");
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), grand.record.id)
        .await
        .expect("revoked");
    assert!(revoked(ctx, grandchild.record.id).await);
    restore(&raw, grandchild.record.id).await;
    assert!(
        revoked(ctx, child.record.id).await,
        "the child stays revoked"
    );
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), grand.record.id)
        .await
        .expect("revoked again");
    assert!(
        revoked(ctx, grandchild.record.id).await,
        "the grandchild under a revoked child is swept"
    );
    assert!(!revoked(ctx, other.record.id).await, "outside the tree");
}

// ---------------------------------------------------------------------------------------
// The record of content saves
// ---------------------------------------------------------------------------------------

fn name(value: &str) -> corlith_core::Identifier {
    corlith_core::Identifier::new(value).expect("an identifier")
}

/// The audit records of `action`, newest first.
async fn records(ctx: &AppContext, action: governance::AuditAction) -> Vec<governance::AuditEntry> {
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

/// An article made by account `author` (its principal), published or not.
async fn article(ctx: &AppContext, author: &User, published: bool) -> corlith_entity::Entity {
    let principal = ctx
        .access
        .principal_for(Some(author.id))
        .await
        .expect("principal");
    ctx.entity_access
        .create(
            &principal,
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

/// AI2 (exploit): the record of a destruction of revisions was written only inside a caller's
/// recording scope, and silently skipped outside one — a deletion through the entity service
/// directly, as `cards::delete_translation` and the plugin host without the access layer did,
/// left no record. It is written at the sink, in the deleting transaction, whoever calls; who
/// made it unknown is said so. The other direction: a deletion through the access layer names
/// its account.
#[corlith_db::test]
async fn ai2_every_deletion_is_recorded_whoever_calls(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let direct = article(ctx, &root, false).await;
    ctx.entities.delete(direct.id).await.expect("deleted");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let deleted = records(ctx, governance::actions::CONTENT_DELETE).await;
    let record = deleted
        .iter()
        .find(|entry| entry.summary["item"] == direct.id.to_string())
        .expect("the direct deletion is recorded");
    assert_eq!(record.summary["revisions"], 1);
    assert!(record.summary["newest_hash"].is_string());
    assert_eq!(
        (record.actor_kind.as_str(), record.source.as_str()),
        ("system", "unattended"),
        "no one known, and said so"
    );
    let through = article(ctx, &root, false).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    ctx.entity_access
        .delete(&principal, through.id)
        .await
        .expect("deleted");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let deleted = records(ctx, governance::actions::CONTENT_DELETE).await;
    let record = deleted
        .iter()
        .find(|entry| entry.summary["item"] == through.id.to_string())
        .expect("recorded");
    assert_eq!(
        record.actor_id.as_deref(),
        Some(root.id.to_string().as_str())
    );
}

/// AI3 (exploit): the record was written by the request's own future after the commit, behind a
/// wait for the gate, so a request dropped there (a client that goes away) left the deletion
/// unrecorded. The record is in the deletion's transaction: the deletion's own future is
/// dropped as soon as it has committed — before anything is carried out — and the record still
/// reaches the log; nothing reaches it for a deletion that did not commit.
#[corlith_db::test]
async fn ai3_a_dropped_request_loses_no_record(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    // The gate is held, as by a long import: before, the request waited for it after its commit
    // and a drop there lost the record. (On SQLite, which has one writer, the gate's open
    // transaction holds back every write — the deletion's own too —, so there the gate is not held:
    // the deletion still completes without waiting for it.)
    let held = if ctx.db.dialect() == corlith_db::Dialect::Sqlite {
        None
    } else {
        Some(ctx.governance.lock().await.expect("the gate"))
    };
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let deletion = ctx.entity_access.delete(&principal, item.id);
    // It completes without the gate: nothing of the request waits for it any more.
    tokio::time::timeout(std::time::Duration::from_secs(20), deletion)
        .await
        .expect("the deletion does not wait for the gate")
        .expect("deleted");
    if let Some(held) = held {
        held.release().await.expect("released");
    }
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    assert!(
        records(ctx, governance::actions::CONTENT_DELETE)
            .await
            .iter()
            .any(|entry| entry.summary["item"] == item.id.to_string()),
        "recorded though the request is gone"
    );
}

/// AI9 (exploit): a translation created published, and a plugin's save that changed `status`,
/// published with no `content.publish` record: the record was written by each caller of the
/// access layer that remembered to. It is written at the sink for every writer — here a save
/// through the entity service directly, as the plugin host makes — and the other direction: a
/// save that does not change the published state writes none.
#[corlith_db::test]
async fn ai9_every_publication_is_recorded_whoever_saves(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    let before = records(ctx, governance::actions::CONTENT_PUBLISH)
        .await
        .len();
    let saved = ctx
        .entities
        .update(
            item.id,
            item.revision_id,
            corlith_entity::EntityData::new("An article").published(true),
            corlith_entity::RevisionMeta::new(None, "saved"),
        )
        .await
        .expect("published by a direct save");
    let unchanged = ctx
        .entities
        .update(
            saved.id,
            saved.revision_id,
            corlith_entity::EntityData::new("Still published").published(true),
            corlith_entity::RevisionMeta::new(None, "saved"),
        )
        .await
        .expect("saved again");
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let published = records(ctx, governance::actions::CONTENT_PUBLISH).await;
    assert_eq!(published.len(), before + 1, "one record: {published:?}");
    assert_eq!(
        published[0].summary["revision"],
        saved.revision_id.to_string()
    );
    assert_ne!(
        published[0].summary["revision"],
        unchanged.revision_id.to_string()
    );
    assert!(published[0].summary["hash"].is_string());
}

/// The breaks `audit verify --content` finds now.
async fn breaks(ctx: &AppContext) -> Vec<(Uuid, Problem)> {
    corlith_kernel::revisions::verify(ctx)
        .await
        .expect("verified")
        .breaks
        .into_iter()
        .map(|found| (found.item, found.problem))
        .collect()
}

/// Rewrite every revision of `item` from the `from`-th on (in the chain's order) as an attacker
/// with the database would: `change` each, and recompute its hash and the next one's link, so the
/// chain is consistent again.
async fn rewrite(
    db: &Db,
    ctx: &AppContext,
    item: Uuid,
    change: impl Fn(&mut corlith_entity::Revision),
) {
    let mut revisions = ctx.entities.revisions(item).await.expect("revisions");
    revisions.sort_by_key(|revision| revision.seq);
    let mut previous: Option<String> = None;
    for mut revision in revisions {
        change(&mut revision);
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

/// AI1 (exploit): the check read no record that names a revision's hash, and no head of an
/// item's chain was kept anywhere, so a history rewritten with recomputed hashes, or cut at its
/// tail, verified. A rewrite of a published revision breaks at the publication's record; a
/// rewrite of a history recorded by the heads anchor breaks at the anchor; a tail cut breaks at
/// the anchor; an item gone with no recorded deletion breaks. The other direction: an intact site
/// and an honest deletion verify.
#[corlith_db::test]
async fn ai1_a_rewritten_or_cut_history_breaks_at_what_the_log_recorded(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let published = article(ctx, &root, true).await;
    let anchored = article(ctx, &root, false).await;
    let cut = article(ctx, &root, false).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let mut last = cut.clone();
    for title in ["two", "three"] {
        last = ctx
            .entity_access
            .update(
                &principal,
                last.id,
                last.revision_id,
                corlith_kernel::EntityEdit {
                    title: title.to_owned(),
                    published: false,
                    fields: serde_json::Map::new(),
                },
            )
            .await
            .expect("saved");
    }
    let gone = article(ctx, &root, false).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    assert!(breaks(ctx).await.is_empty(), "intact");

    rewrite(&raw, ctx, published.id, |revision| {
        revision.title = "Rewritten".to_owned();
    })
    .await;
    rewrite(&raw, ctx, anchored.id, |revision| {
        revision.title = "Rewritten".to_owned();
    })
    .await;
    // The tail cut: the newest revision removed and the row pointed at the one before.
    let mut revisions = ctx.entities.revisions(cut.id).await.expect("revisions");
    revisions.sort_by_key(|revision| revision.seq);
    let kept = revisions[revisions.len() - 2].id;
    raw.execute(
        &Query::update()
            .table("entities")
            .value("revision_id", kept)
            .and_where(Expr::col("id").eq(cut.id))
            .to_owned(),
    )
    .await
    .expect("pointed back");
    raw.execute(
        &Query::delete()
            .from_table("entity_revisions")
            .and_where(Expr::col("id").eq(last.revision_id))
            .to_owned(),
    )
    .await
    .expect("cut");
    // An item removed with no deletion recorded.
    raw.execute(
        &Query::delete()
            .from_table("entities")
            .and_where(Expr::col("id").eq(gone.id))
            .to_owned(),
    )
    .await
    .expect("removed");
    let found = breaks(ctx).await;
    for (item, problem) in [
        (published.id, Problem::Unanchored),
        (anchored.id, Problem::Unanchored),
        (cut.id, Problem::Unanchored),
        (gone.id, Problem::DeletedUnrecorded),
    ] {
        assert!(
            found.contains(&(item, problem)),
            "{item} {problem:?}: {found:?}"
        );
    }
}

/// AI7 (exploit): every hash of an item set to nothing made its whole history "written before
/// the chain existed": no break, only a count. Once the baseline is recorded (at the start), an
/// item with more revisions without a hash than it accounted for — none, for one made after it —
/// breaks. The other direction: the baseline's own legacy revisions verify.
#[corlith_db::test]
async fn ai7_a_history_downgraded_to_unhashed_breaks(db: Db) {
    let raw = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let item = article(ctx, &root, false).await;
    corlith_kernel::revisions::anchor_heads(ctx)
        .await
        .expect("anchored");
    assert!(breaks(ctx).await.is_empty());
    raw.execute(
        &Query::update()
            .table("entity_revisions")
            .value("hash", Option::<String>::None)
            .value("previous_hash", Option::<String>::None)
            .and_where(Expr::col("entity_id").eq(item.id))
            .to_owned(),
    )
    .await
    .expect("downgraded");
    let found = breaks(ctx).await;
    assert!(found.contains(&(item.id, Problem::Downgraded)), "{found:?}");
}

/// AI4 (exploit): the chain's order was its revisions' ids, which are each writing instance's
/// clock: a revision written with an id smaller than its predecessor's (a clock stepped back, or
/// another instance's behind) made the next save link to the wrong revision and the check report
/// tampering for ever. The order is each revision's place in its item's chain: a save after a
/// revision with a smaller id links to it, and the chain verifies.
#[corlith_db::test]
async fn ai4_a_clock_that_went_back_does_not_break_the_chain(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let first = article(ctx, &root, false).await;
    let behind = corlith_entity::with_next_revision_id(
        Uuid::from_u128(1),
        ctx.entities.update(
            first.id,
            first.revision_id,
            corlith_entity::EntityData::new("written by a clock behind"),
            corlith_entity::RevisionMeta::new(None, "saved"),
        ),
    )
    .await
    .expect("saved");
    assert!(behind.revision_id < first.revision_id);
    let after = ctx
        .entities
        .update(
            behind.id,
            behind.revision_id,
            corlith_entity::EntityData::new("after it"),
            corlith_entity::RevisionMeta::new(None, "saved"),
        )
        .await
        .expect("saved");
    let revisions = ctx.entities.revisions(first.id).await.expect("revisions");
    let of = |id: Uuid| {
        revisions
            .iter()
            .find(|revision| revision.id == id)
            .expect("a revision")
    };
    assert_eq!(
        of(after.revision_id).previous_hash,
        of(behind.revision_id).hash,
        "it follows the revision before it in the chain"
    );
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    assert!(breaks(ctx).await.is_empty(), "{:?}", breaks(ctx).await);
}

// ---------------------------------------------------------------------------------------
// AI5: a password proof and the executor
// ---------------------------------------------------------------------------------------

fn session(user: &User) -> Actor {
    Actor::user(user.id).from_origin(
        Origin::testing(Bearer::Session, false).with_session("0123456789abcdef".to_owned()),
    )
}

async fn proof_of(ctx: &AppContext, user: &User) -> corlith_kernel::step_up::PasswordConfirmed {
    match corlith_kernel::step_up::confirm_password(ctx, user.id, PASSWORD)
        .await
        .expect("confirmed")
    {
        corlith_kernel::step_up::StepUp::Confirmed(proof) => proof,
        other => panic!("the password is right: {other:?}"),
    }
}

/// Every document the operator exports, with `system.site` named `name`, as an import's input.
async fn import_input(ctx: &AppContext, name: &str) -> serde_json::Value {
    let mut documents = corlith_kernel::config_transfer::export_documents_within(
        ctx,
        &governance::Authority::Full,
        true,
    )
    .await
    .expect("exported");
    documents.insert(
        "system.site".to_owned(),
        serde_json::json!({ "name": name, "front_page_subtype": "" }),
    );
    serde_json::json!({ "documents": documents })
}

/// AI5: the forty-first review asked for `config.import` run through `tools::run` by a session
/// that gave its password and no step-up. The executor's decision asks the step-up of every tool
/// that changes authority before the site prepares the call, so such a session is refused — the
/// witness the site would make for it is reached by no caller today (no front carries a
/// password proof), and the records say so (AH5 stays open). Run end to end: refused on
/// `step_up`, as a dry run and as the call, and nothing is imported; the other direction, the
/// operator through the same executor imports.
#[corlith_db::test]
async fn ai5_a_password_proof_alone_is_refused_by_the_executor(db: Db) {
    use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    for dry_run in [true, false] {
        let actor = session(&root)
            .with_password(proof_of(ctx, &root).await)
            .expect("its own proof");
        let invoker = Invoker::of(principal.clone(), actor, tools::Front::Api);
        let ran = tools::run(
            ctx,
            &invoker,
            "config.import",
            import_input(ctx, "By a proof").await,
            Flags {
                confirmed: true,
                dry_run,
            },
        )
        .await;
        assert!(
            matches!(&ran, Err(Error::Validation(errors)) if !errors.get(governance::STEP_UP_FIELD).is_empty()),
            "dry run {dry_run}: {ran:?}"
        );
    }
    assert!(
        ctx.config
            .list("")
            .await
            .expect("config")
            .get("system.site")
            .is_none_or(|site| site["name"] != "By a proof"),
        "nothing imported"
    );
    tools::run(
        ctx,
        &Invoker::operator(&OperatorKey::testing()),
        "config.import",
        import_input(ctx, "By the operator").await,
        Flags {
            confirmed: true,
            dry_run: false,
        },
    )
    .await
    .expect("the operator imports");
    assert_eq!(
        ctx.config.list("").await.expect("config")["system.site"]["name"],
        "By the operator"
    );
}

/// AI5's residual: the witness of a tool call had no deadline — once made it admitted the call's
/// commit however late. It is good within the proof's lifetime of its making, and refused after.
#[corlith_db::test]
async fn ai5_a_calls_witness_expires_with_the_proofs_lifetime(db: Db) {
    use corlith_kernel::tools::{self, Invoker};
    use corlith_tools::{Invoker as _, Site as _};
    let clock = corlith_cache::ManualClock::fixed();
    let app = AppBuilder::testing(db)
        .clock(clock.clone())
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let definition = tools::registry()
        .expect("tools")
        .get("config.import")
        .expect("the import tool")
        .definition;
    let documents = |name: &'static str| async move {
        corlith_kernel::config_transfer::Documents::from_values(
            import_input(ctx, name).await["documents"]
                .as_object()
                .expect("documents")
                .clone()
                .into_iter()
                .collect(),
        )
        .expect("documents")
    };
    for (late, expected) in [(false, true), (true, false)] {
        let actor = session(&root)
            .with_password(proof_of(ctx, &root).await)
            .expect("its own proof");
        let invoker = Invoker::of(principal.clone(), actor, tools::Front::Api);
        let call = ctx
            .prepare(&invoker, definition, false)
            .await
            .expect("the proof is good")
            .expect("a witness for the call");
        if late {
            clock.advance(
                corlith_kernel::step_up::PROOF_LIFETIME + std::time::Duration::from_secs(1),
            );
        }
        let committed = governance::import_config(
            ctx,
            &call
                .bound(definition)
                .actor()
                .clone()
                .via(governance::Source::Import),
            documents("Witnessed").await,
            false,
        )
        .await;
        assert_eq!(committed.is_ok(), expected, "late {late}: {committed:?}");
    }
}
