//! The database session store, end to end, on the backend `TEST_DATABASE_URL` selects.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use async_trait::async_trait;
use axum::http::StatusCode;
use corlith_db::sea_query::{Expr, Func, Query, TableRef};
use corlith_db::{Backend, Db};
use corlith_http::headers::{SESSION_COOKIE, XSRF_COOKIE};
use corlith_http::session::{self, SESSION_TABLE};
use corlith_http::testing::{TestClient, TestResponse};
use serde_json::{Value, json};
use support::{Options, app_with_store};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tower_sessions::SessionStore;
use tower_sessions::cookie::time::{Duration as TimeDuration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, ExpiredDeletion};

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

/// Whether there is a row for session `id`, ended or not.
async fn stored(db: &Db, id: &Id) -> bool {
    let key = session::stored_id(id).to_string();
    db.fetch_optional::<(String,)>(
        &Query::select()
            .column("id")
            .from(table(db))
            .and_where(corlith_db::sea_query::ExprTrait::eq(Expr::col("id"), key))
            .to_owned(),
    )
    .await
    .expect("looks")
    .is_some()
}

/// Sixty-third review BD3: a request that left the browser before the answer to a sign-in came
/// names the session from before it. Whatever it asks for, its answer says nothing about the
/// cookies the sign-in has given: the browser stays signed in, and its forms are accepted.
#[corlith_db::test]
async fn a_request_that_a_sign_in_overtook_leaves_the_new_session_alone(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut browser = TestClient::new(router);
    browser.get("/items/new").await;
    let under_way = browser.clone();
    browser.post_form("/login", &[]).await;
    let session = browser.cookie(SESSION_COOKIE).expect("session").to_owned();
    // A page without forms, one that starts a session for its form, one that asks who it is.
    for path in ["/plain", "/items/new", "/me", "/missing"] {
        let answer = under_way.clone().get(path).await;
        assert_eq!(
            answer.header_all("set-cookie"),
            Vec::<&str>::new(),
            "{path}"
        );
    }
    assert_eq!(
        under_way.clone().get("/me").await.json(),
        json!({ "user": null }),
        "the session from before names nobody"
    );
    // The sign-in sent twice: the second one has no token any more, and its refusal starts nothing.
    let twice = under_way.clone().post_form("/login", &[]).await;
    assert_eq!(twice.status, StatusCode::FORBIDDEN);
    assert_eq!(twice.header_all("set-cookie"), Vec::<&str>::new());
    assert_eq!(browser.cookie(SESSION_COOKIE), Some(session.as_str()));
    assert!(browser.get("/me").await.json()["user"].is_string());
    assert_eq!(browser.post_form("/echo", &[]).await.status, StatusCode::OK);

    // Signed out of, a session is dropped by whoever still names it, as before.
    let mut left_over = browser.clone();
    browser.post_form("/logout", &[]).await;
    left_over.get("/plain").await;
    assert_eq!(left_over.cookie(SESSION_COOKIE), None);
    assert_eq!(left_over.cookie(XSRF_COOKIE), None);
}

/// Sixty-ninth review BJ9: the same where somebody was signed in and the first step of another
/// account's sign-in ended that.
#[corlith_db::test]
async fn a_request_that_a_first_step_overtook_leaves_the_pending_session_alone(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut browser = TestClient::new(router);
    browser.get("/items/new").await;
    browser.post_form("/login", &[]).await;
    let under_way = browser.clone();
    browser.post_form("/login/first-step", &[]).await;
    assert_ne!(
        browser.cookie(SESSION_COOKIE),
        under_way.cookie(SESSION_COOKIE)
    );
    for path in ["/plain", "/items/new", "/me", "/missing"] {
        let answer = under_way.clone().get(path).await;
        assert_eq!(
            answer.header_all("set-cookie"),
            Vec::<&str>::new(),
            "{path}"
        );
    }
    for mut client in [under_way, browser.clone()] {
        let user = client.get("/me").await.json();
        assert_eq!(user, json!({ "user": null }), "nobody is signed in");
    }
    // The pending session is there, and takes the next step's form.
    assert_eq!(browser.post_form("/echo", &[]).await.status, StatusCode::OK);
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
    let before: Id = anonymous.parse().expect("a session id");
    assert!(
        !stored(&db, &before).await,
        "the pre-login session was deleted when the id cycled"
    );
    // What is left of it says that it was replaced (sixty-third review BD3).
    assert_eq!(rows(&db).await, 2);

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
    assert_eq!(rows(&db).await, 3);
    assert!(store.load(&expired.id).await.expect("loads").is_none());
    store.delete_expired().await.expect("sweeps");
    assert_eq!(rows(&db).await, 2);
    assert!(!stored(&db, &expired.id).await, "swept");
    store
        .delete(&expired.id)
        .await
        .expect("deleting twice is fine");

    cleanup.abort();
}

/// Sixty-eighth review BI8: the sessions of an account are looked for among a bounded number of
/// the site's, and whether those were all is said.
#[corlith_db::test]
async fn bi8_looking_for_an_accounts_sessions_is_bounded(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let user = uuid::Uuid::now_v7();
    for _ in 0..3 {
        let mut record = Record {
            id: Id::default(),
            data: [("corlith.user_id".to_owned(), json!(user))].into(),
            expiry_date: OffsetDateTime::now_utc() + TimeDuration::minutes(5),
        };
        store.create(&mut record).await.expect("creates");
    }
    for (most, found, complete) in [(0, 0, false), (2, 2, false), (3, 3, true), (1000, 3, true)] {
        let (sessions, all) = session::stored_sessions(&db, user, "marker", most)
            .await
            .expect("looked");
        assert_eq!((sessions.len(), all), (found, complete), "{most}");
    }
}

/// An account's sessions are found by whose they are: neither the visitors' nor other accounts'
/// count towards the bound. A row an earlier version wrote, which does not say there whose it is,
/// is found as well, and says so once its browser comes again.
#[corlith_db::test]
async fn an_accounts_sessions_are_found_among_many(db: Db) {
    use corlith_db::sea_query::ExprTrait;

    let store = session::store_for(&db).await.expect("store");
    // The column is there already the second time.
    session::store_for(&db).await.expect("again");
    let (ann, bob) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let record = |data: Value| Record {
        id: Id::default(),
        data: serde_json::from_value(data).expect("a map"),
        expiry_date: OffsetDateTime::now_utc() + TimeDuration::minutes(5),
    };
    for _ in 0..5 {
        for data in [json!({}), json!({ "corlith.user_id": bob })] {
            store.create(&mut record(data)).await.expect("creates");
        }
    }
    let mut hers = record(json!({ "corlith.user_id": ann, "corlith.signed_in_at": 1_700_000_000 }));
    store.create(&mut hers).await.expect("creates");
    let key = session::stored_id(&hers.id).to_string();
    let look = async |most| {
        session::stored_sessions(&db, ann, "marker", most)
            .await
            .expect("looked")
    };
    let (found, complete) = look(1).await;
    assert!(complete);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].key, key);
    let at = found[0].signed_in_at.expect("kept");
    assert_eq!(at.timestamp(), 1_700_000_000);

    // As an earlier version left it, among others of the kind.
    let forget = Query::update()
        .table(table(&db))
        .value("user_id", None::<String>)
        .to_owned();
    db.execute(&forget).await.expect("forgets");
    assert_eq!(look(1_000).await.0.len(), 1);
    assert!(!look(3).await.1, "too many to look at");
    store.save(&hers).await.expect("saves");
    let (whose,): (Option<String>,) = db
        .fetch_one(
            &Query::select()
                .column("user_id")
                .from(table(&db))
                .and_where(Expr::col("id").eq(key))
                .to_owned(),
        )
        .await
        .expect("reads");
    assert_eq!(whose, Some(ann.to_string()));

    // Signing out, or somebody else signing in, changes whose it is with what it holds.
    hers.data = [("corlith.user_id".to_owned(), json!(bob))].into();
    store.save(&hers).await.expect("saves");
    assert!(look(1_000).await.0.is_empty());
}

/// A site that ran an earlier version has the table without our column: it is added once, with its
/// index, whichever process comes first, and the sessions stay.
#[corlith_db::test]
async fn the_owner_column_is_added_to_a_table_that_is_there(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let mut record = Record {
        id: Id::default(),
        data: Default::default(),
        expiry_date: OffsetDateTime::now_utc() + TimeDuration::minutes(5),
    };
    store.create(&mut record).await.expect("creates");
    let earlier: [&str; 2] = match db.backend() {
        Backend::Postgres => [
            "DROP INDEX tower_sessions.session_user_id_idx",
            "ALTER TABLE tower_sessions.session DROP COLUMN user_id",
        ],
        Backend::MySql | Backend::MariaDb => [
            "DROP INDEX session_user_id_idx ON tower_sessions",
            "ALTER TABLE tower_sessions DROP COLUMN user_id",
        ],
        Backend::Sqlite => [
            "DROP INDEX session_user_id_idx",
            "ALTER TABLE tower_sessions DROP COLUMN user_id",
        ],
    };
    for sql in earlier {
        corlith_db::testing::execute_raw(&db, sql).await.expect(sql);
    }
    let (first, second) = tokio::join!(session::store_for(&db), session::store_for(&db));
    first.expect("the one");
    let store = second.expect("the other");
    assert!(store.load(&record.id).await.expect("loads").is_some());
    store.save(&record).await.expect("saves");
    assert_eq!(rows(&db).await, 1);
}

/// A new session never takes the place of one that has its id: it gets another, and says so.
#[corlith_db::test]
async fn a_new_session_leaves_one_with_its_id_alone(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let id = Id::default();
    let record = |of: &str| Record {
        id,
        data: [("of".to_owned(), json!(of))].into(),
        expiry_date: OffsetDateTime::now_utc() + TimeDuration::minutes(5),
    };
    let (mut first, mut second) = (record("first"), record("second"));
    store.create(&mut first).await.expect("creates");
    store.create(&mut second).await.expect("creates");
    assert_eq!(first.id, id);
    assert_ne!(second.id, id);
    for kept in [&first, &second] {
        let loaded = store.load(&kept.id).await.expect("loads").expect("there");
        assert_eq!((loaded.id, &loaded.data), (kept.id, &kept.data));
    }
    assert_eq!(rows(&db).await, 2);
}

/// Sixty-first review BB1: a visitor who goes away while the session is read, made or written
/// costs nobody a wait. On MySQL and MariaDB the statement runs to its end in a task of its own,
/// which only the database layer does: on the raw pool the cut would reach the driver, and the
/// connection would be asked, for up to five seconds, and closed (sixty-fourth review BE1).
#[tokio::test]
async fn a_session_statement_cut_off_gives_its_place_back_at_once() {
    let url = corlith_db::testing::test_database_url().expect("a test database URL");
    let database = corlith_db::testing::TestDatabase::create_sized(&url, 1)
        .await
        .expect("database");
    let db = database.db();
    let store = session::store_for(&db).await.expect("store");
    let mysql = db.dialect() == corlith_db::Dialect::MySql;
    let connection = || async {
        if !mysql {
            db.ping().await.expect("answers");
            return 0;
        }
        let none = std::iter::empty::<corlith_db::sea_query::Value>();
        let id = corlith_db::frag(db.dialect(), "CAST(CONNECTION_ID() AS SIGNED)", none);
        let id = Query::select().expr(id.expect("sql")).to_owned();
        let (id,): (i64,) = db.fetch_one(&id).await.expect("the connection's number");
        id
    };
    let mut record = Record {
        id: Id::default(),
        data: [("text".to_owned(), json!("long ".repeat(5_000)))].into(),
        expiry_date: OffsetDateTime::now_utc() + TimeDuration::minutes(5),
    };
    store.create(&mut record).await.expect("creates");
    // Cuts that left the connection in place: all but those while the pool hands it out.
    let mut kept = 0;
    for what in ["load", "save", "create", "delete", "delete_expired"] {
        for waits in 0.. {
            assert!(waits < 100, "{what} never ends");
            let before = connection().await;
            // The connection is back at rest: the work waits for its own statements only.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut new = Record {
                id: Id::default(),
                ..record.clone()
            };
            let work = async {
                match what {
                    "load" => store.load(&record.id).await.map(drop),
                    "save" => store.save(&record).await,
                    "create" => store.create(&mut new).await,
                    "delete" => store.delete(&Id::default()).await,
                    _ => store.delete_expired().await,
                }
            };
            let done = {
                let mut work = std::pin::pin!(work);
                let mut waited = 0;
                std::future::poll_fn(|context| match work.as_mut().poll(context) {
                    Poll::Ready(outcome) => Poll::Ready(Some(outcome)),
                    Poll::Pending if waited == waits => Poll::Ready(None),
                    Poll::Pending => {
                        waited += 1;
                        Poll::Pending
                    }
                })
                .await
            };
            let after = tokio::time::timeout(Duration::from_secs(4), connection())
                .await
                .unwrap_or_else(|_| panic!("{what}, cut off at wait {waits}: its place is held"));
            kept += usize::from(done.is_none() && before == after);
            assert_eq!(
                db.closed_connections(),
                0,
                "{what}, cut off at wait {waits}: {before}, then {after}"
            );
            if let Some(outcome) = done {
                assert_eq!(before, after, "{what}: another connection");
                outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
                break;
            }
        }
    }
    assert!(kept > 0 || !mysql, "every cut cost a connection");
    let loaded = store.load(&record.id).await.expect("loads").expect("there");
    assert_eq!(loaded.data, record.data);
    database.drop_database().await.expect("dropped");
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

/// A store that stops one request at its next save or delete until it is let go, and whose
/// deletes fail on demand.
#[derive(Debug, Clone)]
struct Held<S> {
    store: S,
    at: Arc<Gate>,
}

#[derive(Debug, Default)]
struct Gate {
    save: AtomicBool,
    delete: AtomicBool,
    arrived: Notify,
    go: Notify,
    deletes_fail: AtomicBool,
}

impl<S> Held<S> {
    fn new(store: S) -> Self {
        Self {
            store,
            at: Arc::default(),
        }
    }

    async fn stop(&self, at: &AtomicBool) {
        if at.swap(false, Ordering::SeqCst) {
            self.at.arrived.notify_one();
            self.at.go.notified().await;
        }
    }
}

#[async_trait]
impl<S: SessionStore> SessionStore for Held<S> {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        self.store.create(record).await
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        self.stop(&self.at.save).await;
        self.store.save(record).await
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        self.store.load(id).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.stop(&self.at.delete).await;
        if self.at.deletes_fail.load(Ordering::SeqCst) {
            return Err(session_store::Error::Backend("the store is down".into()));
        }
        self.store.delete(id).await
    }
}

/// Make `request` with a copy of `client` and return once it waits at `at`.
async fn stopped<F>(gate: &Gate, at: &AtomicBool, request: F) -> JoinHandle<TestResponse>
where
    F: Future<Output = TestResponse> + Send + 'static,
{
    at.store(true, Ordering::SeqCst);
    let running = tokio::spawn(request);
    tokio::time::timeout(Duration::from_secs(30), gate.arrived.notified())
        .await
        .expect("the request reaches the store");
    running
}

async fn released(gate: &Gate, running: JoinHandle<TestResponse>) -> TestResponse {
    gate.go.notify_one();
    running.await.expect("answers")
}

async fn user(client: &mut TestClient) -> Value {
    client.get("/me").await.json()["user"].clone()
}

fn id_of(client: &TestClient) -> Id {
    let cookie = client.cookie(SESSION_COOKIE).expect("a session");
    cookie.parse().expect("a session id")
}

/// Forty-eighth review AO1, on `store`: requests that read a session and answer after it ended.
async fn an_ended_session_stays_ended<S: SessionStore + Clone>(store: S) {
    let store = Held::new(store);
    let gate = Arc::clone(&store.at);
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);

    // A page, and an answer that repeats a lost token cookie.
    for (late_path, lost_token) in [("/items/new", false), ("/me", true)] {
        for ending in ["/logout", "/login"] {
            let what = format!("{late_path} after {ending}");
            client.get("/items/new").await;
            client.post_form("/login", &[]).await;
            client.get("/items/new").await;
            let ended = id_of(&client);
            assert!(user(&mut client).await.is_string(), "{what}");

            let mut beside = client.clone();
            if lost_token {
                beside.remove_cookie(XSRF_COOKIE);
            }
            let late = stopped(
                &gate,
                &gate.save,
                async move { beside.get(late_path).await },
            )
            .await;
            client.post_form(ending, &[]).await;
            let now = id_of(&client);
            assert_ne!(now, ended, "{what}");

            let answer = released(&gate, late).await;
            assert_eq!(answer.status, StatusCode::OK, "{what}: the page is right");
            assert!(!answer.body.is_empty(), "{what}");
            assert_eq!(
                answer.header_all("set-cookie"),
                Vec::<&str>::new(),
                "{what}"
            );
            assert!(
                store.load(&ended).await.expect("loads").is_none(),
                "{what}: the session is back"
            );
            // The session the browser has now is untouched, and its forms work.
            assert!(store.load(&now).await.expect("loads").is_some(), "{what}");
            assert_eq!(user(&mut client).await.is_string(), ending == "/login");
            let sent = client.post_form("/echo", &[]).await;
            assert_eq!(sent.status, StatusCode::OK, "{what}");
        }
    }

    // A second sign-out that began before the first, once someone has signed in again.
    client.post_form("/login", &[]).await;
    let mut beside = client.clone();
    let late = stopped(&gate, &gate.delete, async move {
        beside.post_form("/logout", &[]).await
    })
    .await;
    client.post_form("/logout", &[]).await;
    client.get("/items/new").await;
    client.post_form("/login", &[]).await;
    let answer = released(&gate, late).await;
    assert_eq!(answer.status, StatusCode::FOUND);
    assert_eq!(answer.header_all("set-cookie"), Vec::<&str>::new());
    assert!(user(&mut client).await.is_string(), "signed in again");
}

#[tokio::test]
async fn an_ended_session_stays_ended_in_memory() {
    an_ended_session_stays_ended(session::MemoryStore::default()).await;
}

#[corlith_db::test]
async fn an_ended_session_stays_ended_in_the_database(db: Db) {
    an_ended_session_stays_ended(session::store_for(&db).await.expect("store")).await;
}

/// Without a sign-out in between, a request that answers late renews the session as ever.
#[corlith_db::test]
async fn a_late_answer_of_a_living_session_renews_it(db: Db) {
    let store = Held::new(session::store_for(&db).await.expect("store"));
    let gate = Arc::clone(&store.at);
    let (router, _) = app_with_store(Options::default(), store);
    let mut client = TestClient::new(router);
    client.get("/items/new").await;
    client.post_form("/login", &[]).await;
    let mut beside = client.clone();
    let late = stopped(
        &gate,
        &gate.save,
        async move { beside.get("/items/new").await },
    )
    .await;
    client.get("/items/new").await;
    let answer = released(&gate, late).await;
    assert_eq!(answer.header_all("set-cookie").len(), 2);
    assert!(user(&mut client).await.is_string());
}

/// Forty-eighth review AO2, on `store`: when the store cannot delete the session, signing out
/// fails and says so, the browser stays signed in, and trying again works.
async fn a_sign_out_that_fails_can_be_repeated<S: SessionStore + Clone>(store: S) {
    let store = Held::new(store);
    let gate = Arc::clone(&store.at);
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/items/new").await;
    let anonymous = id_of(&client);

    // A sign-in that fails leaves the session it began with.
    gate.deletes_fail.store(true, Ordering::SeqCst);
    let failed = client.post_form("/login", &[]).await;
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failed.header_all("set-cookie"), Vec::<&str>::new());
    assert!(store.load(&anonymous).await.expect("loads").is_some());
    gate.deletes_fail.store(false, Ordering::SeqCst);
    client.post_form("/login", &[]).await;
    let signed_in = id_of(&client);

    gate.deletes_fail.store(true, Ordering::SeqCst);
    let failed = client.post_form("/logout", &[]).await;
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failed.header_all("set-cookie"), Vec::<&str>::new());
    assert_eq!(id_of(&client), signed_in);
    assert!(user(&mut client).await.is_string(), "still signed in");

    gate.deletes_fail.store(false, Ordering::SeqCst);
    let again = client.post_form("/logout", &[]).await;
    assert_eq!(again.status, StatusCode::FOUND);
    assert!(user(&mut client).await.is_null());
    assert!(store.load(&signed_in).await.expect("loads").is_none());
}

#[tokio::test]
async fn a_sign_out_that_fails_in_memory_can_be_repeated() {
    a_sign_out_that_fails_can_be_repeated(session::MemoryStore::default()).await;
}

#[corlith_db::test]
async fn a_sign_out_that_fails_in_the_database_can_be_repeated(db: Db) {
    a_sign_out_that_fails_can_be_repeated(session::store_for(&db).await.expect("store")).await;
}

/// Fiftieth review AQ6, on `store`: a sign-in in another tab ends the session a sign-out had
/// read. The sign-out says that it did nothing, and sent once more it signs the browser out.
async fn a_sign_out_that_loses_to_a_sign_in_says_so<S: SessionStore + Clone>(store: S) {
    let store = Held::new(store);
    let gate = Arc::clone(&store.at);
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/items/new").await;
    client.post_form("/login", &[]).await;
    let mut beside = client.clone();
    let late = stopped(&gate, &gate.delete, async move {
        beside.post_form("/sign-out", &[]).await
    })
    .await;
    client.post_form("/login", &[]).await;
    let answer = released(&gate, late).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN, "dropped in silence");
    assert_eq!(answer.header_all("set-cookie"), Vec::<&str>::new());
    assert!(user(&mut client).await.is_string());

    // What the site's client does with that refusal.
    let signed_in = id_of(&client);
    let again = client.post_form("/sign-out", &[]).await;
    assert_eq!(again.status, StatusCode::FOUND);
    assert!(user(&mut client).await.is_null());
    assert!(store.load(&signed_in).await.expect("loads").is_none());
}

#[tokio::test]
async fn a_sign_out_that_loses_to_a_sign_in_in_memory_says_so() {
    a_sign_out_that_loses_to_a_sign_in_says_so(session::MemoryStore::default()).await;
}

#[corlith_db::test]
async fn a_sign_out_that_loses_to_a_sign_in_in_the_database_says_so(db: Db) {
    a_sign_out_that_loses_to_a_sign_in_says_so(session::store_for(&db).await.expect("store")).await;
}

/// Fifty-second review AS2, on `store`: two sign-outs of one browser overlap, and the first one's
/// answer never reaches it. The late one is refused, sent again it still names the session that is
/// gone, and that refusal's cookies let the third attempt end with nobody signed in.
async fn an_overlapping_sign_out_ends_signed_out<S: SessionStore + Clone>(store: S) {
    let store = Held::new(store);
    let gate = Arc::clone(&store.at);
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/items/new").await;
    client.post_form("/login", &[]).await;
    let ended = id_of(&client);
    let mut beside = client.clone();
    let late = stopped(&gate, &gate.delete, {
        let mut client = client.clone();
        async move { client.post_form("/sign-out", &[]).await }
    })
    .await;
    assert_eq!(
        beside.post_form("/sign-out", &[]).await.status,
        StatusCode::FOUND
    );
    let answer = released(&gate, late).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(answer.header_all("set-cookie"), Vec::<&str>::new());

    let second = client.post_form("/sign-out", &[]).await;
    assert_eq!(second.status, StatusCode::FORBIDDEN);
    assert_ne!(id_of(&client), ended, "the refusal gives a new session");
    // A sign-in that got in between is ended too, not left without a word.
    client.post_form("/login", &[]).await;
    let signed_in = id_of(&client);
    let third = client.post_form("/sign-out", &[]).await;
    assert_eq!(third.status, StatusCode::FOUND);
    assert!(user(&mut client).await.is_null());
    for id in [ended, signed_in] {
        assert!(store.load(&id).await.expect("loads").is_none());
    }
}

#[tokio::test]
async fn an_overlapping_sign_out_in_memory_ends_signed_out() {
    an_overlapping_sign_out_ends_signed_out(session::MemoryStore::default()).await;
}

#[corlith_db::test]
async fn an_overlapping_sign_out_in_the_database_ends_signed_out(db: Db) {
    an_overlapping_sign_out_ends_signed_out(session::store_for(&db).await.expect("store")).await;
}

/// Fiftieth review AQ7, on `store`: a page that ends its session and keeps nothing for the next
/// one removes both cookies in the same answer.
async fn a_page_that_ends_its_session_removes_the_cookies<S: SessionStore + Clone>(store: S) {
    let (router, _) = app_with_store(Options::default(), store.clone());
    let mut client = TestClient::new(router);
    client.get("/items/new").await;
    client.post_form("/login", &[]).await;
    client.get("/items/new").await;
    let ended = id_of(&client);
    let answer = client.get("/ended").await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.page().clear_history);
    assert_eq!(client.cookie(SESSION_COOKIE), None, "a dead cookie is left");
    assert_eq!(client.cookie(XSRF_COOKIE), None, "a dead token is left");
    assert!(store.load(&ended).await.expect("loads").is_none());
}

#[tokio::test]
async fn a_page_that_ends_its_session_in_memory_removes_the_cookies() {
    a_page_that_ends_its_session_removes_the_cookies(session::MemoryStore::default()).await;
}

#[corlith_db::test]
async fn a_page_that_ends_its_session_in_the_database_removes_the_cookies(db: Db) {
    a_page_that_ends_its_session_removes_the_cookies(session::store_for(&db).await.expect("store"))
        .await;
}
