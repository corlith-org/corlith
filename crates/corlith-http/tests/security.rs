//! End-to-end tests of sessions, CSRF, security headers and static files.

mod support;

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::header::ORIGIN;
use axum::http::{Method, StatusCode};
use corlith_http::headers::{SESSION_COOKIE, XSRF_COOKIE};
use corlith_http::testing::{self, TestClient, TestResponse, assert_inertia_component};
use serde_json::json;
use support::{Options, app, app_with};
use tower_sessions::cookie::Cookie;
use tower_sessions::cookie::time::Duration;

fn client() -> TestClient {
    TestClient::new(app().0)
}

fn echo(token: Option<&str>, origin: Option<&str>) -> axum::http::Request<Body> {
    let mut builder = testing::request(Method::POST, "/echo");
    if let Some(token) = token {
        builder = builder.header("x-xsrf-token", token);
    }
    if let Some(origin) = origin {
        builder = builder.header(ORIGIN, origin);
    }
    builder.body(Body::from("payload")).expect("request")
}

#[tokio::test]
async fn first_visit_issues_session_and_readable_xsrf_cookie() {
    let mut client = client();
    let response = client.get("/").await;
    let cookies = response.header_all("set-cookie");
    let xsrf = cookies
        .iter()
        .find(|c| c.starts_with("XSRF-TOKEN="))
        .expect("XSRF cookie");
    assert!(xsrf.contains("SameSite=Lax") && xsrf.contains("Path=/"));
    assert!(!xsrf.contains("HttpOnly") && !xsrf.contains("Secure"));
    let session = cookies
        .iter()
        .find(|c| c.starts_with("corlith_session="))
        .expect("session cookie");
    assert!(session.contains("HttpOnly") && session.contains("SameSite=Lax"));
    assert!(session.contains("Max-Age="), "inactivity expiry");
    assert!(!session.contains("Secure"));
    let token = client.cookie(XSRF_COOKIE).expect("stored").to_owned();
    assert!(token.len() >= 43, "32 random bytes, base64url");

    // The next page renews both together, the token unchanged.
    let again = client.get("/").await;
    assert_paired(&again, "the next page");
    assert_eq!(again.header_all("set-cookie").len(), 2);
    assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()));
}

/// The cookies `response` sets, by name.
fn set_cookies(response: &TestResponse) -> BTreeMap<String, Cookie<'static>> {
    let all = response.header_all("set-cookie");
    let cookies: BTreeMap<_, _> = all
        .iter()
        .map(|value| Cookie::parse(str::to_owned(value)).expect("a cookie"))
        .map(|cookie| (cookie.name().to_owned(), cookie))
        .collect();
    assert_eq!(cookies.len(), all.len(), "a cookie is set once: {all:?}");
    cookies
}

/// The token cookie is set exactly when the session cookie is, for as long (or neither is set).
#[track_caller]
fn assert_paired(response: &TestResponse, what: &str) {
    let cookies = set_cookies(response);
    let lifetime = |name| cookies.get(name).map(Cookie::max_age);
    assert_eq!(
        lifetime(SESSION_COOKIE),
        lifetime(XSRF_COOKIE),
        "{what}: {:?}",
        response.header_all("set-cookie")
    );
    assert_ne!(lifetime(XSRF_COOKIE), Some(None), "{what}: no lifetime");
}

/// Review 46 AM2: whatever the answer (a page, a redirect, an error, a refusal, a sign-in or
/// sign-out), the token cookie is set and renewed with the session cookie, for the same time.
#[tokio::test]
async fn the_token_cookie_lives_exactly_as_long_as_the_session_cookie() {
    let paths = [
        "/items/new",
        "/plain",
        "/me",
        "/careless",
        "/missing",
        "/boom",
        "/external-redirect",
        "/dashboard",
        "/build/robots.txt",
    ];
    for path in paths {
        let mut fresh = client();
        assert_paired(&fresh.get(path).await, &format!("first visit of {path}"));
        assert_eq!(
            fresh.cookie(SESSION_COOKIE).is_some(),
            fresh.cookie(XSRF_COOKIE).is_some(),
            "{path}"
        );
    }
    let mut client = client();
    assert_paired(&client.send(echo(None, None)).await, "a refusal");
    for (path, fields) in [
        ("/items", vec![]),
        ("/items", vec![("title", "Hi")]),
        ("/login", vec![]),
        ("/echo", vec![]),
    ] {
        assert_paired(&client.post_form(path, &fields).await, path);
    }
    for path in paths {
        assert_paired(&client.get(path).await, &format!("signed in, {path}"));
        // A lost token cookie never comes back on its own: the session is renewed with it.
        let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();
        client.remove_cookie(XSRF_COOKIE);
        let repeated = client.get(path).await;
        assert_paired(&repeated, &format!("signed in, no token, {path}"));
        if path == "/boom" {
            client.set_cookie(XSRF_COOKIE, &token);
        }
        assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()), "{path}");
    }
    assert_paired(&client.post_form("/logout", &[]).await, "signing out");
}

/// Review 46 AM2: a token cookie whose session is gone (its cookie expired in the browser) goes
/// with the next answer that keeps no session, of any kind.
#[tokio::test]
async fn a_token_cookie_without_a_session_is_removed_by_any_answer() {
    for path in [
        "/plain",
        "/me",
        "/missing",
        "/boom",
        "/external-redirect",
        "/build/robots.txt",
    ] {
        let mut client = client();
        client.set_cookie(XSRF_COOKIE, "stale");
        client.get(path).await;
        assert_eq!(client.cookie(XSRF_COOKIE), None, "{path}");
        assert_eq!(client.cookie(SESSION_COOKIE), None, "{path}");
        let again = client.get(path).await;
        assert!(again.header_all("set-cookie").is_empty(), "{path}");
    }
}

/// Review 46 AM1: a post from another site arrives without the visitor's cookies (they are
/// `SameSite=Lax`), so a session started with its refusal would replace the one of a signed-in
/// visitor. None is started when the browser says the request is foreign. Everyone else is
/// handed a token, so that a retry works: a request that says nothing about where it comes from
/// is no other site's page (a browser that posts across sites sends `Origin`).
#[tokio::test]
async fn a_foreign_refusal_starts_no_session() {
    let post = |headers: &[(&str, &str)]| {
        let mut request = testing::request(Method::POST, "/echo");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(Body::from("payload")).expect("request")
    };
    for foreign in [
        &[("origin", "https://evil.example")][..],
        &[("origin", "null")],
        &[("origin", "https://app.test")],
        &[("origin", "http://other.app.test")],
        &[("origin", "not an origin")],
        &[("sec-fetch-site", "cross-site")],
        &[("sec-fetch-site", "same-site")],
        &[
            ("origin", "http://app.test"),
            ("sec-fetch-site", "cross-site"),
        ],
    ] {
        let mut victim = client();
        let refused = victim.send(post(foreign)).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{foreign:?}");
        assert_eq!(
            refused.header_all("set-cookie"),
            Vec::<&str>::new(),
            "{foreign:?}"
        );
    }
    for own in [
        &[][..],
        &[("origin", "http://app.test")],
        &[("sec-fetch-site", "same-origin")],
        &[("sec-fetch-site", "none")],
        &[
            ("origin", "http://app.test"),
            ("sec-fetch-site", "same-origin"),
        ],
    ] {
        let mut visitor = client();
        let refused = visitor.send(post(own)).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{own:?}");
        assert_paired(&refused, "the refusal");
        let retried = visitor.send(post(own)).await;
        assert_eq!(retried.status, StatusCode::OK, "{own:?}: the retry");
    }
    // A foreign request that does carry the visitor's cookies leaves their session as it is.
    let mut visitor = client();
    visitor.post_form("/echo", &[]).await;
    visitor.post_form("/login", &[]).await;
    let session = visitor.cookie(SESSION_COOKIE).expect("session").to_owned();
    let token = visitor.cookie(XSRF_COOKIE).expect("token").to_owned();
    let refused = visitor
        .send(post(&[("origin", "https://evil.example")]))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(visitor.cookie(SESSION_COOKIE), Some(session.as_str()));
    assert_eq!(visitor.cookie(XSRF_COOKIE), Some(token.as_str()));
    assert!(visitor.get("/me").await.json()["user"].is_string());
}

/// Review 46 AM5: the removal of a dead pair reaches the browser after the pair a form page
/// started. The form's first submission is refused, and the refusal hands out what a second one
/// needs (the client repeats it: `frontend/src/lib/csrf.ts`).
#[tokio::test]
async fn a_form_whose_cookies_a_late_removal_took_works_the_second_time() {
    let mut browser = client();
    browser.set_cookie(SESSION_COOKIE, "AAAAAAAAAAAAAAAAAAAAAA");
    browser.set_cookie(XSRF_COOKIE, "stale");
    let mut beside = browser.clone();
    browser.get("/items/new").await;
    let late = beside.get("/build/robots.txt").await;
    for (name, cookie) in set_cookies(&late) {
        assert_eq!(cookie.max_age(), Some(Duration::ZERO), "{name}");
        browser.remove_cookie(&name);
    }
    assert_eq!(browser.cookie(SESSION_COOKIE), None);
    let refused = browser
        .inertia_json(Method::POST, "/items", &json!({ "title": "Hi" }))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let page = assert_inertia_component(&refused, "Error");
    assert_eq!(page.props["code"], "csrf", "the client can tell why");
    let repeated = browser
        .inertia_json(Method::POST, "/items", &json!({ "title": "Hi" }))
        .await;
    assert_eq!(repeated.status, StatusCode::FOUND);
}

/// Review 46 AM3: signing out ends the session id. What is kept afterwards is under a new one,
/// and the old names nothing.
#[tokio::test]
async fn signing_out_ends_the_session_id() {
    let mut client = client();
    client.get("/").await;
    client.post_form("/login", &[]).await;
    let old = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let mut copy = client.clone();
    client.post_form("/logout", &[]).await;
    let new = client
        .cookie(SESSION_COOKIE)
        .expect("what is kept")
        .to_owned();
    assert_ne!(
        new, old,
        "the goodbye is kept under the id of the signed-in session"
    );
    copy.get("/plain").await;
    assert_eq!(
        copy.cookie(SESSION_COOKIE),
        None,
        "the old id names nothing"
    );
}

/// A page without forms, an error page, a redirect and an answer that is no page set no cookie
/// for a visitor without a session; the page with a form they go to next does, and the form is
/// accepted. A session once there is kept, with its token, on a page without forms too.
#[tokio::test]
async fn a_session_starts_with_the_first_page_that_may_post() {
    let mut client = client();
    for path in ["/plain", "/missing", "/external-redirect", "/me"] {
        let response = client.get(path).await;
        assert!(response.header_all("set-cookie").is_empty(), "GET {path}");
        assert!(client.cookie(SESSION_COOKIE).is_none() && client.cookie(XSRF_COOKIE).is_none());
    }
    // Nothing to match yet.
    let mut hasty = client.clone();
    let refused = hasty.send(echo(Some("guess"), None)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // The refusal starts the session a retry needs.
    let retried = hasty.post_form("/echo", &[]).await;
    assert_eq!(retried.status, StatusCode::OK);

    client.inertia_get("/items/new").await;
    assert!(client.cookie(SESSION_COOKIE).is_some());
    let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);

    client.inertia_get("/plain").await;
    assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()));
    client.remove_cookie(XSRF_COOKIE);
    client.inertia_get("/plain").await;
    assert_eq!(client.cookie(XSRF_COOKIE), Some(token.as_str()), "repeated");
}

/// Whatever a handler keeps in the session starts one, with its token.
#[tokio::test]
async fn a_session_a_handler_starts_has_a_token() {
    let mut client = client();
    client.get("/careless").await;
    assert!(client.cookie(SESSION_COOKIE).is_some());
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);
}

/// A session cookie naming no live session is removed with the token beside it, by an answer
/// that starts no session; so is a token cookie alone.
#[tokio::test]
async fn a_dead_session_cookie_takes_its_token_with_it() {
    for dead in ["AAAAAAAAAAAAAAAAAAAAAA", "malformed"] {
        let mut client = client();
        client.set_cookie(SESSION_COOKIE, dead);
        client.set_cookie(XSRF_COOKIE, "stale");
        client.get("/plain").await;
        assert_eq!(client.cookie(SESSION_COOKIE), None, "{dead}");
        assert_eq!(client.cookie(XSRF_COOKIE), None, "{dead}");
    }
    let mut client = client();
    client.set_cookie(XSRF_COOKIE, "stale");
    client.get("/plain").await;
    assert_eq!(client.cookie(XSRF_COOKIE), None);
    client.set_cookie(XSRF_COOKIE, "stale");
    client.get("/items/new").await;
    assert_ne!(client.cookie(XSRF_COOKIE), Some("stale"), "replaced");
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);
}

#[tokio::test]
async fn csrf_accept_reject_matrix() {
    let mut client = client();
    // No session yet: even a "matching" header cannot exist.
    let response = client.send(echo(Some("guess"), None)).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        assert_inertia_component(&response, "Error").props["status"],
        403
    );
    let mut request = testing::json_request(Method::POST, "/echo", &json!({}));
    request
        .headers_mut()
        .insert("x-xsrf-token", "wrong".parse().expect("header"));
    let response = client.send(request).await;
    assert_eq!(
        response.json()["error"]["code"],
        "csrf",
        "JSON clients get the JSON error"
    );

    client.get("/").await;
    let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();

    let cases: [(Option<&str>, Option<&str>, StatusCode); 7] = [
        (None, None, StatusCode::FORBIDDEN),
        (Some("wrong"), None, StatusCode::FORBIDDEN),
        (Some(&token[..token.len() - 1]), None, StatusCode::FORBIDDEN),
        (
            Some(&token),
            Some("https://evil.example"),
            StatusCode::FORBIDDEN,
        ),
        (Some(&token), Some("null"), StatusCode::FORBIDDEN),
        (Some(&token), Some("http://app.test"), StatusCode::OK),
        (Some(&token), None, StatusCode::OK),
    ];
    for (header, origin, expected) in cases {
        let response = client.send_without_xsrf(echo(header, origin)).await;
        assert_eq!(
            response.status, expected,
            "header {header:?} origin {origin:?}"
        );
        if expected == StatusCode::OK {
            assert_eq!(
                response.text(),
                "payload",
                "body reaches the handler intact"
            );
        }
    }

    // Safe methods are exempt.
    for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
        let request = testing::request(method.clone(), "/")
            .body(Body::empty())
            .expect("request");
        let status = client.send(request).await.status;
        assert_ne!(status, StatusCode::FORBIDDEN, "{method}");
    }

    // The client helpers add the header automatically.
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);
}

#[tokio::test]
async fn csrf_failure_renders_for_inertia_and_html() {
    let mut client = client();
    client.get("/").await;
    let request = testing::inertia(Method::POST, "/items", client.version())
        .header("x-xsrf-token", "wrong")
        .body(Body::empty())
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let page = assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], 403);
    assert!(
        page.props["message"]
            .as_str()
            .is_some_and(|m| m.contains("Reload"))
    );

    client.remove_cookie(XSRF_COOKIE);
    let response = client.send(testing::post_form("/items", &[])).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_inertia_component(&response, "Error");
    assert!(
        response
            .header_all("set-cookie")
            .iter()
            .any(|c| c.starts_with("XSRF-TOKEN=")),
        "the failure response re-issues the cookie so a retry can succeed"
    );
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);
}

#[tokio::test]
async fn login_cycles_the_session_id_and_rotates_the_token() {
    let mut client = client();
    client.get("/").await;
    let session_before = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let token_before = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    assert_eq!(client.get("/me").await.json(), json!({ "user": null }));

    let response = client.post_form("/login", &[]).await;
    assert_eq!(response.status, StatusCode::FOUND);
    let session_after = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let token_after = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    assert_ne!(session_before, session_after, "session fixation prevented");
    assert_ne!(token_before, token_after, "CSRF token rotated");
    let user = client.get("/me").await.json()["user"].clone();
    assert!(user.is_string());

    // The pre-login session id is dead.
    let mut fixated = client.clone();
    fixated.set_cookie(SESSION_COOKIE, &session_before);
    assert_eq!(fixated.get("/me").await.json(), json!({ "user": null }));

    // The pre-login token no longer works.
    assert_eq!(
        client.send(echo(Some(&token_before), None)).await.status,
        StatusCode::FORBIDDEN
    );

    let response = client.post_form("/logout", &[]).await;
    assert_eq!(response.status, StatusCode::FOUND);
    assert_eq!(client.get("/me").await.json(), json!({ "user": null }));
    assert_ne!(client.cookie(XSRF_COOKIE), Some(token_after.as_str()));
    assert_eq!(client.post_form("/echo", &[]).await.status, StatusCode::OK);
}

#[tokio::test]
async fn security_headers_and_request_ids() {
    let mut client = client();
    let response = client.get("/").await;
    assert_eq!(response.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(response.header("x-frame-options"), Some("DENY"));
    assert_eq!(
        response.header("referrer-policy"),
        Some("strict-origin-when-cross-origin")
    );
    let csp = response.header("content-security-policy").expect("CSP");
    assert!(csp.contains("script-src 'self';") && !csp.contains("nonce"));
    assert!(response.header("strict-transport-security").is_none());
    assert!(
        response
            .header("x-request-id")
            .is_some_and(|id| id.len() == 36)
    );

    let request = testing::get("/")
        .header("x-request-id", "trace-123")
        .body(Body::empty())
        .expect("request");
    assert_eq!(
        client.send(request).await.header("x-request-id"),
        Some("trace-123")
    );
    // Ids that could carry arbitrary text into logs and headers are replaced.
    let long = "a".repeat(129);
    for bad in ["has space", "quote\"d", "tab\tbed", long.as_str()] {
        let request = testing::get("/")
            .header("x-request-id", bad)
            .body(Body::empty())
            .expect("request");
        let id = client
            .send(request)
            .await
            .header("x-request-id")
            .map(str::to_owned);
        assert!(
            id.as_deref().is_some_and(|id| id.len() == 36 && id != bad),
            "{bad:?} -> {id:?}"
        );
    }
    let request = testing::get("/")
        .header("x-request-id", "one")
        .header("x-request-id", "two")
        .body(Body::empty())
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.header_all("x-request-id").len(), 1);
    assert_eq!(response.header("x-request-id").map(str::len), Some(36));

    // Error responses get the headers too.
    assert_eq!(
        client.get("/missing").await.header("x-frame-options"),
        Some("DENY")
    );
}

#[tokio::test]
async fn https_sites_get_hsts_and_secure_cookies() {
    let (router, _) = app_with(Options {
        base: "https://secure.test",
        ..Options::default()
    });
    let mut client = TestClient::new(router);
    let response = client.get("/").await;
    assert_eq!(
        response.header("strict-transport-security"),
        Some("max-age=31536000; includeSubDomains")
    );
    let cookies = response.header_all("set-cookie");
    assert_eq!(cookies.len(), 2);
    assert!(cookies.iter().all(|c| c.contains("Secure")));
    // Origin must match the https origin exactly.
    let token = client.cookie(XSRF_COOKIE).expect("token").to_owned();
    assert_eq!(
        client
            .send(echo(Some(&token), Some("http://secure.test")))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .send(echo(Some(&token), Some("https://secure.test:443")))
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn dev_mode_uses_the_dev_server_with_a_nonce() {
    let (router, _) = app_with(Options {
        dev_server: Some("http://localhost:5173"),
        ..Options::default()
    });
    let mut client = TestClient::new(router);
    let response = client.get("/").await;
    let csp = response
        .header("content-security-policy")
        .expect("CSP")
        .to_owned();
    let nonce = csp
        .split("'nonce-")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .expect("nonce in CSP");
    let html = response.text();
    assert!(html.contains(&format!(
        r#"<script type="module" nonce="{nonce}">import RefreshRuntime"#
    )));
    assert!(html.contains(r#"src="http://localhost:5173/@vite/client""#));
    assert!(html.contains(r#"src="http://localhost:5173/src/main.tsx""#));
    assert!(csp.contains("ws://localhost:5173"));
    assert_eq!(response.page().version, "");
    // Nonces are per request.
    let next = client.get("/").await;
    assert!(
        !next
            .header("content-security-policy")
            .expect("CSP")
            .contains(nonce)
    );
    // Empty version: Inertia requests without the header are not a mismatch.
    assert_eq!(client.inertia_get("/").await.status, StatusCode::OK);
}

#[tokio::test]
async fn request_bodies_are_limited() {
    let (router, _) = app_with(Options {
        body_limit: Some(1024),
        ..Options::default()
    });
    let mut client = TestClient::new(router);
    client.get("/").await;
    let big = "x".repeat(4096);
    let response = client.post_form("/echo", &[("data", &big)]).await;
    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        client.post_form("/echo", &[("data", "small")]).await.status,
        StatusCode::OK
    );
    // Bodies the Inertia middleware does not buffer are limited when the handler reads them.
    let request = testing::request(Method::POST, "/echo")
        .header("content-type", "text/plain")
        .body(Body::from(big.clone()))
        .expect("request");
    assert_eq!(
        client.send(request).await.status,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // A declared oversized Content-Length is refused up front.
    let request = testing::request(Method::POST, "/echo")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("content-length", "4096")
        .body(Body::from(big))
        .expect("request");
    assert_eq!(
        client.send(request).await.status,
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn static_files_are_cached_and_traversal_is_impossible() {
    let mut client = client();
    // In this test app the assets sit inside the session layer (the kernel serves them outside
    // it): an answer that removes a dead session's cookies is never shared-cacheable (X9), and
    // a file starts no session of its own.
    client.set_cookie(SESSION_COOKIE, "dead");
    let first = client.get("/build/assets/main-4f2a9c1e.js").await;
    assert!(!first.header_all("set-cookie").is_empty());
    assert_eq!(first.header("cache-control"), Some("no-store"));
    let response = client.get("/build/assets/main-4f2a9c1e.js").await;
    assert!(response.header_all("set-cookie").is_empty());
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert!(response.text().contains("console.log"));
    let response = client.get("/build/robots.txt").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header("cache-control"), Some("no-cache"));
    // Dot-files stay hidden however the path is encoded.
    for path in [
        "/build/.vite/manifest.json",
        "/build/%2evite/manifest.json",
        "/build/%2Evite/manifest.json",
        "/build/%252evite/manifest.json",
        "/build/assets/..%2f.vite/manifest.json",
    ] {
        let response = client.get(path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            !response.text().contains("\"file\""),
            "{path} served the manifest"
        );
    }
    assert_eq!(
        client.get("/build/assets/nope.js").await.status,
        StatusCode::NOT_FOUND
    );

    for path in [
        "/build/../secret.txt",
        "/build/assets/../../secret.txt",
        "/build/%2e%2e/secret.txt",
        "/build/..%2fsecret.txt",
        "/build/assets/..%2f..%2fsecret.txt",
        "/build/..%5csecret.txt",
        "/build/%2e%2e%5csecret.txt",
        "/build//secret.txt",
    ] {
        let Ok(request) = testing::get(path).body(Body::empty()) else {
            continue;
        };
        let response = client.send(request).await;
        assert!(
            !response.text().contains("TOP-SECRET-FIXTURE"),
            "{path} leaked a file outside the build directory"
        );
        assert_ne!(response.status, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn misconfiguration_fails_closed() {
    // CSRF without the session layer refuses everything.
    let router = axum::Router::new()
        .route("/", axum::routing::get(|| async { "open" }))
        .layer(axum::middleware::from_fn_with_state(
            std::sync::Arc::new(corlith_http::csrf::CsrfConfig {
                base_url: corlith_http::BaseUrl::parse(support::BASE).expect("base"),
            }),
            corlith_http::csrf::middleware,
        ));
    let response = TestClient::new(router).get("/").await;
    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.json()["error"]["code"], "internal");

    // An entry missing from the manifest: pages fail with 500 and the error page falls
    // back to the JSON error body.
    let (router, _) = app_with(Options {
        entry: "src/missing.tsx",
        ..Options::default()
    });
    let mut client = TestClient::new(router);
    let response = client.get("/missing").await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.json()["error"]["code"], "not_found");
    let response = client.get("/").await;
    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.json()["error"]["message"], "Something went wrong.");
    // The client never learned a version, so an Inertia visit is told to reload fully.
    assert_eq!(client.inertia_get("/").await.status, StatusCode::CONFLICT);
}

/// Seventh review X9 remainder: a dynamic response that no one marked cacheable is never
/// stored by any cache (a shared one configured to cache everything included), and a response
/// that carries a cookie is never shared-cacheable whatever its handler said. Pages keep their
/// own `private` policy, and static assets their long one.
#[tokio::test]
async fn x9_dynamic_responses_default_to_no_store_and_cookies_are_never_shared() {
    let mut client = client();
    // Session-dependent JSON, a plain-text answer and a redirect: nobody set a policy.
    let me = client.get("/me").await;
    assert_eq!(
        me.header("cache-control"),
        Some("no-store"),
        "X9: session-dependent JSON carries no Cache-Control"
    );
    client.get("/items/new").await;
    let echoed = client
        .send(echo(
            client.cookie(XSRF_COOKIE).map(str::to_owned).as_deref(),
            None,
        ))
        .await;
    assert_eq!(echoed.status, StatusCode::OK);
    assert_eq!(
        echoed.header("cache-control"),
        Some("no-store"),
        "X9: a POST answer"
    );
    let redirect = client.get("/external-redirect").await;
    assert_eq!(
        redirect.header("cache-control"),
        Some("no-store"),
        "X9: a redirect"
    );
    // A handler's public policy does not survive a cookie on the response.
    let careless = TestClient::new(app().0).get("/careless").await;
    assert!(
        !careless.header_all("set-cookie").is_empty(),
        "the session layer set a cookie"
    );
    assert_eq!(
        careless.header("cache-control"),
        Some("no-store"),
        "X9: a response carrying a cookie was marked shared-cacheable"
    );
    // Pages keep their per-visitor policy; errors too.
    assert_eq!(
        client.get("/").await.header("cache-control"),
        Some("private, no-cache")
    );
    assert!(
        client
            .get("/missing")
            .await
            .header("cache-control")
            .is_some()
    );
    // Static assets keep theirs.
    let asset = client.get("/build/assets/main-4f2a9c1e.js").await;
    assert_eq!(asset.status, StatusCode::OK);
    assert_ne!(asset.header("cache-control"), Some("no-store"));
}

/// Forty-eighth review AO5: an answer with a server error saves nothing and renews neither
/// cookie; a message waiting for the next page still waits.
#[tokio::test]
async fn a_server_error_neither_saves_nor_renews() {
    let mut client = client();
    client.get("/items/new").await;
    let sent = client.post_form("/items", &[("title", "Hi")]).await;
    assert_eq!(sent.status, StatusCode::FOUND);
    for path in ["/boom", "/careless-boom"] {
        let mut lost = client.clone();
        lost.remove_cookie(XSRF_COOKIE);
        for failed in [client.get(path).await, lost.get(path).await] {
            assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
            assert!(failed.header_all("set-cookie").is_empty(), "{path}");
        }
    }
    let shown = client.get("/").await.text();
    assert!(shown.contains("Item created"), "the message was lost");

    // The edge: a session that is gone, written to by a request that fails. Its token is
    // removed; its cookie stays until the next answer.
    client.set_cookie(SESSION_COOKIE, "AAAAAAAAAAAAAAAAAAAAAA");
    let failed = client.get("/careless-boom").await;
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(client.cookie(SESSION_COOKIE).is_some() && client.cookie(XSRF_COOKIE).is_none());
    client.get("/plain").await;
    assert_eq!(client.cookie(SESSION_COOKIE), None);
}

/// Forty-eighth review AO6: a public file answered with cookies, because the browser had lost
/// its token, is not stored by a shared cache.
#[tokio::test]
async fn a_public_file_that_sets_cookies_is_not_cached() {
    let mut client = client();
    client.get("/items/new").await;
    let plain = client.get("/build/robots.txt").await;
    assert!(plain.header_all("set-cookie").is_empty());
    assert_ne!(plain.header("cache-control"), Some("no-store"));
    client.remove_cookie(XSRF_COOKIE);
    let repeated = client.get("/build/robots.txt").await;
    assert_eq!(repeated.status, StatusCode::OK);
    assert_eq!(repeated.header_all("set-cookie").len(), 2);
    assert_eq!(repeated.header("cache-control"), Some("no-store"));
}

/// Forty-eighth review AO8: the error page says why only when the client acts on it.
#[tokio::test]
async fn an_error_page_does_not_name_the_part_that_failed() {
    let mut client = client();
    for path in ["/boom", "/missing"] {
        let page = client.get(path).await.page();
        assert_eq!(page.component, "Error");
        assert_eq!(page.props.get("code"), None, "{path}");
    }
}
