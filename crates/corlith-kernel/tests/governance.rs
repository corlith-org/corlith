//! The governance lock on every backend: one connection per change (a pool of one never
//! deadlocks), all-or-nothing changes, serialization across server instances, and the
//! no-escalation rule for role assignment.

use corlith_kernel::governance::Actor;
use std::collections::BTreeSet;
use std::time::Duration;

use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::schema::{Migration, Sql, Step};
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_kernel::governance::{
    self, ADMIN_ROLES_ONLY_BY_ADMINS, LAST_ADMIN, ROLE_BEYOND_ACTOR, UserChange,
};
use corlith_kernel::{App, AppBuilder, AppContext};

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    let new = NewRole {
        name: name.to_owned(),
        label: name.to_owned(),
        position: 0,
        is_admin: false,
    };
    governance::create_role(ctx, &Actor::testing_operator(), new)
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

fn change(user: &User, status: UserStatus, roles: &[&str]) -> UserChange {
    UserChange {
        username: user.username.clone(),
        email: user.email.clone(),
        status,
        roles: roles.iter().map(|r| (*r).to_owned()).collect(),
        password: None,
    }
}

fn roles_error(error: &Error) -> String {
    match error {
        Error::Validation(errors) => errors.get("roles").join(" | "),
        other => panic!("not a validation error: {other}"),
    }
}

/// Every administration change runs on one connection: the whole application, startup
/// included, works on a pool of a single connection.
#[tokio::test]
async fn a_pool_of_one_connection_never_deadlocks() {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create_sized(&url, 1).await.expect("database");
    let work = async {
        let app = app(database.db()).await;
        let ctx = app.context();
        let root = user(ctx, "root", &["administrator"]).await;
        role(ctx, "editor", &["admin.access"]).await;
        let created = governance::create_user(
            ctx,
            &Actor::unattended(root.id),
            UserChange {
                username: "editor1".into(),
                email: "editor1@example.com".into(),
                status: UserStatus::Active,
                roles: vec!["editor".into()],
                password: Some(PASSWORD.into()),
            },
        )
        .await
        .expect("created");
        governance::update_user(
            ctx,
            &Actor::unattended(root.id),
            created.id,
            change(&created, UserStatus::Blocked, &["editor"]),
            &[],
        )
        .await
        .expect("updated");
        governance::save_grants(
            ctx,
            &Actor::unattended(root.id),
            [("editor".to_owned(), vec!["user.view".to_owned()])].into(),
            false,
            &[],
        )
        .await
        .expect("grants");
        governance::grant(
            ctx,
            &Actor::testing_operator(),
            "editor",
            "admin.access",
            false,
        )
        .await
        .expect("grant");
        governance::delete_user(ctx, &Actor::unattended(root.id), created.id)
            .await
            .expect("deleted");
        governance::delete_role(ctx, &Actor::unattended(root.id), "editor", &[])
            .await
            .expect("role deleted");
        governance::revoke_forbidden_grants(ctx, &Actor::testing_system())
            .await
            .expect("revoke");
        drop(app);
    };
    tokio::time::timeout(Duration::from_secs(60), work)
        .await
        .expect("no change waits for a second connection");
    database.drop_database().await.expect("dropped");
}

/// A change fails half way (after the account was updated, while its roles are written):
/// nothing of it is applied.
#[corlith_db::test]
async fn a_change_that_fails_half_way_applies_nothing(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    let root = user(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &[]).await;
    role(ctx, "tripwire", &[]).await;
    let target = user(ctx, "target", &["editor"]).await;
    // Assigning the role `tripwire` fails in the database.
    const TRIPWIRE: Migration = Migration::new(
        "test",
        "0001_tripwire",
        &[Step::Raw {
            postgres: Sql::Run(
                "ALTER TABLE user_roles ADD CONSTRAINT tripwire CHECK (role <> 'tripwire')",
            ),
            mysql: Sql::Run(
                "ALTER TABLE user_roles ADD CONSTRAINT tripwire CHECK (role <> 'tripwire')",
            ),
            sqlite: Sql::Run(
                "CREATE TRIGGER tripwire BEFORE INSERT ON user_roles \
                 WHEN NEW.role = 'tripwire' BEGIN SELECT RAISE(ABORT, 'tripwire'); END",
            ),
        }],
    );
    db.migrate(&[TRIPWIRE]).await.expect("tripwire");
    let mut renamed = change(&target, UserStatus::Blocked, &["tripwire"]);
    renamed.username = "renamed".into();
    governance::update_user(ctx, &Actor::unattended(root.id), target.id, renamed, &[])
        .await
        .expect_err("the role write fails");
    let after = ctx.users.get(target.id).await.expect("user");
    assert_eq!(after.username, "target", "the account update was undone");
    assert_eq!(after.status, UserStatus::Active);
    assert_eq!(
        ctx.users.roles_of(target.id).await.expect("roles"),
        ["editor"]
    );
    // Creating an account with that role leaves no account behind.
    let created = governance::create_user(
        ctx,
        &Actor::unattended(root.id),
        UserChange {
            username: "ghost".into(),
            email: "ghost@example.com".into(),
            status: UserStatus::Active,
            roles: vec!["tripwire".into()],
            password: Some(PASSWORD.into()),
        },
    )
    .await;
    assert!(created.is_err());
    assert!(
        ctx.users
            .find_by_username("ghost")
            .await
            .expect("query")
            .is_none()
    );
    // The lock is free again: the next change goes through.
    governance::update_user(
        ctx,
        &Actor::unattended(root.id),
        target.id,
        change(&target, UserStatus::Blocked, &["editor"]),
        &[],
    )
    .await
    .expect("updated");
}

/// Two server instances (two applications on one database) blocking each other's only
/// administrators at the same time: the site keeps an active administrator.
#[corlith_db::test]
async fn instances_serialize_changes_and_keep_an_administrator(db: Db) {
    let first = app(db.clone()).await;
    let second = app(db).await;
    let (a, b) = (first.context(), second.context());
    for round in 0..4 {
        let one = user(a, &format!("one{round}"), &["administrator"]).await;
        let two = user(a, &format!("two{round}"), &["administrator"]).await;
        // Earlier rounds' survivors are blocked first, so exactly these two are active.
        for admin in a.users.active_admin_ids().await.expect("admins") {
            if admin != one.id && admin != two.id {
                governance::set_user_status(
                    a,
                    &Actor::testing_operator(),
                    admin,
                    UserStatus::Blocked,
                )
                .await
                .expect("blocked");
            }
        }
        let (by_one, by_two) = (Actor::unattended(one.id), Actor::unattended(two.id));
        let (x, y) = tokio::join!(
            governance::set_user_status(a, &by_one, two.id, UserStatus::Blocked),
            governance::set_user_status(b, &by_two, one.id, UserStatus::Blocked),
        );
        // Serialized: the first change wins; the second finds either the site's last
        // administrator (refused) or its actor no longer an administrator (refused).
        let succeeded = [&x, &y].iter().filter(|outcome| outcome.is_ok()).count();
        assert_eq!(succeeded, 1, "round {round}: {x:?} / {y:?}");
        for outcome in [&x, &y] {
            if let Err(error) = outcome {
                assert!(
                    matches!(error, Error::Conflict(m) if m == LAST_ADMIN)
                        || matches!(error, Error::AccessDenied(_)),
                    "round {round}: {error:?}"
                );
            }
        }
        assert_eq!(a.users.active_admin_ids().await.expect("admins").len(), 1);
    }
}

/// A non-administrator may assign or remove only roles whose every permission they hold
/// themselves and none of which is restricted — on any account, also when creating one.
#[corlith_db::test]
async fn role_assignment_is_limited_to_what_the_actor_holds(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    user(ctx, "root", &["administrator"]).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    role(ctx, "viewer", &["user.view"]).await;
    // `role.administer` is restricted; `content.article.create` is not, but the manager
    // does not hold it.
    role(ctx, "plugins", &["admin.access", "role.administer"]).await;
    role(ctx, "configurer", &["content.article.create"]).await;
    let manager = user(ctx, "manager", &["manager"]).await;
    let other = user(ctx, "other", &["plugins"]).await;
    let actor = &Actor::unattended(manager.id);

    // Self-assigning a role that carries a restricted permission is refused.
    let error = governance::update_user(
        ctx,
        actor,
        manager.id,
        change(&manager, UserStatus::Active, &["manager", "plugins"]),
        &["user.administer"],
    )
    .await
    .expect_err("escalation");
    assert!(roles_error(&error).contains(ROLE_BEYOND_ACTOR), "{error}");
    assert_eq!(
        ctx.users.roles_of(manager.id).await.expect("roles"),
        ["manager"]
    );
    // So is creating an account with it, or with a role carrying permissions they lack.
    for roles in [vec!["plugins".to_owned()], vec!["configurer".to_owned()]] {
        let error = governance::create_user(
            ctx,
            actor,
            UserChange {
                username: "sock".into(),
                email: "sock@example.com".into(),
                status: UserStatus::Active,
                roles,
                password: Some(PASSWORD.into()),
            },
        )
        .await
        .expect_err("escalation");
        assert!(roles_error(&error).contains(ROLE_BEYOND_ACTOR), "{error}");
    }
    assert!(
        ctx.users
            .find_by_username("sock")
            .await
            .expect("query")
            .is_none()
    );
    // Removing such a role from someone else is refused too (that account holds a
    // restricted power, so the manager may not change it at all: finding T1).
    let error = governance::update_user(
        ctx,
        actor,
        other.id,
        change(&other, UserStatus::Active, &[]),
        &[],
    )
    .await
    .expect_err("removal");
    assert!(
        matches!(&error, Error::AccessDenied(m) if m == governance::ACCOUNT_BEYOND_ACTOR),
        "{error}"
    );
    // A role within the actor's own permissions is fine; administrator roles still are not.
    let viewer = governance::create_user(
        ctx,
        actor,
        UserChange {
            username: "viewer".into(),
            email: "viewer@example.com".into(),
            status: UserStatus::Active,
            roles: vec!["viewer".into()],
            password: Some(PASSWORD.into()),
        },
    )
    .await
    .expect("within the actor's permissions");
    let error = governance::update_user(
        ctx,
        actor,
        viewer.id,
        change(&viewer, UserStatus::Active, &["viewer", "administrator"]),
        &[],
    )
    .await
    .expect_err("administrator role");
    assert!(
        roles_error(&error).contains(ADMIN_ROLES_ONLY_BY_ADMINS),
        "{error}"
    );
    // Administrators and the command line are not limited.
    governance::update_user(
        ctx,
        &Actor::testing_operator(),
        other.id,
        change(&other, UserStatus::Active, &["configurer"]),
        &[],
    )
    .await
    .expect("the command line");
    let roles: BTreeSet<String> = ctx
        .users
        .roles_of(other.id)
        .await
        .expect("roles")
        .into_iter()
        .collect();
    assert_eq!(roles, BTreeSet::from(["configurer".to_owned()]));
}
