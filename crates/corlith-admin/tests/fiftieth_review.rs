//! The fiftieth security review: signing out, and what a browser keeps, through the whole
//! application with sessions in the database.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::sea_query::{Expr, ExprTrait, Query, TableRef};
use corlith_db::{Backend, Db};
use corlith_http::headers::{SESSION_COOKIE, XSRF_COOKIE};
use corlith_http::session::{SESSION_TABLE, stored_id};
use serde_json::{Value, json};

/// AQ6: the site's sign-out, overtaken by another request of the browser that gave it a new
/// session, is refused with the code the site's client repeats a request for.
#[corlith_db::test]
async fn an_overtaken_sign_out_is_refused_for_its_token(db: Db) {
    let app = app_with(db.clone(), |builder| builder.database_sessions()).await;
    admin(app.context()).await;
    let mut client = sign_in(&app, "root").await;
    let id = client.cookie(SESSION_COOKIE).expect("session");
    let key = stored_id(&id.parse().expect("a session id")).to_string();

    // Another request deletes the session's row and has not committed yet: the sign-out reads
    // the session, then waits to delete it.
    let table: TableRef = match db.backend() {
        Backend::Postgres => ("tower_sessions", "session").into(),
        _ => SESSION_TABLE.into(),
    };
    let mut other = db.begin_write().await.expect("transaction");
    let deleted = other
        .execute(
            &Query::delete()
                .from_table(table)
                .and_where(Expr::col("id").eq(key))
                .to_owned(),
        )
        .await
        .expect("deleted");
    assert_eq!(deleted, 1);
    let late = tokio::spawn(async move {
        client
            .inertia_json(Method::POST, "/logout", &json!({}))
            .await
    });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!late.is_finished(), "the sign-out waits for the row");
    other.commit().await.expect("committed");

    let answer = late.await.expect("answers");
    assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", answer.text());
    assert_eq!(answer.page().props["code"], "csrf");
    assert_eq!(answer.header_all("set-cookie"), Vec::<&str>::new());
}

/// AQ7: a public page that finds out that the account's sessions were ended keeps no session,
/// and removes both cookies itself.
#[corlith_db::test]
async fn a_forced_sign_out_on_a_page_without_forms_leaves_no_cookie(db: Db) {
    let app = app_with(db, |builder| builder.database_sessions()).await;
    let alice = user(app.context(), "alice", &[]).await;
    let mut client = sign_in(&app, "alice").await;
    app.context()
        .users
        .end_sessions(&corlith_auth::testing::authorized(), alice.id)
        .await
        .expect("ended");
    let page = client.inertia_get("/").await.page();
    assert_eq!(page.props["auth"]["user"], Value::Null);
    assert!(page.clear_history, "the history is cleared by this page");
    assert_eq!(client.cookie(SESSION_COOKIE), None);
    assert_eq!(client.cookie(XSRF_COOKIE), None);
}

/// AQ8: every page of the administration is kept encrypted in the browser's history, and so is
/// every other page shown to the account, an empty front page too: it says who is signed in
/// (fifty-fifth review AV2). None is where the browser has no encryption to offer, since the
/// client could not show the page.
#[corlith_db::test]
async fn the_administration_is_encrypted_in_history(db: Db) {
    for (base, encrypted) in [
        ("https://site.example", true),
        ("http://localhost:8080", true),
        ("http://site.example", false),
    ] {
        let app = app_with(db.clone(), |builder| {
            builder.settings(|settings| settings.app.base_url = base.to_owned())
        })
        .await;
        if app
            .context()
            .users
            .find_by_username("root")
            .await
            .expect("looks")
            .is_none()
        {
            admin(app.context()).await;
        }
        let mut client = sign_in(&app, "root").await;
        for path in ["/admin", "/admin/people", "/admin/audit", "/"] {
            let page = client.inertia_get(path).await.page();
            assert_eq!(page.encrypt_history, encrypted, "{base}{path}");
        }
    }
}
