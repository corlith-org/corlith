//! End-to-end tests of the Inertia adapter, redirects, validation, flash and errors.

mod support;

use axum::body::Body;
use axum::http::header::REFERER;
use axum::http::{Method, StatusCode};
use corlith_http::testing::{self, TestClient, assert_inertia_component, page_from_html};
use serde_json::json;
use support::{XSS, app};

fn client() -> (TestClient, support::Probes) {
    let (router, probes) = app();
    (TestClient::new(router), probes)
}

#[tokio::test]
async fn full_visit_renders_the_html_shell_with_vite_tags() {
    let (mut client, _) = client();
    let response = client.get("/?tab=1").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert!(response.header_all("vary").contains(&"X-Inertia"));
    let html = response.text();
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<title>Test &lt;Site&gt;</title>"));
    assert!(html.contains(r#"<link rel="stylesheet" href="/build/assets/main-7b3d2e10.css">"#));
    assert!(
        html.contains(r#"<script type="module" src="/build/assets/main-4f2a9c1e.js"></script>"#)
    );
    assert!(html.contains(r#"<link rel="modulepreload" href="/build/assets/vendor-0c9e8f21.js">"#));
    assert!(html.contains(r#"<script data-page="app" type="application/json">{"#));
    // Between the two, what a browser without scripts says (sixtieth review BA7).
    assert!(html.contains("</script>\n<noscript><p>This page needs JavaScript."));
    assert!(html.contains("</noscript>\n<div id=\"app\"></div>"));

    let page = assert_inertia_component(&response, "Home");
    assert_eq!(page.url, "/?tab=1");
    assert_eq!(page.version.len(), 32);
    assert_eq!(page.props["title"], "Home");
    assert_eq!(page.props["expensive"], json!([1, 2, 3]));
    assert_eq!(page.props["errors"], json!({}));
    assert!(
        page.props.get("extra").is_none(),
        "optional props are not on full visits"
    );
    assert!(page.props.get("stats").is_none());
    assert_eq!(page.deferred_props["sidebar"], ["stats"]);
    assert_eq!(client.version(), Some(page.version.as_str()));
}

#[tokio::test]
async fn inertia_visit_returns_the_page_object_as_json() {
    let (mut client, _) = client();
    let version = client.get("/").await.page().version;
    let response = client.inertia_get("/items/new").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header("x-inertia"), Some("true"));
    assert_eq!(response.header("vary"), Some("X-Inertia"));
    assert!(
        response
            .header("content-type")
            .is_some_and(|ct| ct.starts_with("application/json"))
    );
    let json = response.json();
    assert_eq!(
        json,
        json!({
            "component": "Items/Create",
            "props": { "errors": {}, "site": { "name": "Test Site" }, "auth": { "user": null } },
            "url": "/items/new",
            "version": version,
            "sharedProps": ["auth", "errors", "site"],
        })
    );
}

#[tokio::test]
async fn props_are_escaped_for_the_script_element() {
    let (mut client, _) = client();
    let response = client.get("/xss").await;
    let html = response.text();
    assert!(!html.contains("<script>alert(1)"));
    assert!(!html.contains("<!--"));
    assert!(!html.contains('\u{2028}') && !html.contains('\u{2029}'));
    let script = html
        .split(r#"<script data-page="app" type="application/json">"#)
        .nth(1)
        .and_then(|rest| rest.split("</script>").next())
        .expect("data-page script");
    assert!(
        !script.contains("&lt;") && !script.contains("&amp;"),
        "no HTML entities in the script"
    );
    assert!(script.contains(r"\u003c/script\u003e"));
    // Exactly the module script and the data-page script are closed.
    assert_eq!(html.matches("</script>").count(), 2);
    let page = page_from_html(&html).expect("page object");
    assert_eq!(
        page.props["payload"], XSS,
        "the payload round-trips unchanged"
    );
    // The JSON response carries the raw value.
    assert_eq!(
        client.inertia_get("/xss").await.page().props["payload"],
        XSS
    );
}

#[tokio::test]
async fn stale_asset_version_gets_409_on_get_only() {
    let (mut client, _) = client();
    let version = client.get("/").await.page().version;
    client.set_version(Some("stale"));
    let response = client.inertia_get("/items/new?x=1").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.header("x-inertia-location"),
        Some("http://app.test/items/new?x=1")
    );
    assert_eq!(response.header("x-inertia-version"), Some(version.as_str()));
    assert_eq!(response.header("vary"), Some("X-Inertia"));
    assert!(response.header("x-inertia").is_none());

    // A missing header counts as the empty version: also a mismatch.
    client.set_version(None);
    assert_eq!(client.inertia_get("/").await.status, StatusCode::CONFLICT);

    // Non-GET requests never get the version 409.
    client.set_version(Some("stale"));
    let response = client
        .inertia_json(Method::PUT, "/items/1", &json!({}))
        .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    // Non-Inertia GETs are unaffected.
    assert_eq!(client.get("/").await.status, StatusCode::OK);
}

#[tokio::test]
async fn redirects_after_put_patch_delete_become_303() {
    let (mut client, _) = client();
    client.get("/").await;
    for method in [Method::PUT, Method::PATCH, Method::DELETE] {
        let response = client
            .inertia_json(method.clone(), "/items/1", &json!({}))
            .await;
        assert_eq!(response.status, StatusCode::SEE_OTHER, "{method}");
        assert_eq!(response.location(), Some("/"));
    }
    let response = client
        .inertia_json(Method::POST, "/items/1", &json!({}))
        .await;
    assert_eq!(response.status, StatusCode::FOUND, "POST keeps 302");
}

#[tokio::test]
async fn external_and_fragment_redirects_use_409_for_inertia() {
    let (mut client, _) = client();
    client.get("/").await;
    let response = client
        .inertia_json(Method::POST, "/external", &json!({}))
        .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.header("x-inertia-location"),
        Some("https://pay.example/checkout")
    );
    // Without X-Inertia it is an ordinary redirect.
    let response = client.post_form("/external", &[]).await;
    assert_eq!(response.status, StatusCode::FOUND);
    assert_eq!(response.location(), Some("https://pay.example/checkout"));

    // A plain handler redirect to another origin is converted by the middleware.
    let response = client.inertia_get("/external-redirect").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.header("x-inertia-location"),
        Some("https://pay.example/")
    );
    assert_eq!(
        client.get("/external-redirect").await.status,
        StatusCode::SEE_OTHER
    );

    let response = client.inertia_get("/fragment").await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.header("x-inertia-redirect"),
        Some("http://app.test/items/new#details")
    );
    let prefetch = testing::inertia_get("/fragment", client.version())
        .header("purpose", "prefetch")
        .body(Body::empty())
        .expect("request");
    assert_eq!(client.send(prefetch).await.status, StatusCode::FOUND);
}

#[tokio::test]
async fn partial_reloads_filter_props_and_skip_lazy_evaluation() {
    let (mut client, probes) = client();
    client.get("/").await;
    assert_eq!(probes.lazy(), 1);
    let version = client.version().map(str::to_owned);
    let partial = |data: Option<&str>, except: Option<&str>, component: &str| {
        let mut builder = testing::inertia_get("/", version.as_deref())
            .header("x-inertia-partial-component", component);
        if let Some(data) = data {
            builder = builder.header("x-inertia-partial-data", data);
        }
        if let Some(except) = except {
            builder = builder.header("x-inertia-partial-except", except);
        }
        builder.body(Body::empty()).expect("request")
    };

    let page = client
        .send(partial(Some("title,extra,stats"), None, "Home"))
        .await
        .page();
    let keys: Vec<&str> = page.props.keys().map(String::as_str).collect();
    assert_eq!(keys, ["errors", "extra", "stats", "title"]);
    assert_eq!(page.props["extra"], "extra!");
    assert_eq!(page.props["stats"], json!({ "views": 7 }));
    assert!(page.deferred_props.is_empty());
    assert_eq!(probes.lazy(), 1, "lazy prop not requested, not evaluated");

    let page = client
        .send(partial(
            Some("title,expensive"),
            Some("expensive,site,auth"),
            "Home",
        ))
        .await
        .page();
    let keys: Vec<&str> = page.props.keys().map(String::as_str).collect();
    assert_eq!(keys, ["errors", "title"]);
    assert_eq!(probes.lazy(), 1);

    let page = client
        .send(partial(None, Some("title"), "Home"))
        .await
        .page();
    assert!(page.props.contains_key("expensive") && !page.props.contains_key("title"));
    assert_eq!(probes.lazy(), 2);

    // A partial reload for another component is a full visit.
    let page = client
        .send(partial(Some("title"), None, "Other"))
        .await
        .page();
    assert!(page.props.contains_key("expensive") && page.props.contains_key("site"));
    assert_eq!(page.deferred_props["sidebar"], ["stats"]);
}

#[tokio::test]
async fn shared_props_are_merged_and_page_props_win() {
    let (mut client, probes) = client();
    let page = client.get("/").await.page();
    assert_eq!(page.props["site"], json!({ "name": "Test Site" }));
    assert_eq!(page.props["auth"], json!({ "user": null }));
    let page = client.get("/override").await.page();
    assert_eq!(page.props["site"], "page wins");
    assert_eq!(page.props["errors"], json!({ "custom": "kept" }));
    assert!(
        probes
            .shared_calls
            .load(std::sync::atomic::Ordering::SeqCst)
            >= 2
    );
}

#[tokio::test]
async fn history_flags_are_emitted_when_set() {
    let (mut client, _) = client();
    let page = client.get("/history").await.page();
    assert!(page.encrypt_history && page.clear_history);
    let json = client.inertia_get("/history").await.json();
    assert_eq!(json["encryptHistory"], true);
    assert_eq!(json["clearHistory"], true);
    let json = client.inertia_get("/").await.json();
    assert!(json.get("encryptHistory").is_none() && json.get("flash").is_none());
}

fn with_referer(
    client: &TestClient,
    method: Method,
    path: &str,
    referer: &str,
    body: &serde_json::Value,
) -> axum::http::Request<Body> {
    testing::inertia(method, path, client.version())
        .header(REFERER, referer)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request")
}

#[tokio::test]
async fn validation_errors_redirect_back_with_errors_and_old_input() {
    let (mut client, _) = client();
    client.get("/items/new").await;
    let request = with_referer(
        &client,
        Method::POST,
        "/items",
        "http://app.test/items/new",
        &json!({ "title": " ", "body": "draft", "password": "hunter2" }),
    );
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(response.location(), Some("/items/new"));

    let page = client.follow(&response, true).await.page();
    assert_eq!(page.component, "Items/Create");
    assert_eq!(page.props["errors"], json!({ "title": "is required" }));
    assert_eq!(page.props["old"], json!({ "title": " ", "body": "draft" }));
    assert!(page.flash.is_none());

    // Read once.
    let page = client.inertia_get("/items/new").await.page();
    assert_eq!(page.props["errors"], json!({}));
    assert!(page.props.get("old").is_none());
}

#[tokio::test]
async fn nested_secrets_and_oversized_values_are_never_echoed_back() {
    let (mut client, _) = client();
    client.get("/items/new").await;
    let request = with_referer(
        &client,
        Method::POST,
        "/items",
        "http://app.test/items/new",
        &json!({
            "title": "",
            "account": { "email": "a@example.com", "password_confirmation": "hunter2", "api-token": "t" },
            "cards": [{ "card_number": "4111111111111111", "label": "work" }],
            "essay": "x".repeat(9 * 1024)
        }),
    );
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let page = client.follow(&response, true).await.page();
    assert_eq!(
        page.props["old"],
        json!({
            "title": "",
            "account": { "email": "a@example.com" },
            "cards": [{ "label": "work" }]
        })
    );
    let html = serde_json::to_string(&page.props).expect("json");
    assert!(!html.contains("hunter2") && !html.contains("4111"));
}

#[tokio::test]
async fn error_bags_nest_errors() {
    let (mut client, _) = client();
    client.get("/items/new").await;
    let mut request = with_referer(
        &client,
        Method::POST,
        "/items",
        "http://app.test/items/new",
        &json!({ "title": "" }),
    );
    request
        .headers_mut()
        .insert("x-inertia-error-bag", "createItem".parse().expect("header"));
    let response = client.send(request).await;
    let page = client.follow(&response, true).await.page();
    assert_eq!(
        page.props["errors"],
        json!({ "createItem": { "title": "is required" } })
    );

    // A bag named only by the rendering request also nests.
    let request = with_referer(&client, Method::POST, "/items", "/items/new", &json!({}));
    let response = client.send(request).await;
    let follow = testing::inertia_get("/items/new", client.version())
        .header("x-inertia-error-bag", "other")
        .body(Body::empty())
        .expect("request");
    assert_eq!(response.location(), Some("/items/new"));
    let page = client.send(follow).await.page();
    assert_eq!(
        page.props["errors"],
        json!({ "other": { "title": "is required" } })
    );
}

#[tokio::test]
async fn plain_form_validation_round_trip_and_cross_origin_referer() {
    let (mut client, _) = client();
    client.get("/items/new").await;
    let mut request = testing::post_form("/items", &[("title", ""), ("body", "a b")]);
    request.headers_mut().insert(
        REFERER,
        "http://app.test/items/new".parse().expect("header"),
    );
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let page = client.follow(&response, false).await.page();
    assert_eq!(page.props["errors"], json!({ "title": "is required" }));
    assert_eq!(page.props["old"], json!({ "title": "", "body": "a b" }));

    // A foreign Referer never becomes the redirect target.
    let mut request = testing::post_form("/items", &[("title", "")]);
    request.headers_mut().insert(
        REFERER,
        "https://evil.example/phish".parse().expect("header"),
    );
    assert_eq!(client.send(request).await.location(), Some("/"));
    let mut request = testing::post_form("/back", &[]);
    request
        .headers_mut()
        .insert(REFERER, "//evil.example/".parse().expect("header"));
    assert_eq!(client.send(request).await.location(), Some("/"));
    let mut request = testing::post_form("/back", &[]);
    request.headers_mut().insert(
        REFERER,
        "http://app.test/items/new?x=1".parse().expect("header"),
    );
    assert_eq!(
        client.send(request).await.location(),
        Some("/items/new?x=1")
    );
}

/// A page that sends no `Referer` (one about credentials) still gets its visitor back: the
/// frontend names it. What it names is a place of this site or nothing.
#[tokio::test]
async fn a_form_leads_back_to_the_page_the_frontend_names() {
    let (mut client, _) = client();
    client.get("/").await;
    let back = |from: &str, referer: Option<&str>| {
        let mut request = testing::post_form("/back", &[]);
        let headers = request.headers_mut();
        headers.insert("x-corlith-from", from.parse().expect("header"));
        if let Some(referer) = referer {
            headers.insert(REFERER, referer.parse().expect("header"));
        }
        request
    };
    let response = client.send(back("/items/new?x=1", None)).await;
    assert_eq!(response.location(), Some("/items/new?x=1"));
    let response = client
        .send(back("/items/new", Some("http://app.test/other")))
        .await;
    assert_eq!(response.location(), Some("/items/new"));
    for foreign in [
        "https://evil.example/phish",
        "//evil.example/",
        "/\\evil.example",
        "items",
        "",
    ] {
        let response = client.send(back(foreign, None)).await;
        assert_eq!(response.location(), Some("/"), "{foreign}");
        // Nor does it hide where the browser itself says the form was.
        let response = client
            .send(back(foreign, Some("http://app.test/items/new")))
            .await;
        assert_eq!(response.location(), Some("/items/new"), "{foreign}");
    }
}

#[tokio::test]
async fn json_clients_get_json_errors() {
    let (mut client, _) = client();
    client.get("/").await;
    let response = client.post_json("/items", &json!({ "title": "" })).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        response.json(),
        json!({ "error": {
            "code": "validation",
            "message": "validation failed: title: is required, second message is not sent",
            "fields": { "title": ["is required", "second message is not sent"] }
        } })
    );
    let request = testing::request(Method::GET, "/missing")
        .header("accept", "application/json")
        .body(Body::empty())
        .expect("request");
    let response = client.send(request).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(
        response.json(),
        json!({ "error": { "code": "not_found", "message": "page not found" } })
    );
    let request = testing::request(Method::GET, "/dashboard")
        .header("accept", "application/json")
        .body(Body::empty())
        .expect("request");
    assert_eq!(client.send(request).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn errors_render_the_error_component_without_leaking_detail() {
    let (mut client, _) = client();
    let response = client.get("/missing").await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    let page = assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], 404);
    assert_eq!(page.props["message"], "page not found");
    assert_eq!(page.props["site"], json!({ "name": "Test Site" }));

    let response = client.inertia_get("/boom").await;
    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response.is_inertia());
    let page = assert_inertia_component(&response, "Error");
    assert_eq!(page.props["status"], 500);
    assert_eq!(page.props["message"], "Something went wrong.");
    assert!(!response.text().contains("secret detail"));
    assert!(!client.get("/boom").await.text().contains("secret detail"));
}

#[tokio::test]
async fn flash_messages_are_shown_once() {
    let (mut client, _) = client();
    client.get("/").await;
    let response = client
        .inertia_json(Method::POST, "/items", &json!({ "title": "Hi" }))
        .await;
    assert_eq!(response.status, StatusCode::FOUND);
    assert_eq!(response.location(), Some("/"));
    let page = client.follow(&response, true).await.page();
    assert_eq!(
        page.flash,
        Some(json!({ "messages": [{ "level": "success", "message": "Item created" }] }))
    );
    assert_eq!(page.props["errors"], json!({}));
    assert!(client.inertia_get("/").await.page().flash.is_none());
}

#[tokio::test]
async fn flash_survives_a_version_mismatch() {
    let (mut client, _) = client();
    client.get("/").await;
    let response = client
        .inertia_json(Method::POST, "/items", &json!({ "title": "Hi" }))
        .await;
    let current = client.version().map(str::to_owned);
    client.set_version(Some("old-build"));
    assert_eq!(
        client.follow(&response, true).await.status,
        StatusCode::CONFLICT
    );
    client.set_version(current.as_deref());
    assert!(client.get("/").await.page().flash.is_some());
}

#[tokio::test]
async fn unauthenticated_visitors_go_to_login_and_back_to_the_intended_page() {
    let (mut client, _) = client();
    let response = client.get("/dashboard?tab=2").await;
    assert_eq!(response.status, StatusCode::FOUND);
    assert_eq!(response.location(), Some("/login"));
    assert_inertia_component(&client.follow(&response, false).await, "Auth/Login");

    let response = client.post_form("/login", &[]).await;
    assert_eq!(response.location(), Some("/dashboard?tab=2"));
    let page = assert_inertia_component(&client.follow(&response, false).await, "Dashboard");
    assert!(
        page.props["auth"]["user"].is_string(),
        "shared props see the user"
    );

    // Intended URL is consumed.
    client.post_form("/logout", &[]).await;
    assert_eq!(
        client.post_form("/login", &[]).await.location(),
        Some("/home")
    );
}

#[tokio::test]
async fn intended_url_cannot_become_an_open_redirect() {
    for path in ["//evil.example/x", "/\\evil.example/x", "//evil.example"] {
        let (mut client, _) = client();
        let Ok(request) = testing::get(path).body(Body::empty()) else {
            continue; // not even a valid request target
        };
        let response = client.send(request).await;
        assert_eq!(response.status, StatusCode::FOUND, "{path}");
        assert_eq!(response.location(), Some("/login"));
        client.follow(&response, false).await;
        let response = client.post_form("/login", &[]).await;
        assert_eq!(response.status, StatusCode::FOUND, "{path}");
        assert_eq!(
            response.location(),
            Some("/home"),
            "{path} must not be stored"
        );
    }
}

/// Second review L8: pages carry the visitor's own props, so neither the HTML shell nor
/// the Inertia page object may be stored by a shared cache.
#[tokio::test]
async fn l8_pages_are_never_publicly_cacheable() {
    let (mut client, _) = client();
    let full = client.get("/").await;
    assert_eq!(full.header("cache-control"), Some("private, no-cache"));
    let inertia = client.inertia_get("/items/new").await;
    assert_eq!(inertia.header("cache-control"), Some("private, no-cache"));
}
