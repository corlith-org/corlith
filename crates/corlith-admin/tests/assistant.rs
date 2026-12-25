//! The streamed assistant (`POST /admin/assistant/stream`): events, refusals, failures and
//! cancellation by disconnecting.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use corlith_ai::testing::{MockProvider, placeholder_config, submission, text_reply};
use corlith_ai::{CheckedRequest, Completion, ModelProvider, StreamEvent, StreamSink};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const STREAM: &str = "/admin/assistant/stream";

fn borrowed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|(path, contents)| (path.as_str(), contents.as_str()))
        .collect()
}

async fn post(client: &mut TestClient, body: &Value) -> TestResponse {
    client
        .send(
            Request::builder()
                .method(Method::POST)
                .uri(STREAM)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/x-ndjson")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
}

fn events(response: &TestResponse) -> Vec<Value> {
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type"),
        Some("application/x-ndjson; charset=utf-8")
    );
    assert_eq!(response.header("cache-control"), Some("no-store"));
    response
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is JSON"))
        .collect()
}

/// A site that has its model for the site assistant alone, as a preview it is lent to, sends it
/// nothing from here (seventy-ninth review BT1).
#[corlith_db::test]
async fn a_model_for_the_site_assistant_alone_is_not_this_ones(db: Db) {
    let provider = Arc::new(MockProvider::new());
    let app = app_with(db, |builder| {
        builder
            .settings(|settings| settings.ai.site_assistant = true)
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
            .model_for_the_site_assistant_only()
    })
    .await;
    assert!(app.context().site_assistant.is_some());
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let shown = page(&mut client, "/admin/assistant", "Admin/Assistant").await;
    assert_eq!(shown.props["configured"], json!(false));
    let answer = post(&mut client, &json!({ "instructions": "Greet visitors" })).await;
    assert!(!answer.text().contains("\"draft\""), "{}", answer.text());
    assert!(provider.requests().is_empty());
}

#[corlith_db::test]
async fn streams_progress_then_the_draft(db: Db) {
    let good = plugin_files("greeter");
    // The manifest lacks `name` and `api_version`: the host's validation rejects it.
    let mut bad = good.clone();
    bad[0].1 = "id = \"greeter\"\nversion = \"0.1.0\"\ncapabilities = [\"log\"]\n".to_owned();
    let provider = Arc::new(
        MockProvider::new()
            .then(Ok(text_reply("Let me think.")))
            .then(Ok(submission(
                &borrowed(&bad),
                &[],
                &[("log", "Log greetings")],
                "first try",
            )))
            .then(Ok(submission(
                &borrowed(&good),
                &[],
                &[("log", "Log greetings")],
                "A greeter",
            ))),
    );
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let response = post(
        &mut client,
        &json!({ "instructions": "Greet visitors", "plugin_id": "greeter" }),
    )
    .await;
    let events = events(&response);
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().expect("type"))
        .collect();
    assert_eq!(
        kinds,
        [
            "round", "text", "round", "tool", "rejected", "round", "tool", "draft"
        ]
    );
    assert_eq!(events[0], json!({ "type": "round", "round": 1 }));
    assert_eq!(
        events[1],
        json!({ "type": "text", "text": "Let me think." })
    );
    assert_eq!(
        events[3],
        json!({ "type": "tool", "name": "submit_plugin_draft" })
    );
    assert_eq!(events[4]["round"], json!(2));
    assert!(events[4]["problems"].as_u64().expect("count") >= 1);
    let draft = &events[7]["draft"];
    assert_keys(
        draft,
        &[
            "summary",
            "requested_capabilities",
            "dependencies",
            "capability_changes",
            "warnings",
            "files",
        ],
    );
    assert_eq!(draft["summary"], json!("A greeter"));
    assert!(draft["dependencies"].is_array());
    assert_eq!(
        draft["capability_changes"],
        json!(null),
        "not a customisation"
    );
    assert_eq!(provider.remaining(), 0);
    // The model saw the host's validation messages when asked to repair.
    let repair = format!("{:?}", provider.requests()[2].messages);
    assert!(repair.contains("missing field `name`"), "{repair}");
}

#[corlith_db::test]
async fn refusals_come_before_streaming_as_json_errors(db: Db) {
    let unconfigured = app(db.clone()).await;
    let ctx = unconfigured.context();
    admin(ctx).await;
    role(ctx, "staff", &["admin.access"]).await;
    user(ctx, "staffer", &["staff"]).await;

    let mut root = login(&unconfigured, "root").await;
    let response = post(&mut root, &json!({ "instructions": "x", "plugin_id": "" })).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    let fields = &response.json()["error"]["fields"];
    assert!(
        fields["instructions"][0]
            .as_str()
            .expect("message")
            .contains("not configured"),
        "{fields}"
    );

    let mut staffer = login(&unconfigured, "staffer").await;
    let response = post(&mut staffer, &json!({ "instructions": "x" })).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);

    let mut anonymous = visitor(&unconfigured).await;
    let response = post(&mut anonymous, &json!({ "instructions": "x" })).await;
    assert!(
        response.status.is_redirection() || response.status == StatusCode::UNAUTHORIZED,
        "{}",
        response.status
    );
    assert_ne!(
        response.header("content-type"),
        Some("application/x-ndjson; charset=utf-8")
    );

    // The CSRF header is required like on every other unsafe request.
    let response = root
        .send_without_xsrf(
            Request::builder()
                .method(Method::POST)
                .uri(STREAM)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "instructions": "x" }).to_string()))
                .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_ne!(
        response.header("content-type"),
        Some("application/x-ndjson; charset=utf-8")
    );
}

#[corlith_db::test]
async fn invalid_input_is_refused_before_the_model_is_called(db: Db) {
    let provider = Arc::new(MockProvider::new());
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    for (body, field) in [
        (
            json!({ "instructions": "  ", "plugin_id": "" }),
            "instructions",
        ),
        (
            json!({ "instructions": "x", "plugin_id": "Bad Id" }),
            "plugin_id",
        ),
    ] {
        let response = post(&mut client, &body).await;
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(response.json()["error"]["fields"][field].is_array());
    }
    let response = client
        .send(
            Request::builder()
                .method(Method::POST)
                .uri(STREAM)
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("instructions"))
                .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(provider.requests().is_empty());
}

#[corlith_db::test]
async fn a_failing_model_ends_the_stream_with_an_error_event(db: Db) {
    let provider =
        Arc::new(MockProvider::new().then(Err(Error::internal("upstream said: key=sk-secret"))));
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider)
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let response = post(&mut client, &json!({ "instructions": "Greet" })).await;
    let events = events(&response);
    assert_eq!(events[0], json!({ "type": "round", "round": 1 }));
    let last = events.last().expect("events");
    assert_eq!(
        last,
        &json!({
            "type": "error",
            "code": "internal",
            "message": "Something went wrong.",
            "fields": {},
        })
    );
    assert!(!response.text().contains("sk-secret"));
}

/// Streams one text event, then never finishes; records when its work is dropped.
#[derive(Debug, Default)]
struct Hanging {
    started: AtomicUsize,
    dropped: Arc<AtomicBool>,
}

struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl ModelProvider for Hanging {
    async fn complete(&self, _request: CheckedRequest) -> Result<Completion> {
        Err(Error::internal("only streaming is used"))
    }

    async fn complete_streaming(
        &self,
        _request: CheckedRequest,
        sink: StreamSink<'_>,
    ) -> Result<Completion> {
        let _guard = SetOnDrop(Arc::clone(&self.dropped));
        self.started.fetch_add(1, Ordering::SeqCst);
        sink(StreamEvent::Text("working".to_owned()));
        std::future::pending::<()>().await;
        Err(Error::internal("unreachable"))
    }
}

#[corlith_db::test]
async fn disconnecting_cancels_the_generation(db: Db) {
    let provider = Arc::new(Hanging::default());
    let app = app_with(db, |builder| {
        builder
            .model_provider(provider.clone())
            .assistant_config(placeholder_config())
    })
    .await;
    admin(app.context()).await;
    let client = login(&app, "root").await;
    let session = client
        .cookie(corlith_http::headers::SESSION_COOKIE)
        .expect("session")
        .to_owned();
    let token = client
        .cookie(corlith_http::headers::XSRF_COOKIE)
        .expect("token")
        .to_owned();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(app.serve_with_shutdown(listener, async {
        let _ = stopped.await;
    }));

    let body = json!({ "instructions": "Greet" }).to_string();
    let request = format!(
        "POST {STREAM} HTTP/1.1\r\nHost: {address}\r\n\
         Cookie: {}={session}; {}={token}\r\nX-XSRF-TOKEN: {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        corlith_http::headers::SESSION_COOKIE,
        corlith_http::headers::XSRF_COOKIE,
        body.len()
    );
    let mut connection = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    connection
        .write_all(request.as_bytes())
        .await
        .expect("request sent");
    let mut received = Vec::new();
    let mut buffer = [0u8; 4096];
    tokio::time::timeout(Duration::from_secs(30), async {
        while !String::from_utf8_lossy(&received).contains("\"working\"") {
            let read = connection.read(&mut buffer).await.expect("read");
            assert!(read > 0, "connection closed early");
            received.extend_from_slice(&buffer[..read]);
        }
    })
    .await
    .expect("progress arrives before the generation ends");
    let head = String::from_utf8_lossy(&received);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("{\"round\":1,\"type\":\"round\"}") || head.contains("\"round\":1"));
    assert_eq!(provider.started.load(Ordering::SeqCst), 1);
    assert!(!provider.dropped.load(Ordering::SeqCst));

    // The visitor cancels: the connection goes away, and so does the model call.
    drop(connection);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !provider.dropped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the generation is aborted after the client disconnects");

    let _ = stop.send(());
    server.await.expect("server task").expect("server");
}
