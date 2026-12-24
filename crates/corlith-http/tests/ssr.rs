//! Server-side rendering against a local mock of the render service: success, slow, error,
//! oversized, malformed, wrong content type, injected script, unreachable, and the circuit
//! breaker. A failing render service never fails the page.

mod support;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use corlith_http::headers::XSRF_COOKIE;
use corlith_http::inertia::{HttpSsrRenderer, Page, PageCatalogue, SsrOutput, SsrRenderer};
use corlith_http::testing::{TestClient, page_from_html};
use serde_json::{Value, json};
use support::{Options, app_with};
use tokio::sync::Semaphore;

#[derive(Clone)]
enum Behaviour {
    Render,
    Slow(Duration),
    Status(u16),
    Oversized,
    Malformed,
    PlainText,
    Script,
}

#[derive(Default)]
struct Shared {
    script: Mutex<VecDeque<Behaviour>>,
    pages: Mutex<Vec<Value>>,
}

struct RenderService {
    url: String,
    shared: Arc<Shared>,
}

impl RenderService {
    async fn start(script: Vec<Behaviour>) -> Self {
        let shared = Arc::new(Shared {
            script: Mutex::new(script.into()),
            pages: Mutex::default(),
        });
        let app = Router::new()
            .route("/render", post(render))
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        Self {
            url: format!("http://{addr}"),
            shared,
        }
    }

    fn calls(&self) -> usize {
        self.shared.pages.lock().expect("lock").len()
    }

    fn renderer(&self, threshold: u32) -> Arc<dyn SsrRenderer> {
        Arc::new(
            HttpSsrRenderer::new(&self.url, Duration::from_millis(300), 64 * 1024)
                .expect("renderer")
                .with_circuit_breaker(threshold, Duration::from_secs(60)),
        )
    }
}

/// What the v3 render service returns for `page`.
fn answer(page: &Value, inner: &str) -> String {
    let json = page.to_string().replace('/', "\\/").replace('<', "\\u003c");
    json!({
        "head": [
            format!("<title data-inertia=\"\">{} - Rendered</title>", page["props"]["title"].as_str().unwrap_or("?")),
            "<meta name=\"description\" content=\"Server rendered\" data-inertia=\"\">",
            "<script>alert('head')</script>"
        ],
        "body": format!("<script data-page=\"app\" type=\"application/json\">{json}</script><div data-server-rendered=\"true\" id=\"app\">{inner}</div>")
    })
    .to_string()
}

fn json_response(body: String) -> Response {
    (StatusCode::OK, [("content-type", "application/json")], body).into_response()
}

async fn render(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let page: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    shared.pages.lock().expect("lock").push(page.clone());
    let behaviour = shared
        .script
        .lock()
        .expect("lock")
        .pop_front()
        .unwrap_or(Behaviour::Render);
    let title = page["props"]["title"].as_str().unwrap_or("?").to_owned();
    match behaviour {
        Behaviour::Render => {
            json_response(answer(&page, &format!("<main><h1>{title}</h1></main>")))
        }
        Behaviour::Slow(delay) => {
            tokio::time::sleep(delay).await;
            json_response(answer(&page, "<h1>late</h1>"))
        }
        Behaviour::Status(status) => (
            StatusCode::from_u16(status).expect("status"),
            [("content-type", "application/json")],
            json!({"error": "boom", "type": "render"}).to_string(),
        )
            .into_response(),
        Behaviour::Oversized => json_response(answer(&page, &"x".repeat(200 * 1024))),
        Behaviour::Malformed => json_response("{\"head\": [], \"body\": ".to_owned()),
        Behaviour::PlainText => (StatusCode::OK, answer(&page, "<h1>text</h1>")).into_response(),
        Behaviour::Script => json_response(answer(&page, "<h1>x</h1><script>alert(1)</script>")),
    }
}

fn client(renderer: Arc<dyn SsrRenderer>) -> TestClient {
    TestClient::new(
        app_with(Options {
            ssr: Some(renderer),
            ..Options::default()
        })
        .0,
    )
}

fn assert_client_rendered(html: &str) {
    assert!(html.contains("</script>\n<noscript>"), "{html}");
    assert!(
        html.contains("</noscript>\n<div id=\"app\"></div>"),
        "{html}"
    );
    assert!(!html.contains("data-server-rendered"));
    assert!(page_from_html(html).is_some());
}

#[tokio::test]
async fn opted_in_full_visits_are_rendered_on_the_server() {
    let service = RenderService::start(vec![]).await;
    let mut client = client(service.renderer(3));
    let response = client.get("/public").await;
    assert_eq!(response.status, StatusCode::OK);
    let html = response.text();
    assert!(
        html.contains(
            "<div data-server-rendered=\"true\" id=\"app\"><main><h1>Public</h1></main></div>"
        ),
        "{html}"
    );
    assert!(html.contains("<title data-inertia=\"\">Public - Rendered</title>"));
    assert!(
        !html.contains("<title>Test &lt;Site&gt;</title>"),
        "the rendered title replaces the template's"
    );
    assert!(html.contains("<meta name=\"description\" content=\"Server rendered\""));
    assert!(
        !html.contains("alert('head')"),
        "script head elements are dropped"
    );
    assert_eq!(
        html.matches("<script").count(),
        2,
        "only the module and page data scripts"
    );
    let page = page_from_html(&html).expect("the server's own page data");
    assert_eq!(page.component, "Public");
    let csp = response.header("content-security-policy").expect("CSP");
    assert!(csp.contains("script-src 'self';"), "{csp}");

    let sent = service.shared.pages.lock().expect("lock")[0].clone();
    assert_eq!(sent["component"], "Public");
    assert_eq!(sent["url"], "/public");
    assert_eq!(sent["props"]["title"], "Public");

    // A route group behind `enable_ssr` is opted in as a whole.
    let html = client.get("/site/about").await.text();
    assert!(html.contains("<h1>About</h1></main></div>"), "{html}");
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn other_requests_are_never_sent_to_the_render_service() {
    let service = RenderService::start(vec![]).await;
    let mut client = client(service.renderer(3));
    assert_client_rendered(&client.get("/").await.text());
    let json = client.inertia_get("/public").await.json();
    assert_eq!(json["component"], "Public");
    // A failed CSRF check: its page belongs to a form.
    let mut without_token = client.clone();
    without_token.set_cookie(XSRF_COOKIE, "another");
    let error = without_token.post_form("/echo", &[]).await;
    assert_eq!(error.status, StatusCode::FORBIDDEN);
    assert_client_rendered(&error.text());
    assert_eq!(service.calls(), 0);
    // Any other error page outside the administration is a public page.
    let error = client.get("/site/boom").await;
    assert_eq!(error.status, StatusCode::NOT_FOUND);
    assert!(error.text().contains("data-server-rendered"));
    assert_eq!(service.calls(), 1);

    // Without a renderer, opting in changes nothing.
    let mut plain = TestClient::new(support::app().0);
    assert_client_rendered(&plain.get("/public").await.text());
}

#[tokio::test]
async fn every_failure_falls_back_to_client_rendering() {
    let behaviours = vec![
        Behaviour::Status(500),
        Behaviour::Oversized,
        Behaviour::Malformed,
        Behaviour::PlainText,
        Behaviour::Script,
        Behaviour::Slow(Duration::from_secs(3)),
    ];
    let count = behaviours.len();
    let service = RenderService::start(behaviours).await;
    let mut client = client(service.renderer(100));
    for _ in 0..count {
        let started = Instant::now();
        let response = client.get("/public").await;
        assert_eq!(response.status, StatusCode::OK);
        assert_client_rendered(&response.text());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }
    assert_eq!(service.calls(), count);
    // The service recovered: rendering resumes.
    assert!(
        client
            .get("/public")
            .await
            .text()
            .contains("data-server-rendered")
    );
}

#[tokio::test]
async fn an_unreachable_service_trips_the_breaker() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let renderer: Arc<dyn SsrRenderer> = Arc::new(
        HttpSsrRenderer::new(&format!("http://{addr}"), Duration::from_millis(300), 1024)
            .expect("renderer"),
    );
    let mut unreachable = client(renderer);
    assert_client_rendered(&unreachable.get("/public").await.text());

    let service = RenderService::start(vec![Behaviour::Status(503), Behaviour::Status(503)]).await;
    let mut client = client(service.renderer(2));
    for _ in 0..4 {
        assert_client_rendered(&client.get("/public").await.text());
    }
    assert_eq!(service.calls(), 2, "the open breaker skips the service");
}

/// Renders a page only when it is let go.
struct Held {
    under_way: Semaphore,
    go: Semaphore,
}

#[async_trait]
impl SsrRenderer for Held {
    async fn render(&self, _: &Page, _: Option<&PageCatalogue>) -> corlith_core::Result<SsrOutput> {
        self.under_way.add_permits(1);
        self.go.acquire().await.expect("open").forget();
        Ok(SsrOutput {
            head: Vec::new(),
            html: "<h1>Held</h1>".to_owned(),
        })
    }
}

impl Held {
    /// Wait until `renders` more have begun.
    async fn begun(&self, renders: u32) {
        let begun = self.under_way.acquire_many(renders);
        let begun = tokio::time::timeout(Duration::from_secs(20), begun).await;
        begun.expect("they begin").expect("open").forget();
    }
}

/// Sixty-ninth review BJ7: only so many renders are under way at once. A page above that is drawn
/// in the browser without waiting, and error pages, which any made-up address asks for, long
/// before the others. A visitor who goes away gives the place back.
#[tokio::test]
async fn renders_under_way_are_bounded_and_error_pages_go_without_first() {
    let held = Arc::new(Held {
        under_way: Semaphore::new(0),
        go: Semaphore::new(0),
    });
    let client = client(held.clone());
    let visit = |path: &'static str| {
        let mut client = client.clone();
        tokio::spawn(async move { client.get(path).await.text() })
    };
    // Nothing is let go meanwhile, so whoever is answered did not wait for a render.
    let answered_at_once = async |path: &'static str| {
        let html = tokio::time::timeout(Duration::from_secs(20), visit(path)).await;
        assert_client_rendered(&html.expect("no waiting").expect("answered"));
    };
    let mut errors: Vec<_> = (0..4).map(|_| visit("/missing")).collect();
    held.begun(4).await;
    answered_at_once("/missing").await;
    let mut pages: Vec<_> = (0..12).map(|_| visit("/public")).collect();
    held.begun(12).await;
    answered_at_once("/public").await;
    answered_at_once("/missing").await;

    // One visitor goes away: one page more, and no error page.
    let gone = pages.pop().expect("a page");
    gone.abort();
    assert!(gone.await.expect_err("cut off").is_cancelled());
    answered_at_once("/missing").await;
    pages.push(visit("/public"));
    held.begun(1).await;
    answered_at_once("/public").await;

    held.go.add_permits(16);
    for visit in errors.drain(..).chain(pages) {
        let html = visit.await.expect("answered");
        assert!(html.contains("<h1>Held</h1>"), "{html}");
    }
    // Every place is free again: as many are under way at once as before, and no more
    // (seventieth review BK5).
    let mut again: Vec<_> = (0..4).map(|_| visit("/missing")).collect();
    held.begun(4).await;
    again.extend((0..12).map(|_| visit("/public")));
    held.begun(12).await;
    answered_at_once("/public").await;
    held.go.add_permits(16);
    for visit in again {
        let html = visit.await.expect("answered");
        assert!(html.contains("<h1>Held</h1>"), "{html}");
    }
}
