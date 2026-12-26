//! The access matrix of every admin page: anonymous → login, authenticated without the
//! permission → 403, a role with exactly the needed permissions → 200, admin → 200.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse, assert_inertia_component};
use serde_json::json;

#[corlith_db::test]
async fn every_admin_page_is_gated(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let target = user(ctx, "target", &[]).await;
    let entity = article(ctx, "Gated", false, None).await;
    // The staffer may see the (unpublished) item: refused an operation on an item one may not
    // see is answered as not found, like a missing id (twenty-third review P2), so the 403 of a
    // missing grant is asked of someone who sees it.
    role(ctx, "staff", &["admin.access", "content.view_unpublished"]).await;
    user(ctx, "staffer", &["staff"]).await;
    user(ctx, "nobody", &[]).await;

    let id = entity.id;
    let user_id = target.id;
    let cases: Vec<(String, &str, Vec<&str>)> = vec![
        ("/admin".into(), "Admin/Dashboard", vec![]),
        (
            "/admin/content/content".into(),
            "Admin/Content/Index",
            vec![],
        ),
        (
            "/admin/content/content/new/article".into(),
            "Admin/Content/Form",
            vec!["content.article.create"],
        ),
        (
            format!("/admin/content/content/{id}/edit"),
            "Admin/Content/Form",
            vec!["content.article.edit_any"],
        ),
        (
            format!("/admin/content/content/{id}/revisions"),
            "Admin/Content/Revisions",
            vec!["content.article.edit_any"],
        ),
        (
            "/admin/structure".into(),
            "Admin/Structure/Index",
            vec!["structure.administer"],
        ),
        (
            "/admin/structure/content/new".into(),
            "Admin/Structure/Form",
            vec!["structure.administer"],
        ),
        (
            "/admin/structure/content/article/edit".into(),
            "Admin/Structure/Form",
            vec!["structure.administer"],
        ),
        (
            "/admin/people".into(),
            "Admin/People/Index",
            vec!["user.view"],
        ),
        (
            "/admin/people/new".into(),
            "Admin/People/Form",
            vec!["user.administer"],
        ),
        (
            format!("/admin/people/{user_id}/edit"),
            "Admin/People/Form",
            vec!["user.administer"],
        ),
        (
            "/admin/people/permissions".into(),
            "Admin/People/Permissions",
            vec!["role.administer"],
        ),
        (
            "/admin/config".into(),
            "Admin/Config/Index",
            vec!["config.administer"],
        ),
        (
            "/admin/previews".into(),
            "Admin/Previews",
            vec!["previews.view"],
        ),
        (
            "/admin/site-assistant".into(),
            "Admin/SiteAssistant",
            vec!["site_assistant.use"],
        ),
        (
            "/admin/assistant".into(),
            "Admin/Assistant",
            vec!["assistant.use"],
        ),
        (
            "/admin/plugins".into(),
            "Admin/Plugins/Index",
            vec!["plugin.administer"],
        ),
        (
            "/admin/browse-plugins".into(),
            "Admin/Plugins/Browse",
            vec!["plugin.administer"],
        ),
        (
            "/admin/jobs".into(),
            "Admin/Jobs/Index",
            vec!["jobs.administer"],
        ),
        (
            "/admin/caches".into(),
            "Admin/Caches/Index",
            vec!["cache.administer"],
        ),
        (
            "/admin/text-formats".into(),
            "Admin/TextFormats/Index",
            vec!["text.administer"],
        ),
        (
            "/admin/text-formats/basic".into(),
            "Admin/TextFormats/Form",
            vec!["text.administer"],
        ),
    ];

    let mut anonymous = visitor(&app).await;
    let mut nobody = login(&app, "nobody").await;
    let mut staffer = login(&app, "staffer").await;
    let mut root = login(&app, "root").await;
    for (index, (path, component, needed)) in cases.iter().enumerate() {
        assert_redirect(&anonymous.inertia_get(path).await, 302, "/login");
        let denied = nobody.inertia_get(path).await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(
            assert_inertia_component(&denied, "Error").props["status"],
            json!(403)
        );
        if !needed.is_empty() {
            assert_eq!(
                staffer.inertia_get(path).await.status,
                StatusCode::FORBIDDEN,
                "{path} without {needed:?}"
            );
        }

        let role_name = format!("r{index}");
        let mut permissions = vec!["admin.access"];
        permissions.extend(needed.iter().copied());
        role(ctx, &role_name, &permissions).await;
        let username = format!("user{index}");
        user(ctx, &username, &[&role_name]).await;
        let mut permitted = login(&app, &username).await;
        page(&mut permitted, path, component).await;
        page(&mut root, path, component).await;
    }

    // Mutations are gated the same way.
    let mutations: [(Method, String); 14] = [
        (Method::PUT, "/admin/config".into()),
        (Method::PUT, "/admin/people/permissions".into()),
        (Method::POST, "/admin/people".into()),
        (Method::POST, "/admin/structure/content".into()),
        (Method::POST, "/admin/assistant".into()),
        (Method::POST, "/admin/plugins/hello/enable".into()),
        (Method::POST, "/admin/browse-plugins/look-again".into()),
        (Method::POST, "/admin/browse-plugins/once-a-day".into()),
        (Method::POST, "/admin/browse-plugins/hello/install".into()),
        (Method::POST, "/admin/jobs/purge".into()),
        (Method::POST, "/admin/jobs/queues/packages/pause".into()),
        (Method::POST, "/admin/jobs/queues/packages/resume".into()),
        (
            Method::POST,
            "/admin/jobs/0190a000-0000-7000-8000-0000000000a1/retry".into(),
        ),
        (Method::POST, "/admin/caches/clear".into()),
    ];
    for (method, path) in mutations {
        let response = mutate(&mut anonymous, method.clone(), &path).await;
        assert!(response.status.is_redirection(), "{path}");
        assert_eq!(response.location(), Some("/login"), "{path}");
        assert_eq!(
            mutate(&mut staffer, method, &path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}

async fn mutate(client: &mut TestClient, method: Method, path: &str) -> TestResponse {
    client
        .inertia_json(method, path, &json!({ "grants": {}, "capabilities": [] }))
        .await
}
