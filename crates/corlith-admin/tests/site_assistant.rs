//! The admin's page of the site assistant: who opens it, that a plan is drafted as a stream,
//! changed and carried out by the digest that was shown, and that each account sees its own. What
//! the assistant may do is the kernel's (`tests/site_assistant.rs`). Runs on every backend.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_ai::testing::{MockProvider, text_reply, tool_call};
use corlith_http::testing::TestClient;
use corlith_kernel::App;
use corlith_kernel::site_assistant::SITE_ASSISTANT_USE;
use corlith_kernel::tools::{self, Invoker, OperatorKey};
use corlith_tools::Flags;
use serde_json::{Value, json};

const PAGE: &str = "/admin/site-assistant";

async fn assisted(db: corlith_db::Db, model: &Arc<MockProvider>) -> App {
    let model = model.clone();
    app_with(db, |builder| {
        builder
            .database_sessions()
            .settings(|settings| settings.ai.site_assistant = true)
            .model_provider(model)
    })
    .await
}

async fn conversation(client: &mut TestClient) -> Value {
    page(client, PAGE, "Admin/SiteAssistant").await.props["conversation"].clone()
}

async fn post(client: &mut TestClient, action: &str, body: Value) -> StatusCode {
    let path = format!("{PAGE}/{action}");
    send(client, Method::POST, &path, body, PAGE).await.status
}

/// Ask, and read the stream to its end: its lines.
async fn ask(client: &mut TestClient, message: &str) -> Vec<Value> {
    let path = format!("{PAGE}/ask");
    let answer = send(
        client,
        Method::POST,
        &path,
        json!({ "message": message }),
        PAGE,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(answer.header("cache-control"), Some("no-store"));
    answer
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line of JSON"))
        .collect()
}

fn link(id: &str) -> Value {
    json!({ "menu": "main", "id": id, "title": format!("<b>{id}</b>"), "path": format!("/{id}") })
}

#[corlith_db::test]
async fn a_plan_is_drafted_changed_and_carried_out_in_the_admin(db: corlith_db::Db) {
    let model = Arc::new(MockProvider::new());
    let app = assisted(db, &model).await;
    let ctx = app.context();
    admin(ctx).await;
    let builder = [
        "admin.access",
        SITE_ASSISTANT_USE,
        "menus.administer",
        "content.view_published",
    ];
    role(ctx, "builder", &builder).await;
    role(ctx, "writer", &["admin.access"]).await;
    user(ctx, "bea", &["builder"]).await;
    user(ctx, "wanda", &["writer"]).await;
    let mut wanda = sign_in(&app, "wanda").await;
    assert_eq!(wanda.inertia_get(PAGE).await.status, StatusCode::FORBIDDEN);
    for action in ["ask", "remove", "move", "edit", "run", "clear"] {
        let refused = post(&mut wanda, action, json!({ "message": "x" })).await;
        assert_eq!(refused, StatusCode::FORBIDDEN, "{action}");
    }

    let mut bea = login(&app, "bea").await;
    assert_eq!(conversation(&mut bea).await["steps"], json!([]));
    for id in ["one", "two"] {
        model.push(Ok(tool_call("menu_add", link(id))));
    }
    model.push(Ok(text_reply("Two links.")));
    let lines = ask(&mut bea, "Two links").await;
    let kinds: Vec<&str> = lines
        .iter()
        .filter_map(|line| line["type"].as_str())
        .collect();
    assert_eq!(
        kinds,
        ["asking", "drafted", "asking", "drafted", "asking", "done"]
    );
    let shown = conversation(&mut bea).await;
    assert_eq!(shown["steps"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        shown["said"][1],
        json!({ "who": "model", "text": "Two links." })
    );
    let digest = shown["digest"].as_str().expect("a plan").to_owned();

    // An administrator sees their own, and cannot run hers by its digest.
    let mut root = login(&app, "root").await;
    assert_eq!(conversation(&mut root).await["steps"], json!([]));
    post(&mut root, "run", json!({ "plan": digest })).await;
    assert_eq!(conversation(&mut bea).await["digest"], json!(digest));

    // Moved, and given another title; what is refused leaves the plan as it is.
    let step = json!({ "plan": digest, "step": 2, "to": 1 });
    post(&mut bea, "move", step).await;
    let moved = conversation(&mut bea).await;
    assert!(moved["steps"][0].to_string().contains("/two"), "{moved}");
    let digest = moved["digest"].as_str().expect("a plan").to_owned();
    let wrong = json!({ "plan": digest, "step": 1, "values": { "/not_there": "x" } });
    post(&mut bea, "edit", wrong).await;
    assert_eq!(conversation(&mut bea).await["digest"], json!(digest));
    let values = json!({ "plan": digest, "step": 1, "values": { "/title": "Second" } });
    post(&mut bea, "edit", values).await;
    let edited = conversation(&mut bea).await;
    assert_ne!(edited["digest"], json!(digest));
    assert_eq!(edited["steps"][0]["destroys"], Value::Null);
    let digest = edited["digest"].as_str().expect("a plan").to_owned();

    post(&mut bea, "remove", json!({ "plan": digest, "step": 2 })).await;
    let shown = conversation(&mut bea).await;
    assert_eq!(shown["steps"].as_array().map(Vec::len), Some(1));
    // The digest of the former plan runs nothing.
    post(&mut bea, "run", json!({ "plan": digest })).await;
    let still = conversation(&mut bea).await;
    assert_eq!(still["ended"], Value::Null, "{still}");
    post(&mut bea, "run", json!({ "plan": still["digest"] })).await;
    let after = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let now = conversation(&mut bea).await;
            if now["state"] == "ready" {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("it ends");
    assert_eq!(after["ended"], "done", "{after}");
    let menu = ctx.config.get("menu.main").await.expect("read");
    let menu = json!(menu).to_string();
    assert!(menu.contains("/two") && !menu.contains("/one"), "{menu}");
    assert!(menu.contains("Second"), "{menu}");

    // A step that destroys something is not run without its own confirmation.
    let plain = Flags::default();
    let listing = json!({ "name": "old", "label": "Old", "types": ["article"] });
    let operator = Invoker::operator(&OperatorKey::testing());
    tools::run(ctx, &operator, "listing.create", listing, plain)
        .await
        .expect("a listing");
    model.push(Ok(tool_call("listing_delete", json!({ "name": "old" }))));
    model.push(Ok(text_reply("One listing.")));
    ask(&mut root, "No listing").await;
    let shown = conversation(&mut root).await;
    assert!(shown["steps"][0]["destroys"].is_string(), "{shown}");
    post(&mut root, "run", json!({ "plan": shown["digest"] })).await;
    let still = conversation(&mut root).await;
    assert_eq!(still["digest"], shown["digest"], "nothing was run");
    let confirmed = json!({ "plan": shown["digest"], "confirmed": [1] });
    post(&mut root, "run", confirmed).await;
    let ended = tokio::time::timeout(Duration::from_secs(20), async {
        while conversation(&mut root).await["ended"] == Value::Null {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    ended.await.expect("it ends");
    assert_eq!(conversation(&mut root).await["ended"], "done");

    let refused = ask(&mut bea, "  ").await;
    assert_eq!(refused[0]["type"], "error");
    assert!(refused[0]["fields"]["message"].is_array(), "{refused:?}");
    post(&mut bea, "clear", json!({})).await;
    assert_eq!(conversation(&mut bea).await["said"], json!([]));
}

/// Whether the menu leads to it.
async fn in_the_menu(client: &mut TestClient) -> bool {
    let shown = page(client, "/admin", "Admin/Dashboard").await;
    shown.props["menu"].to_string().contains(PAGE)
}

#[corlith_db::test]
async fn the_menu_leads_to_it_while_it_is_on(db: corlith_db::Db) {
    let app = assisted(db, &Arc::new(MockProvider::new())).await;
    admin(app.context()).await;
    role(app.context(), "writer", &["admin.access"]).await;
    user(app.context(), "wanda", &["writer"]).await;
    let mut root = login(&app, "root").await;
    assert!(in_the_menu(&mut root).await);
    let mut wanda = login(&app, "wanda").await;
    assert!(!in_the_menu(&mut wanda).await);
}

#[corlith_db::test]
async fn the_page_says_that_it_is_off(db: corlith_db::Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut root = login(&app, "root").await;
    assert_eq!(conversation(&mut root).await, Value::Null);
    assert!(
        !in_the_menu(&mut root).await,
        "the page explains it to who asks"
    );
    let refused = post(&mut root, "clear", json!({})).await;
    assert_eq!(refused, StatusCode::NOT_FOUND);
}
