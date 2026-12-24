//! The forty-first review's findings at the authority gate and the tools: an empty `only` is
//! not a full import (AH4), a password proof admits one tool call — its plan and its commit
//! (AH5), and the token tree records and sweeps what it should (AH9).

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_kernel::config_transfer::{self, Documents};
use corlith_kernel::governance::{self, Actor, Authority, Bearer, Origin, STEP_UP_FIELD, Source};
use corlith_kernel::step_up::{self, StepUp};
use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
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

fn refused_with(result: &Result<impl std::fmt::Debug, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

/// Every document the operator exports, with `system.site` named `name`.
async fn documents_with_site(ctx: &AppContext, name: &str) -> Documents {
    let mut documents = config_transfer::export_documents_within(ctx, &Authority::Full, true)
        .await
        .expect("exported");
    documents.insert(
        "system.site".to_owned(),
        json!({ "name": name, "front_page_subtype": "" }),
    );
    Documents::from_values(documents).expect("documents")
}

// ---------------------------------------------------------------------------------------
// AH4: "only these: none" is not "everything"
// ---------------------------------------------------------------------------------------

/// AH4 (exploit): `"only": []` was read as no `only` at all — a full import, which deletes every
/// stored document not given. An empty list is refused on `only` and changes nothing, as a dry
/// run and as the real call; a list that names a document imports just that one.
#[corlith_db::test]
async fn ah4_an_empty_only_list_is_refused_and_deletes_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let stored = ctx.config.list("").await.expect("config");
    assert!(stored.len() > 1, "the site has documents to lose");
    let operator = Invoker::operator(&OperatorKey::testing());
    let input = |only: serde_json::Value| {
        json!({
            "documents": { "system.site": { "name": "Only", "front_page_subtype": "" } },
            "only": only,
        })
    };
    for flags in [
        Flags {
            confirmed: true,
            dry_run: false,
        },
        Flags {
            confirmed: false,
            dry_run: true,
        },
    ] {
        let ran = tools::run(ctx, &operator, "config.import", input(json!([])), flags).await;
        assert!(refused_with(&ran, "only"), "{flags:?}: {ran:?}");
        assert_eq!(ctx.config.list("").await.expect("config"), stored);
    }
    // The gate itself: an import of only no documents is refused, previewed or real.
    let none = governance::ImportScope::Only(std::collections::BTreeSet::new());
    let previewed = governance::preview_import_in(
        ctx,
        &Actor::testing_operator(),
        documents_with_site(ctx, "None").await,
        &none,
    )
    .await;
    assert!(refused_with(&previewed, "only"), "{previewed:?}");
    let imported = governance::import_config_in(
        ctx,
        &Actor::testing_operator(),
        documents_with_site(ctx, "None").await,
        false,
        &none,
    )
    .await;
    assert!(refused_with(&imported, "only"), "{imported:?}");
    assert_eq!(ctx.config.list("").await.expect("config"), stored);
    tools::run(
        ctx,
        &operator,
        "config.import",
        input(json!(["system.site"])),
        Flags {
            confirmed: true,
            dry_run: false,
        },
    )
    .await
    .expect("imported");
    let after = ctx.config.list("").await.expect("config");
    assert_eq!(after["system.site"]["name"], "Only");
    let deleted: Vec<&String> = stored
        .keys()
        .filter(|name| !after.contains_key(*name))
        .collect();
    assert!(deleted.is_empty(), "nothing was deleted: {deleted:?}");
}

// ---------------------------------------------------------------------------------------
// AH5: one proof, one tool call
// ---------------------------------------------------------------------------------------

fn session(user: &User) -> Actor {
    Actor::user(user.id).from_origin(
        Origin::testing(Bearer::Session, false).with_session("0123456789abcdef".to_owned()),
    )
}

async fn proof_of(ctx: &AppContext, user: &User) -> step_up::PasswordConfirmed {
    match step_up::confirm_password(ctx, user.id, PASSWORD)
        .await
        .expect("confirmed")
    {
        StepUp::Confirmed(proof) => proof,
        other => panic!("the password is right: {other:?}"),
    }
}

/// AH5 (exploit): the executor runs a tool's plan and its commit with copies of one actor; a
/// password proof the plan's preview used up was gone when the commit asked, so an import the
/// preview said would go through was refused. The proof is asked once for the call, and both
/// halves of that call — and nothing after it — are admitted by it.
#[corlith_db::test]
async fn ah5_a_password_proof_admits_the_plan_and_the_commit_of_one_call(db: Db) {
    use corlith_tools::{Invoker as _, Site as _};
    let app = app(db).await;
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
    let actor = session(&root)
        .with_password(proof_of(ctx, &root).await)
        .expect("its own proof");
    let invoker = Invoker::of(principal, actor, tools::Front::Api);
    // What the executor does with a call it admitted: ask for the proof once, then plan and
    // commit with the invoker that comes back.
    let call = ctx
        .prepare(&invoker, definition, false)
        .await
        .expect("the proof is good")
        .expect("a witness for the call");
    let planner = call.planning(definition);
    let committer = call.bound(definition);
    governance::preview_import(
        ctx,
        &planner.actor().clone().via(Source::Import),
        documents_with_site(ctx, "Planned").await,
    )
    .await
    .expect("the plan is admitted");
    governance::import_config(
        ctx,
        &committer.actor().clone().via(Source::Import),
        documents_with_site(ctx, "Committed").await,
        false,
    )
    .await
    .expect("the commit is admitted too");
    assert_eq!(
        ctx.config.list("").await.expect("config")["system.site"]["name"],
        "Committed"
    );
    // Single use: a second commit with the same call is refused, and so is the invoker the
    // proof was taken from.
    let again = governance::import_config(
        ctx,
        &committer.actor().clone().via(Source::Import),
        documents_with_site(ctx, "Again").await,
        false,
    )
    .await;
    assert!(refused_with(&again, STEP_UP_FIELD), "{again:?}");
    let original = governance::preview_import(
        ctx,
        &invoker.actor().clone().via(Source::Import),
        documents_with_site(ctx, "Original").await,
    )
    .await;
    assert!(refused_with(&original, STEP_UP_FIELD), "{original:?}");
}

/// AH5: a proof is never given to an actor narrowed to less than its account (a token's scope):
/// `with_password` refuses it itself, whoever calls it.
#[corlith_db::test]
async fn ah5_a_narrowed_actor_is_given_no_password_proof(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let narrowed = session(&root).within(&["config.administer".to_owned()].into_iter().collect());
    let given = narrowed.with_password(proof_of(ctx, &root).await);
    assert!(refused_with(&given, STEP_UP_FIELD), "{given:?}");
    session(&root)
        .with_password(proof_of(ctx, &root).await)
        .expect("the whole account's actor is given it");
}

// ---------------------------------------------------------------------------------------
// AH9: the token tree
// ---------------------------------------------------------------------------------------

fn scope(permissions: &[&str]) -> std::collections::BTreeSet<String> {
    permissions.iter().map(|p| (*p).to_owned()).collect()
}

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
        .within(&scope(&["api.tokens.own"]))
        .from_origin(Origin::testing(Bearer::Unattended, false).with_token(token))
}

/// `(revoked_at is set, revoked_by)` of token `id`.
async fn revocation(ctx: &AppContext, id: Uuid) -> (bool, Option<Uuid>) {
    let (at, by): (Option<corlith_db::Timestamp>, Option<Uuid>) = ctx
        .db
        .fetch_one(
            &Query::select()
                .columns(["revoked_at", "revoked_by"])
                .from(governance::api_tokens::TOKENS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("the token");
    (at.is_some(), by)
}

/// AH9 (exploit): a token's descendants were revoked with no one named as revoking them, and
/// only one generation was ever tested. Three generations go with the first, each naming who
/// revoked it.
#[corlith_db::test]
async fn ah9_three_generations_are_revoked_with_the_first_each_naming_who(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let first = mint(ctx, &Actor::testing_operator(), &root, "first")
        .await
        .expect("first");
    let second = mint(ctx, &with_token(&root, first.record.id), &root, "second")
        .await
        .expect("second");
    let third = mint(ctx, &with_token(&root, second.record.id), &root, "third")
        .await
        .expect("third");
    let revoker = Actor::unattended(root.id);
    governance::api_tokens::revoke(ctx, &revoker, first.record.id)
        .await
        .expect("revoked");
    for token in [&first, &second, &third] {
        assert_eq!(
            revocation(ctx, token.record.id).await,
            (true, Some(root.id)),
            "{}",
            token.record.name
        );
    }
}

/// AH9 (exploit): revoking a token already revoked returned before the sweep, so a descendant
/// left unrevoked (rows restored from a backup taken between the two) stayed usable. The sweep
/// runs whatever the parent's state, and what it revokes is recorded.
#[corlith_db::test]
async fn ah9_revoking_a_revoked_parent_still_sweeps_its_descendants(db: Db) {
    // The database itself, as a restore from a backup writes it (the site's handle may not).
    let restore = db.clone();
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let parent = mint(ctx, &Actor::testing_operator(), &root, "parent")
        .await
        .expect("parent");
    let child = mint(ctx, &with_token(&root, parent.record.id), &root, "child")
        .await
        .expect("child");
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), parent.record.id)
        .await
        .expect("revoked");
    // The child's row as a restored backup has it.
    restore
        .execute(
            &Query::update()
                .table(governance::api_tokens::TOKENS_TABLE)
                .value("revoked_at", Option::<corlith_db::Timestamp>::None)
                .value("revoked_by", Option::<Uuid>::None)
                .and_where(Expr::col("id").eq(child.record.id))
                .to_owned(),
        )
        .await
        .expect("restored");
    assert!(!revocation(ctx, child.record.id).await.0);
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), parent.record.id)
        .await
        .expect("revoked again");
    assert!(revocation(ctx, child.record.id).await.0, "swept");
    // A parent with nothing left to sweep records nothing more.
    let records = || async {
        governance::audit_log(
            ctx,
            &governance::AuditQuery {
                action: Some(governance::actions::API_TOKEN_REVOKE.name().to_owned()),
                limit: 10,
                ..governance::AuditQuery::default()
            },
        )
        .await
        .expect("log")
        .total
    };
    let before = records().await;
    governance::api_tokens::revoke(ctx, &Actor::testing_operator(), parent.record.id)
        .await
        .expect("nothing to do");
    assert_eq!(records().await, before);
}

/// AH9 (exploit): parentage was read from the actor's origin alone, so an actor narrowed to less
/// than its account with no token in its origin minted a token that descended from nothing and
/// outlived whatever narrowed it. Such an actor mints nothing; the same actor carrying its token
/// mints a child, and the whole account's actor an unparented token.
#[corlith_db::test]
async fn ah9_a_narrowed_actor_without_a_credential_mints_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let narrowed = Actor::unattended(root.id).within(&scope(&["api.tokens.own"]));
    let refused = mint(ctx, &narrowed, &root, "orphan").await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    let parent = mint(ctx, &Actor::unattended(root.id), &root, "parent")
        .await
        .expect("the whole account mints");
    mint(ctx, &with_token(&root, parent.record.id), &root, "child")
        .await
        .expect("a token's actor mints a child");
}
