//! Escalation attempts by non-administrators (finding H2) and the role-administration
//! lockout guard on every path (users, roles, grants, blocking, deletion).

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::UserStatus;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::{
    self, ADMIN_ROLES_ONLY_BY_ADMINS, LAST_ROLE_ADMINISTRATOR, NOT_HELD, RESTRICTED_BY_ADMINS,
    ROLE_BEYOND_ACTOR, SELF_LOCKOUT, UserChange,
};
use serde_json::{Value, json};

async fn delete(client: &mut TestClient, path: &str) -> TestResponse {
    let request = corlith_http::testing::inertia(Method::DELETE, path, client.version())
        .body(axum::body::Body::empty())
        .expect("request");
    client.send(request).await
}

fn account(username: &str, roles: Value) -> Value {
    json!({
        "username": username,
        "email": format!("{username}@example.com"),
        "status": "active",
        "roles": roles,
    })
}

const PERMISSIONS: &str = "/admin/people/permissions";

#[corlith_db::test]
async fn user_managers_cannot_escalate(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    let manager = user(ctx, "manager", &["manager"]).await;
    let mut client = login(&app, "manager").await;

    // Give themselves the administrator role.
    let own = format!("/admin/people/{}", manager.id);
    let own_edit = format!("{own}/edit");
    let response = send(
        &mut client,
        Method::PUT,
        &own,
        account("manager", json!(["manager", "administrator"])),
        &own_edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &own_edit).await;
    assert_eq!(errors["roles"], json!(ADMIN_ROLES_ONLY_BY_ADMINS));
    assert_eq!(
        ctx.users.roles_of(manager.id).await.expect("roles"),
        ["manager"]
    );

    // Give themselves a role carrying a restricted permission they do not hold
    // (`plugin.administer`): refused, as is any role beyond their own permissions.
    role(ctx, "plugin_admins", &["admin.access", "plugin.administer"]).await;
    let response = send(
        &mut client,
        Method::PUT,
        &own,
        account("manager", json!(["manager", "plugin_admins"])),
        &own_edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &own_edit).await;
    assert!(
        errors["roles"]
            .as_str()
            .is_some_and(|m| m.contains(ROLE_BEYOND_ACTOR)),
        "{errors}"
    );
    assert_eq!(
        ctx.users.roles_of(manager.id).await.expect("roles"),
        ["manager"]
    );

    // Create an administrator account.
    let response = send(
        &mut client,
        Method::POST,
        "/admin/people",
        json!({
            "username": "sleeper", "email": "sleeper@example.com", "status": "active",
            "roles": ["administrator"], "password": PASSWORD,
        }),
        "/admin/people/new",
    )
    .await;
    let errors = errors_after(&mut client, &response, "/admin/people/new").await;
    assert_eq!(errors["roles"], json!(ADMIN_ROLES_ONLY_BY_ADMINS));
    assert!(
        ctx.users
            .find_by_username("sleeper")
            .await
            .expect("query")
            .is_none()
    );

    // Take over the administrator's account: password, e-mail, status, deletion.
    let path = format!("/admin/people/{}", root.id);
    let mut takeover = account("root", json!(["administrator"]));
    takeover["password"] = json!("a brand new password for root");
    takeover["email"] = json!("attacker@example.com");
    for body in [takeover, {
        let mut blocked = account("root", json!(["administrator"]));
        blocked["status"] = json!("blocked");
        blocked
    }] {
        let response = send(
            &mut client,
            Method::PUT,
            &path,
            body,
            &format!("{path}/edit"),
        )
        .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN);
    }
    let response = delete(&mut client, &path).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let unchanged = ctx.users.get(root.id).await.expect("root");
    assert_eq!(unchanged.email, "root@example.com");
    assert_eq!(unchanged.status, UserStatus::Active);
    let root_login = login(&app, "root").await;
    drop(root_login);

    // Editing themselves must not remove the access to the page they are using. (The role
    // giving it carries `user.administer`, which is restricted, so removing it is refused
    // first for that reason.)
    let response = send(
        &mut client,
        Method::PUT,
        &own,
        account("manager", json!([])),
        &own_edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &own_edit).await;
    assert!(
        errors["roles"]
            .as_str()
            .is_some_and(|m| m.contains(ROLE_BEYOND_ACTOR) || m == SELF_LOCKOUT),
        "{errors}"
    );
    assert_eq!(
        ctx.users.roles_of(manager.id).await.expect("roles"),
        ["manager"]
    );

    // An administrator may do all of it.
    let mut root_client = login(&app, "root").await;
    let response = send(
        &mut root_client,
        Method::PUT,
        &own,
        account("manager", json!(["manager", "administrator"])),
        &own_edit,
    )
    .await;
    assert_redirect(&response, 303, "/admin/people");
}

#[corlith_db::test]
async fn role_managers_grant_only_what_they_hold(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(
        ctx,
        "keeper",
        &["admin.access", "role.administer", "content.article.create"],
    )
    .await;
    role(ctx, "editor", &[]).await;
    user(ctx, "keeper", &["keeper"]).await;
    let mut client = login(&app, "keeper").await;
    let attempt = |grants: Value| json!({ "grants": grants, "confirm_restricted": true });

    // Grant themselves a restricted permission (user administration).
    let response = send(
        &mut client,
        Method::PUT,
        PERMISSIONS,
        attempt(json!({ "keeper": ["admin.access", "role.administer", "content.article.create", "user.administer"] })),
        PERMISSIONS,
    )
    .await;
    let errors = errors_after(&mut client, &response, PERMISSIONS).await;
    assert!(
        errors["grants.keeper"]
            .as_str()
            .is_some_and(|e| e.ends_with(RESTRICTED_BY_ADMINS)),
        "{errors}"
    );
    // Grant another role an ordinary permission they do not hold.
    let response = send(
        &mut client,
        Method::PUT,
        PERMISSIONS,
        attempt(json!({ "editor": ["content.view_unpublished"] })),
        PERMISSIONS,
    )
    .await;
    let errors = errors_after(&mut client, &response, PERMISSIONS).await;
    assert!(
        errors["grants.editor"]
            .as_str()
            .is_some_and(|e| e.ends_with(NOT_HELD)),
        "{errors}"
    );
    assert!(
        ctx.roles
            .permissions_of("editor")
            .await
            .expect("grants")
            .is_empty()
    );
    assert!(
        !ctx.roles
            .permissions_of("keeper")
            .await
            .expect("grants")
            .contains(&"user.administer".to_owned())
    );
    // What they hold they may pass on, and grants that were already there may stay.
    let response = send(
        &mut client,
        Method::PUT,
        PERMISSIONS,
        attempt(json!({ "editor": ["content.article.create"] })),
        PERMISSIONS,
    )
    .await;
    assert_redirect(&response, 303, PERMISSIONS);
    assert_eq!(
        ctx.roles.permissions_of("editor").await.expect("grants"),
        ["content.article.create"]
    );
    // An administrator role cannot be deleted by them.
    role(ctx, "spare", &[]).await;
    ctx.roles
        .update(
            &corlith_auth::testing::authorized(),
            "spare",
            corlith_auth::RoleUpdate {
                is_admin: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("admin role");
    let response = delete(&mut client, "/admin/people/roles/spare").await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert!(ctx.roles.get("spare").await.is_ok());
}

/// A site run without administrator accounts, by a role administrator: no path may leave
/// it without anyone who can administer roles.
#[corlith_db::test]
async fn the_last_role_administrator_is_kept_on_every_path(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "governor", &["admin.access", "role.administer"]).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    let governor = user(ctx, "governor", &["governor"]).await;
    user(ctx, "manager", &["manager"]).await;
    let mut client = login(&app, "manager").await;
    let path = format!("/admin/people/{}", governor.id);
    let edit = format!("{path}/edit");

    // The governor's role carries `role.administer`, which the manager does not hold (and
    // which is restricted), so the manager may not change that account at all (finding
    // T1): removing the role, blocking and deleting are refused before any invariant…
    let mut blocked = account("governor", json!(["governor"]));
    blocked["status"] = json!("blocked");
    for body in [account("governor", json!([])), blocked] {
        let response = send(&mut client, Method::PUT, &path, body, &edit).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN);
    }
    let response = delete(&mut client, &path).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        ctx.users.roles_of(governor.id).await.expect("roles"),
        ["governor"]
    );
    // …and where nothing limits the actor (the command line), the invariant refuses it.
    let refused = governance::update_user(
        ctx,
        &Actor::testing_operator(),
        governor.id,
        UserChange {
            username: "governor".into(),
            email: "governor@example.com".into(),
            status: UserStatus::Active,
            roles: vec![],
            password: None,
        },
        &[],
    )
    .await
    .expect_err("the last role administrator");
    assert!(
        matches!(&refused, corlith_core::Error::Validation(errors)
            if errors.get("roles").iter().any(|m| m.as_str() == LAST_ROLE_ADMINISTRATOR)),
        "{refused:?}"
    );
    // Blocking as the command line does.
    assert!(matches!(
        governance::set_user_status(ctx, &Actor::testing_operator(), governor.id, UserStatus::Blocked).await,
        Err(corlith_core::Error::Conflict(message)) if message == LAST_ROLE_ADMINISTRATOR
    ));
    // Grant changes (no actor: the command line) and role deletion.
    let grants = std::collections::BTreeMap::from([(
        "governor".to_owned(),
        vec!["admin.access".to_owned()],
    )]);
    assert!(matches!(
        governance::save_grants(ctx, &Actor::testing_operator(), grants, false, &[]).await,
        Err(corlith_core::Error::Validation(_))
    ));
    assert!(matches!(
        governance::delete_role(ctx, &Actor::testing_operator(), "governor", &[]).await,
        Err(corlith_core::Error::Conflict(message)) if message == LAST_ROLE_ADMINISTRATOR
    ));
    // Deleting the user as the command line would.
    assert!(matches!(
        governance::delete_user(ctx, &Actor::testing_operator(), governor.id).await,
        Err(corlith_core::Error::Conflict(message)) if message == LAST_ROLE_ADMINISTRATOR
    ));
    assert_eq!(
        ctx.users.roles_of(governor.id).await.expect("roles"),
        ["governor"]
    );
    assert_eq!(
        ctx.users.get(governor.id).await.expect("governor").status,
        UserStatus::Active
    );

    // With a second role administrator each change is allowed.
    let second = user(ctx, "deputy", &["governor"]).await;
    governance::update_user(
        ctx,
        &Actor::testing_operator(),
        governor.id,
        UserChange {
            username: "governor".into(),
            email: "governor@example.com".into(),
            status: UserStatus::Blocked,
            roles: vec!["governor".into()],
            password: None,
        },
        &[],
    )
    .await
    .expect("one of two blocked");
    assert!(
        governance::delete_user(ctx, &Actor::testing_operator(), second.id)
            .await
            .is_err()
    );
}

/// Third review T1 over HTTP: a `user.administer` holder cannot take over an account
/// holding the restricted `plugin.administer` — not by its password (roles unchanged),
/// its address (then a reset), its status or by deleting it — and nothing is written.
#[corlith_db::test]
async fn t1_user_managers_cannot_take_over_privileged_accounts(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    role(ctx, "ops", &["admin.access", "plugin.administer"]).await;
    role(ctx, "viewer", &["user.view"]).await;
    user(ctx, "manager", &["manager"]).await;
    let ops = user(ctx, "ops", &["ops"]).await;
    let plain = user(ctx, "plain", &["viewer"]).await;
    let mut client = login(&app, "manager").await;
    let path = format!("/admin/people/{}", ops.id);
    let edit = format!("{path}/edit");

    let mut password = account("ops", json!(["ops"]));
    password["password"] = json!("an attacker's chosen passphrase");
    let mut address = account("ops", json!(["ops"]));
    address["email"] = json!("mallory@example.com");
    let mut blocked = account("ops", json!(["ops"]));
    blocked["status"] = json!("blocked");
    for body in [password, address, blocked] {
        let response = send(&mut client, Method::PUT, &path, body, &edit).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN);
    }
    let response = delete(&mut client, &path).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let unchanged = ctx.users.get(ops.id).await.expect("ops");
    assert_eq!(unchanged.email, "ops@example.com");
    assert_eq!(unchanged.status, UserStatus::Active);
    assert!(
        ctx.users
            .verify_password(ops.id, PASSWORD)
            .await
            .expect("verify")
    );
    // The victim's session survives (no epoch bump happened).
    login(&app, "ops").await;

    // An account within the manager's reach is still editable.
    let plain_path = format!("/admin/people/{}", plain.id);
    let mut reset = account("plain", json!(["viewer"]));
    reset["password"] = json!("a fresh and long passphrase");
    let response = send(
        &mut client,
        Method::PUT,
        &plain_path,
        reset,
        &format!("{plain_path}/edit"),
    )
    .await;
    assert_redirect(&response, 303, "/admin/people");
}

/// The audit log page: every authority change is listed with who, where from and what,
/// filterable; only holders of the restricted `audit.view` see it.
#[corlith_db::test]
async fn the_audit_log_lists_authority_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(
        ctx,
        "manager",
        &["admin.access", "user.administer", "user.view"],
    )
    .await;
    user(ctx, "manager", &["manager"]).await;
    let mut root = login(&app, "root").await;
    let response = send(
        &mut root,
        Method::POST,
        "/admin/people",
        json!({
            "username": "carol", "email": "carol@example.com", "status": "active",
            "roles": [], "password": PASSWORD,
        }),
        "/admin/people/new",
    )
    .await;
    assert_redirect(&response, 302, "/admin/people");

    let listed = page(
        &mut root,
        "/admin/audit?action=user.&source=admin&q=carol",
        "Admin/Audit/Index",
    )
    .await;
    assert_eq!(
        listed.props["filters"],
        json!({ "action": "user.", "source": "admin", "q": "carol" })
    );
    let entries = listed.props["entries"]["items"]
        .as_array()
        .expect("entries");
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["action"], json!("user.create"));
    assert_eq!(entries[0]["actor_name"], json!("root"));
    assert_eq!(entries[0]["source"], json!("admin"));
    assert_eq!(
        listed.props["actions"],
        json!([
            "user.",
            "role.",
            "config.",
            "plugin.",
            "subtype.",
            "job.",
            "cache.",
            "mail.",
            "text.",
            "paths.",
            "redirect.",
            "menu.",
            "media.",
            "display.",
            "listing.",
            "agent.",
            "approval.",
            "site_assistant.",
            "audit."
        ])
    );
    // Unknown filters are ignored rather than trusted.
    let all = page(
        &mut root,
        "/admin/audit?action=bogus&source=nowhere",
        "Admin/Audit/Index",
    )
    .await;
    assert!(all.props["entries"]["total"].as_u64().expect("total") >= 1);

    let mut manager = login(&app, "manager").await;
    let response = manager.inertia_get("/admin/audit").await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
}

/// Twenty-fifth review R8, twenty-sixth review S1: the paths an address or redirect record lists
/// (evicted, pruned, changed; a manual redirect's source in its target) may name hidden titles;
/// a reader of the audit log who administers neither addresses nor redirects sees those records
/// without their summary or target (`term_paths.rs` covers the search and menu records too).
#[corlith_db::test]
async fn attack_an_auditor_without_path_rights_reads_no_listed_paths(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "auditor", &["admin.access", "audit.view"]).await;
    user(ctx, "auditor", &["auditor"]).await;
    corlith_kernel::paths::prune_redirects(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        30,
    )
    .await
    .expect("pruned");
    // Twenty-sixth review S1: a manual redirect's record names its source in the target.
    corlith_kernel::paths::save_redirect(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        "/embargoed-source",
        "/",
        301,
    )
    .await
    .expect("redirect");
    let create_target = |listed: &corlith_http::inertia::Page| {
        listed.props["entries"]["items"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|entry| entry["action"] == json!("redirect.create"))
            .expect("the redirect is listed")["target"]
            .clone()
    };
    let prune_summary = |listed: &corlith_http::inertia::Page| {
        listed.props["entries"]["items"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|entry| entry["action"] == json!("redirect.prune"))
            .expect("the prune is listed")["summary"]
            .clone()
    };
    let mut root = login(&app, "root").await;
    let listed = page(
        &mut root,
        "/admin/audit?action=redirect.",
        "Admin/Audit/Index",
    )
    .await;
    assert!(
        prune_summary(&listed)["pruned"].is_array(),
        "an administrator reads it"
    );
    assert_eq!(create_target(&listed), json!("/embargoed-source"));
    let mut auditor = login(&app, "auditor").await;
    let listed = page(
        &mut auditor,
        "/admin/audit?action=redirect.",
        "Admin/Audit/Index",
    )
    .await;
    assert_eq!(
        prune_summary(&listed),
        Value::Null,
        "R8: an auditor without path rights read the paths a prune freed"
    );
    assert_eq!(
        create_target(&listed),
        json!(""),
        "S1: an auditor without path rights read a redirect's source in its target"
    );
}
