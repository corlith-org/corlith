mod common;

use common::Harness;
use corlith_auth::{NewRole, RoleUpdate};
use corlith_core::Error;
use corlith_db::Db;

fn editor() -> NewRole {
    NewRole {
        name: "editor".into(),
        label: " Editor ".into(),
        position: 5,
        is_admin: false,
    }
}

fn validation(result: Result<impl std::fmt::Debug, Error>) -> corlith_core::ValidationErrors {
    match result {
        Err(Error::Validation(errors)) => errors,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

#[corlith_db::test]
async fn seeds_locked_built_in_roles(db: Db) {
    let h = Harness::new(db).await;
    let roles = h.roles.list().await.expect("lists");
    let summary: Vec<_> = roles
        .iter()
        .map(|r| (r.name.as_str(), r.is_admin, r.locked))
        .collect();
    assert_eq!(
        summary,
        [
            ("anonymous", false, true),
            ("authenticated", false, true),
            ("administrator", true, true)
        ]
    );
    // Administrators hold everything implicitly, never through rows.
    let rows = h.count("role_permissions", None).await;
    assert_eq!(rows, 0);
}

#[corlith_db::test]
async fn creates_updates_and_deletes_roles(db: Db) {
    let h = Harness::new(db).await;
    let role = h
        .roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    assert_eq!(role.label, "Editor");
    assert!(!role.locked && !role.is_admin);
    assert_eq!(h.roles.get("editor").await.expect("gets"), role);

    let errors = validation(
        h.roles
            .create(
                &corlith_auth::testing::authorized(),
                NewRole {
                    name: "Bad Name".into(),
                    label: "  ".into(),
                    ..NewRole::default()
                },
            )
            .await,
    );
    assert_eq!(errors.get("name").len(), 1);
    assert_eq!(errors.get("label"), ["must be 1 to 128 characters"]);
    assert_eq!(
        validation(
            h.roles
                .create(&corlith_auth::testing::authorized(), editor())
                .await
        )
        .get("name"),
        ["is already in use"]
    );

    let updated = h
        .roles
        .update(
            &corlith_auth::testing::authorized(),
            "editor",
            RoleUpdate {
                label: Some("Content editor".into()),
                position: Some(-1),
                is_admin: None,
            },
        )
        .await
        .expect("updates");
    assert_eq!(
        (updated.label.as_str(), updated.position),
        ("Content editor", -1)
    );
    assert_eq!(h.roles.list().await.expect("lists")[0].name, "editor");
    assert!(
        !validation(
            h.roles
                .update(
                    &corlith_auth::testing::authorized(),
                    "editor",
                    RoleUpdate {
                        label: Some(String::new()),
                        ..RoleUpdate::default()
                    }
                )
                .await
        )
        .get("label")
        .is_empty()
    );

    let bob = h.user("bob").await;
    h.users
        .assign_roles(&corlith_auth::testing::authorized(), bob.id, ["editor"])
        .await
        .expect("assigns");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("grants");
    h.roles
        .delete(&corlith_auth::testing::authorized(), "editor")
        .await
        .expect("deletes");
    assert!(matches!(
        h.roles.get("editor").await,
        Err(Error::NotFound(_))
    ));
    assert!(h.users.roles_of(bob.id).await.expect("ok").is_empty());
    assert!(matches!(
        h.roles
            .delete(&corlith_auth::testing::authorized(), "editor")
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        h.roles
            .update(
                &corlith_auth::testing::authorized(),
                "editor",
                RoleUpdate::default()
            )
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn built_in_roles_are_locked(db: Db) {
    let h = Harness::new(db).await;
    for name in ["anonymous", "authenticated", "administrator"] {
        assert!(
            matches!(h.roles.delete(&corlith_auth::testing::authorized(), name).await, Err(Error::Conflict(m)) if m.contains(name)),
            "{name}"
        );
        let role = h.roles.get(name).await.expect("still there");
        let flip = h
            .roles
            .update(
                &corlith_auth::testing::authorized(),
                name,
                RoleUpdate {
                    is_admin: Some(!role.is_admin),
                    ..RoleUpdate::default()
                },
            )
            .await;
        assert_eq!(
            validation(flip).get("is_admin"),
            ["cannot be changed on a built-in role"]
        );
        // Restating the current value and relabelling are fine.
        let relabelled = h
            .roles
            .update(
                &corlith_auth::testing::authorized(),
                name,
                RoleUpdate {
                    label: Some("Renamed".into()),
                    is_admin: Some(role.is_admin),
                    ..RoleUpdate::default()
                },
            )
            .await
            .expect("relabels");
        assert_eq!(relabelled.label, "Renamed");
        assert_eq!(relabelled.is_admin, role.is_admin);
    }
}

#[corlith_db::test]
async fn grants_and_revokes_declared_permissions(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("grants");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("granting twice is a no-op");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.view",
        )
        .await
        .expect("grants");
    assert_eq!(
        h.roles.permissions_of("editor").await.expect("ok"),
        ["content.edit", "content.view"]
    );
    h.roles
        .revoke(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("revokes");
    h.roles
        .revoke(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("revoking twice is a no-op");
    assert_eq!(
        h.roles.permissions_of("editor").await.expect("ok"),
        ["content.view"]
    );

    h.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "editor",
            ["user.view", "content.edit", "user.view"],
        )
        .await
        .expect("sets");
    assert_eq!(
        h.roles.permissions_of("editor").await.expect("ok"),
        ["content.edit", "user.view"]
    );
    h.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "editor",
            Vec::<String>::new(),
        )
        .await
        .expect("clears");
    assert!(
        h.roles
            .permissions_of("editor")
            .await
            .expect("ok")
            .is_empty()
    );

    for missing in [
        h.roles
            .grant(
                &corlith_auth::testing::authorized(),
                "ghost",
                "content.view",
            )
            .await,
        h.roles
            .revoke(
                &corlith_auth::testing::authorized(),
                "ghost",
                "content.view",
            )
            .await,
        h.roles
            .set_permissions(
                &corlith_auth::testing::authorized(),
                "ghost",
                ["content.view"],
            )
            .await,
    ] {
        assert!(matches!(missing, Err(Error::NotFound(_))));
    }
    assert!(matches!(
        h.roles.permissions_of("ghost").await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn rejects_unknown_permissions(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    assert_eq!(
        validation(
            h.roles
                .grant(
                    &corlith_auth::testing::authorized(),
                    "editor",
                    "plugin.evil"
                )
                .await
        )
        .get("permissions"),
        ["`plugin.evil` is not a declared permission"]
    );
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.view",
        )
        .await
        .expect("grants");
    let errors = validation(
        h.roles
            .set_permissions(
                &corlith_auth::testing::authorized(),
                "editor",
                ["content.edit", "nope.one", "nope.two"],
            )
            .await,
    );
    assert_eq!(errors.get("permissions").len(), 2);
    // The failed replacement left the existing grants alone.
    assert_eq!(
        h.roles.permissions_of("editor").await.expect("ok"),
        ["content.view"]
    );
}

#[corlith_db::test]
async fn admin_roles_never_hold_rows(db: Db) {
    let h = Harness::new(db).await;
    assert_eq!(
        validation(
            h.roles
                .grant(
                    &corlith_auth::testing::authorized(),
                    "administrator",
                    "content.view"
                )
                .await
        )
        .get("permissions"),
        ["administrator roles hold every permission implicitly"]
    );
    assert!(
        h.roles
            .set_permissions(
                &corlith_auth::testing::authorized(),
                "administrator",
                ["content.view"]
            )
            .await
            .is_err()
    );

    // Promoting a custom role to admin drops its explicit grants.
    h.roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.view",
        )
        .await
        .expect("grants");
    let promoted = h
        .roles
        .update(
            &corlith_auth::testing::authorized(),
            "editor",
            RoleUpdate {
                is_admin: Some(true),
                ..RoleUpdate::default()
            },
        )
        .await
        .expect("promotes");
    assert!(promoted.is_admin);
    assert!(
        h.roles
            .permissions_of("editor")
            .await
            .expect("ok")
            .is_empty()
    );
}

#[corlith_db::test]
async fn builds_the_permission_matrix(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "editor",
            "content.edit",
        )
        .await
        .expect("grants");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "anonymous",
            "content.view",
        )
        .await
        .expect("grants");

    let matrix = h.roles.matrix().await.expect("builds");
    let role_names: Vec<_> = matrix.roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        role_names,
        ["anonymous", "authenticated", "administrator", "editor"]
    );
    assert_eq!(matrix.permissions, h.registry.all());
    assert_eq!(matrix.grants.len(), 4);
    assert!(matrix.grants["authenticated"].is_empty());
    assert!(matrix.has("editor", "content.edit"));
    assert!(!matrix.has("editor", "content.view"));
    assert!(matrix.has("anonymous", "content.view"));
    assert!(matrix.has("administrator", "role.administer"));
    let json = serde_json::to_value(&matrix).expect("serializes");
    assert_eq!(
        json["grants"]["editor"],
        serde_json::json!(["content.edit"])
    );
}

#[corlith_db::test]
async fn prunes_grants_of_undeclared_permissions(db: Db) {
    let h = Harness::new(db).await;
    h.roles
        .create(&corlith_auth::testing::authorized(), editor())
        .await
        .expect("creates");
    h.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            "editor",
            ["content.view", "content.edit", "user.view"],
        )
        .await
        .expect("sets");
    h.roles
        .grant(
            &corlith_auth::testing::authorized(),
            "authenticated",
            "content.view",
        )
        .await
        .expect("grants");
    assert_eq!(
        h.roles
            .prune_unknown(&corlith_auth::testing::authorized())
            .await
            .expect("prunes"),
        0
    );

    // The `content` provider goes away (plugin uninstalled).
    h.registry.remove_provider("content");
    assert_eq!(
        h.roles
            .prune_unknown(&corlith_auth::testing::authorized())
            .await
            .expect("prunes"),
        3
    );
    assert_eq!(
        h.roles.permissions_of("editor").await.expect("ok"),
        ["user.view"]
    );
    assert!(
        h.roles
            .permissions_of("authenticated")
            .await
            .expect("ok")
            .is_empty()
    );
    assert_eq!(
        h.roles
            .prune_unknown(&corlith_auth::testing::authorized())
            .await
            .expect("prunes"),
        0
    );
}
