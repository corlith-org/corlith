//! The public site is rendered on the server when `ssr` is enabled; the admin never is, and
//! an unpublished item is not revealed to the render service (it is a 404 like before).

mod common;

use axum::http::StatusCode;
use corlith_db::Db;
use corlith_kernel::ssr::testing::FakeRenderService;

use common::*;

#[corlith_db::test]
async fn public_pages_are_server_rendered_and_the_admin_is_not(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let url = service.url();
    let app = app_with(db, move |builder| {
        builder.settings(move |settings| {
            settings.ssr.enabled = true;
            settings.ssr.url = url;
        })
    })
    .await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let published = article(ctx, "Public story", true, Some(&root)).await;
    let draft = article(ctx, "Secret draft", false, Some(&root)).await;

    let mut visitor = visitor(&app).await;
    let home = visitor.get("/").await;
    assert_eq!(home.status, StatusCode::OK);
    assert!(
        home.text().contains("<h1>Site/Home</h1>"),
        "{}",
        home.text()
    );
    let entity = visitor.get(&format!("/content/{}", published.id)).await;
    assert!(entity.text().contains("<h1>Site/Entity</h1>"));
    let renders = service.renders();
    // The visitor's `/login` visit (an auth page) was not rendered; home and entity were.
    assert_eq!(renders, 2);

    let hidden = visitor.get(&format!("/content/{}", draft.id)).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert!(!hidden.text().contains("Secret draft"));
    // The error page is rendered on the server like any public page, says the same for what
    // is hidden as for what was never there, and starts no session.
    assert!(
        hidden.text().contains("<h1>Error</h1>"),
        "{}",
        hidden.text()
    );
    assert_eq!(service.renders(), renders + 1);
    let missing = visitor.get("/nowhere-at-all").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert!(missing.text().contains("<h1>Error</h1>"));
    assert_eq!(service.renders(), renders + 2);
    // To a visitor with no session yet.
    for path in [
        format!("/content/{}", draft.id),
        "/nowhere-at-all".to_owned(),
    ] {
        let refused = corlith_http::testing::TestClient::new(app.router())
            .get(&path)
            .await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(refused.header("set-cookie"), None, "{path}");
    }

    let mut admin = login(&app, "root").await;
    let before = service.renders();
    for path in ["/admin", "/admin/content/content", "/admin/structure"] {
        let html = admin.get(path).await.text();
        assert!(html.contains("<div id=\"app\"></div>"), "{path}: {html}");
        assert!(!html.contains("data-server-rendered"), "{path}");
    }
    assert_eq!(
        service.renders(),
        before,
        "the admin is never sent to the service"
    );
}
