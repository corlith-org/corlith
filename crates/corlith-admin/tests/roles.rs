//! `Admin/People/Roles` and `Admin/People/RoleForm`, the restricted-permission policy of
//! the matrix, and the administrator invariants under concurrent requests.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{NewRole, UserStatus};
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use corlith_kernel::App;
use corlith_kernel::governance::Actor;
use serde_json::{Value, json};

const ROLES: &str = "/admin/people/roles";
const MATRIX: &str = "/admin/people/permissions";

async fn delete(client: &mut TestClient, path: &str) -> TestResponse {
    let request = corlith_http::testing::inertia(Method::DELETE, path, client.version())
        .body(axum::body::Body::empty())
        .expect("request");
    client.send(request).await
}

#[corlith_db::test]
async fn roles_are_listed_created_edited_and_deleted(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, ROLES, "Admin/People/Roles").await;
    assert_props(&page, &["roles", "can_set_admin"]);
    assert_eq!(page.props["can_set_admin"], json!(true));
    let roles = page.props["roles"].as_array().expect("roles");
    assert_keys(
        &roles[0],
        &[
            "name",
            "label",
            "position",
            "is_admin",
            "locked",
            "two_step_required",
        ],
    );
    let names: Vec<&str> = roles.iter().filter_map(|r| r["name"].as_str()).collect();
    assert_eq!(names, ["anonymous", "authenticated", "administrator"]);
    assert!(roles.iter().all(|r| r["locked"] == json!(true)));

    let new = page_of(&mut client, "/admin/people/roles/new").await;
    assert_props(&new, &["role", "can_set_admin"]);
    assert_eq!(new.props["role"], Value::Null);

    let referer = "/admin/people/roles/new";
    let response = send(
        &mut client,
        Method::POST,
        ROLES,
        json!({ "name": "Bad Name", "label": "", "position": 1 }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["label", "name"]
    );
    let response = send(
        &mut client,
        Method::POST,
        ROLES,
        json!({ "name": "editor", "label": "Editor", "position": 5, "is_admin": false }),
        referer,
    )
    .await;
    assert_redirect(&response, 302, ROLES);
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Created role Editor."]
    );
    let response = send(
        &mut client,
        Method::POST,
        ROLES,
        json!({ "name": "editor", "label": "Again" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(errors["name"], json!("is already in use"));

    let edit = page_of(&mut client, "/admin/people/roles/editor/edit").await;
    assert_eq!(
        edit.props["role"],
        json!({ "name": "editor", "label": "Editor", "position": 5, "is_admin": false, "locked": false, "two_step_required": false })
    );
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/editor",
        json!({ "label": "Writer", "position": -3, "is_admin": false }),
        "/admin/people/roles/editor/edit",
    )
    .await;
    assert_redirect(&response, 303, ROLES);
    let editor = ctx.roles.get("editor").await.expect("editor");
    assert_eq!((editor.label.as_str(), editor.position), ("Writer", -3));

    // Built-in roles: renamed, but never deleted and never changing their admin flag.
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/authenticated",
        json!({ "label": "Members", "position": 0, "is_admin": true }),
        "/admin/people/roles/authenticated/edit",
    )
    .await;
    let errors = errors_after(
        &mut client,
        &response,
        "/admin/people/roles/authenticated/edit",
    )
    .await;
    assert!(errors["is_admin"].is_string(), "{errors}");
    let response = delete(&mut client, "/admin/people/roles/anonymous").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_inertia_component(&response, "Error");
    assert!(ctx.roles.get("anonymous").await.is_ok());

    let response = delete(&mut client, "/admin/people/roles/editor").await;
    assert_redirect(&response, 303, ROLES);
    assert!(ctx.roles.get("editor").await.is_err());
    for path in [
        "/admin/people/roles/ghost/edit",
        "/admin/people/roles/Bad%20Name/edit",
    ] {
        assert_eq!(
            client.inertia_get(path).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let menu = page.props["menu"].to_string();
    assert!(menu.contains("/admin/people/roles"), "{menu}");
}

async fn page_of(client: &mut TestClient, path: &str) -> corlith_http::inertia::Page {
    page(client, path, "Admin/People/RoleForm").await
}

#[corlith_db::test]
async fn role_administrators_cannot_escalate_or_lock_themselves_out(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "keeper", &["role.administer"]).await;
    role(ctx, "door", &["admin.access"]).await;
    user(ctx, "keeper", &["keeper", "door"]).await;
    let mut client = login(&app, "keeper").await;
    let page = page(&mut client, ROLES, "Admin/People/Roles").await;
    assert_eq!(page.props["can_set_admin"], json!(false));

    // Only administrators create or change administrator roles.
    let referer = "/admin/people/roles/new";
    let response = send(
        &mut client,
        Method::POST,
        ROLES,
        json!({ "name": "boss", "label": "Boss", "is_admin": true }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors["is_admin"],
        json!(corlith_kernel::governance::ADMIN_FLAG)
    );
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/keeper",
        json!({ "label": "Keeper", "is_admin": true }),
        "/admin/people/roles/keeper/edit",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/people/roles/keeper/edit").await;
    assert!(errors["is_admin"].is_string());
    assert!(!ctx.roles.get("keeper").await.expect("keeper").is_admin);

    // Deleting the role that grants this page would lock the keeper out.
    let response = delete(&mut client, "/admin/people/roles/door").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert!(ctx.roles.get("door").await.is_ok());
    // A role carrying a restricted permission is beyond a non-administrator altogether.
    let response = delete(&mut client, "/admin/people/roles/keeper").await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert!(ctx.roles.get("keeper").await.is_ok());
}

#[corlith_db::test]
async fn administrators_cannot_demote_or_delete_their_own_last_admin_role(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: "owners".into(),
                label: "Owners".into(),
                is_admin: true,
                ..NewRole::default()
            },
        )
        .await
        .expect("owners");
    let owner = user(ctx, "owner", &["owners"]).await;
    let other = admin(ctx).await;
    let mut client = login(&app, "owner").await;

    // The owner's only administrator role: no self-demotion, no deletion.
    let edit = "/admin/people/roles/owners/edit";
    let response = send(
        &mut client,
        Method::PUT,
        "/admin/people/roles/owners",
        json!({ "label": "Owners", "is_admin": false }),
        edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, edit).await;
    assert_eq!(
        errors["is_admin"],
        json!(corlith_kernel::governance::SELF_DEMOTE)
    );
    let response = delete(&mut client, "/admin/people/roles/owners").await;
    assert_eq!(response.status, StatusCode::CONFLICT);

    // Another administrator may demote it while one administrator remains (root)...
    let mut root = login(&app, "root").await;
    let response = send(
        &mut root,
        Method::PUT,
        "/admin/people/roles/owners",
        json!({ "label": "Owners", "is_admin": false }),
        edit,
    )
    .await;
    assert_redirect(&response, 303, ROLES);
    assert_eq!(
        ctx.users.active_admin_ids().await.expect("admins"),
        [other.id]
    );
    // ... but the last one stays: make `owners` admin again, block root, then try.
    ctx.roles
        .update(
            &corlith_auth::testing::authorized(),
            "owners",
            corlith_auth::RoleUpdate {
                is_admin: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("admin again");
    corlith_kernel::governance::set_user_status(
        ctx,
        &Actor::testing_operator(),
        other.id,
        UserStatus::Blocked,
    )
    .await
    .expect("root blocked");
    let mut owner_client = login(&app, "owner").await;
    let response = delete(&mut owner_client, "/admin/people/roles/owners").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        ctx.users.active_admin_ids().await.expect("admins"),
        [owner.id]
    );
}

#[corlith_db::test]
async fn restricted_permissions_never_reach_anonymous_and_need_confirmation_for_everyone(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, MATRIX, "Admin/People/Permissions").await;
    assert_props(
        &page,
        &["roles", "permissions", "grants", "confirm_restricted_roles"],
    );
    assert_eq!(
        page.props["confirm_restricted_roles"],
        json!(["authenticated"])
    );
    let permissions = page.props["permissions"].as_array().expect("permissions");
    let config = permissions
        .iter()
        .find(|p| p["id"] == json!("config.administer"))
        .expect("declared");
    assert_eq!(
        config["unavailable"],
        json!({ "anonymous": corlith_kernel::governance::ANONYMOUS_RESTRICTED })
    );
    let view = permissions
        .iter()
        .find(|p| p["id"] == json!("content.view_published"))
        .expect("declared");
    assert_eq!(view["unavailable"], json!({}));

    // Bypassing the interface does not help: the server refuses.
    let response = send(
        &mut client,
        Method::PUT,
        MATRIX,
        json!({ "grants": { "anonymous": ["content.view_published", "config.administer"] } }),
        MATRIX,
    )
    .await;
    let errors = errors_after(&mut client, &response, MATRIX).await;
    assert!(
        errors["grants.anonymous"]
            .as_str()
            .is_some_and(|m| m.contains("not signed in")),
        "{errors}"
    );
    assert_eq!(
        ctx.roles.permissions_of("anonymous").await.expect("perms"),
        ["content.view_published", "term.view_published"]
    );

    // `authenticated` needs explicit confirmation for a newly granted restricted one.
    let grant =
        json!({ "grants": { "authenticated": ["content.view_published", "config.administer"] } });
    let response = send(&mut client, Method::PUT, MATRIX, grant.clone(), MATRIX).await;
    let errors = errors_after(&mut client, &response, MATRIX).await;
    assert!(
        errors["confirm_restricted"]
            .as_str()
            .is_some_and(|m| m.contains("Administer site configuration")),
        "{errors}"
    );
    let mut confirmed = grant.clone();
    confirmed["confirm_restricted"] = json!(true);
    let response = send(&mut client, Method::PUT, MATRIX, confirmed, MATRIX).await;
    assert_redirect(&response, 303, MATRIX);
    // Already granted: saving it again needs no new confirmation.
    let response = send(&mut client, Method::PUT, MATRIX, grant, MATRIX).await;
    assert_redirect(&response, 303, MATRIX);

    // A restricted grant to anonymous from before the rule is revoked at startup.
    // (On the raw pool: modules' `ctx.db` cannot write the grant tables.)
    db.execute(
        &corlith_db::sea_query::Query::insert()
            .into_table("role_permissions")
            .columns(["role", "permission"])
            .values_panic(["anonymous".into(), "plugin.administer".into()])
            .to_owned(),
    )
    .await
    .expect("legacy grant");
    let revoked =
        corlith_kernel::governance::revoke_forbidden_grants(ctx, &Actor::testing_system())
            .await
            .expect("revoked");
    assert_eq!(revoked, ["plugin.administer"]);
    // The single-grant path follows the same rules.
    let refused = corlith_kernel::governance::grant(
        ctx,
        &Actor::testing_operator(),
        "anonymous",
        "config.administer",
        true,
    )
    .await
    .expect_err("refused");
    assert!(
        matches!(refused, corlith_core::Error::Validation(_)),
        "{refused}"
    );
    assert!(
        corlith_kernel::governance::grant(
            ctx,
            &Actor::testing_operator(),
            "authenticated",
            "plugin.administer",
            false
        )
        .await
        .is_err()
    );
    assert!(
        corlith_kernel::governance::grant(
            ctx,
            &Actor::testing_operator(),
            "anonymous",
            "ghost.permission",
            false
        )
        .await
        .is_err()
    );
    corlith_kernel::governance::grant(
        ctx,
        &Actor::testing_operator(),
        "authenticated",
        "plugin.administer",
        true,
    )
    .await
    .expect("confirmed grant");
}

/// Two administrators each blocking the other at the same moment: one wins, the other is
/// refused, and an active administrator always remains.
#[corlith_db::test]
async fn concurrent_demotions_never_leave_zero_administrators(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for round in 0..4 {
        let a = user(ctx, &format!("alpha{round}"), &["administrator"]).await;
        let b = user(ctx, &format!("bravo{round}"), &["administrator"]).await;
        // Only these two are active administrators in this round.
        for id in ctx.users.active_admin_ids().await.expect("admins") {
            if id != a.id && id != b.id {
                corlith_kernel::governance::set_user_status(
                    ctx,
                    &Actor::testing_operator(),
                    id,
                    UserStatus::Blocked,
                )
                .await
                .expect("blocked");
            }
        }
        let mut alpha = login(&app, &a.username).await;
        let mut bravo = login(&app, &b.username).await;
        let block = |name: &str| json!({ "username": name, "email": format!("{name}@example.com"), "status": "blocked", "roles": ["administrator"] });
        let (path_b, path_a) = (
            format!("/admin/people/{}", b.id),
            format!("/admin/people/{}", a.id),
        );
        let (first, second) = tokio::join!(
            send(
                &mut alpha,
                Method::PUT,
                &path_b,
                block(&b.username),
                "/admin/people"
            ),
            send(
                &mut bravo,
                Method::PUT,
                &path_a,
                block(&a.username),
                "/admin/people"
            ),
        );
        let admins = ctx.users.active_admin_ids().await.expect("admins");
        assert_eq!(admins.len(), 1, "round {round}: {admins:?}");
        let statuses = [first.status.as_u16(), second.status.as_u16()];
        assert!(
            statuses.contains(&303),
            "round {round}: one request succeeds: {statuses:?}"
        );
    }
}

/// Concurrent role demotions and deletions by a third party, the same invariant.
#[corlith_db::test]
async fn concurrent_role_changes_keep_an_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for name in ["left", "right"] {
        ctx.roles
            .create(
                &corlith_auth::testing::authorized(),
                NewRole {
                    name: name.into(),
                    label: name.into(),
                    is_admin: true,
                    ..NewRole::default()
                },
            )
            .await
            .expect("role");
    }
    user(ctx, "lefty", &["left"]).await;
    user(ctx, "righty", &["right"]).await;
    let mut lefty = login(&app, "lefty").await;
    let mut righty = login(&app, "righty").await;
    let demote = json!({ "label": "Demoted", "position": 0, "is_admin": false });
    let (first, second) = tokio::join!(
        send(
            &mut lefty,
            Method::PUT,
            "/admin/people/roles/right",
            demote.clone(),
            ROLES
        ),
        send(
            &mut righty,
            Method::PUT,
            "/admin/people/roles/left",
            demote.clone(),
            ROLES
        ),
    );
    let admins = ctx.users.active_admin_ids().await.expect("admins");
    assert_eq!(admins.len(), 1, "{:?}", [first.status, second.status]);

    // A (non-admin) role manager may not delete administrator roles at all, also not
    // concurrently in two sessions: both are refused and both administrators remain.
    for name in ["left", "right"] {
        ctx.roles
            .update(
                &corlith_auth::testing::authorized(),
                name,
                corlith_auth::RoleUpdate {
                    is_admin: Some(true),
                    ..Default::default()
                },
            )
            .await
            .expect("admin again");
    }
    role(ctx, "manager", &["admin.access", "role.administer"]).await;
    user(ctx, "manager", &["manager"]).await;
    let mut one = login(&app, "manager").await;
    let mut two = login(&app, "manager").await;
    let (first, second) = tokio::join!(
        delete(&mut one, "/admin/people/roles/left"),
        delete(&mut two, "/admin/people/roles/right"),
    );
    assert_eq!(
        [first.status, second.status],
        [StatusCode::FORBIDDEN, StatusCode::FORBIDDEN]
    );
    assert_eq!(app_admins(&app).await, 2);
}

async fn app_admins(app: &App) -> usize {
    app.context()
        .users
        .active_admin_ids()
        .await
        .expect("admins")
        .len()
}
