mod common;

use common::{Harness, PASSWORD};
use corlith_auth::{NewUser, UserQuery, UserStatus, UserUpdate};
use corlith_core::Error;
use corlith_db::Db;
use uuid::Uuid;

fn field_error(result: Result<impl std::fmt::Debug, Error>, field: &str) -> Vec<String> {
    match result {
        Err(Error::Validation(errors)) => {
            errors.get(field).iter().map(ToString::to_string).collect()
        }
        other => panic!("expected a validation error on {field}, got {other:?}"),
    }
}

#[corlith_db::test]
async fn creates_and_reads_users(db: Db) {
    let h = Harness::new(db).await;
    let user = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(" Alice ", " Alice@Example.com ", PASSWORD),
        )
        .await
        .expect("creates");
    assert_eq!(user.username, "Alice");
    assert_eq!(user.email, "Alice@Example.com");
    assert_eq!(user.status, UserStatus::Active);
    assert!(user.is_active());
    assert_eq!(user.last_login_at, None);
    assert_eq!(user.id.get_version_num(), 7);

    assert_eq!(h.users.get(user.id).await.expect("gets"), user);
    for name in ["alice", "ALICE", " Alice "] {
        assert_eq!(
            h.users.find_by_username(name).await.expect("finds"),
            Some(user.clone())
        );
    }
    assert_eq!(
        h.users
            .find_by_email("alice@EXAMPLE.com")
            .await
            .expect("finds"),
        Some(user.clone())
    );
    assert_eq!(h.users.find_by_username("nobody").await.expect("ok"), None);
    assert_eq!(
        h.users.find_by_email("no@example.com").await.expect("ok"),
        None
    );
    assert!(matches!(
        h.users.get(Uuid::now_v7()).await,
        Err(Error::NotFound(_))
    ));

    // The stored hash is argon2id, never the plain password.
    let hash = h.stored_hash(&user).await;
    assert!(hash.starts_with("$argon2id$"));
    assert!(!hash.contains(PASSWORD));
}

#[corlith_db::test]
async fn create_validates_every_field_at_once(db: Db) {
    let h = Harness::new(db).await;
    let result = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("x", "not-an-email", "short"),
        )
        .await;
    let Err(Error::Validation(errors)) = result else {
        panic!("expected validation errors, got {result:?}");
    };
    assert_eq!(errors.get("username").len(), 1);
    assert_eq!(errors.get("email").len(), 1);
    assert_eq!(errors.get("password"), ["must be at least 12 characters"]);

    let same = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("longusername1", "a@example.com", "LONGUSERNAME1"),
        )
        .await;
    assert_eq!(
        field_error(same, "password"),
        ["must not be the same as your username"]
    );
    let blocked = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser {
                status: UserStatus::Blocked,
                ..NewUser::new("blocked", "blocked@example.com", PASSWORD)
            },
        )
        .await
        .expect("creates");
    assert_eq!(blocked.status, UserStatus::Blocked);
}

#[corlith_db::test]
async fn usernames_and_emails_are_unique_case_insensitively(db: Db) {
    let h = Harness::new(db).await;
    let alice = h.user("alice").await;
    let dup_name = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("ALICE", "other@example.com", PASSWORD),
        )
        .await;
    assert_eq!(field_error(dup_name, "username"), ["is already taken"]);
    let dup_email = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("other", "ALICE@example.COM", PASSWORD),
        )
        .await;
    assert_eq!(field_error(dup_email, "email"), ["is already in use"]);

    let bob = h.user("bob").await;
    let rename = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                username: Some("Alice".into()),
                ..UserUpdate::default()
            },
        )
        .await;
    assert_eq!(field_error(rename, "username"), ["is already taken"]);
    let re_email = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                email: Some(alice.email.to_uppercase()),
                ..UserUpdate::default()
            },
        )
        .await;
    assert_eq!(field_error(re_email, "email"), ["is already in use"]);
}

#[corlith_db::test]
async fn updates_fields_selectively(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    let renamed = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                username: Some("robert".into()),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("updates");
    assert_eq!(renamed.username, "robert");
    assert_eq!(renamed.email, bob.email);
    assert!(renamed.updated_at >= bob.updated_at);

    let blocked = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                email: Some("rob@example.com".into()),
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("updates");
    assert_eq!(
        (blocked.username.as_str(), blocked.email.as_str()),
        ("robert", "rob@example.com")
    );
    assert_eq!(blocked.status, UserStatus::Blocked);

    let invalid = h
        .users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                username: Some("no spaces".into()),
                email: Some("bad".into()),
                status: None,
            },
        )
        .await;
    let Err(Error::Validation(errors)) = invalid else {
        panic!("expected validation errors");
    };
    assert!(!errors.get("username").is_empty() && !errors.get("email").is_empty());

    assert!(matches!(
        h.users
            .update(
                &corlith_auth::testing::authorized(),
                Uuid::now_v7(),
                UserUpdate::default()
            )
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn lists_with_search_status_and_paging(db: Db) {
    let h = Harness::new(db).await;
    for name in ["carol", "alice", "bob", "dave_x", "davexy"] {
        h.user(name).await;
    }
    let dave = h
        .users
        .find_by_username("dave_x")
        .await
        .expect("ok")
        .expect("exists");
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            dave.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");

    let all = h.users.list(&UserQuery::default()).await.expect("lists");
    assert_eq!(all.total, 5);
    let names: Vec<_> = all.users.iter().map(|u| u.username.as_str()).collect();
    assert_eq!(names, ["alice", "bob", "carol", "dave_x", "davexy"]);

    let page = h
        .users
        .list(&UserQuery {
            limit: 2,
            offset: 1,
            ..UserQuery::default()
        })
        .await
        .expect("lists");
    assert_eq!(page.total, 5);
    let names: Vec<_> = page.users.iter().map(|u| u.username.as_str()).collect();
    assert_eq!(names, ["bob", "carol"]);

    // Out-of-range paging is clamped rather than rejected.
    let clamped = h
        .users
        .list(&UserQuery {
            limit: 0,
            offset: -5,
            ..UserQuery::default()
        })
        .await
        .expect("lists");
    assert_eq!(clamped.users.len(), 1);
    let beyond = h
        .users
        .list(&UserQuery {
            offset: 100,
            ..UserQuery::default()
        })
        .await
        .expect("lists");
    assert!(beyond.users.is_empty());
    assert_eq!(beyond.total, 5);

    // Search is case-insensitive, matches email too, and treats LIKE wildcards literally.
    let search = |s: &str| UserQuery {
        search: Some(s.into()),
        ..UserQuery::default()
    };
    assert_eq!(h.users.list(&search("ALI")).await.expect("ok").total, 1);
    assert_eq!(
        h.users.list(&search("@EXAMPLE")).await.expect("ok").total,
        5
    );
    let underscore = h.users.list(&search("dave_")).await.expect("ok");
    assert_eq!(underscore.total, 1);
    assert_eq!(underscore.users[0].username, "dave_x");
    assert_eq!(h.users.list(&search("%")).await.expect("ok").total, 0);
    assert_eq!(h.users.list(&search("   ")).await.expect("ok").total, 5);

    let blocked = h
        .users
        .list(&UserQuery {
            status: Some(UserStatus::Blocked),
            ..UserQuery::default()
        })
        .await
        .expect("lists");
    assert_eq!(blocked.total, 1);
    assert_eq!(blocked.users[0].id, dave.id);
}

#[corlith_db::test]
async fn sets_passwords_under_the_policy(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    let before = h.stored_hash(&bob).await;
    assert_eq!(
        field_error(
            h.users
                .set_password(&corlith_auth::testing::authorized(), bob.id, "short")
                .await,
            "password"
        ),
        ["must be at least 12 characters"]
    );
    assert_eq!(
        field_error(
            h.users
                .set_password(
                    &corlith_auth::testing::authorized(),
                    bob.id,
                    "BOB@example.com"
                )
                .await,
            "password"
        ),
        ["must not be the same as your email address"]
    );
    assert_eq!(h.stored_hash(&bob).await, before);

    h.users
        .set_password(
            &corlith_auth::testing::authorized(),
            bob.id,
            "a brand new passphrase",
        )
        .await
        .expect("sets");
    assert_ne!(h.stored_hash(&bob).await, before);
    assert!(h.users.authenticate("bob", PASSWORD, None).await.is_err());
    h.users
        .authenticate("bob", "a brand new passphrase", None)
        .await
        .expect("new password works");
    assert!(matches!(
        h.users
            .set_password(
                &corlith_auth::testing::authorized(),
                Uuid::now_v7(),
                PASSWORD
            )
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn deletes_users_and_their_assignments(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["administrator"],
        )
        .await
        .expect("assigns");
    h.users
        .delete(&corlith_auth::testing::authorized(), bob.id)
        .await
        .expect("deletes");
    assert!(matches!(h.users.get(bob.id).await, Err(Error::NotFound(_))));
    assert!(h.users.roles_of(bob.id).await.expect("ok").is_empty());
    assert!(matches!(
        h.users
            .delete(&corlith_auth::testing::authorized(), bob.id)
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn assigns_roles(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    h.roles
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewRole {
                name: "editor".into(),
                label: "Editor".into(),
                ..Default::default()
            },
        )
        .await
        .expect("creates role");

    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["editor", "administrator", "editor"],
        )
        .await
        .expect("assigns");
    assert_eq!(
        h.users.roles_of(bob.id).await.expect("ok"),
        ["administrator", "editor"]
    );
    h.users
        .assign_roles(&corlith_auth::testing::authorized(), bob.id, ["editor"])
        .await
        .expect("replaces");
    assert_eq!(h.users.roles_of(bob.id).await.expect("ok"), ["editor"]);
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            Vec::<String>::new(),
        )
        .await
        .expect("clears");
    assert!(h.users.roles_of(bob.id).await.expect("ok").is_empty());

    let implicit = h
        .users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["anonymous", "authenticated", "ghost"],
        )
        .await;
    assert_eq!(
        field_error(implicit, "roles"),
        [
            "`anonymous` is assigned implicitly",
            "`authenticated` is assigned implicitly",
            "`ghost` does not exist"
        ]
    );
    assert!(matches!(
        h.users
            .assign_roles(
                &corlith_auth::testing::authorized(),
                Uuid::now_v7(),
                ["editor"]
            )
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn user_never_exposes_the_password_hash(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    let hash = h.stored_hash(&bob).await;
    let authenticated = h
        .users
        .authenticate("bob", PASSWORD, None)
        .await
        .expect("logs in");
    for user in [&bob, &authenticated] {
        let json = serde_json::to_string(user).expect("serializes");
        let debug = format!("{user:?}");
        for output in [&json, &debug] {
            assert!(!output.contains(&hash), "{output}");
            assert!(!output.contains("argon2"), "{output}");
            assert!(!output.contains("password"), "{output}");
        }
    }
    let list = h.users.list(&UserQuery::default()).await.expect("lists");
    let json = serde_json::to_string(&list).expect("serializes");
    assert!(!json.contains("argon2"));
}

#[corlith_db::test]
async fn batch_lookups_and_active_admins(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    let ann = h.user("ann").await;
    let ghost = Uuid::now_v7();

    let summaries = h
        .users
        .summaries(&[bob.id, ghost])
        .await
        .expect("summaries");
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[&bob.id], bob.summary());

    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["administrator"],
        )
        .await
        .expect("assigns");
    let roles = h
        .users
        .roles_of_many(&[bob.id, ann.id])
        .await
        .expect("roles");
    assert_eq!(roles[&bob.id], ["administrator"]);
    assert!(roles[&ann.id].is_empty());

    assert_eq!(h.users.active_admin_ids().await.expect("admins"), [bob.id]);
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    assert!(h.users.active_admin_ids().await.expect("admins").is_empty());
}

#[corlith_db::test]
async fn concurrent_duplicates_get_the_same_field_errors_on_every_backend(db: Db) {
    let h = Harness::new(db).await;
    // Eight creates race for one username (in different cases), each with its own address.
    let mut creates = tokio::task::JoinSet::new();
    for i in 0..8 {
        let users = h.users.clone();
        let name = if i % 2 == 0 { "Racer" } else { "rACER" };
        creates.spawn(async move {
            users
                .create(
                    &corlith_auth::testing::authorized(),
                    NewUser::new(name, format!("r{i}@example.com"), PASSWORD),
                )
                .await
        });
    }
    let mut created = 0;
    while let Some(result) = creates.join_next().await {
        match result.expect("task completes") {
            Ok(_) => created += 1,
            Err(error) => assert_eq!(
                field_error(Err::<(), _>(error), "username"),
                ["is already taken"]
            ),
        }
    }
    assert_eq!(created, 1);

    // And for one address, typed in different cases.
    let mut creates = tokio::task::JoinSet::new();
    for i in 0..8 {
        let users = h.users.clone();
        let email = if i % 2 == 0 {
            "Same@Example.com"
        } else {
            "same@EXAMPLE.COM"
        };
        creates.spawn(async move {
            users
                .create(
                    &corlith_auth::testing::authorized(),
                    NewUser::new(format!("user{i}"), email, PASSWORD),
                )
                .await
        });
    }
    let mut created = 0;
    while let Some(result) = creates.join_next().await {
        match result.expect("task completes") {
            Ok(_) => created += 1,
            Err(error) => assert_eq!(
                field_error(Err::<(), _>(error), "email"),
                ["is already in use"]
            ),
        }
    }
    assert_eq!(created, 1);
    assert_eq!(h.count("users", None).await, 2);
}

#[corlith_db::test]
async fn folding_is_full_unicode_on_every_backend(db: Db) {
    let h = Harness::new(db).await;
    let user = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("elodie", "ÉLODIE@Exämple.org", PASSWORD),
        )
        .await
        .expect("creates");
    assert_eq!(
        h.users
            .find_by_email("élodie@EXÄMPLE.org")
            .await
            .expect("ok"),
        Some(user.clone())
    );
    let dup = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("other", "élodie@exämple.ORG", PASSWORD),
        )
        .await;
    assert_eq!(field_error(dup, "email"), ["is already in use"]);
    let search = UserQuery {
        search: Some("ÄMPLE".into()),
        ..UserQuery::default()
    };
    assert_eq!(h.users.list(&search).await.expect("lists").total, 1);
    h.users
        .authenticate("Élodie@exÄmple.org", PASSWORD, None)
        .await
        .expect("logs in by the folded address");
}
