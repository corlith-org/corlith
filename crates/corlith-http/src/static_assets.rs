//! Serving the Vite build directory.

use std::path::Path;

use axum::Router;
use axum::extract::Request;
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use tower_http::services::ServeDir;

/// Vite writes content-hashed files under this directory of the build.
const HASHED_DIR: &str = "/assets/";

/// A router serving `build_dir`; mount it with
/// `router.nest_service("/build", static_assets::service(dir))`.
///
/// Files under `assets/` (content-hashed by Vite) are cached for a year as immutable;
/// anything else must be revalidated. Dot-files (such as `.vite/manifest.json`) are not
/// served, however the path is encoded (see [`refused`]), and `ServeDir` rejects any path
/// escaping the directory.
pub fn service(build_dir: impl AsRef<Path>) -> Router {
    Router::new()
        .fallback_service(ServeDir::new(build_dir.as_ref()))
        .layer(from_fn(cache_control))
}

async fn cache_control(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    if refused(&path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut response = next.run(request).await;
    if response.status().is_success() {
        let value = if path.starts_with(HASHED_DIR) {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static(value));
    }
    response
}

/// Whether a request path must not be served. `ServeDir` percent-decodes the path once
/// before mapping it to a file, so the checks run on that decoded form:
///
/// * a path that does not decode (bad escape, invalid UTF-8) is refused;
/// * any segment starting with `.` (dot-files, `.` and `..`), split on `/` and `\`;
/// * double encoding: a decoded path that still holds an encoded `.`, `/`, `\` or `%`
///   (`%252e…`) is refused too. `ServeDir` would look for a file literally named
///   `%2evite`, which a build never contains, so this only closes the door on any layer
///   that might decode twice.
fn refused(path: &str) -> bool {
    let Some(decoded) = percent_decode(path) else {
        return true;
    };
    let dot_segment = decoded
        .split(['/', '\\'])
        .any(|segment| segment.starts_with('.'));
    let lowered = decoded.to_ascii_lowercase();
    let encoded_again = ["%2e", "%2f", "%5c", "%25"]
        .iter()
        .any(|escape| lowered.contains(escape));
    dot_segment || encoded_again
}

/// Decode `%XX` escapes once; `None` for a malformed escape or a result that is not UTF-8.
fn percent_decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let text = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(text, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_dot_files_however_encoded() {
        for path in [
            "/.vite/manifest.json",
            "/%2evite/manifest.json",
            "/%2Evite/manifest.json",
            "/assets/%2e%2e/x.js",
            "/assets%2f..%2fsecret.txt",
            "/assets%5c.hidden",
            "/%252evite/manifest.json",
            "/%25%32%65vite/manifest.json",
            "/bad%zz.js",
            "/truncated%2",
            "/not-utf8-%ff.js",
        ] {
            assert!(refused(path), "{path}");
        }
        for path in ["/assets/main-4f2a9c1e.js", "/robots.txt", "/a%20b.txt", "/"] {
            assert!(!refused(path), "{path}");
        }
        assert_eq!(percent_decode("/a%20b%2E").as_deref(), Some("/a b."));
    }
}
