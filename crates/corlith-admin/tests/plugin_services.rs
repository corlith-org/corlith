//! What the admin shows and does of the services plugins use: whose schedules the jobs page
//! lists, the personal data page, and the roles plugins gave an account.

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;

use axum::http::{Method, StatusCode};
use common_clerk::{done, hire, id};
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::App;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::disable;
use corlith_kernel::plugin_mail_jobs::each_minute;
use serde_json::{Value, json};

const PERSONAL: &str = "/admin/people/personal-data";

async fn site(db: Db) -> App {
    let app = common::app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    common::admin(app.context()).await;
    hire(app.context(), "clerk").await;
    app
}

async fn nightly(client: &mut TestClient) -> Value {
    let page = common::page(client, "/admin/jobs", "Admin/Jobs/Index").await;
    let rows = page.props["schedules"].as_array().expect("rows").clone();
    let own = "module:kernel/kernel.jobs_prune";
    let own = rows
        .iter()
        .find(|row| row["name"] == own)
        .expect("the site's");
    assert_eq!(own["package"], Value::Null);
    let mut theirs = rows
        .into_iter()
        .filter(|row| row["name"] == "package:clerk/nightly");
    let row = theirs.next().expect("the plugin's");
    assert_eq!(theirs.next(), None, "listed once");
    assert_eq!(row["package"], "clerk");
    row
}

#[corlith_db::test]
async fn a_plugins_schedule_is_shown_as_the_plugins(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut client = common::login(&app, "root").await;
    // Before the scheduler first looked, and after.
    let row = nightly(&mut client).await;
    assert_eq!(
        (&row["registered"], &row["next_at"]),
        (&json!(true), &Value::Null)
    );
    each_minute(ctx).await.expect("runs");
    let row = nightly(&mut client).await;
    assert_eq!(row["registered"], json!(true));
    assert!(row["next_at"].is_string());
    disable(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("disables");
    assert_eq!(nightly(&mut client).await["registered"], json!(false));
}

#[corlith_db::test]
async fn personal_data_is_shown_and_erased_by_who_may(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let put =
        json!({"do": "put", "in": "orders", "id": "1", "value": {"email": "ann@example.com"}});
    done(ctx, "clerk", put).await;
    let body = json!({"email": "ann@example.com"});
    let export = format!("{PERSONAL}/export");
    let erase = format!("{PERSONAL}/erase");

    common::role(ctx, "viewer", &["admin.access", "user.view"]).await;
    common::user(ctx, "vera", &["viewer"]).await;
    let mut viewer = common::login(&app, "vera").await;
    assert_eq!(
        viewer.inertia_get(PERSONAL).await.status,
        StatusCode::FORBIDDEN
    );
    for path in [&export, &erase] {
        let refused = viewer.inertia_json(Method::POST, path, &body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
    }
    // Signed in, but not asked again who they are.
    let mut unproven = common::sign_in(&app, "root").await;
    for path in [&export, &erase] {
        let refused = unproven.inertia_json(Method::POST, path, &body).await;
        assert!(refused.status.is_redirection(), "{}", refused.status);
    }
    let get = json!({"do": "get", "in": "orders", "id": "1"});
    assert_ne!(done(ctx, "clerk", get.clone()).await, Value::Null);

    let mut root = common::login(&app, "root").await;
    let page = common::page(&mut root, PERSONAL, "Admin/People/PersonalData").await;
    assert_eq!(page.props["found"], Value::Null);
    let shown = root.inertia_json(Method::POST, &export, &body).await;
    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(shown.headers["cache-control"], "no-store");
    let props = &shown.page().props;
    assert_eq!(props["email"], "ann@example.com");
    assert_eq!(props["found"]["records"][0]["plugin"], "clerk");
    let erased = root.inertia_json(Method::POST, &erase, &body).await;
    assert!(erased.status.is_redirection());
    assert_eq!(done(ctx, "clerk", get).await, Value::Null);

    // What is left stays on the page, with why.
    let put = json!({"do": "put", "in": "seats", "id": "1", "value": {"for": "ann@example.com"}});
    done(ctx, "clerk", put).await;
    let left = root.inertia_json(Method::POST, &erase, &body).await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(
        left.page().props["erased"]["unreached"],
        json!([{"plugin": "clerk", "why": "records_name_them", "collection": "seats"}])
    );
}
