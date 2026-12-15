mod common;

use std::collections::BTreeSet;

use common::{Harness, PASSWORD};
use corlith_auth::{NewRole, UserStatus, UserUpdate};
use corlith_core::Error;
use corlith_db::Db;
use uuid::Uuid;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[corlith_db::test]
async fn anonymous_gets_the_anonymous_role_grants(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "content.view",
        )
        .await
        .expect("grants");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "authenticated",
            "content.edit",
        )
        .await
        .expect("grants");
    let anonymous = h.access.principal_for(None).await.expect("resolves");
    assert_eq!(anonymous.user, None);
    assert_eq!(anonymous.roles, set(&["anonymous"]));
    assert_eq!(anonymous.permissions, set(&["content.view"]));
    assert!(!anonymous.is_admin);
    assert!(anonymous.can("content.view"));
    assert!(matches!(
        anonymous.require("content.edit"),
        Err(Error::Unauthenticated)
    ));
    assert_eq!(
        anonymous,
        corlith_auth::Principal::anonymous(["content.view"])
    );
}

#[corlith_db::test]
async fn users_get_authenticated_plus_assigned_roles(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: "editor".into(),
                label: "Editor".into(),
                ..NewRole::default()
            },
        )
        .await
        .expect("creates");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "content.view",
        )
        .await
        .expect("grants");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "authenticated",
            "user.view",
        )
        .await
        .expect("grants");
    h.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "editor",
            ["content.edit", "user.view"],
        )
        .await
        .expect("grants");

    let bob = h.user("bob").await;
    let plain = h
        .access
        .principal_for(Some(bob.id))
        .await
        .expect("resolves");
    assert_eq!(plain.user, Some(bob.summary()));
    assert_eq!(plain.user_id(), Some(bob.id));
    assert_eq!(plain.roles, set(&["authenticated"]));
    // Logged-in users do not inherit the anonymous role's grants.
    assert_eq!(plain.permissions, set(&["user.view"]));
    assert!(matches!(
        plain.require("content.edit"),
        Err(Error::AccessDenied(_))
    ));

    h.users
        .assign_roles(&corlith_auth::testing::authorized(), bob.id, ["editor"])
        .await
        .expect("assigns");
    let editor = h
        .access
        .principal_for(Some(bob.id))
        .await
        .expect("resolves");
    assert_eq!(editor.roles, set(&["authenticated", "editor"]));
    assert_eq!(editor.permissions, set(&["content.edit", "user.view"]));
    assert!(editor.require("content.edit").is_ok());
    assert!(!editor.is_admin);
}

#[corlith_db::test]
async fn administrators_can_do_everything(db: Db) {
    let h = Harness::new(db).await;
    let root = h.user("root").await;
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            root.id,
            ["administrator"],
        )
        .await
        .expect("assigns");
    let principal = h
        .access
        .principal_for(Some(root.id))
        .await
        .expect("resolves");
    assert!(principal.is_admin);
    assert!(principal.permissions.is_empty());
    for permission in ["user.administer", "role.administer", "never.declared"] {
        assert!(principal.can(permission));
        assert!(principal.require(permission).is_ok());
    }
}

#[corlith_db::test]
async fn blocked_deleted_or_unknown_users_are_anonymous(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "authenticated",
            "content.edit",
        )
        .await
        .expect("grants");
    let bob = h.user("bob").await;
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["administrator"],
        )
        .await
        .expect("assigns");
    assert!(
        h.access
            .principal_for(Some(bob.id))
            .await
            .expect("resolves")
            .is_admin
    );

    let anonymous = h.access.principal_for(None).await.expect("resolves");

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
    let blocked = h
        .access
        .principal_for(Some(bob.id))
        .await
        .expect("resolves");
    assert_eq!(blocked, anonymous);
    assert!(!blocked.is_authenticated() && !blocked.is_admin);
    // A blocked user cannot log in either, even with the right password.
    assert!(h.users.authenticate("bob", PASSWORD, None).await.is_err());

    h.users
        .delete(&corlith_auth::testing::authorized(), bob.id)
        .await
        .expect("deletes");
    assert_eq!(
        h.access
            .principal_for(Some(bob.id))
            .await
            .expect("resolves"),
        anonymous
    );
    assert_eq!(
        h.access
            .principal_for(Some(Uuid::now_v7()))
            .await
            .expect("resolves"),
        anonymous
    );
}

#[corlith_db::test]
async fn principal_json_is_safe_to_share(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    let hash = h.stored_hash(&bob).await;
    let principal = h
        .access
        .principal_for(Some(bob.id))
        .await
        .expect("resolves");
    let json = serde_json::to_value(&principal).expect("serializes");
    assert_eq!(
        json["user"],
        serde_json::json!({
            "id": bob.id,
            "username": "bob",
            "email": "bob@example.com"
        })
    );
    let text = json.to_string();
    assert!(!text.contains(&hash) && !text.contains("argon2") && !text.contains("status"));
}
