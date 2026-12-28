//! The operator's tools through the real command line: accounts and their sessions, sign-in links,
//! role deletion, the key/value store, the logs, due jobs, renditions, the interface's wording,
//! content types described and sample content. That each is refused alike on every front without
//! its permission, records what it declares and plans without a change is `tools.rs`'s; what is
//! asked here is what each does, and every check of its own.

use std::time::Duration;

use clap::Parser;
use corlith_admin::AdminModule;
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_cli::log::{Follow, follow_until};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_kernel::governance::{
    self, Actor, AuditEntry, AuditQuery, Bearer, Origin, Source, actions,
};
use corlith_kernel::tools::{self, Flags, Front, Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const YES: Flags = Flags {
    confirmed: true,
    dry_run: false,
};
const DRY: Flags = Flags {
    confirmed: false,
    dry_run: true,
};

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .module(AdminModule)
        .database_sessions()
        .settings(|settings| settings.cache.sync_interval_ms = 0)
        .build()
        .await
        .expect("builds")
}

async fn role(ctx: &AppContext, name: &str, grants: &[&str]) {
    let witness = corlith_auth::testing::authorized();
    ctx.roles
        .create(
            &witness,
            NewRole {
                name: name.to_owned(),
                label: name.to_owned(),
                ..NewRole::default()
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(&witness, name, grants.iter().copied())
        .await
        .expect("grants");
}

async fn account(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let witness = corlith_auth::testing::authorized();
    let user = ctx
        .users
        .create(
            &witness,
            NewUser {
                username: username.to_owned(),
                email: format!("{username}@example.com"),
                password: PASSWORD.to_owned(),
                status: UserStatus::Active,
            },
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&witness, user.id, roles.iter().copied())
        .await
        .expect("roles");
    user
}

/// A session with `user` signed in, stored as a served site stores it: its cookie's value.
async fn stored_session(db: &Db, user: Uuid) -> String {
    let store = corlith_http::session::store_for(db)
        .await
        .expect("the session store");
    let session = corlith_http::session::Session::new(None, std::sync::Arc::new(store), None);
    corlith_http::session::login(&session, user)
        .await
        .expect("signed in");
    session.save().await.expect("stored");
    session.id().expect("an id").to_string()
}

fn operator() -> Invoker {
    Invoker::operator(&OperatorKey::testing())
}

/// `user` in a session that passed the step-up.
async fn person(ctx: &AppContext, user: &User) -> Invoker {
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Api,
    );
    Invoker::of(principal, actor, Front::Api)
}

async fn run(
    ctx: &AppContext,
    who: &Invoker,
    name: &str,
    input: Value,
    flags: Flags,
) -> Result<Value> {
    tools::run(ctx, who, name, input, flags)
        .await
        .map(|ran| ran.output)
}

/// The command line as the operator: what it printed.
async fn cli(ctx: &AppContext, args: &[&str], stdin: &str) -> Result<String> {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let command = cli.command.tool().expect("a tool command").clone();
    let (mut out, mut input) = (Vec::new(), stdin.as_bytes());
    corlith_cli::tool::run_in(
        ctx,
        &command,
        &Environment::default(),
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &operator(),
    )
    .await?;
    Ok(String::from_utf8(out).expect("utf-8"))
}

async fn audit(ctx: &AppContext, action: &str) -> Vec<AuditEntry> {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
}

async fn audit_total(ctx: &AppContext) -> u64 {
    governance::audit_log(
        ctx,
        &AuditQuery {
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .total
}

/// How many records of `action` say it was carried through (such an action is recorded before it
/// starts, too).
async fn completed(ctx: &AppContext, action: &str) -> usize {
    audit(ctx, action)
        .await
        .iter()
        .filter(|entry| entry.summary["phase"] == "completed")
        .count()
}

fn denied(ran: &Result<Value>) -> bool {
    matches!(ran, Err(Error::AccessDenied(_)))
}

fn invalid(ran: &Result<Value>, field: &str) -> bool {
    matches!(ran, Err(Error::Validation(errors))
        if !errors.get(field).is_empty())
}

// ---------------------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn accounts_are_listed_filtered_and_shown(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    account(ctx, "ada", &["editor"]).await;
    account(ctx, "bob", &[]).await;

    let listed = run(ctx, &operator(), "user.list", json!({}), YES)
        .await
        .expect("listed");
    let names: Vec<&str> = listed["users"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["username"].as_str())
        .collect();
    assert_eq!(names, ["ada", "bob", "root"]);
    assert_eq!(listed["total"], 3);

    // `--filter`: exactly, inside a list, and with a piece of the text; a field that is not
    // there is an error, and so is a condition that does not parse.
    let filtered = |filter: &'static str| async move {
        let out = cli(
            ctx,
            &["user", "list", "--format", "json", "--filter", filter],
            "",
        )
        .await?;
        let rows: Value = serde_json::from_str(&out).expect("JSON");
        Ok::<_, Error>(
            rows["users"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["username"].as_str().unwrap_or_default().to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(filtered("username=ada").await.expect("rows"), ["ada"]);
    assert_eq!(filtered("roles=editor").await.expect("rows"), ["ada"]);
    assert_eq!(filtered("email~BOB@").await.expect("rows"), ["bob"]);
    assert!(filtered("username=ad").await.expect("rows").is_empty());
    for wrong in ["nothing=1", "username", "=x"] {
        assert!(
            matches!(filtered(wrong).await, Err(Error::Validation(_))),
            "{wrong}"
        );
    }
    // In text, a filtered list is a table of what is left.
    let out = cli(ctx, &["user", "list", "--filter", "username=bob"], "")
        .await
        .expect("listed");
    // Whole words: an id may have `ada` in it.
    let has = |name: &str| out.split_whitespace().any(|word| word == name);
    assert!(has("bob") && !has("ada"), "{out}");
    assert!(!out.contains("ada@"), "{out}");

    let shown = run(
        ctx,
        &operator(),
        "user.show",
        json!({ "username": "ada" }),
        YES,
    )
    .await
    .expect("shown");
    assert_eq!(shown["roles"], json!(["editor"]));
    assert_eq!(shown["two_step"], false);
    let nobody = run(
        ctx,
        &operator(),
        "user.show",
        json!({ "username": "nobody" }),
        YES,
    )
    .await;
    assert!(matches!(nobody, Err(Error::NotFound(_))), "{nobody:?}");
}

/// Who administers accounts changes no one who may do more than they may, gives no role they do
/// not hold, and never takes the last administrator: the rules of the people pages, through the
/// same gate — and a dry run refuses what the change refuses.
#[corlith_db::test]
async fn account_changes_keep_to_the_takeover_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.view", "user.administer"],
    )
    .await;
    role(ctx, "powerful", &["config.administer"]).await;
    let manager = account(ctx, "manager", &["manager"]).await;
    let ada = account(ctx, "ada", &[]).await;
    let who = person(ctx, &manager).await;
    let before = audit_total(ctx).await;

    let refused = [
        ("user.delete", json!({ "username": "root" })),
        (
            "user.assign_role",
            json!({ "username": "root", "role": "editor" }),
        ),
        // A role they have already: nothing would change, and it is refused all the same.
        (
            "user.assign_role",
            json!({ "username": "root", "role": "administrator" }),
        ),
        ("user.end_sessions", json!({ "username": "root" })),
        (
            "user.assign_role",
            json!({ "username": "ada", "role": "powerful" }),
        ),
        (
            "user.assign_role",
            json!({ "username": "ada", "role": "administrator" }),
        ),
    ];
    for (name, input) in &refused {
        for flags in [YES, DRY] {
            let ran = run(ctx, &who, name, input.clone(), flags).await;
            assert!(ran.is_err(), "{name} {input} {flags:?}: {ran:?}");
            assert!(!matches!(ran, Err(Error::Internal(_))), "{name}: {ran:?}");
        }
    }
    // The gate itself refuses who does not administer accounts, whatever calls it.
    let editor = account(ctx, "edith", &["editor"]).await;
    let principal = ctx
        .access
        .principal_for(Some(editor.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Api,
    );
    let direct = governance::accounts::end_sessions(ctx, &actor, ada.id, None).await;
    assert!(matches!(direct, Err(Error::AccessDenied(_))), "{direct:?}");
    // The last administrator, whoever asks.
    for (name, input) in [
        ("user.delete", json!({ "username": "root" })),
        (
            "user.remove_role",
            json!({ "username": "root", "role": "administrator" }),
        ),
    ] {
        for flags in [YES, DRY] {
            let ran = run(ctx, &operator(), name, input.clone(), flags).await;
            assert!(ran.is_err(), "{name} {flags:?}: {ran:?}");
        }
    }
    assert_eq!(audit_total(ctx).await, before, "nothing was recorded");
    assert_eq!(
        ctx.users.get(root.id).await.expect("root").status,
        UserStatus::Active
    );

    // What they may: the same change, dry and then real.
    let give = json!({ "username": "ada", "role": "editor" });
    let dry = run(ctx, &who, "user.assign_role", give.clone(), DRY)
        .await
        .expect("reported");
    assert_eq!(
        (&dry["roles"], &dry["changed"], &dry["dry_run"]),
        (&json!(["editor"]), &json!(true), &json!(true))
    );
    assert!(
        ctx.users.roles_of(ada.id).await.expect("roles").is_empty(),
        "a dry run gives nothing"
    );
    assert_eq!(audit_total(ctx).await, before);
    run(ctx, &who, "user.assign_role", give.clone(), YES)
        .await
        .expect("given");
    assert_eq!(ctx.users.roles_of(ada.id).await.expect("roles").len(), 1);
    assert_eq!(audit(ctx, "user.update").await.len(), 1);
    // Again: nothing to do, nothing recorded.
    let again = run(ctx, &who, "user.assign_role", give.clone(), YES)
        .await
        .expect("nothing to do");
    assert_eq!(again["changed"], false);
    assert_eq!(audit(ctx, "user.update").await.len(), 1);
    run(ctx, &who, "user.remove_role", give.clone(), YES)
        .await
        .expect("taken");
    let not_held = run(ctx, &who, "user.remove_role", give, YES).await;
    assert!(not_held.is_err(), "a role they do not have: {not_held:?}");

    run(ctx, &who, "user.delete", json!({ "username": "ada" }), YES)
        .await
        .expect("deleted");
    assert!(ctx.users.get(ada.id).await.is_err());
}

#[corlith_db::test]
async fn sessions_are_listed_and_ended_one_or_all(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    let ada = account(ctx, "ada", &[]).await;
    let bob = account(ctx, "bob", &[]).await;
    let first = stored_session(&db, ada.id).await;
    stored_session(&db, ada.id).await;
    let others = stored_session(&db, bob.id).await;

    let sessions = |username: &'static str| async move {
        run(
            ctx,
            &operator(),
            "user.sessions",
            json!({ "username": username }),
            YES,
        )
        .await
        .expect("listed")["sessions"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["session"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    let listed = sessions("ada").await;
    assert_eq!(listed.len(), 2);
    // What is listed names a session and is not its cookie's value: it cannot be used as one.
    assert!(listed.iter().all(|key| *key != first), "{listed:?}");

    let end = |session: &str| json!({ "username": "ada", "session": session });
    let dry = run(ctx, &operator(), "user.end_sessions", end(&listed[0]), DRY).await;
    assert_eq!(dry.expect("reported")["dry_run"], true);
    assert_eq!(sessions("ada").await.len(), 2, "a dry run ends none");
    // Another account's session is not ada's.
    let bobs = sessions("bob").await;
    let ran = run(ctx, &operator(), "user.end_sessions", end(&bobs[0]), YES).await;
    assert!(matches!(ran, Err(Error::NotFound(_))), "{ran:?}");
    assert_eq!(sessions("bob").await, bobs, "{others}");

    run(ctx, &operator(), "user.end_sessions", end(&listed[0]), YES)
        .await
        .expect("ended");
    assert_eq!(sessions("ada").await, [listed[1].clone()]);
    let epoch = ctx.users.credential_epoch(ada.id).await.expect("epoch");
    run(
        ctx,
        &operator(),
        "user.end_sessions",
        json!({ "username": "ada" }),
        YES,
    )
    .await
    .expect("all ended");
    assert!(ctx.users.credential_epoch(ada.id).await.expect("epoch") > epoch);
    assert_eq!(audit(ctx, "user.sessions.end").await.len(), 2);
}

/// Sixty-eighth review BI8: the sessions of an account are listed on the command line only, and
/// for whom may end them; listing ends none and records nothing.
#[corlith_db::test]
async fn bi8_sessions_are_listed_for_who_may_end_them(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    role(ctx, "viewer", &["admin.access", "user.view"]).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.view", "user.administer"],
    )
    .await;
    let viewer = account(ctx, "viewer", &["viewer"]).await;
    let manager = account(ctx, "manager", &["manager"]).await;
    let ada = account(ctx, "ada", &[]).await;
    stored_session(&db, ada.id).await;
    stored_session(&db, root.id).await;
    let before = audit_total(ctx).await;
    let epoch = ctx.users.credential_epoch(ada.id).await.expect("epoch");
    let list = async |user: &User, front: Front, whose: &str| {
        let principal = ctx
            .access
            .principal_for(Some(user.id))
            .await
            .expect("principal");
        let actor = Actor::for_request(
            &principal,
            Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
            Source::Api,
        );
        let who = Invoker::of(principal, actor, front);
        run(
            ctx,
            &who,
            "user.sessions",
            json!({ "username": whose }),
            YES,
        )
        .await
    };
    for front in [Front::Api, Front::Agent] {
        let ran = list(&root, front, "ada").await;
        assert!(ran.is_err(), "{front:?}: {ran:?}");
    }
    for (user, whose) in [(&viewer, "ada"), (&manager, "root")] {
        let ran = list(user, Front::Cli, whose).await;
        assert!(denied(&ran), "{} of {whose}: {ran:?}", user.username);
    }
    let listed = list(&manager, Front::Cli, "ada").await.expect("listed");
    assert_eq!(listed["complete"], true);
    assert_eq!(listed["sessions"].as_array().expect("rows").len(), 1);
    assert_eq!(audit_total(ctx).await, before);
    assert_eq!(
        ctx.users.credential_epoch(ada.id).await.expect("epoch"),
        epoch
    );
}

/// A sign-in link is made by the operator alone, never by an administrator, on any front; the
/// log says it was made and never what it is; and ending the sessions voids it.
#[corlith_db::test]
async fn only_the_operator_makes_a_sign_in_link(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let ada = account(ctx, "ada", &[]).await;
    let ask = json!({ "username": "ada" });
    for front in [Front::Api, Front::Cli] {
        let principal = ctx
            .access
            .principal_for(Some(root.id))
            .await
            .expect("principal");
        let actor = Actor::for_request(
            &principal,
            Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
            Source::Api,
        );
        // The gate itself refuses, whatever calls it.
        let direct = governance::accounts::issue_sign_in_link(ctx, &actor, ada.id, false).await;
        assert!(matches!(direct, Err(Error::AccessDenied(_))), "{direct:?}");
        let who = Invoker::of(principal, actor, front);
        for flags in [YES, DRY] {
            let ran = run(ctx, &who, "user.sign_in_link", ask.clone(), flags).await;
            assert!(ran.is_err(), "{front:?} {flags:?}: {ran:?}");
        }
    }
    assert!(audit(ctx, "user.sign_in_link").await.is_empty());

    let dry = run(ctx, &operator(), "user.sign_in_link", ask.clone(), DRY)
        .await
        .expect("reported");
    assert_eq!(dry["link"], Value::Null, "a dry run makes no link");
    let out = cli(ctx, &["user", "sign-in-link", "ada"], "")
        .await
        .expect("made");
    let link = out
        .split_whitespace()
        .find(|word| word.contains("/sign-in-link?token="))
        .expect("a link");
    let token = link.split_once("token=").expect("a token").1;
    let secret = token.split_once('.').expect("two parts").1;
    let records = audit(ctx, "user.sign_in_link").await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].summary["recovery"], false);
    let record = serde_json::to_string(&records[0]).expect("JSON");
    assert!(!record.contains(secret), "{record}");

    ctx.users
        .admit_sign_in(token, None)
        .await
        .expect("it can be used");
    run(ctx, &operator(), "user.end_sessions", ask, YES)
        .await
        .expect("ended");
    assert!(
        ctx.users.admit_sign_in(token, None).await.is_err(),
        "voided"
    );
}

/// Deleting a role keeps the role pages' rules: a built-in role, one held by an account that may
/// do more than the caller, and the caller's own way to repair it.
#[corlith_db::test]
async fn a_role_is_deleted_within_the_role_pages_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    role(ctx, "stewards", &["admin.access", "role.administer"]).await;
    let steward = account(ctx, "steward", &["stewards"]).await;
    let who = person(ctx, &steward).await;
    let before = audit_total(ctx).await;
    for (caller, name) in [
        (&who, "administrator"),
        (&who, "stewards"),
        (&operator(), "administrator"),
        (&operator(), "authenticated"),
        (&operator(), "nothing"),
    ] {
        for flags in [YES, DRY] {
            let ran = run(ctx, caller, "role.delete", json!({ "role": name }), flags).await;
            assert!(ran.is_err(), "{name} {flags:?}: {ran:?}");
        }
    }
    assert_eq!(audit_total(ctx).await, before);
    let dry = run(ctx, &who, "role.delete", json!({ "role": "editor" }), DRY)
        .await
        .expect("reported");
    assert_eq!(dry["permissions"], json!(["admin.access"]));
    assert!(ctx.roles.get("editor").await.is_ok());
    run(ctx, &who, "role.delete", json!({ "role": "editor" }), YES)
        .await
        .expect("deleted");
    assert!(ctx.roles.get("editor").await.is_err());
}

// ---------------------------------------------------------------------------------------
// Running the site
// ---------------------------------------------------------------------------------------

/// The key/value store is the operator's, and only its open entries: a key of the site, a
/// plugin's data and a namespace nobody knows are refused to read as to write.
#[corlith_db::test]
async fn the_state_is_the_operators_and_never_a_secret(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let admin = person(ctx, &root).await;
    let entry = json!({ "namespace": "search", "key": "rebuild" });
    let set = json!({ "namespace": "search", "key": "rebuild", "value": "{\"done\":1}" });
    for (name, input) in [
        ("state.get", &entry),
        ("state.set", &set),
        ("state.delete", &entry),
        ("state.list", &json!({ "namespace": "search" })),
    ] {
        let ran = run(ctx, &admin, name, input.clone(), YES).await;
        assert!(ran.is_err(), "{name}: {ran:?}");
    }
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let actor = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Api,
    );
    let direct = corlith_kernel::state::put(ctx, &actor, "search", "rebuild", None).await;
    assert!(matches!(direct, Err(Error::AccessDenied(_))), "{direct:?}");

    for (namespace, key) in [
        ("auth", "two_step_key"),
        ("api", "token_key"),
        ("plugin_acme", "anything"),
        ("media", "signing_key"),
        ("unknown", "x"),
        ("search", "another"),
    ] {
        let input = json!({ "namespace": namespace, "key": key });
        let mut write = input.clone();
        write["value"] = json!("1");
        for (name, input) in [
            ("state.get", input.clone()),
            ("state.delete", input),
            ("state.set", write),
        ] {
            for flags in [YES, DRY] {
                if name == "state.get" && flags.dry_run {
                    continue;
                }
                let ran = run(ctx, &operator(), name, input.clone(), flags).await;
                assert!(denied(&ran), "{name} {namespace}/{key} {flags:?}: {ran:?}");
            }
        }
    }
    assert!(audit(ctx, "state.set").await.is_empty());

    let dry = run(ctx, &operator(), "state.set", set.clone(), DRY)
        .await
        .expect("reported");
    assert_eq!(dry["dry_run"], true);
    let missing = run(ctx, &operator(), "state.get", entry.clone(), YES).await;
    assert!(matches!(missing, Err(Error::NotFound(_))), "{missing:?}");
    let not_json = json!({ "namespace": "search", "key": "rebuild", "value": "{done" });
    assert!(invalid(
        &run(ctx, &operator(), "state.set", not_json, YES).await,
        "value"
    ));
    run(ctx, &operator(), "state.set", set, YES)
        .await
        .expect("written");
    let held = run(ctx, &operator(), "state.get", entry.clone(), YES)
        .await
        .expect("read");
    assert_eq!(held["value"], json!({ "done": 1 }));
    let keys = run(
        ctx,
        &operator(),
        "state.list",
        json!({ "namespace": "search" }),
        YES,
    )
    .await
    .expect("listed");
    assert_eq!(keys["keys"], json!(["rebuild"]));
    let records = audit(ctx, "state.set").await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].target, "search/rebuild");
    let gone = run(ctx, &operator(), "state.delete", entry.clone(), YES)
        .await
        .expect("removed");
    assert_eq!(gone["changed"], true);
    let again = run(ctx, &operator(), "state.delete", entry, YES)
        .await
        .expect("nothing to remove");
    assert_eq!(again["changed"], false);
    assert_eq!(audit(ctx, "state.delete").await.len(), 1);
}

/// Sixty-eighth review BI15: an entry no decision rests on is no change of authority (the
/// decision epoch stays where it is), and the value that is there already is no change at all.
#[corlith_db::test]
async fn bi15_a_state_already_so_is_neither_written_nor_recorded(db: Db) {
    use corlith_db::sea_query::Query;
    let app = app(db.clone()).await;
    let ctx = app.context();
    let epoch = async || {
        let (epoch,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .column("epoch")
                    .from("decision_epoch")
                    .to_owned(),
            )
            .await
            .expect("epoch");
        epoch
    };
    let before = epoch().await;
    let set = json!({ "namespace": "search", "key": "rebuild", "value": "{\"done\":1}" });
    for changed in [true, false] {
        let ran = run(ctx, &operator(), "state.set", set.clone(), YES)
            .await
            .expect("set");
        assert_eq!(ran["changed"], changed);
        assert_eq!(audit(ctx, "state.set").await.len(), 1);
    }
    // The gate's function itself, which may be called when the value has come to be there since.
    let value = json!({ "done": 1 });
    let actor = Actor::testing_operator();
    let put = corlith_kernel::state::put(ctx, &actor, "search", "rebuild", Some(&value));
    assert!(!put.await.expect("nothing to do"));
    assert_eq!(audit(ctx, "state.set").await.len(), 1);
    assert_eq!(epoch().await, before, "no authority changed");
}

/// Sixty-eighth review BI17: a dry run says what a grant would do without the confirmation the
/// grant itself needs, as every dry run does.
#[corlith_db::test]
async fn bi17_a_dry_run_asks_for_no_confirmation(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    let grant = json!({ "role": "authenticated", "permissions": ["events.view"] });
    let dry = run(ctx, &operator(), "role.grant", grant.clone(), DRY)
        .await
        .expect("reported");
    assert_eq!(
        (&dry["changed"], &dry["dry_run"]),
        (&json!(true), &json!(true))
    );
    let ran = run(ctx, &operator(), "role.grant", grant, YES).await;
    assert!(invalid(&ran, "confirm_restricted"), "{ran:?}");
    let held = ctx
        .roles
        .permissions_of("authenticated")
        .await
        .expect("grants");
    assert!(!held.contains(&"events.view".to_owned()), "{held:?}");
    // Every other refusal is the dry run's too.
    let never = json!({ "role": "anonymous", "permissions": ["events.view"] });
    let ran = run(ctx, &operator(), "role.grant", never, DRY).await;
    assert!(ran.is_err(), "{ran:?}");
}

/// Each log is read with its own permission; what a reader may not read of an audit record is
/// left out of the list and of the record alike.
#[corlith_db::test]
async fn the_logs_are_read_within_the_readers_rights(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    role(ctx, "auditors", &["admin.access", "audit.view"]).await;
    let editor = account(ctx, "ada", &["editor"]).await;
    let auditor = account(ctx, "vera", &["auditors"]).await;
    ctx.events
        .record(
            corlith_kernel::events::Event::warning("jobs", "job.slow", "A job took long.")
                .with("queue", "default"),
        )
        .await;
    // Recorded for the auditors, and one whose target only administrators read.
    run(
        ctx,
        &operator(),
        "state.set",
        json!({ "namespace": "search", "key": "rebuild", "value": "1" }),
        YES,
    )
    .await
    .expect("written");

    let plain = person(ctx, &editor).await;
    for input in [json!({}), json!({ "log": "audit" })] {
        let ran = run(ctx, &plain, "log.list", input.clone(), YES).await;
        assert!(denied(&ran), "{input}: {ran:?}");
    }
    let record = audit(ctx, "state.set").await[0].id;
    let show = json!({ "log": "audit", "id": record.to_string() });
    assert!(
        run(ctx, &plain, "log.show", show.clone(), YES)
            .await
            .is_err()
    );

    let reader = person(ctx, &auditor).await;
    let ran = run(ctx, &reader, "log.show", show.clone(), YES)
        .await
        .expect("shown");
    let text = ran.to_string();
    assert!(!text.contains("search/rebuild"), "{text}");
    let listed = run(ctx, &reader, "log.list", json!({ "log": "audit" }), YES)
        .await
        .expect("listed");
    assert!(!listed.to_string().contains("search/rebuild"), "{listed}");
    let whole = run(ctx, &person(ctx, &root).await, "log.show", show, YES)
        .await
        .expect("shown");
    assert_eq!(whole["record"]["target"], "search/rebuild");

    let events = run(
        ctx,
        &operator(),
        "log.list",
        json!({ "severity": "warning", "source": "jobs" }),
        YES,
    )
    .await
    .expect("listed");
    assert_eq!(events["records"][0]["what"], "job.slow");
    let id = events["records"][0]["id"].clone();
    let shown = run(ctx, &operator(), "log.show", json!({ "id": id }), YES)
        .await
        .expect("shown");
    assert_eq!(shown["record"]["message"], "A job took long.");
    for (input, field) in [
        (json!({ "log": "other" }), "log"),
        (json!({ "severity": "loud" }), "severity"),
        (json!({ "action": "user." }), "action"),
        (json!({ "log": "audit", "severity": "info" }), "severity"),
        (json!({ "log": "audit", "source": "moon" }), "source"),
    ] {
        let ran = run(ctx, &operator(), "log.list", input.clone(), YES).await;
        assert!(invalid(&ran, field), "{input}: {ran:?}");
    }
    let unknown = json!({ "id": Uuid::nil().to_string() });
    let ran = run(ctx, &operator(), "log.show", unknown, YES).await;
    assert!(matches!(ran, Err(Error::NotFound(_))), "{ran:?}");
}

/// `log follow` prints what is there and then each new record once, in the order they came.
#[corlith_db::test]
async fn a_log_is_followed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let note = |code: &'static str| {
        corlith_kernel::events::Event::warning("jobs", code, "Something happened.")
    };
    for code in ["job.first", "job.second"] {
        ctx.events.record(note(code)).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let follow = Follow {
        source: Some("jobs".to_owned()),
        lines: 1,
        every: 1,
        ..Follow::default()
    };
    let (mut out, mut input) = (Vec::new(), "".as_bytes());
    follow_until(
        ctx,
        &follow,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &operator(),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            for code in ["job.third", "job.fourth"] {
                ctx.events.record(note(code)).await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(3500)).await;
        },
    )
    .await
    .expect("followed");
    let out = String::from_utf8(out).expect("utf-8");
    let codes: Vec<&str> = out
        .split_whitespace()
        .filter(|word| word.starts_with("job."))
        .collect();
    assert_eq!(codes, ["job.second", "job.third", "job.fourth"], "{out}");
}

#[corlith_db::test]
async fn due_jobs_are_run_and_counted(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    // Whatever a new site has to do, until nothing is left.
    let first = cli(ctx, &["jobs", "run-due"], "").await.expect("ran");
    assert!(first.contains("Jobs: "), "{first}");
    // Some of it is due every minute: where one began since, the run after that has nothing to do.
    let mut runs = 1;
    let ran = loop {
        let ran = run(ctx, &operator(), "jobs.run_due", json!({}), YES)
            .await
            .expect("ran");
        runs += 1;
        assert_eq!(ran["more"], false, "{ran}");
        if ran["schedules"] == 0 || runs == 4 {
            break ran;
        }
    };
    assert_eq!(ran["schedules"], 0, "{ran}");
    assert_eq!(ran["succeeded"], 0, "nothing was due any more: {ran}");
    assert_eq!(completed(ctx, "job.run_due").await, runs);
    let ran = run(
        ctx,
        &person(ctx, &root).await,
        "jobs.run_due",
        json!({}),
        YES,
    )
    .await;
    assert!(matches!(ran, Err(Error::NotFound(_))), "{ran:?}");
}

#[corlith_db::test]
async fn renditions_are_made_and_removed(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let mut image = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2400, 1600)
        .write_to(&mut image, image::ImageFormat::Png)
        .expect("a picture");
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    ctx.media
        .upload(
            ctx,
            &principal,
            &Actor::principal(&principal),
            None,
            corlith_kernel::media::NewUpload {
                filename: "photo.png".to_owned(),
                declared_type: Some("image/png".to_owned()),
                visibility: corlith_media::Visibility::Public,
            },
            std::io::Cursor::new(image.into_inner()),
        )
        .await
        .expect("uploaded");
    let count = |name: &'static str, flags: Flags, member: &'static str| async move {
        run(ctx, &operator(), name, json!({}), flags)
            .await
            .expect("ran")[member]
            .as_u64()
            .expect("a number")
    };
    let missing = count("media.build_renditions", DRY, "queued").await;
    assert!(missing > 0);
    assert_eq!(
        count("media.flush_renditions", DRY, "removed").await,
        0,
        "a dry run made none"
    );
    // Sixty-eighth review BI2: a job that waits is not queued again, here the upload's own.
    let waiting = async || {
        ctx.jobs
            .jobs()
            .list(&corlith_kernel::jobs::JobFilter {
                job_type: Some("media.derive".to_owned()),
                state: Some(corlith_kernel::jobs::JobState::Pending),
                ..Default::default()
            })
            .await
            .expect("jobs")
            .len() as u64
    };
    assert_eq!(waiting().await, missing, "queued by the upload");
    assert_eq!(count("media.build_renditions", YES, "queued").await, 0);
    assert_eq!(waiting().await, missing);
    run(ctx, &operator(), "jobs.run_due", json!({}), YES)
        .await
        .expect("made");
    assert_eq!(count("media.build_renditions", DRY, "queued").await, 0);
    assert_eq!(
        count("media.flush_renditions", DRY, "removed").await,
        missing
    );
    assert_eq!(
        count("media.flush_renditions", YES, "removed").await,
        missing
    );
    assert_eq!(
        count("media.build_renditions", DRY, "queued").await,
        missing,
        "each can be made again"
    );
    // Exploit (BI2): every call queued all of them once more. However often it is asked, one job
    // waits for each.
    for queued in [missing, 0, 0] {
        assert_eq!(count("media.build_renditions", YES, "queued").await, queued);
        assert_eq!(waiting().await, missing);
    }
    for name in ["media.flush_renditions", "media.build_renditions"] {
        let ran = run(
            ctx,
            &operator(),
            name,
            json!({ "rendition": "no-such" }),
            YES,
        )
        .await;
        assert!(ran.is_err(), "{name}: {ran:?}");
    }
    assert_eq!(
        completed(ctx, actions::MEDIA_RENDITIONS_FLUSH.name()).await,
        1
    );
}

/// The renditions are kept by tools as on their page: a dry run changes nothing and refuses what
/// the call would, each change is on the audit log, and one in use stays.
#[corlith_db::test]
async fn the_renditions_are_kept_by_tools(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let names = async || -> Vec<String> {
        let listed = run(ctx, &operator(), "media.list_renditions", json!({}), YES)
            .await
            .expect("listed");
        assert_eq!(listed["fixed"], json!(false));
        listed["renditions"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["name"].as_str().expect("a name").to_owned())
            .collect()
    };
    let card = json!({ "name": "card", "operations": [{ "op": "scale_and_crop", "width": 300, "height": 200 }],
        "image_format": "webp" });
    let would = run(ctx, &operator(), "media.add_rendition", card.clone(), DRY)
        .await
        .expect("a dry run");
    assert_eq!(would["dry_run"], json!(true));
    assert_eq!(names().await, ["medium", "large"]);
    run(ctx, &operator(), "media.add_rendition", card.clone(), YES)
        .await
        .expect("added");
    assert_eq!(names().await, ["medium", "large", "card"]);
    let changed = run(
        ctx,
        &operator(),
        "media.change_rendition",
        json!({ "name": "card", "quality": 60, "own_format": true }),
        YES,
    )
    .await
    .expect("changed");
    assert_eq!(changed["quality"], json!(60));
    assert_eq!(changed["image_format"], json!(null));
    assert_eq!(changed["operations"][0]["width"], json!(300), "it stays");

    // Refused alike by the dry run and the call: a name in use, a size out of bounds, an unknown
    // step, one that is not there, both ways to say the format.
    for (tool, input) in [
        ("media.add_rendition", card),
        (
            "media.add_rendition",
            json!({ "name": "wide", "operations": [{ "op": "scale", "width": 99_999 }] }),
        ),
        (
            "media.add_rendition",
            json!({ "name": "odd", "operations": [{ "op": "shell" }] }),
        ),
        (
            "media.change_rendition",
            json!({ "name": "none", "quality": 5 }),
        ),
        (
            "media.change_rendition",
            json!({ "name": "card", "own_format": true, "image_format": "png" }),
        ),
        ("media.remove_rendition", json!({ "name": "none" })),
    ] {
        for flags in [DRY, YES] {
            let ran = run(ctx, &operator(), tool, input.clone(), flags).await;
            assert!(ran.is_err(), "{tool} {input}: {ran:?}");
        }
    }

    // One that a presentation names is not removed; else it is.
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(
                corlith_core::Identifier::new("content").expect("a name"),
                corlith_core::Identifier::new("album").expect("a name"),
                "Album",
            )
            .with_field(corlith_entity::FieldDefinition::new(
                corlith_core::Identifier::new("cover").expect("a name"),
                "Cover",
                corlith_core::Identifier::new("image").expect("a name"),
            )),
        )
        .await
        .expect("a type");
    let shown = |rendition: &str| {
        serde_json::from_value(json!({
            "entity_type": "content", "subtype": "album", "name": "full", "label": "Full",
            "components": [{ "field": "cover", "presenter": "image",
                "settings": { "rendition": rendition } }],
        }))
        .expect("a presentation")
    };
    let by = Actor::testing_operator();
    corlith_kernel::display::save_presentation(ctx, &by, shown("card"))
        .await
        .expect("saved");
    let listed = run(ctx, &operator(), "media.list_renditions", json!({}), YES)
        .await
        .expect("listed");
    assert_eq!(
        listed["renditions"][2]["used"],
        json!(["content.album: full (cover)"])
    );
    let remove = json!({ "name": "card" });
    for flags in [DRY, YES] {
        let ran = run(
            ctx,
            &operator(),
            "media.remove_rendition",
            remove.clone(),
            flags,
        )
        .await;
        let refused = ran.expect_err("in use").to_string();
        assert!(refused.contains("content.album: full (cover)"), "{refused}");
    }
    corlith_kernel::display::save_presentation(ctx, &by, shown("large"))
        .await
        .expect("saved");
    run(ctx, &operator(), "media.remove_rendition", remove, YES)
        .await
        .expect("removed");
    assert_eq!(names().await, ["medium", "large"]);
    let records = corlith_kernel::governance::audit_log(
        ctx,
        &corlith_kernel::governance::AuditQuery {
            action: Some(actions::MEDIA_RENDITIONS_UPDATE.name().to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(records.entries.len(), 3, "added, changed, removed");
}

// ---------------------------------------------------------------------------------------
// The interface's wording
// ---------------------------------------------------------------------------------------

/// A file goes out to a translator and comes back: what it words otherwise becomes the site's own
/// wording, what it words as installed needs none, and a dry run says so without a change.
#[corlith_db::test]
async fn wording_is_exported_and_imported(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("en.ftl");
    let file = path.display().to_string();
    cli(ctx, &["translations", "export", "en", &file], "")
        .await
        .expect("exported");
    let exported = std::fs::read_to_string(&path).expect("the file");
    assert!(
        exported.contains("auth-reset-submit = Change password"),
        "every message"
    );

    // As it went out, it changes nothing.
    let out = cli(ctx, &["translations", "import", "en", &file], "")
        .await
        .expect("imported");
    assert!(out.contains("0 added, 0 altered, 0 back"), "{out}");
    assert!(audit(ctx, "interface.overrides.update").await.is_empty());

    std::fs::write(
        &path,
        exported.replace(
            "auth-reset-submit = Change password",
            "auth-reset-submit = Save it",
        ),
    )
    .expect("written");
    let out = cli(
        ctx,
        &["translations", "import", "en", &file, "--dry-run"],
        "",
    )
    .await
    .expect("reported");
    assert!(out.contains("1 added") && out.contains("Dry run"), "{out}");
    assert!(
        ctx.interface
            .overrides("en")
            .await
            .expect("overrides")
            .messages
            .is_empty()
    );
    cli(ctx, &["translations", "import", "en", &file], "")
        .await
        .expect("imported");
    let own = ctx.interface.overrides("en").await.expect("overrides");
    assert_eq!(own.messages["auth-reset-submit"], "Save it");
    assert_eq!(audit(ctx, "interface.overrides.update").await.len(), 1);
    // Only the site's own, to standard output; and back at the installed wording, from standard
    // input.
    let out = cli(
        ctx,
        &["translations", "export", "en", "-", "--which", "overrides"],
        "",
    )
    .await
    .expect("exported");
    assert!(out.contains("auth-reset-submit = Save it"), "{out}");
    assert!(!out.contains("auth-verify-submit"), "{out}");
    let status = run(ctx, &operator(), "translations.status", json!({}), YES)
        .await
        .expect("status");
    assert_eq!(status["languages"][0]["overrides"], 1);
    cli(
        ctx,
        &["translations", "import", "en", "-", "--replace"],
        "auth-verify-submit = Confirm and set password\n",
    )
    .await
    .expect("imported");
    assert!(
        ctx.interface
            .overrides("en")
            .await
            .expect("overrides")
            .messages
            .is_empty()
    );

    // A file that does not parse, an unknown language, and who may not.
    for (language, catalogue) in [
        ("en", "this is not fluent"),
        ("en", "no-such-message = X\n"),
        ("tlh", "auth-reset-submit = X\n"),
    ] {
        for flags in [YES, DRY] {
            let ran = run(
                ctx,
                &operator(),
                "translations.import",
                json!({ "language": language, "catalogue": catalogue }),
                flags,
            )
            .await;
            assert!(
                matches!(ran, Err(Error::Validation(_))),
                "{language} {catalogue}: {ran:?}"
            );
        }
    }
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let unstepped = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, false).with_session("0123456789abcdef".to_owned()),
        Source::Api,
    );
    let texts = std::collections::BTreeMap::from([(
        "auth-reset-submit".to_owned(),
        "Taken over".to_owned(),
    )]);
    let direct =
        corlith_kernel::language::exchange::import(ctx, &unstepped, "en", &texts, false).await;
    assert!(direct.is_err(), "the gate asks for the step-up: {direct:?}");
}

// ---------------------------------------------------------------------------------------
// Content types described, and sample content
// ---------------------------------------------------------------------------------------

/// The description is enough to write an item with: an item made of nothing but its examples is
/// taken; and it offers a person only what their own entry form does.
#[corlith_db::test]
async fn a_described_type_can_be_written_from_its_description(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    let editor = account(ctx, "ada", &["editor"]).await;
    let described = run(ctx, &operator(), "content.describe", json!({}), YES)
        .await
        .expect("described");
    let types = described["types"].as_array().expect("types");
    assert!(!types.is_empty());
    for found in types.iter().filter(|found| found["kind"] == "content") {
        let values: serde_json::Map<String, Value> = found["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .filter(|field| !field["example"].is_null())
            .map(|field| {
                (
                    field["name"].as_str().expect("a name").to_owned(),
                    field["example"].clone(),
                )
            })
            .collect();
        run(
            ctx,
            &operator(),
            "content.create",
            json!({ "type": found["type"], "title": "From its description", "values": values }),
            YES,
        )
        .await
        .unwrap_or_else(|error| panic!("{}: {error} ({values:?})", found["type"]));
    }
    let mine = run(
        ctx,
        &person(ctx, &editor).await,
        "content.describe",
        json!({}),
        YES,
    )
    .await
    .expect("described");
    assert!(
        mine["types"]
            .as_array()
            .expect("types")
            .iter()
            .all(|found| found["may_create"] == false),
        "{mine}"
    );
    let unknown = run(
        ctx,
        &operator(),
        "content.describe",
        json!({ "type": "nothing" }),
        YES,
    )
    .await;
    assert!(matches!(unknown, Err(Error::NotFound(_))), "{unknown:?}");
}

#[corlith_db::test]
async fn sample_content_is_made_and_refused_in_production(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let made = run(
        ctx,
        &operator(),
        "content.sample",
        json!({ "type": "article", "count": 3, "published": true }),
        YES,
    )
    .await
    .expect("made");
    assert_eq!(made["items"].as_array().map(Vec::len), Some(3));
    for id in made["items"].as_array().expect("ids") {
        let id = Uuid::parse_str(id.as_str().expect("an id")).expect("an id");
        assert!(ctx.entities.get(id).await.expect("made").status);
    }
    for count in [0, 51] {
        let ran = run(
            ctx,
            &operator(),
            "content.sample",
            json!({ "type": "article", "count": count }),
            YES,
        )
        .await;
        assert!(invalid(&ran, "count"), "{ran:?}");
    }

    let production = AppBuilder::testing(db)
        .module(AdminModule)
        .settings(|settings| {
            settings.app.environment = corlith_core::settings::Environment::Production;
            settings.app.base_url = "https://example.com".to_owned();
            settings.http.behind_proxy = Some(false);
        })
        .build()
        .await
        .expect("builds");
    let ctx = production.context();
    let input = json!({ "type": "article", "count": 1 });
    for flags in [YES, DRY] {
        let ran = run(ctx, &operator(), "content.sample", input.clone(), flags).await;
        assert!(invalid(&ran, "allow_production"), "{ran:?}");
    }
    let out = cli(
        ctx,
        &[
            "content",
            "sample",
            "article",
            "--count",
            "1",
            "--allow-production",
        ],
        "",
    )
    .await
    .expect("made");
    assert!(out.contains("1 unpublished"), "{out}");
}

/// The completion script names the commands, and needs no site.
#[test]
fn a_completion_script_names_the_commands() {
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        assert!(Cli::try_parse_from(["corlith", "completion", shell]).is_ok());
    }
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    corlith_cli::completion(
        clap_complete::Shell::Bash,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
    )
    .expect("a script");
    let script = String::from_utf8(out).expect("utf-8");
    for word in ["run-due", "sign-in-link", "translations", "--dry-run"] {
        assert!(script.contains(word), "{word}");
    }
}
