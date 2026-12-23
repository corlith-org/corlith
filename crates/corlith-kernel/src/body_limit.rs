//! Oversized requests answered with a readable `413` instead of a reset connection.
//!
//! The HTTP stack refuses a body over the limit as soon as it sees the `Content-Length`,
//! before reading it. A browser that is still sending then usually sees the connection
//! closed under it and reports a network error rather than the `413`. [`drain`] sits in
//! front of that check: a request declaring a body over the limit (but not absurdly over
//! it) has its body read and discarded — never stored — and continues with an empty body
//! and a [`BodyTooLarge`] marker, so sessions, CSRF and the Inertia protocol still apply
//! and [`reject`] renders the `Error` page with status 413. The limit itself is unchanged:
//! no handler ever sees the oversized body.

use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CONNECTION, CONTENT_LENGTH, TRANSFER_ENCODING};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use corlith_http::error::ErrorReport;
use http_body_util::BodyExt;

/// How long reading and discarding an oversized body may take.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(60);
/// Code of the 413 error.
pub const CODE: &str = "payload_too_large";

/// Request extension: the body was over `limit` bytes and has been discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyTooLarge {
    pub limit: usize,
}

/// The body limit and how much of an oversized body is read before giving up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyLimits {
    pub limit: usize,
    /// Bodies declared larger than this are refused without reading (connection closed).
    pub drain_cap: usize,
}

impl BodyLimits {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            drain_cap: limit.saturating_mul(4),
        }
    }
}

/// The message of the 413 page.
pub fn message(limit: usize) -> String {
    corlith_core::Text::from(corlith_core::msg!(
        "kernel-body-too-large",
        limit = human_size(limit)
    ))
    .current()
}

/// `8 MB`, `512 KB`, `100 bytes` (powers of 1024, as browsers report file sizes).
pub fn human_size(bytes: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MB", bytes / MIB)
    } else if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{} KB", bytes / KIB)
    } else {
        format!("{bytes} bytes")
    }
}

fn declared_length(request: &Request) -> Option<usize> {
    request
        .headers()
        .get(CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The readable answer to more than `limit` bytes.
pub(crate) fn too_large(limit: usize) -> Response {
    let report = ErrorReport {
        status: StatusCode::PAYLOAD_TOO_LARGE,
        code: CODE,
        message: message(limit),
        validation: None,
    };
    let mut response = report.json_response();
    response.extensions_mut().insert(report);
    response
}

/// Outermost middleware: discard an oversized body and mark the request (see the module
/// documentation).
pub async fn drain(State(limits): State<BodyLimits>, request: Request, next: Next) -> Response {
    let Some(length) = declared_length(&request) else {
        return next.run(request).await;
    };
    if length <= limits.limit {
        return next.run(request).await;
    }
    let refuse = || {
        let mut response = too_large(limits.limit).into_response();
        response
            .headers_mut()
            .insert(CONNECTION, HeaderValue::from_static("close"));
        response
    };
    if length > limits.drain_cap {
        return refuse();
    }
    let (mut parts, body) = request.into_parts();
    let discard = async {
        let mut body = body;
        let mut read = 0usize;
        while let Some(frame) = body.frame().await {
            let Ok(frame) = frame else { return false };
            if let Some(data) = frame.data_ref() {
                read = read.saturating_add(data.len());
                if read > limits.drain_cap {
                    return false;
                }
            }
        }
        true
    };
    if !matches!(tokio::time::timeout(DRAIN_TIMEOUT, discard).await, Ok(true)) {
        return refuse();
    }
    parts.headers.remove(TRANSFER_ENCODING);
    parts
        .headers
        .insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    parts.extensions.insert(BodyTooLarge {
        limit: limits.limit,
    });
    next.run(Request::from_parts(parts, Body::empty())).await
}

/// Route middleware (inside sessions, CSRF and Inertia): a marked request gets the 413
/// `Error` page.
pub async fn reject(request: Request, next: Next) -> Response {
    match request.extensions().get::<BodyTooLarge>() {
        Some(marker) => too_large(marker.limit),
        None => next.run(request).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_a_file_browser() {
        assert_eq!(human_size(8 * 1024 * 1024), "8 MB");
        assert_eq!(human_size(1536 * 1024), "1.5 MB");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(100), "100 bytes");
        assert!(message(1024).contains("(1 KB)"));
        assert_eq!(BodyLimits::new(10).drain_cap, 40);
    }
}
