//! Server-side rendering end to end: pages declared with `Routes::page` are rendered by the
//! render service (here a stand-in speaking the real wire protocol over HTTP), the admin and
//! ordinary routes never are, Inertia visits are never rendered, the health check reports
//! the service, and everything falls back to browser rendering when it stops.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::Response;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::ssr::testing::FakeRenderService;
use corlith_kernel::{App, AppBuilder, HEALTH_PATH, Module, Routes};

async fn page(inertia: Inertia) -> Result<Response, HttpError> {
    inertia
        .render("Site/Demo", Props::new().value("x", 1))
        .await
}

async fn item(Path(id): Path<String>, inertia: Inertia) -> Result<Response, HttpError> {
    inertia
        .render("Site/Item", Props::new().value("id", id))
        .await
}

async fn admin(inertia: Inertia) -> Result<Response, HttpError> {
    inertia.render("Admin/Demo", Props::new()).await
}

struct Site;

#[async_trait::async_trait]
impl Module for Site {
    fn name(&self) -> &'static str {
        "site_demo"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> Routes {
        Routes::new()
            .page("/demo", page)
            .page("/item/{id}", item)
            .get("/admin/demo", admin)
            .get("/plain", page)
    }
}

async fn app(db: Db, service: &FakeRenderService) -> App {
    let url = service.url();
    AppBuilder::testing(db)
        .module(Site)
        .settings(move |settings| {
            settings.ssr.enabled = true;
            settings.ssr.url = url;
            settings.ssr.timeout_ms = 2_000;
            // Keep trying after failures, so the test sees every fallback.
            settings.ssr.failure_threshold = 1_000;
        })
        .build()
        .await
        .expect("builds")
}

#[corlith_db::test]
async fn public_pages_are_rendered_on_the_server(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let app = app(db, &service).await;
    let mut client = TestClient::new(app.router());

    let response = client.get("/demo").await;
    assert_eq!(response.status, StatusCode::OK);
    let html = response.text();
    assert!(
        html.contains(
            "<div data-server-rendered=\"true\" id=\"app\"><h1>Site/Demo</h1><p>/demo</p></div>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<title data-inertia=\"\">SSR Site/Demo</title>"),
        "{html}"
    );
    assert_eq!(
        html.matches("<title").count(),
        1,
        "the template title is replaced"
    );
    assert!(html.contains("<meta name=\"description\" content=\"rendered on the server\""));
    assert!(
        !html.contains("alert(1)"),
        "head scripts are dropped: {html}"
    );
    // The page data is always the server's own copy, exactly once.
    assert_eq!(html.matches("data-page=\"app\"").count(), 1);
    // The policy is the production one: rendering needs no relaxation.
    let csp = response
        .header("content-security-policy")
        .expect("csp")
        .to_owned();
    assert!(csp.contains("script-src 'self'"), "{csp}");

    let item = client.get("/item/42").await.text();
    assert!(item.contains("<h1>Site/Item</h1><p>/item/42</p>"), "{item}");
    assert_eq!(service.renders(), 2);

    // Inertia visits get JSON and are never rendered on the server.
    let visit = client.inertia_get("/demo").await;
    assert_eq!(visit.status, StatusCode::OK);
    assert_eq!(service.renders(), 2);

    // Neither the admin nor routes not declared as pages are rendered.
    for path in ["/admin/demo", "/plain"] {
        let html = client.get(path).await.text();
        assert!(html.contains("<div id=\"app\"></div>"), "{path}: {html}");
        assert!(!html.contains("data-server-rendered"), "{path}");
    }
    assert_eq!(service.renders(), 2);

    let health = client.get(HEALTH_PATH).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.text(), "ok\nssr: ok");
}

#[corlith_db::test]
async fn pages_fall_back_to_the_browser_when_the_service_stops(db: Db) {
    let mut service = FakeRenderService::start().await.expect("render service");
    let app = app(db.clone(), &service).await;
    let mut client = TestClient::new(app.router());
    assert!(
        client
            .get("/demo")
            .await
            .text()
            .contains("data-server-rendered")
    );

    service.stop().await;
    let response = client.get("/demo").await;
    assert_eq!(response.status, StatusCode::OK);
    let html = response.text();
    assert!(html.contains("<div id=\"app\"></div>"), "{html}");
    assert!(html.contains("\"component\":\"Site/Demo\""), "{html}");
    assert!(!html.contains("data-server-rendered"));

    // The render service never fails the health check; the database does.
    let health = client.get(HEALTH_PATH).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.text(), "ok\nssr: unavailable");
    db.close().await;
    let down = client.get(HEALTH_PATH).await;
    assert_eq!(down.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(down.text(), "database unavailable\nssr: unavailable");
}

#[corlith_db::test]
async fn without_ssr_settings_nothing_is_rendered_on_the_server(db: Db) {
    let service = FakeRenderService::start().await.expect("render service");
    let app = AppBuilder::testing(db)
        .module(Site)
        .build()
        .await
        .expect("builds");
    let mut client = TestClient::new(app.router());
    assert!(
        client
            .get("/demo")
            .await
            .text()
            .contains("<div id=\"app\"></div>")
    );
    assert_eq!(client.get(HEALTH_PATH).await.text(), "ok");
    assert_eq!(service.renders(), 0);
}

struct AdminPage;

#[async_trait::async_trait]
impl Module for AdminPage {
    fn name(&self) -> &'static str {
        "admin_page"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> Routes {
        Routes::new().page("/admin/reports", admin)
    }
}

#[corlith_db::test]
async fn an_admin_page_cannot_be_declared_server_rendered(db: Db) {
    let error = AppBuilder::testing(db)
        .module(AdminPage)
        .build()
        .await
        .expect_err("refused");
    assert!(
        error.to_string().contains("never rendered on the server"),
        "{error}"
    );
}
