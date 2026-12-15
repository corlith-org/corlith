//! The access log: one `INFO` span per request (method, path, request id) and one event
//! when the response is ready (status, latency). Query strings are not logged: they carry
//! search terms and other visitor input.
//!
//! Everything logged from the request is visitor-controlled, so it is made safe for any log
//! sink first ([`log_safe`]): control characters, quotes, backslashes and non-ASCII are
//! escaped (a forged line break or field cannot be injected) and long values are cut. The
//! request id is either generated here or a client-sent id that passed
//! [`crate::security::is_valid_request_id`].

use axum::extract::Request;
use tower_http::classify::{ServerErrorsAsFailures, SharedClassifier};
use tower_http::trace::{DefaultOnRequest, DefaultOnResponse, TraceLayer};
use tracing::{Level, Span};

use crate::headers::X_REQUEST_ID;

/// Longest logged path, in characters.
pub const MAX_LOGGED_PATH: usize = 512;

/// `text` escaped for a log line and cut to `max` characters: printable ASCII other than
/// `"` and `\` is kept, everything else is written as a Rust-style escape.
pub fn log_safe(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (count, c) in text.chars().enumerate() {
        if count == max {
            out.push('…');
            break;
        }
        match c {
            ' '..='~' if c != '"' && c != '\\' => out.push(c),
            _ => out.extend(c.escape_default()),
        }
    }
    out
}

/// Span for one request.
fn request_span(request: &Request) -> Span {
    let request_id = request
        .headers()
        .get(X_REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .map(|id| log_safe(id, 128))
        .unwrap_or_default();
    tracing::info_span!(
        "request",
        method = %log_safe(request.method().as_str(), 32),
        path = %log_safe(request.uri().path(), MAX_LOGGED_PATH),
        request_id = %request_id,
    )
}

/// The access-log layer applied by [`crate::stack`].
pub type AccessLogLayer = TraceLayer<
    SharedClassifier<ServerErrorsAsFailures>,
    fn(&Request) -> Span,
    DefaultOnRequest,
    DefaultOnResponse,
>;

pub fn layer() -> AccessLogLayer {
    TraceLayer::new_for_http()
        .make_span_with(request_span as fn(&Request) -> Span)
        .on_request(DefaultOnRequest::new().level(Level::DEBUG))
        .on_response(DefaultOnResponse::new().level(Level::INFO))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex, PoisonError};

    use axum::Router;
    use axum::body::Body;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn logs_method_path_status_and_request_id_but_not_the_query() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(Level::INFO)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let app = Router::new()
            .route("/things", get(|| async { "ok" }))
            .layer(layer());
        let request = Request::builder()
            .uri("/things?q=secret-search")
            .header(X_REQUEST_ID, "req-123")
            .body(Body::empty())
            .expect("request");
        let response = app.oneshot(request).await.expect("response");
        assert_eq!(response.status(), 200);

        let log = String::from_utf8(captured.0.lock().expect("log").clone()).expect("utf-8");
        assert!(log.contains("method=GET"), "{log}");
        assert!(log.contains("path=/things"), "{log}");
        assert!(
            log.contains("request_id=\"req-123\"") || log.contains("request_id=req-123"),
            "{log}"
        );
        assert!(log.contains("status=200"), "{log}");
        assert!(!log.contains("secret-search"), "{log}");
    }

    #[test]
    fn log_values_cannot_forge_lines_or_fields() {
        assert_eq!(log_safe("/plain/path-1_2.x", 100), "/plain/path-1_2.x");
        assert_eq!(log_safe("a\nb\rc\td", 100), "a\\nb\\rc\\td");
        assert_eq!(log_safe("x\" status=500", 100), "x\\\" status=500");
        assert_eq!(log_safe("\\", 100), "\\\\");
        assert_eq!(log_safe("é\u{1b}[31m", 100), "\\u{e9}\\u{1b}[31m");
        assert_eq!(log_safe("abcdef", 3), "abc…");
        assert_eq!(log_safe("", 3), "");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn long_paths_are_cut_and_methods_escaped() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(Level::INFO)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let app = Router::new().fallback(|| async { "ok" }).layer(layer());
        let long = format!("/{}", "a".repeat(MAX_LOGGED_PATH * 4));
        let request = Request::builder()
            .uri(long.as_str())
            .body(Body::empty())
            .expect("request");
        app.clone().oneshot(request).await.expect("response");
        let request = Request::builder()
            .method("PURGE")
            .uri("/%0A%22forged")
            .body(Body::empty())
            .expect("request");
        app.oneshot(request).await.expect("response");
        let log = String::from_utf8(captured.0.lock().expect("log").clone()).expect("utf-8");
        assert!(!log.contains(&"a".repeat(MAX_LOGGED_PATH + 1)), "path cut");
        assert!(log.contains('…'));
        assert!(log.contains("method=PURGE"), "{log}");
        assert!(log.contains("path=/%0A%22forged"), "{log}");
        assert_eq!(
            log.lines().filter(|line| line.contains("forged")).count(),
            log.lines().filter(|line| line.contains("PURGE")).count()
        );
    }
}
