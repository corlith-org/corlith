//! End-to-end tests of the Inertia v3 page-object features the React client relies on:
//! merged props and reset, once props, nested partial reloads, infinite scroll,
//! `sharedProps` and `preserveFragment`.

mod support;

use std::sync::atomic::Ordering;

use axum::body::Body;
use corlith_http::testing::{self, TestClient, TestResponse};
use serde_json::{Value, json};
use support::app;

fn client() -> TestClient {
    TestClient::new(app().0)
}

/// An Inertia `GET` of `path` with extra headers.
async fn visit(client: &mut TestClient, path: &str, headers: &[(&str, &str)]) -> TestResponse {
    let mut builder = testing::inertia_get(path, client.version());
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    client
        .send(builder.body(Body::empty()).expect("request"))
        .await
}

#[tokio::test]
async fn full_visits_announce_every_merge_strategy() {
    let mut client = client();
    let page = client.get("/feed").await.page();
    assert_eq!(page.merge_props, ["comments", "items.data", "posts"]);
    assert_eq!(page.prepend_props, ["messages"]);
    assert_eq!(page.deep_merge_props, ["stats"]);
    assert_eq!(page.match_props_on, ["posts.id"]);
    assert_eq!(page.props["items"], json!({ "data": [1] }));
    assert_eq!(page.shared_props, ["auth", "errors", "site"]);

    let json = visit(&mut client, "/feed", &[]).await.json();
    assert_eq!(
        json["mergeProps"],
        json!(["comments", "items.data", "posts"])
    );
    assert_eq!(json["prependProps"], json!(["messages"]));
    assert_eq!(json["deepMergeProps"], json!(["stats"]));
    assert_eq!(json["matchPropsOn"], json!(["posts.id"]));
}

#[tokio::test]
async fn partial_reloads_carry_merge_labels_only_for_selected_props_and_reset_drops_them() {
    let mut client = client();
    client.get("/feed").await;
    let partial = [
        ("x-inertia-partial-component", "Feed"),
        ("x-inertia-partial-data", "posts,stats"),
    ];
    let json = visit(&mut client, "/feed?page=2", &partial).await.json();
    assert_eq!(json["props"]["posts"], json!([{ "id": 20 }]));
    assert_eq!(json["mergeProps"], json!(["posts"]));
    assert_eq!(json["deepMergeProps"], json!(["stats"]));
    assert!(json.get("prependProps").is_none());
    assert_eq!(json["matchPropsOn"], json!(["posts.id"]));

    // The client sends reset paths in both headers; the prop comes back unlabelled.
    let reset = [
        ("x-inertia-partial-component", "Feed"),
        ("x-inertia-partial-data", "posts,stats"),
        ("x-inertia-reset", "posts"),
    ];
    let json = visit(&mut client, "/feed?page=2", &reset).await.json();
    assert_eq!(json["props"]["posts"], json!([{ "id": 20 }]));
    assert!(json.get("mergeProps").is_none(), "{json}");
    assert!(json.get("matchPropsOn").is_none());
    assert_eq!(json["deepMergeProps"], json!(["stats"]));

    // Reset without a partial reload of this component is ignored.
    let json = visit(&mut client, "/feed", &[("x-inertia-reset", "posts")])
        .await
        .json();
    assert!(
        json["mergeProps"]
            .as_array()
            .expect("labels")
            .contains(&json!("posts"))
    );
}

#[tokio::test]
async fn nested_partial_reload_paths() {
    let mut client = client();
    client.get("/feed").await;
    let json = visit(
        &mut client,
        "/feed",
        &[
            ("x-inertia-partial-component", "Feed"),
            ("x-inertia-partial-data", "user.permissions"),
            ("x-inertia-partial-except", "user.permissions.delete"),
        ],
    )
    .await
    .json();
    let keys: Vec<&String> = json["props"].as_object().expect("props").keys().collect();
    assert_eq!(keys, ["errors", "user"]);
    assert_eq!(
        json["props"]["user"],
        json!({ "permissions": { "edit": true } })
    );

    let json = visit(
        &mut client,
        "/feed",
        &[
            ("x-inertia-partial-component", "Feed"),
            (
                "x-inertia-partial-except",
                "user.teams,posts,stats,messages,items,comments,plans,rates",
            ),
        ],
    )
    .await
    .json();
    assert_eq!(
        json["props"]["user"],
        json!({ "name": "Ada", "permissions": { "edit": true, "delete": false } })
    );
    assert!(json["props"].get("posts").is_none());
}

#[tokio::test]
async fn once_props_are_sent_once_and_announced_with_expiry() {
    let (router, probes) = app();
    let mut client = TestClient::new(router);
    let calls = || probes.once_calls.load(Ordering::SeqCst);
    let before = calls();
    let page = client.get("/feed").await.page();
    assert_eq!(page.props["plans"], json!(["basic", "pro"]));
    assert_eq!(page.once_props["plans"].prop, "plans");
    assert_eq!(page.once_props["plans"].expires_at, None);
    assert_eq!(page.once_props["rates"].expires_at, Some(4_102_444_800_000));
    assert_eq!(calls(), before + 1);

    // The client lists what it holds: the value is skipped but still announced.
    let json = visit(
        &mut client,
        "/feed",
        &[("x-inertia-except-once-props", "plans,rates")],
    )
    .await
    .json();
    assert!(json["props"].get("plans").is_none() && json["props"].get("rates").is_none());
    assert_eq!(
        json["onceProps"]["plans"],
        json!({ "prop": "plans", "expiresAt": null })
    );
    assert_eq!(
        json["onceProps"]["rates"]["expiresAt"],
        4_102_444_800_000_u64
    );
    assert_eq!(calls(), before + 1, "not evaluated again");

    // A partial reload that asks for it gets it, whatever the header says.
    let json = visit(
        &mut client,
        "/feed",
        &[
            ("x-inertia-partial-component", "Feed"),
            ("x-inertia-partial-data", "plans"),
            ("x-inertia-except-once-props", "plans"),
        ],
    )
    .await
    .json();
    assert_eq!(json["props"]["plans"], json!(["basic", "pro"]));
    assert_eq!(calls(), before + 2);

    // A plain browser visit never skips (it has nothing yet).
    let request = testing::get("/feed")
        .header("x-inertia-except-once-props", "plans")
        .body(Body::empty())
        .expect("request");
    let page = client.send(request).await.page();
    assert!(page.props.contains_key("plans"));
}

#[tokio::test]
async fn infinite_scroll_pages_follow_the_merge_intent() {
    let mut client = client();
    let page = client.get("/feed?page=3").await.page();
    let meta = &page.scroll_props["items"];
    assert_eq!(
        (meta.previous_page, meta.current_page, meta.next_page),
        (Some(2), 3, Some(4))
    );
    assert_eq!(meta.page_name, "page");
    assert!(!meta.reset);

    let scroll = |intent: &'static str| {
        [
            ("x-inertia-partial-component", "Feed"),
            ("x-inertia-partial-data", "items"),
            ("x-inertia-infinite-scroll-merge-intent", intent),
        ]
    };
    let json = visit(&mut client, "/feed?page=2", &scroll("prepend"))
        .await
        .json();
    assert_eq!(json["prependProps"], json!(["items.data"]));
    assert!(json.get("mergeProps").is_none());
    assert_eq!(json["props"]["items"], json!({ "data": [2] }));
    assert_eq!(
        json["scrollProps"]["items"],
        json!({ "pageName": "page", "previousPage": 1, "nextPage": 3, "currentPage": 2, "reset": false })
    );

    let json = visit(&mut client, "/feed?page=4", &scroll("append"))
        .await
        .json();
    assert_eq!(json["mergeProps"], json!(["items.data"]));

    let mut reset = scroll("append").to_vec();
    reset.push(("x-inertia-reset", "items"));
    let json = visit(&mut client, "/feed?page=1", &reset).await.json();
    assert_eq!(json["scrollProps"]["items"]["reset"], true);
    assert!(json.get("mergeProps").is_none());
    assert_eq!(json["scrollProps"]["items"]["previousPage"], Value::Null);
}

#[tokio::test]
async fn preserve_fragment_and_shared_keys() {
    let mut client = client();
    assert!(client.get("/section").await.page().preserve_fragment);
    let json = visit(&mut client, "/section", &[]).await.json();
    assert_eq!(json["preserveFragment"], true);
    assert_eq!(json["sharedProps"], json!(["auth", "errors", "site"]));
    let json = visit(&mut client, "/feed", &[]).await.json();
    assert!(json.get("preserveFragment").is_none());

    // Shared keys filtered out of a partial reload are not announced.
    let json = visit(
        &mut client,
        "/feed",
        &[
            ("x-inertia-partial-component", "Feed"),
            ("x-inertia-partial-data", "posts"),
        ],
    )
    .await
    .json();
    assert_eq!(json["sharedProps"], json!(["errors"]));
}
