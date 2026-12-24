//! The thirty-eighth review's findings at the authority gate: an actor narrowed to a token's
//! scope is never its whole account (AE2), an import — and its dry run — needs the step-up at
//! the gate itself and compares no secret (AE5), and the audit chain notices a stripped or
//! altered token or front (AE8). The tool fronts' share is in `corlith-cli/tests/tools.rs`.

use std::collections::BTreeSet;

use corlith_auth::{NewUser, User, UserStatus};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_kernel::config_transfer::{self, Documents};
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::governance::{
    self, Actor, Authority, Bearer, Origin, STEP_UP_FIELD, Source, UserChange, actions, two_step,
};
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

/// Account `owner` as a token scoped to `scope` acts the day it passes the step-up (an approved
/// token): its authority narrowed to the scope, no one present.
fn narrowed(owner: &User, scope: &[&str]) -> Actor {
    Actor::unattended(owner.id).within(&scope.iter().map(|p| (*p).to_owned()).collect())
}

fn refused_with(result: &Result<impl std::fmt::Debug, Error>, field: &str) -> bool {
    matches!(result, Err(Error::Validation(errors)) if !errors.get(field).is_empty())
}

// ---------------------------------------------------------------------------------------
// AE2: a narrowed actor is never its whole account
// ---------------------------------------------------------------------------------------

/// AE2 (exploit): an actor narrowed to `api.tokens.own` minted an unscoped token of its owner —
/// an administrator —, or one scoped past its own ceiling: a credential wider than the one that
/// asked. Now it mints only scoped tokens inside its ceiling.
#[corlith_db::test]
async fn ae2_a_narrowed_actor_mints_nothing_wider_than_itself(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let mint = |scopes: Option<&[&str]>| NewToken {
        owner: root.id,
        name: "minted".to_owned(),
        scopes: scopes.map(|s| s.iter().map(|p| (*p).to_owned()).collect()),
        expires_in_days: None,
    };
    // The narrowed actor acts with a token scoped as it is (forty-first review AH9: a narrowed
    // actor with no credential to descend from mints nothing at all, which
    // `forty_first_review.rs` holds), so each refusal below is the ceiling's.
    let parent = api_tokens::create(
        ctx,
        &Actor::testing_operator(),
        mint(Some(&["api.tokens.own"])),
    )
    .await
    .expect("the token the actor acts with");
    let actor = narrowed(&root, &["api.tokens.own"]).from_origin(
        corlith_kernel::governance::Origin::testing(
            corlith_kernel::governance::Bearer::Unattended,
            false,
        )
        .with_token(parent.record.id),
    );
    let unscoped = api_tokens::create(ctx, &actor, mint(None)).await;
    assert!(
        matches!(unscoped, Err(Error::AccessDenied(_))),
        "an unscoped token from a narrowed actor: {unscoped:?}"
    );
    let wider = api_tokens::create(ctx, &actor, mint(Some(&["user.administer"]))).await;
    assert!(
        matches!(wider, Err(Error::Validation(_) | Error::AccessDenied(_))),
        "a scope past the ceiling: {wider:?}"
    );
    let (_, total) = api_tokens::list(ctx, Some(root.id), 0, 10)
        .await
        .expect("list");
    assert_eq!(total, 1, "no token was made but the one it acts with");
    // Inside its ceiling it may; the owner itself may mint either (so each refusal is the
    // ceiling's).
    api_tokens::create(ctx, &actor, mint(Some(&["api.tokens.own"])))
        .await
        .expect("a token within the ceiling");
    let owner = Actor::unattended(root.id);
    api_tokens::create(ctx, &owner, mint(None))
        .await
        .expect("the owner's unscoped token");
    api_tokens::create(ctx, &owner, mint(Some(&["user.administer"])))
        .await
        .expect("the owner's scoped token");
}

/// AE2 (exploit): "changing one's own account is not a takeover" exempted a narrowed actor: an
/// administrator's token scoped to `user.administer` could change its owner's password or
/// address — and then sign in as the administrator. Now the actor's own account is guarded like
/// any other: the ceiling must cover its roles.
#[corlith_db::test]
async fn ae2_a_narrowed_actor_is_not_its_owner_for_the_takeover_rule(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let actor = narrowed(&root, &["user.administer"]);
    let password = governance::set_password(ctx, &actor, root.id, "a new long passphrase").await;
    assert!(
        matches!(password, Err(Error::AccessDenied(_))),
        "its owner's password: {password:?}"
    );
    let change = |email: &str, roles: &[&str]| UserChange {
        username: "root".to_owned(),
        email: email.to_owned(),
        status: UserStatus::Active,
        roles: roles.iter().map(|r| (*r).to_owned()).collect(),
        password: None,
    };
    let address = governance::update_user(
        ctx,
        &actor,
        root.id,
        change("taken@example.com", &["administrator"]),
        &[],
    )
    .await;
    assert!(
        matches!(address, Err(Error::AccessDenied(_))),
        "its owner's address: {address:?}"
    );
    // Nor may it demote its owner (the self-demotion and the limited-actor rules alike).
    let demoted =
        governance::update_user(ctx, &actor, root.id, change("root@example.com", &[]), &[]).await;
    assert!(demoted.is_err(), "{demoted:?}");
    let stored = ctx.users.get(root.id).await.expect("root");
    assert_eq!(stored.email, "root@example.com");
    assert_eq!(
        ctx.users.roles_of(root.id).await.expect("roles"),
        ["administrator"]
    );
    assert!(
        ctx.users
            .verify_password(root.id, PASSWORD)
            .await
            .expect("checked"),
        "the password is unchanged"
    );
    // The owner itself, unnarrowed, may change its own account.
    governance::set_password(
        ctx,
        &Actor::unattended(root.id),
        root.id,
        "a new long passphrase",
    )
    .await
    .expect("the owner's own change");
}

/// AE2 (exploit): an account's own two-step settings asked nothing but that the actor be that
/// account: a narrowed actor could cancel or replace its owner's. No scope grants that now.
#[corlith_db::test]
async fn ae2_a_narrowed_actor_changes_no_two_step_setting_of_its_owner(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let before = audit_count(ctx).await;
    let cancelled = two_step::cancel(ctx, &narrowed(&root, &["user.administer"])).await;
    assert!(
        matches!(cancelled, Err(Error::AccessDenied(_))),
        "{cancelled:?}"
    );
    assert_eq!(audit_count(ctx).await, before, "nothing was recorded");
    two_step::cancel(ctx, &Actor::unattended(root.id))
        .await
        .expect("the owner itself");
}

/// AE2: the one question every self rule asks — whether the actor stands for its whole
/// account — is false for any actor with a ceiling, whatever the ceiling holds.
#[test]
fn ae2_a_ceiling_makes_an_actor_never_its_whole_account() {
    let id = Uuid::now_v7();
    assert!(Actor::unattended(id).is_unnarrowed_self(id));
    assert!(!Actor::unattended(id).is_unnarrowed_self(Uuid::now_v7()));
    let everything: BTreeSet<String> = ["user.administer", "api.tokens.own", "admin.access"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert!(
        !Actor::unattended(id)
            .within(&everything)
            .is_unnarrowed_self(id)
    );
    assert!(!Actor::testing_system().is_unnarrowed_self(id));
}

// ---------------------------------------------------------------------------------------
// AE5: the import's step-up at the gate, and a dry run that compares no secret
// ---------------------------------------------------------------------------------------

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

fn session(user: &User) -> Actor {
    Actor::user(user.id).from_origin(
        Origin::testing(Bearer::Session, false).with_session("0123456789abcdef".to_owned()),
    )
}

fn token(user: &User) -> Actor {
    Actor::user(user.id)
        .from_origin(Origin::testing(Bearer::Token, false).with_token(Uuid::now_v7()))
}

/// AE5 (exploit): the gate let a browser session through an import when its account had no
/// authenticator — right for the admin page, which took the password a few lines before, but
/// the gate could not tell that page from a session that gave no password. Now the gate asks
/// for proof the password was taken (or the session's step-up), whether or not the account has
/// an authenticator.
#[corlith_db::test]
async fn ae5_a_session_that_gave_no_password_imports_nothing(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let stored = ctx.config.list("").await.expect("config");
    let actor = session(&root).via(Source::Import);
    let second = two_step::require_second_factor(ctx, &actor).await;
    assert!(refused_with(&second, STEP_UP_FIELD), "{second:?}");
    let imported = governance::import_config(
        ctx,
        &actor,
        documents_with_site(ctx, "Taken over").await,
        false,
    )
    .await;
    assert!(refused_with(&imported, STEP_UP_FIELD), "{imported:?}");
    assert_eq!(ctx.config.list("").await.expect("config"), stored);
}

/// AE5 (exploit): a dry-run import asked nothing of its actor — not even what the import asks —
/// so only the executor kept a token from it. Now the gate holds a dry run to the import's own
/// step-up.
#[corlith_db::test]
async fn ae5_a_dry_run_import_asks_what_the_import_asks(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    for actor in [token(&root), session(&root), Actor::user(root.id)] {
        let actor = actor.via(Source::Import);
        let previewed =
            governance::import_config(ctx, &actor, documents_with_site(ctx, "Guess").await, true)
                .await;
        assert!(
            refused_with(&previewed, STEP_UP_FIELD),
            "{actor:?}: {previewed:?}"
        );
    }
    governance::import_config(
        ctx,
        &Actor::unattended(root.id),
        documents_with_site(ctx, "Guess").await,
        true,
    )
    .await
    .expect("a dry run with the step-up");
}

/// AE5 (exploit): a dry run compared a secret document's stored value with the one sent — an
/// equality oracle on a value `config.export` redacts for the same caller. Now a secret sent is
/// reported as changed whatever is stored, and the redacted placeholder as unchanged.
#[corlith_db::test]
async fn ae5_a_dry_run_compares_no_secret(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    ctx.config.mark_secret("system.site");
    ctx.config
        .set(
            "system.site",
            &json!({ "name": "Hidden", "front_page_subtype": "" }),
        )
        .await
        .expect("stored");
    let actor = Actor::unattended(root.id).via(Source::Import);
    let mut reports = Vec::new();
    for value in [
        json!({ "name": "Hidden", "front_page_subtype": "" }),
        json!({ "name": "Guess", "front_page_subtype": "" }),
    ] {
        let mut documents = config_transfer::export_documents_within(ctx, &Authority::Full, true)
            .await
            .expect("exported");
        documents.insert("system.site".to_owned(), value);
        let summary = governance::import_config(
            ctx,
            &actor,
            Documents::from_values(documents).expect("documents"),
            true,
        )
        .await
        .expect("a dry run");
        reports.push(summary.updated.contains(&"system.site".to_owned()));
    }
    assert_eq!(
        reports,
        [true, true],
        "the right guess and a wrong one are told apart by nothing"
    );
    let mut documents = config_transfer::export_documents_within(ctx, &Authority::Full, false)
        .await
        .expect("exported");
    assert_eq!(
        documents.get("system.site"),
        Some(&json!(corlith_entity::REDACTED))
    );
    documents.insert("system.site".to_owned(), json!(corlith_entity::REDACTED));
    let summary = governance::import_config(
        ctx,
        &actor,
        Documents::from_values(documents).expect("documents"),
        true,
    )
    .await
    .expect("a dry run");
    assert!(
        !summary.updated.contains(&"system.site".to_owned()),
        "the placeholder keeps the stored value: {summary:?}"
    );
}

// ---------------------------------------------------------------------------------------
// AE8: the audit chain and the token and front columns
// ---------------------------------------------------------------------------------------

async fn audit_count(ctx: &AppContext) -> u64 {
    governance::audit_log(
        ctx,
        &governance::AuditQuery {
            limit: 1,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .total
}

/// Wait until the records the application writes as it starts have been written (no new one for
/// a while), then store the chain as older versions wrote it: the records a test restates in an
/// older form then stand where older versions put theirs, before any third-form record
/// (fortieth review AG1).
async fn begun_by_an_older_version(ctx: &AppContext, db: &Db) {
    // Settled: no new record for two seconds (at most thirty).
    let mut count = audit_count(ctx).await;
    let mut quiet = 0;
    for _ in 0..300 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let now = audit_count(ctx).await;
        if now == count {
            quiet += 1;
            if quiet == 20 {
                break;
            }
        } else {
            quiet = 0;
            count = now;
        }
    }
    governance::audit::testing::restate_chain_in_older_forms(db)
        .await
        .expect("restated");
    assert!(chain(ctx).await.intact);
}

/// The newest audit record.
async fn newest(ctx: &AppContext) -> governance::AuditEntry {
    governance::audit_log(
        ctx,
        &governance::AuditQuery {
            limit: 1,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .next()
    .expect("a record")
}

/// Drop the audit log's append-only guards, as someone holding the application's (DDL-capable)
/// database credentials can.
async fn drop_guards(db: &Db) {
    let table = governance::AUDIT_TABLE;
    let statements = match db.backend() {
        corlith_db::Backend::Postgres => vec![
            format!("DROP TRIGGER IF EXISTS {table}_append_only ON {table}"),
            format!("DROP TRIGGER IF EXISTS {table}_no_truncate ON {table}"),
        ],
        _ => vec![
            format!("DROP TRIGGER IF EXISTS {table}_no_update"),
            format!("DROP TRIGGER IF EXISTS {table}_no_delete"),
        ],
    };
    for statement in statements {
        corlith_db::testing::execute_raw(db, &statement)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
}

/// Set `column` of audit record `id` to `value`, as someone with the database would.
async fn tamper(db: &Db, id: Uuid, column: &'static str, value: Option<String>) {
    db.execute(
        &Query::update()
            .table(governance::AUDIT_TABLE)
            .value(column, Expr::val(value))
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("tampered");
}

/// AE8: a record that names a token and a front is hashed with both. Nulling either, or
/// writing another value into either, breaks the chain at that record — the downgrade to the
/// older form included —, and putting each back mends it.
#[corlith_db::test]
async fn ae8_stripping_or_altering_the_token_or_front_breaks_the_chain(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let token_id = Uuid::now_v7();
    let actor = governance::Actor::testing_system()
        .from_origin(Origin::testing(Bearer::Unstated, false).with_token(token_id))
        .via(Source::Api)
        .via(Source::Import);
    governance::run_cache_action(
        ctx,
        &actor,
        actions::CACHE_CLEAR,
        "all",
        json!({}),
        || async { Ok(()) },
        |()| json!({}),
    )
    .await
    .expect("recorded");
    let record = newest(ctx).await;
    assert_eq!(record.token.as_deref(), Some(token_id.to_string().as_str()));
    assert_eq!(record.front.as_deref(), Some("api"));
    let intact = || async { governance::verify_audit_chain(ctx).await.expect("verified") };
    assert!(intact().await.intact);
    drop_guards(&db).await;
    let other = Some(Uuid::now_v7().to_string());
    for (column, value, kept) in [
        ("token", None, record.token.clone()),
        ("front", None, record.front.clone()),
        ("token", other, record.token.clone()),
        ("front", Some("agent".to_owned()), record.front.clone()),
    ] {
        tamper(&db, record.id, column, value.clone()).await;
        let report = intact().await;
        assert!(!report.intact, "{column} = {value:?}: {report:?}");
        assert!(
            report
                .problem
                .as_deref()
                .is_some_and(|problem| problem.contains("was changed after it was written")),
            "{report:?}"
        );
        tamper(&db, record.id, column, kept).await;
        assert!(intact().await.intact, "{column} put back");
    }
    // The form named downgraded to the first, which hashes neither column: changed.
    tamper(&db, record.id, "form", Some("corlith-audit-v1".to_owned())).await;
    let report = intact().await;
    assert!(!report.intact, "{report:?}");
    assert!(
        report
            .problem
            .as_deref()
            .is_some_and(|problem| problem.contains("was changed after it was written")),
        "{report:?}"
    );
    // A form this version does not know: not vouched for, and not taken at the row's word
    // either (thirty-ninth review AF2: `af2_…` below).
    tamper(&db, record.id, "form", Some("corlith-audit-v9".to_owned())).await;
    let report = intact().await;
    assert!(!report.intact, "{report:?}");
    let problem = report.problem.clone().unwrap_or_default();
    assert!(
        problem.contains("a form this version does not know")
            && !problem.contains("verify the chain with that version"),
        "{report:?}"
    );
    tamper(&db, record.id, "form", Some("corlith-audit-v3".to_owned())).await;
    assert!(intact().await.intact);
    // Both columns stripped at once and the form with them: the record reads as the older
    // form, which its hash is not.
    tamper(&db, record.id, "token", None).await;
    tamper(&db, record.id, "front", None).await;
    tamper(&db, record.id, "form", None).await;
    assert!(!intact().await.intact);
}

// ---------------------------------------------------------------------------------------
// AE6: one constructor of a request's actor
// ---------------------------------------------------------------------------------------

/// Scans of the sources that are test modules in files of their own, with the module that has them
/// and their name there: their samples are exploits.
const SCANS: [(&str, &str, &str); 2] = [
    (
        "corlith-kernel/src/tools/scan.rs",
        "src/tools/mod.rs",
        "scan",
    ),
    (
        "corlith-kernel/src/governance/step_up_coverage.rs",
        "src/governance/mod.rs",
        "step_up_coverage",
    ),
];

/// The server crates' sources outside tests: each file's path (from `crates/`) and text.
fn server_sources() -> Vec<(String, String)> {
    for (scan, parent, name) in SCANS {
        let parent = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(parent);
        let parent = std::fs::read_to_string(parent).expect("source");
        assert!(
            parent
                .replace("\r\n", "\n")
                .contains(&format!("#[cfg(test)]\nmod {name};\n")),
            "{scan} is server code"
        );
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates")
        .to_path_buf();
    let mut sources = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read").flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "tests" | "target") {
                    stack.push(path);
                }
            } else if name.ends_with(".rs") {
                let relative = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string()
                    .replace('\\', "/");
                if SCANS.iter().any(|(scan, ..)| relative == *scan) {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("source");
                // A file's own unit tests are not server code.
                let tests = text
                    .find("#[cfg(test)]\nmod tests")
                    .or_else(|| text.find("#[cfg(test)]\r\nmod tests"));
                let text = match tests {
                    Some(at) => text[..at].to_owned(),
                    None => text,
                };
                sources.push((relative, text));
            }
        }
    }
    sources
}

/// Whether `text` names `path` (`Actor::user`), as a call or as a value: not followed by
/// another identifier character (`Actor::user_id` is not `Actor::user`).
fn names(text: &str, path: &str) -> bool {
    text.match_indices(path).any(|(at, _)| {
        !text[at + path.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

/// AE6 (tripwire): an actor is built from a request's principal in one place,
/// `Actor::for_request`, which carries the request's origin (its token's id included) and, for
/// a token, its scope as a ceiling. No other source of the server crates builds an account's
/// actor from a principal or an account id but the gate's own module, and `for_request` is
/// called only by the two request extractors: the web API's caller and the admin's principal.
/// Thirty-ninth review AF5: an account's actor with no one present (`Actor::unattended`, which
/// passes every step-up) is built only by the gate, the schedule's runner and the address
/// follow-ups — the job code that acts for an account by design —; a name is matched as a call
/// and as a value; and no source renames `Actor` or the gate's module on import (an alias would
/// pass every needle).
#[test]
fn ae6_no_other_constructor_builds_a_requests_actor() {
    let sources = server_sources();
    let outside = |needle: &str, allowed: &[&str]| -> Vec<String> {
        sources
            .iter()
            .filter(|(path, text)| {
                names(text, needle) && !allowed.iter().any(|allowed| path.starts_with(allowed))
            })
            .map(|(path, _)| path.clone())
            .collect()
    };
    for needle in ["Actor::principal", "Actor::user"] {
        let found = outside(needle, &["corlith-kernel/src/governance/"]);
        assert!(found.is_empty(), "{needle}: {found:?}");
    }
    let found = outside(
        "Actor::unattended",
        &[
            "corlith-kernel/src/governance/",
            "corlith-kernel/src/editorial/schedule.rs",
            "corlith-kernel/src/paths/follow_ups.rs",
        ],
    );
    assert!(found.is_empty(), "Actor::unattended: {found:?}");
    let found = outside(
        "Actor::for_request",
        &[
            "corlith-kernel/src/governance/mod.rs",
            "corlith-kernel/src/api/auth.rs",
            "corlith-kernel/src/principal.rs",
        ],
    );
    assert!(found.is_empty(), "{found:?}");
    let renamed: Vec<&String> = sources
        .iter()
        .filter(|(_, text)| text.contains("Actor as ") || text.contains("governance as "))
        .map(|(path, _)| path)
        .collect();
    assert!(
        renamed.is_empty(),
        "`Actor` or the gate renamed on import: {renamed:?}"
    );
}

/// AF5: the tripwire's matcher finds a name as a call, as a value and behind a path, and not a
/// longer name that starts with it.
#[test]
fn af5_the_tripwire_finds_a_constructor_named_as_a_value() {
    assert!(names("let f = Actor::unattended;", "Actor::unattended"));
    assert!(names("Actor::unattended(id)", "Actor::unattended"));
    assert!(names("governance::Actor::user(id)", "Actor::user"));
    assert!(!names("actors.map(Actor::user_id)", "Actor::user"));
}

/// AE6: a token's actor carries its token and is narrowed to its scope; a session's is its
/// account's whole.
#[test]
fn ae6_a_tokens_request_actor_carries_its_token_and_scope() {
    let id = Uuid::now_v7();
    let token = Uuid::now_v7();
    let principal = corlith_auth::Principal {
        user: Some(corlith_auth::UserSummary {
            id,
            username: "someone".to_owned(),
            email: "someone@example.com".to_owned(),
        }),
        permissions: ["user.administer".to_owned()].into_iter().collect(),
        ..corlith_auth::Principal::default()
    };
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Token, false).with_token(token),
        Source::Api,
    );
    assert_eq!(actor.origin().token, Some(token));
    assert_eq!(actor.source(), Source::Api);
    assert!(!actor.is_unnarrowed_self(id), "narrowed to the scope");
    let session = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, false),
        Source::Admin,
    );
    assert!(session.is_unnarrowed_self(id), "a session is its account");
}

// ---------------------------------------------------------------------------------------
// Thirty-ninth review AF1, AF2: a record's columns decide its form
// ---------------------------------------------------------------------------------------

/// One change recorded through the gate as `actor`; its record.
async fn recorded(ctx: &AppContext, actor: &Actor) -> governance::AuditEntry {
    governance::run_cache_action(
        ctx,
        actor,
        actions::CACHE_CLEAR,
        "all",
        json!({}),
        || async { Ok(()) },
        |()| json!({}),
    )
    .await
    .expect("recorded");
    newest(ctx).await
}

/// An actor whose records name a token and a front.
fn with_credential() -> Actor {
    Actor::testing_system()
        .from_origin(Origin::testing(Bearer::Unstated, false).with_token(Uuid::now_v7()))
        .via(Source::Api)
        .via(Source::Import)
}

/// The form stored with record `id`.
async fn stored_form(db: &Db, id: Uuid) -> Option<String> {
    let (form,): (Option<String>,) = db
        .fetch_one(
            &Query::select()
                .column("form")
                .from(governance::AUDIT_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("form");
    form
}

async fn chain(ctx: &AppContext) -> governance::ChainReport {
    governance::verify_audit_chain(ctx).await.expect("verified")
}

fn changed(report: &governance::ChainReport, seq: i64) -> bool {
    !report.intact
        && report.problem.as_deref().is_some_and(|problem| {
            problem.contains(&format!("record {seq} "))
                && problem.contains("was changed after it was written")
        })
}

/// AF1 (exploit): a record written without a token or a front, stored in the first form — or
/// with no form stored, as before the form was, or with the form emptied — took a token and a
/// front written into it without breaking the chain: the stored form was believed over the
/// columns, and the first form hashes neither, so `audit verify` attributed a change to a token
/// that never made it. Writing the token, the front or both into such a record now breaks the
/// chain at that record, whatever its form column says.
#[corlith_db::test]
async fn af1_a_token_or_front_written_into_a_record_without_them_breaks_the_chain(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let record = recorded(ctx, &Actor::testing_system()).await;
    let seq = record.seq.expect("chained");
    assert!(record.token.is_none() && record.front.is_none());
    drop_guards(&db).await;
    // The record restated in the older forms below is the chain's last, of a chain an older
    // version began (fortieth review AG1: no older form after a third-form record).
    begun_by_an_older_version(ctx, &db).await;
    let token = Some(Uuid::now_v7().to_string());
    let front = Some("agent".to_owned());
    // As a version storing the first form wrote it, and as one from before the form was stored.
    for stored in [Some("corlith-audit-v1"), None] {
        governance::audit::testing::restate_newest(&db, stored)
            .await
            .expect("restated");
        assert!(chain(ctx).await.intact, "{stored:?}");
        // The form left as it is, set to the first, emptied and removed.
        for form in [
            stored.map(str::to_owned),
            Some("corlith-audit-v1".to_owned()),
            Some(String::new()),
            None,
        ] {
            for (token, front) in [
                (token.clone(), None),
                (None, front.clone()),
                (token.clone(), front.clone()),
            ] {
                tamper(&db, record.id, "token", token.clone()).await;
                tamper(&db, record.id, "front", front.clone()).await;
                tamper(&db, record.id, "form", form.clone()).await;
                let report = chain(ctx).await;
                assert!(
                    !report.intact,
                    "{stored:?} as {form:?} with {token:?} {front:?}: {report:?}"
                );
                if form.as_deref() != Some("") {
                    assert!(
                        changed(&report, seq),
                        "{stored:?} as {form:?} with {token:?} {front:?}: {report:?}"
                    );
                }
                tamper(&db, record.id, "token", None).await;
                tamper(&db, record.id, "front", None).await;
                tamper(&db, record.id, "form", stored.map(str::to_owned)).await;
                assert!(chain(ctx).await.intact, "{stored:?} put back");
            }
        }
    }
}

/// AF1: every record this version writes is hashed in a form that covers the token, the front
/// and the form's own name whatever they hold, so no column's coverage depends on another.
/// And in every form — the one written now, the second, the first, and none stored — a token or
/// a front stripped, altered or added breaks the chain at that record.
#[corlith_db::test]
async fn af1_every_form_holds_its_token_and_front_in_every_direction(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    for actor in [Actor::testing_system(), with_credential()] {
        let record = recorded(ctx, &actor).await;
        assert_eq!(
            stored_form(&db, record.id).await.as_deref(),
            Some("corlith-audit-v3"),
            "{actor:?}"
        );
    }
    drop_guards(&db).await;
    // The records restated in older forms stand where older versions put theirs, before the
    // first third-form record (fortieth review AG1); the third-form ones come after them.
    begun_by_an_older_version(ctx, &db).await;
    let other_token = Some(Uuid::now_v7().to_string());
    for (credential, restated) in [
        (false, Some(Some("corlith-audit-v1"))),
        (false, Some(None)),
        (true, Some(Some("corlith-audit-v2"))),
        (true, Some(None)),
        (false, None),
        (true, None),
    ] {
        let actor = if credential {
            with_credential()
        } else {
            Actor::testing_system()
        };
        let record = recorded(ctx, &actor).await;
        let seq = record.seq.expect("chained");
        if let Some(form) = restated {
            // A change records twice (as it starts, and done): the chain so far is restated as
            // older versions wrote it, so the record before this one is in an older form too.
            governance::audit::testing::restate_chain_in_older_forms(&db)
                .await
                .expect("restated");
            governance::audit::testing::restate_newest(&db, form)
                .await
                .expect("restated");
        }
        assert!(chain(ctx).await.intact, "{credential} {restated:?}");
        let mut changes = Vec::new();
        for (column, kept, other) in [
            ("token", record.token.clone(), other_token.clone()),
            ("front", record.front.clone(), Some("agent".to_owned())),
        ] {
            if kept.is_some() {
                changes.push((column, kept.clone(), None));
                changes.push((column, kept, other));
            } else {
                changes.push((column, None, other));
            }
        }
        for (column, kept, value) in changes {
            tamper(&db, record.id, column, value.clone()).await;
            let report = chain(ctx).await;
            assert!(
                changed(&report, seq),
                "{credential} {restated:?}: {column} = {value:?}: {report:?}"
            );
            tamper(&db, record.id, column, kept).await;
            assert!(chain(ctx).await.intact, "{column} put back");
        }
    }
}

/// AF2: a form this version does not know was taken at the row's word — reported as a newer
/// version's record, and nothing after it was examined. It is now a break at that record, which
/// says it was either changed or written by a newer version and that it could not be verified;
/// the records after it are still checked (a change among them is reported), and the report
/// names a newer version only as far as the evidence goes: the unknown records are the chain's
/// last, and the database has applied a migration this version does not know.
#[corlith_db::test]
async fn af2_an_unknown_form_is_a_break_and_the_records_after_it_are_still_checked(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let mut records = Vec::new();
    for _ in 0..3 {
        records.push(recorded(ctx, &Actor::testing_system()).await);
    }
    let (middle, last) = (&records[1], &records[2]);
    let (middle_seq, last_seq) = (middle.seq.expect("chained"), last.seq.expect("chained"));
    let (middle_form, last_form) = (
        stored_form(&db, middle.id).await,
        stored_form(&db, last.id).await,
    );
    drop_guards(&db).await;
    let unknown = Some("corlith-audit-v9".to_owned());
    // In the middle, followed by a record of this version's: not a newer version's tail.
    tamper(&db, middle.id, "form", unknown.clone()).await;
    let report = chain(ctx).await;
    assert!(!report.intact, "{report:?}");
    let problem = report.problem.clone().unwrap_or_default();
    assert!(
        problem.contains(&format!("record {middle_seq} "))
            && problem.contains("a form this version does not know")
            && problem.contains("1 record(s) could not be verified")
            && problem.contains("records in a form this version knows follow it")
            && !problem.contains("verify the chain with that version"),
        "{report:?}"
    );
    // A record changed after it is still found.
    tamper(&db, last.id, "actor_name", Some("someone else".to_owned())).await;
    let report = chain(ctx).await;
    assert!(changed(&report, last_seq), "{report:?}");
    tamper(&db, last.id, "actor_name", Some(last.actor_name.clone())).await;
    tamper(&db, middle.id, "form", middle_form).await;
    assert!(chain(ctx).await.intact);
    // At the tail, with no migration this version does not know: still a break, and no newer
    // version is offered as the cause.
    tamper(&db, last.id, "form", unknown.clone()).await;
    let report = chain(ctx).await;
    assert!(!report.intact, "{report:?}");
    let problem = report.problem.clone().unwrap_or_default();
    assert!(
        problem.contains(&format!("record {last_seq} "))
            && problem.contains("no migration this version does not know")
            && !problem.contains("verify the chain with that version"),
        "{report:?}"
    );
    // With such a migration in the ledger — a row whoever rewrote the records can insert as well
    // (fortieth review AG2) — the report lists it and concludes nothing from it: it says the
    // ledger does not show a newer version, sends the operator to the head kept outside the
    // database, and the chain is still not reported intact.
    db.execute(
        &Query::insert()
            .into_table(corlith_db::LEDGER)
            .columns(["provider", "name", "step", "seq", "applied_at"])
            .values_panic([
                "system".into(),
                "0099_from_a_newer_version".into(),
                1_i32.into(),
                1_000_000_i64.into(),
                corlith_db::Timestamp::now().into(),
            ])
            .to_owned(),
    )
    .await
    .expect("a newer version's migration");
    let report = chain(ctx).await;
    assert!(!report.intact, "{report:?}");
    let problem = report.problem.clone().unwrap_or_default();
    assert!(
        problem.contains("0099_from_a_newer_version")
            && problem.contains("is not protected against the same change")
            && problem.contains("does not show one")
            && problem.contains("noted outside the database")
            && !problem.contains("verify the chain with that version")
            && !problem.contains("as a newer version leaves them"),
        "{report:?}"
    );
    tamper(&db, last.id, "form", last_form).await;
    assert!(chain(ctx).await.intact);
}

/// Fortieth review AG1 (exploit): each record's form was decided alone, so after the chain's
/// first third-form record a record in an older form — written by a binary from before the third
/// form (a rollback, an instance not yet upgraded), or restated so — verified as intact. Forms now
/// never go back along the chain: after a third-form record, a first-form, a second-form or a
/// formless record is a break at that record, with every hash right.
#[corlith_db::test]
async fn ag1_a_record_after_a_third_form_record_in_an_older_form_is_a_break(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let first = recorded(ctx, &Actor::testing_system()).await;
    assert_eq!(
        stored_form(&db, first.id).await.as_deref(),
        Some("corlith-audit-v3")
    );
    drop_guards(&db).await;
    for (actor, older) in [
        (Actor::testing_system(), Some("corlith-audit-v1")),
        (Actor::testing_system(), None),
        (with_credential(), Some("corlith-audit-v2")),
        (with_credential(), None),
    ] {
        let record = recorded(ctx, &actor).await;
        let seq = record.seq.expect("chained");
        assert!(chain(ctx).await.intact, "{older:?} before the restatement");
        governance::audit::testing::restate_newest(&db, older)
            .await
            .expect("restated");
        let report = chain(ctx).await;
        assert!(!report.intact, "{older:?}: {report:?}");
        assert!(
            report.problem.as_deref().is_some_and(|problem| {
                problem.contains(&format!("record {seq} "))
                    && problem.contains("an older form than record")
            }),
            "{older:?}: {report:?}"
        );
        // Put back in the third form, the chain is whole again.
        governance::audit::testing::restate_newest(&db, Some("corlith-audit-v3"))
            .await
            .expect("restated");
        assert!(chain(ctx).await.intact, "{older:?} put back");
    }
}

/// AG1: older forms before the first third-form record are what older versions wrote, and verify
/// as before: a chain of a first-form record, a formless second-form one and a third-form one is
/// intact.
#[corlith_db::test]
async fn ag1_older_forms_before_the_first_third_form_record_still_verify(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    drop_guards(&db).await;
    // First- and second-form records — the second's last one with no form stored, as before
    // the form was — then third-form ones.
    recorded(ctx, &Actor::testing_system()).await;
    recorded(ctx, &with_credential()).await;
    begun_by_an_older_version(ctx, &db).await;
    governance::audit::testing::restate_newest(&db, None)
        .await
        .expect("restated");
    let last = recorded(ctx, &Actor::testing_system()).await;
    let report = chain(ctx).await;
    let recent: Vec<(Option<i64>, String, String)> = governance::audit_log(
        ctx,
        &governance::AuditQuery {
            limit: 5,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .map(|entry| (entry.seq, entry.action, entry.source))
    .collect();
    assert!(report.intact, "{report:?} {recent:?}");
    assert_eq!(report.head_seq, last.seq);
}
