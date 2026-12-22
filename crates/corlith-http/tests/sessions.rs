//! The database session store, end to end, on the backend `TEST_DATABASE_URL` selects.

mod support;

use std::time::Duration;

use corlith_db::sea_query::{Expr, Func, Query, TableRef};
use corlith_db::{Backend, Db};
use corlith_http::headers::SESSION_COOKIE;
use corlith_http::session::{self, SESSION_TABLE};
use corlith_http::testing::TestClient;
use serde_json::json;
use support::{Options, app_with_store};
use tower_sessions::SessionStore;
use tower_sessions::cookie::time::{Duration as TimeDuration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::ExpiredDeletion;

/// Where each backend's store keeps its rows.
fn table(db: &Db) -> TableRef {
    match db.backend() {
        Backend::Postgres => ("tower_sessions", "session").into(),
        _ => SESSION_TABLE.into(),
    }
}

async fn rows(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::val(1)))
                .from(table(db))
                .to_owned(),
        )
        .await
        .expect("counts");
    count
}

#[corlith_db::test]
async fn sessions_persist_in_the_database(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    // Creating the table again is harmless.
    session::store_for(&db).await.expect("idempotent");
    let expected = match db.backend() {
        Backend::Postgres => "Postgres",
        Backend::MySql | Backend::MariaDb => "MySql",
        Backend::Sqlite => "Sqlite",
    };
    assert!(format!("{store:?}").starts_with(expected), "{store:?}");
    if db.backend() != Backend::Postgres {
        // In the application's own database (on MySQL: not a separate schema).
        assert!(db.table_exists(SESSION_TABLE).await.expect("looks"));
    }
    let cleanup = session::spawn_cleanup(store.clone(), Duration::from_secs(60));

    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/plain").await;
    assert_eq!(rows(&db).await, 0, "a page without forms stores no session");
    client.get("/").await;
    assert_eq!(rows(&db).await, 1);
    let anonymous = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    client.post_form("/login", &[]).await;
    let user = client.get("/me").await.json()["user"].clone();
    assert!(user.is_string());
    assert_ne!(client.cookie(SESSION_COOKIE), Some(anonymous.as_str()));
    assert_eq!(
        rows(&db).await,
        1,
        "the pre-login session was deleted when the id cycled"
    );

    // A second app over the same database sees the same session.
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut other = TestClient::new(router);
    other.set_cookie(
        SESSION_COOKIE,
        client.cookie(SESSION_COOKIE).expect("session"),
    );
    assert_eq!(other.get("/me").await.json(), json!({ "user": user }));

    // Expired sessions are not loaded and are swept; live ones stay.
    let mut expired = Record {
        id: Id::default(),
        data: Default::default(),
        expiry_date: OffsetDateTime::now_utc() - TimeDuration::minutes(5),
    };
    store.create(&mut expired).await.expect("creates");
    assert_eq!(rows(&db).await, 2);
    assert!(store.load(&expired.id).await.expect("loads").is_none());
    store.delete_expired().await.expect("sweeps");
    assert_eq!(rows(&db).await, 1);
    store
        .delete(&expired.id)
        .await
        .expect("deleting twice is fine");

    cleanup.abort();
}

/// Third review T11: the session table holds a digest of each session id, never the
/// cookie value itself, so reading the database does not yield a usable session.
#[corlith_db::test]
async fn session_ids_are_not_stored_in_plain_text(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/").await;
    client.post_form("/login", &[]).await;
    let cookie = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let stored: Vec<(String,)> = db
        .fetch_all(&Query::select().column("id").from(table(&db)).to_owned())
        .await
        .expect("ids");
    assert!(!stored.is_empty());
    assert!(
        stored.iter().all(|(id,)| id != &cookie),
        "the cookie value is not in the table"
    );
    let id: Id = cookie.parse().expect("a session id");
    let key = session::stored_id(&id).to_string();
    assert!(
        stored.iter().any(|(id,)| id == &key),
        "stored under its digest"
    );
    // ...and the session still works.
    assert!(client.get("/me").await.json()["user"].is_string());
    assert_eq!(
        store
            .load(&id)
            .await
            .expect("loads")
            .map(|record| record.id),
        Some(id)
    );
}
