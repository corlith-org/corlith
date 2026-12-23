//! Building `Set-Cookie` values and reading request cookies, in one place.

use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use tower_sessions::cookie::{Cookie, SameSite};

/// Security attributes shared by every cookie this crate sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CookieSpec {
    /// Mark the cookie `Secure` (the site is served over https).
    pub secure: bool,
    /// Hide the cookie from JavaScript.
    pub http_only: bool,
}

/// A `Path=/; SameSite=Lax` cookie with the attributes in `spec`.
pub fn build(name: &str, value: &str, spec: CookieSpec) -> Cookie<'static> {
    Cookie::build((name.to_owned(), value.to_owned()))
        .path("/")
        .same_site(SameSite::Lax)
        .secure(spec.secure)
        .http_only(spec.http_only)
        .build()
}

/// The cookie that makes the browser forget the cookie `name` [`build`] made with `spec`.
pub fn removal(name: &str, spec: CookieSpec) -> Cookie<'static> {
    let mut cookie = build(name, "", spec);
    cookie.make_removal();
    cookie
}

/// Append a `Set-Cookie` header for `cookie`.
pub fn set(headers: &mut HeaderMap, cookie: &Cookie<'_>) {
    // Cookie names and values set by this crate are ASCII, so this cannot fail; a failure
    // would only drop the cookie, never panic.
    if let Ok(value) = HeaderValue::from_str(&cookie.to_string()) {
        headers.append(SET_COOKIE, value);
    }
}

/// The value of the request cookie `name`, if sent.
pub fn get(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(Cookie::split_parse)
        .filter_map(std::result::Result::ok)
        .find(|cookie| cookie.name() == name)
        .map(|cookie| cookie.value().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_with_attributes() {
        let spec = CookieSpec {
            secure: true,
            http_only: false,
        };
        let text = build("A", "b", spec).to_string();
        assert!(text.starts_with("A=b"));
        assert!(
            text.contains("SameSite=Lax") && text.contains("Secure") && text.contains("Path=/")
        );
        assert!(!text.contains("HttpOnly"));
        let strict = build(
            "A",
            "b",
            CookieSpec {
                secure: false,
                http_only: true,
            },
        )
        .to_string();
        assert!(strict.contains("HttpOnly") && !strict.contains("Secure"));
    }

    #[test]
    fn removes_what_it_built() {
        let spec = CookieSpec {
            secure: true,
            http_only: false,
        };
        let text = removal("A", spec).to_string();
        assert!(
            text.starts_with("A=;") && text.contains("Max-Age=0"),
            "{text}"
        );
        assert!(text.contains("Path=/") && text.contains("Secure"), "{text}");
    }

    #[test]
    fn sets_and_reads() {
        let mut headers = HeaderMap::new();
        set(
            &mut headers,
            &build(
                "x",
                "1",
                CookieSpec {
                    secure: false,
                    http_only: true,
                },
            ),
        );
        assert_eq!(headers.get_all(SET_COOKIE).iter().count(), 1);

        let mut request = HeaderMap::new();
        request.append(COOKIE, HeaderValue::from_static("a=1; XSRF-TOKEN=abc"));
        request.append(COOKIE, HeaderValue::from_static("b=2"));
        assert_eq!(get(&request, "XSRF-TOKEN").as_deref(), Some("abc"));
        assert_eq!(get(&request, "b").as_deref(), Some("2"));
        assert_eq!(get(&request, "missing"), None);
    }
}
