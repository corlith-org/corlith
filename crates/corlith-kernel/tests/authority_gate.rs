//! Exploit tests of the authority gate (`corlith_kernel::governance`), on every backend:
//! a limited actor takes over, confers, removes or retires only what it fully holds
//! (third review T1, second review N3), plugins and visitors have no authority, account
//! changes end sessions (second review N6), and every change is audited in its own
//! transaction.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, RoleUpdate, User, UserStatus};
use corlith_core::Error;
use corlith_db::Db;
use corlith_kernel::governance::{
    self, ACCOUNT_BEYOND_ACTOR, ADMIN_ACCOUNT, Actor, AuditQuery, NO_AUTHORITY, REVOKE_NOT_HELD,
    REVOKE_RESTRICTED_BY_ADMINS, ROLE_CHANGE_BEYOND_ACTOR, Source, UserChange,
};
use corlith_kernel::{App, AppBuilder, AppContext};

const PASSWORD: &str = "correct horse battery staple";
const NEW_PASSWORD: &str = "an attacker's chosen passphrase";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

/// A role holding exactly `permissions` (test fixture: written directly).
async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: name.to_owned(),
                label: name.to_owned(),
                position: 0,
                is_admin: false,
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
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

fn change(user: &User) -> UserChange {
    UserChange {
        username: user.username.clone(),
        email: user.email.clone(),
        status: user.status,
        roles: Vec::new(),
        password: None,
    }
}

fn denied(result: Result<impl std::fmt::Debug, Error>, why: &str) {
    match result {
        Err(Error::AccessDenied(message)) => assert_eq!(message, why),
        other => panic!("expected access denied ({why}), got {other:?}"),
    }
}

fn invalid(result: Result<impl std::fmt::Debug, Error>, key: &str, ends_with: &str) {
    match result {
        Err(Error::Validation(errors)) => assert!(
            errors.get(key).iter().any(|m| m.ends_with(ends_with)),
            "{key}: {:?}",
            errors.get(key)
        ),
        other => panic!("expected a validation error on {key}, got {other:?}"),
    }
}

async fn audited(ctx: &AppContext, action: &str) -> usize {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit log")
    .entries
    .len()
}

/// Third review T1: a `user.administer` holder cannot take over an account holding a
/// restricted power — by its password, its address (then a reset), its status, or by
/// deleting it to re-create the name — while accounts within its own reach stay editable.
#[corlith_db::test]
async fn t1_a_user_manager_cannot_take_over_a_privileged_account(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    user(ctx, "root", &["administrator"]).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    // `role.administer` is restricted (the review used `plugin.administer`, declared by the
    // admin module; the admin suite repeats this over HTTP with it).
    role(ctx, "ops", &["admin.access", "role.administer"]).await;
    role(ctx, "viewer", &["user.view"]).await;
    let manager = user(ctx, "manager", &["manager"]).await;
    let ops = user(ctx, "ops", &["ops"]).await;
    let plain = user(ctx, "plain", &["viewer"]).await;
    let actor = Actor::unattended(manager.id);

    // The password, with the roles unchanged (the reported attack).
    let mut takeover = change(&ops);
    takeover.roles = vec!["ops".into()];
    takeover.password = Some(NEW_PASSWORD.into());
    denied(
        governance::update_user(ctx, &actor, ops.id, takeover.clone(), &[]).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    denied(
        governance::set_password(ctx, &actor, ops.id, NEW_PASSWORD).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    // The address (the first half of "change the email, then reset").
    takeover.password = None;
    takeover.email = "mallory@example.com".into();
    denied(
        governance::update_user(ctx, &actor, ops.id, takeover, &[]).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    // Blocking or unblocking, and deleting to re-create the name.
    denied(
        governance::set_user_status(ctx, &actor, ops.id, UserStatus::Blocked).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    denied(
        governance::delete_user(ctx, &actor, ops.id).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    let unchanged = ctx.users.get(ops.id).await.expect("still there");
    assert_eq!(unchanged.email, "ops@example.com");
    assert_eq!(unchanged.status, UserStatus::Active);
    assert!(
        ctx.users
            .verify_password(ops.id, PASSWORD)
            .await
            .expect("verify"),
        "the password is unchanged"
    );
    // Administrators' accounts are refused the same way.
    let root = ctx
        .users
        .find_by_username("root")
        .await
        .expect("q")
        .expect("root");
    denied(
        governance::set_password(ctx, &actor, root.id, NEW_PASSWORD).await,
        ADMIN_ACCOUNT,
    );

    // Within its reach: an account whose roles it holds, and its own account.
    governance::set_password(ctx, &actor, plain.id, NEW_PASSWORD)
        .await
        .expect("within reach");
    let mut own = change(&manager);
    own.roles = vec!["manager".into()];
    own.email = "manager2@example.com".into();
    governance::update_user(ctx, &actor, manager.id, own, &["user.administer"])
        .await
        .expect("its own account");
    // A peer user manager is out of reach (their role carries a restricted permission).
    let peer = user(ctx, "peer", &["manager"]).await;
    denied(
        governance::set_password(ctx, &actor, peer.id, NEW_PASSWORD).await,
        ACCOUNT_BEYOND_ACTOR,
    );
    // Administrators and the command line are not limited.
    governance::set_password(ctx, &Actor::testing_operator(), ops.id, NEW_PASSWORD)
        .await
        .expect("the operator");
}

/// Second review N3 (residual) and third review Part 1: a limited role administrator
/// cannot delete or change a role, or revoke grants, beyond what it could assign.
#[corlith_db::test]
async fn a_limited_role_administrator_retires_only_what_it_could_assign(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    user(ctx, "root", &["administrator"]).await;
    role(
        ctx,
        "keeper",
        &["admin.access", "role.administer", "user.view"],
    )
    .await;
    role(ctx, "ops", &["role.administer"]).await;
    role(ctx, "editors", &["content.article.create", "user.view"]).await;
    role(ctx, "spare", &["user.view"]).await;
    let keeper = user(ctx, "keeper", &["keeper"]).await;
    let actor = Actor::unattended(keeper.id);
    const KEEP: [&str; 2] = ["admin.access", "role.administer"];

    denied(
        governance::delete_role(ctx, &actor, "ops", &KEEP).await,
        ROLE_CHANGE_BEYOND_ACTOR,
    );
    denied(
        governance::update_role(
            ctx,
            &actor,
            "ops",
            RoleUpdate {
                label: Some("Harmless".into()),
                ..RoleUpdate::default()
            },
        )
        .await,
        ROLE_CHANGE_BEYOND_ACTOR,
    );
    // Revoking a restricted grant, or one it does not hold.
    invalid(
        governance::save_grants(
            ctx,
            &actor,
            BTreeMap::from([("ops".to_owned(), Vec::new())]),
            false,
            &KEEP,
        )
        .await,
        "grants.ops",
        REVOKE_RESTRICTED_BY_ADMINS,
    );
    invalid(
        governance::save_grants(
            ctx,
            &actor,
            BTreeMap::from([("editors".to_owned(), vec!["user.view".to_owned()])]),
            false,
            &KEEP,
        )
        .await,
        "grants.editors",
        REVOKE_NOT_HELD,
    );
    assert_eq!(
        ctx.roles.permissions_of("ops").await.expect("grants"),
        ["role.administer"]
    );
    assert!(ctx.roles.get("ops").await.is_ok());
    // What it covers it may change and delete.
    governance::save_grants(
        ctx,
        &actor,
        BTreeMap::from([("spare".to_owned(), Vec::new())]),
        false,
        &KEEP,
    )
    .await
    .expect("revokes what it holds");
    governance::delete_role(ctx, &actor, "spare", &KEEP)
        .await
        .expect("deletes a role it covers");
}

/// Plugins and anonymous visitors have no authority at all; a blocked account neither.
#[corlith_db::test]
async fn plugins_and_visitors_have_no_authority(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = user(ctx, "root", &["administrator"]).await;
    let target = user(ctx, "target", &[]).await;
    let plugin = Actor::plugin(corlith_core::Identifier::new("evil").expect("id"));
    let anonymous = Actor::principal(&corlith_auth::Principal::default());
    for actor in [&plugin, &anonymous] {
        denied(
            governance::set_password(ctx, actor, target.id, NEW_PASSWORD).await,
            NO_AUTHORITY,
        );
        denied(
            governance::create_role(
                ctx,
                actor,
                NewRole {
                    name: "sneaky".into(),
                    label: "Sneaky".into(),
                    ..NewRole::default()
                },
            )
            .await,
            NO_AUTHORITY,
        );
        denied(
            governance::grant(ctx, actor, "authenticated", "user.view", false).await,
            NO_AUTHORITY,
        );
        denied(
            governance::revoke_forbidden_grants(ctx, actor).await,
            NO_AUTHORITY,
        );
    }
    // An administrator blocked meanwhile acts with nothing.
    let second = user(ctx, "second", &["administrator"]).await;
    governance::set_user_status(
        ctx,
        &Actor::unattended(root.id),
        second.id,
        UserStatus::Blocked,
    )
    .await
    .expect("blocked");
    denied(
        governance::set_password(ctx, &Actor::unattended(second.id), target.id, NEW_PASSWORD).await,
        NO_AUTHORITY,
    );
    assert!(ctx.roles.get("sneaky").await.is_err());
}

/// Second review N6 through the gate: blocking then unblocking never revives a session; a
/// new address ends sessions and needs confirming; new roles end sessions.
#[corlith_db::test]
async fn n6_account_changes_through_the_gate_end_sessions(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = Actor::unattended(user(ctx, "root", &["administrator"]).await.id);
    role(ctx, "viewer", &["user.view"]).await;
    let bob = user(ctx, "bob", &[]).await;
    let resolves = |epoch: i64| async move {
        ctx.access
            .principal_for_session(Some(bob.id), epoch)
            .await
            .expect("resolves")
            .is_authenticated()
    };
    assert!(resolves(0).await);
    governance::set_user_status(ctx, &root, bob.id, UserStatus::Blocked)
        .await
        .expect("blocks");
    governance::set_user_status(ctx, &root, bob.id, UserStatus::Active)
        .await
        .expect("unblocks");
    assert!(!resolves(0).await, "the old session stays ended");

    let epoch = ctx.users.credential_epoch(bob.id).await.expect("epoch");
    let mut moved = change(&bob);
    moved.email = "robert@example.com".into();
    governance::update_user(ctx, &root, bob.id, moved, &[])
        .await
        .expect("new address");
    assert!(!resolves(epoch).await);
    assert_eq!(ctx.users.email_verified_at(bob.id).await.expect("ok"), None);

    let epoch = ctx.users.credential_epoch(bob.id).await.expect("epoch");
    let mut promoted = change(&ctx.users.get(bob.id).await.expect("bob"));
    promoted.roles = vec!["viewer".into()];
    governance::update_user(ctx, &root, bob.id, promoted.clone(), &[])
        .await
        .expect("new role");
    assert!(!resolves(epoch).await);
    // Saving the same account again changes nothing that sessions depend on.
    let epoch = ctx.users.credential_epoch(bob.id).await.expect("epoch");
    governance::update_user(ctx, &root, bob.id, promoted, &[])
        .await
        .expect("same");
    assert!(resolves(epoch).await);
}

/// Every change is recorded with who, from where and what, in its own transaction: a
/// refused or failed change records nothing; the command line's role creation is atomic
/// (a refused grant leaves no role, third review: CLI `role.rs` wrote outside the lock).
#[corlith_db::test]
async fn changes_are_audited_atomically(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = user(ctx, "root", &["administrator"]).await;
    let before = audited(ctx, "role.").await;
    governance::create_role_with_grants(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: "visitors".into(),
            label: "Visitors".into(),
            ..NewRole::default()
        },
        vec!["user.view".into(), "no.such.permission".into()],
        false,
    )
    .await
    .expect_err("an undeclared grant");
    assert!(ctx.roles.get("visitors").await.is_err(), "no role is left");
    assert_eq!(audited(ctx, "role.").await, before, "nothing recorded");

    governance::create_role_with_grants(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: "visitors".into(),
            label: "Visitors".into(),
            ..NewRole::default()
        },
        vec!["user.view".into()],
        false,
    )
    .await
    .expect("created");
    let created = governance::create_user(
        ctx,
        &Actor::unattended(root.id),
        UserChange {
            username: "carol".into(),
            email: "carol@example.com".into(),
            status: UserStatus::Active,
            roles: vec!["visitors".into()],
            password: Some(PASSWORD.into()),
        },
    )
    .await
    .expect("created");
    let page = governance::audit_log(
        ctx,
        &AuditQuery {
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.action == "user.create")
        .expect("the account creation is recorded");
    assert_eq!(entry.actor_name, "root");
    assert_eq!(entry.source, "admin");
    assert!(entry.target.contains(&created.id.to_string()));
    assert_eq!(
        entry.summary["after"]["roles"],
        serde_json::json!(["visitors"])
    );
    assert!(
        page.entries
            .iter()
            .any(|entry| entry.action == "role.create" && entry.source == "cli"),
        "{:?}",
        page.entries
    );
    // Filters: by source and by text.
    let cli = governance::audit_log(
        ctx,
        &AuditQuery {
            source: Some(Source::Cli),
            search: Some("visitors".into()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert!(!cli.entries.is_empty());
    assert!(cli.entries.iter().all(|entry| entry.source == "cli"));
}
