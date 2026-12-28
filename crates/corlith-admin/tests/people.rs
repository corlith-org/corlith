//! `Admin/People/*`: users, roles, the permission matrix and self-lockout guards.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use serde_json::{Value, json};

async fn delete(client: &mut TestClient, path: &str) -> TestResponse {
    let request = corlith_http::testing::inertia(Method::DELETE, path, client.version())
        .body(axum::body::Body::empty())
        .expect("request");
    client.send(request).await
}

#[corlith_db::test]
async fn index_search_and_forms(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &[]).await;
    user(ctx, "alice", &["editor"]).await;
    let mut client = login(&app, "root").await;

    let page = page(&mut client, "/admin/people", "Admin/People/Index").await;
    assert_props(&page, &["users", "filters", "registration_open"]);
    assert_keys(&page.props["users"], &PAGINATED_KEYS);
    assert_eq!(page.props["users"]["total"], json!(2));
    let alice = &page.props["users"]["items"][0];
    assert_keys(
        alice,
        &[
            "id",
            "username",
            "email",
            "status",
            "roles",
            "last_login_at",
            "card",
        ],
    );
    assert_eq!(alice["roles"], json!(["editor"]));
    assert_eq!(alice["status"], json!("active"));
    assert_eq!(alice["last_login_at"], Value::Null);
    assert!(
        page.props["users"]["items"][1]["last_login_at"].is_string(),
        "root logged in"
    );

    let found = page_at(&mut client, "/admin/people?q=ali&offset=0").await;
    assert_eq!(found.props["filters"], json!({ "q": "ali" }));
    assert_eq!(found.props["users"]["total"], json!(1));

    let new = page_form(&mut client, "/admin/people/new").await;
    assert_props(
        &new,
        &[
            "user",
            "roles",
            "can_reset_two_step",
            "second_step",
            "enrolment_code",
        ],
    );
    assert_eq!(new.props["user"], Value::Null);
    assert_eq!(
        new.props["roles"],
        json!([{ "name": "editor", "label": "editor" }, { "name": "administrator", "label": "Administrator" }]),
        "role order: position, then name"
    );
    let id = alice["id"].as_str().expect("id");
    let edit = page_form(&mut client, &format!("/admin/people/{id}/edit")).await;
    assert_keys(
        &edit.props["user"],
        &[
            "id",
            "username",
            "email",
            "status",
            "roles",
            "lent_roles",
            "two_step_enrolled",
            "two_step_required",
        ],
    );
    assert_eq!(
        client
            .inertia_get(&format!("/admin/people/{}/edit", uuid::Uuid::now_v7()))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

async fn page_at(client: &mut TestClient, path: &str) -> corlith_http::inertia::Page {
    page(client, path, "Admin/People/Index").await
}

async fn page_form(client: &mut TestClient, path: &str) -> corlith_http::inertia::Page {
    page(client, path, "Admin/People/Form").await
}

#[corlith_db::test]
async fn create_update_delete(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &[]).await;
    let mut client = login(&app, "root").await;
    let referer = "/admin/people/new";

    let response = send(
        &mut client,
        Method::POST,
        "/admin/people",
        json!({ "username": "x", "email": "nope", "status": "active", "roles": ["ghost", "authenticated"], "password": "short" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(keys(&errors).into_iter().collect::<Vec<_>>(), ["roles"]);
    let response = send(
        &mut client,
        Method::POST,
        "/admin/people",
        json!({ "username": "x", "email": "nope", "status": "active", "roles": [], "password": "short" }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["email", "password", "username"]
    );

    let response = send(
        &mut client,
        Method::POST,
        "/admin/people",
        json!({ "username": "carol", "email": "carol@example.com", "status": "active", "roles": ["editor"], "password": PASSWORD }),
        referer,
    )
    .await;
    assert_redirect(&response, 302, "/admin/people");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Created carol."]
    );
    let carol = ctx
        .users
        .find_by_username("carol")
        .await
        .expect("query")
        .expect("carol");
    assert_eq!(
        ctx.users.roles_of(carol.id).await.expect("roles"),
        ["editor"]
    );

    let path = format!("/admin/people/{}", carol.id);
    let edit = format!("{path}/edit");
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "username": "carol2", "email": "carol2@example.com", "status": "blocked", "roles": [], "password": "weak" }),
        &edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &edit).await;
    assert!(errors["password"].is_string(), "{errors}");
    assert_eq!(
        ctx.users.get(carol.id).await.expect("carol").username,
        "carol",
        "nothing written"
    );

    let new_password = "another long passphrase here";
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        json!({ "username": "carol2", "email": "carol2@example.com", "status": "blocked", "roles": [], "password": new_password }),
        &edit,
    )
    .await;
    assert_redirect(&response, 303, "/admin/people");
    let updated = ctx.users.get(carol.id).await.expect("carol");
    assert_eq!(
        (updated.username.as_str(), updated.status.as_str()),
        ("carol2", "blocked")
    );
    assert!(
        ctx.users
            .roles_of(carol.id)
            .await
            .expect("roles")
            .is_empty()
    );

    let response = delete(&mut client, &path).await;
    assert_redirect(&response, 303, "/admin/people");
    assert!(ctx.users.get(carol.id).await.is_err());
}

#[corlith_db::test]
async fn self_lockout_and_last_admin_guards(db: Db) {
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
    let mut client = login(&app, "root").await;
    let path = format!("/admin/people/{}", root.id);
    let edit = format!("{path}/edit");

    let body = |status: &str, roles: Value| json!({ "username": "root", "email": "root@example.com", "status": status, "roles": roles });
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        body("blocked", json!(["administrator"])),
        &edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &edit).await;
    assert_eq!(
        errors,
        json!({ "status": "You cannot block your own account." })
    );
    let response = send(
        &mut client,
        Method::PUT,
        &path,
        body("active", json!([])),
        &edit,
    )
    .await;
    let errors = errors_after(&mut client, &response, &edit).await;
    assert_eq!(
        errors,
        json!({ "roles": "You cannot remove your own administrator access." })
    );

    let response = delete(&mut client, &path).await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_inertia_component(&response, "Error");

    // A non-admin user manager cannot touch an administrator's account at all.
    let mut managing = login(&app, "manager").await;
    let response = send(
        &mut managing,
        Method::PUT,
        &path,
        body("active", json!([])),
        &edit,
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let response = delete(&mut managing, &path).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    // ... but may delete someone else.
    let response = delete(&mut client, &format!("/admin/people/{}", manager.id)).await;
    assert_redirect(&response, 303, "/admin/people");
    assert_eq!(
        ctx.users.roles_of(root.id).await.expect("roles"),
        ["administrator"]
    );
}

#[corlith_db::test]
async fn permission_matrix(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    role(ctx, "editor", &["content.article.create"]).await;
    let mut client = login(&app, "root").await;

    let page = page(
        &mut client,
        "/admin/people/permissions",
        "Admin/People/Permissions",
    )
    .await;
    assert_props(
        &page,
        &["roles", "permissions", "grants", "confirm_restricted_roles"],
    );
    assert_keys(&page.props["roles"][0], &["name", "label", "is_admin"]);
    let permissions = page.props["permissions"].as_array().expect("permissions");
    assert_keys(
        &permissions[0],
        &[
            "id",
            "title",
            "declared_title",
            "description",
            "restricted",
            "provider",
            "unavailable",
        ],
    );
    let config = permissions
        .iter()
        .find(|p| p["id"] == json!("config.administer"))
        .expect("declared");
    assert_eq!(config["title"], json!("Administer site configuration"));
    assert_eq!(config["restricted"], json!(true));
    assert_eq!(config["provider"], json!("admin"));
    assert_eq!(
        page.props["grants"]["editor"],
        json!(["content.article.create"])
    );
    assert_eq!(page.props["grants"]["administrator"], json!([]));
    assert_eq!(
        page.props["grants"]["anonymous"],
        json!(["content.view_published", "term.view_published"])
    );

    let referer = "/admin/people/permissions";
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "grants": { "editor": ["content.page.create", "bogus.permission"], "ghost": [] } }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        keys(&errors).into_iter().collect::<Vec<_>>(),
        ["grants.editor", "grants.ghost"]
    );

    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "grants": { "editor": ["content.page.create"], "administrator": ["ignored.too"] } }),
        referer,
    )
    .await;
    assert_redirect(&response, 303, referer);
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Permissions saved."]
    );
    assert_eq!(
        ctx.roles.permissions_of("editor").await.expect("perms"),
        ["content.page.create"]
    );
}

#[corlith_db::test]
async fn role_administrators_cannot_lock_themselves_out(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "keeper", &["admin.access", "role.administer"]).await;
    user(ctx, "keeper", &["keeper"]).await;
    let mut client = login(&app, "keeper").await;
    let referer = "/admin/people/permissions";
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "grants": { "keeper": ["role.administer"] } }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert_eq!(
        errors,
        json!({ "grants": "You cannot remove your own access to this page." })
    );
    // A non-administrator cannot hand a restricted permission to everyone ...
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "grants": { "keeper": ["admin.access", "role.administer"], "authenticated": ["content.view_published", "role.administer"] }, "confirm_restricted": true }),
        referer,
    )
    .await;
    let errors = errors_after(&mut client, &response, referer).await;
    assert!(
        errors["grants.authenticated"]
            .as_str()
            .is_some_and(|e| e.ends_with(corlith_kernel::governance::RESTRICTED_BY_ADMINS)),
        "{errors}"
    );
    // ... but access held through another role keeps the keeper in. (Changing the
    // keeper's roles ends their sessions, so they sign in again.)
    role(ctx, "backup", &["admin.access"]).await;
    let keeper = ctx
        .users
        .find_by_username("keeper")
        .await
        .expect("query")
        .expect("keeper");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            keeper.id,
            ["keeper", "backup"],
        )
        .await
        .expect("roles");
    let mut client = login(&app, "keeper").await;
    let response = send(
        &mut client,
        Method::PUT,
        referer,
        json!({ "grants": { "keeper": ["role.administer"] } }),
        referer,
    )
    .await;
    assert_redirect(&response, 303, referer);
}
