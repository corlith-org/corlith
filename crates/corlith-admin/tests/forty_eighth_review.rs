//! The forty-eighth security review: requests still running when the session they read ends,
//! through the whole application with sessions in the database.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::time_step;
use corlith_db::Db;
use corlith_http::headers::SESSION_COOKIE;
use corlith_http::session;
use corlith_http::testing::{TestClient, TestResponse, inertia_get};
use corlith_http::{HttpError, Inertia, Session};
use corlith_kernel::{App, AppContext, Principal, governance};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Two pages that read the session, then wait.
#[derive(Default)]
struct Slow {
    arrived: Arc<Notify>,
    go: Arc<Notify>,
}

impl Slow {
    /// Start `path` in a copy of `client`; returns once it has read the session.
    async fn start(&self, client: &TestClient, path: String) -> JoinHandle<TestResponse> {
        let mut beside = client.clone();
        let running = tokio::spawn(async move { beside.get(&path).await });
        tokio::time::timeout(Duration::from_secs(60), self.arrived.notified())
            .await
            .expect("the page is reached");
        running
    }

    async fn finish(&self, running: JoinHandle<TestResponse>) -> TestResponse {
        self.go.notify_one();
        running.await.expect("answers")
    }
}

struct SlowModule(Arc<Slow>);

#[async_trait::async_trait]
impl corlith_kernel::Module for SlowModule {
    fn name(&self) -> &'static str {
        "slow"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }
    fn routes(&self) -> corlith_kernel::Routes {
        let (page, codes) = (Arc::clone(&self.0), Arc::clone(&self.0));
        corlith_kernel::Routes::new()
            // Who is signed in is looked up after the wait, when the page is made.
            .get("/slow", move |inertia: Inertia, session: Session| {
                let slow = Arc::clone(&page);
                async move {
                    session::current_user_id(&session).await?;
                    slow.arrived.notify_one();
                    slow.go.notified().await;
                    inertia.render("Site/Slow", json!({})).await
                }
            })
            // New recovery codes, which keep this browser signed in under a new id.
            .get(
                "/slow-codes",
                move |axum::extract::State(ctx): axum::extract::State<AppContext>,
                      principal: Principal,
                      inertia: Inertia,
                      session: Session| {
                    let slow = Arc::clone(&codes);
                    async move {
                        slow.arrived.notify_one();
                        slow.go.notified().await;
                        let otp = inertia.parts().uri.query().map(str::to_owned);
                        corlith_kernel::two_step::replace_recovery_codes(
                            &ctx,
                            &session,
                            &principal.actor(),
                            PASSWORD,
                            otp.as_deref(),
                        )
                        .await?;
                        Ok::<_, HttpError>("done")
                    }
                },
            )
    }
}

async fn slow_app(db: Db) -> (App, Arc<Slow>) {
    let slow = Arc::new(Slow::default());
    let module = SlowModule(Arc::clone(&slow));
    let app = app_with(db, |builder| builder.database_sessions().module(module)).await;
    (app, slow)
}

async fn signed_in_user(client: &mut TestClient) -> Value {
    client.inertia_get("/").await.page().props["auth"]["user"]["username"].clone()
}

/// AO1: a page that finds out late that the account's sessions were ended (blocked, a changed
/// password) does not replace the session the browser has signed in with since.
#[corlith_db::test]
async fn a_late_page_of_an_ended_session_leaves_the_new_one_alone(db: Db) {
    let (app, slow) = slow_app(db).await;
    let ctx = app.context();
    let alice = user(ctx, "alice", &[]).await;
    let mut client = sign_in(&app, "alice").await;
    let ended = client.cookie(SESSION_COOKIE).expect("session").to_owned();
    let late = slow.start(&client, "/slow".to_owned()).await;

    ctx.users
        .end_sessions(&corlith_auth::testing::authorized(), alice.id)
        .await
        .expect("ended");
    client.get("/login").await;
    let again = json!({ "identifier": "alice", "password": PASSWORD });
    let answer = client.inertia_json(Method::POST, "/login", &again).await;
    assert_redirect(&answer, 302, "/");

    let answer = slow.finish(late).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    assert_eq!(answer.page().props["auth"]["user"], Value::Null);
    assert_eq!(answer.header_all("set-cookie"), Vec::<&str>::new());
    assert_eq!(signed_in_user(&mut client).await, "alice");
    let mut old = TestClient::new(app.router());
    old.set_cookie(SESSION_COOKIE, &ended);
    assert_eq!(signed_in_user(&mut old).await, Value::Null);
}

/// AO1: a change that keeps its browser signed in under a new id does not sign it in again
/// when the person signed out while it ran; without a sign-out it does keep it.
#[corlith_db::test]
async fn a_change_that_keeps_the_browser_signed_in_does_not_undo_a_sign_out(db: Db) {
    let (app, slow) = slow_app(db).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    for sign_out in [false, true] {
        let mut client = {
            // An authenticator, confirmed with the step before this one.
            let witness = corlith_auth::testing::authorized();
            let mut enrolled = None;
            for _ in 0..3 {
                let setup = ctx.users.start_two_step(&witness, root.id, &key).await;
                let setup = setup.expect("started");
                let step = time_step(chrono::Utc::now()) - 1;
                let code = format!("{:06}", setup.secret.code_at(step));
                let done = ctx
                    .users
                    .confirm_two_step(&witness, root.id, &setup.binding, &code, &key)
                    .await;
                if let Ok(codes) = done {
                    enrolled = Some(codes);
                    break;
                }
            }
            let codes = enrolled.expect("enrolled");
            let mut client = sign_in(&app, "root").await;
            let codes = codes.shown();
            let first = json!({ "otp": codes[0] });
            let answer = client
                .inertia_json(Method::POST, "/login/two-step", &first)
                .await;
            assert_redirect(&answer, 302, "/admin");
            client.set_cookie("second-code", &codes[1]);
            client
        };
        let code = client.cookie("second-code").expect("code").to_owned();
        client.remove_cookie("second-code");
        assert_eq!(signed_in_user(&mut client).await, "root");
        let late = slow.start(&client, format!("/slow-codes?{code}")).await;
        if sign_out {
            let out = client
                .inertia_json(Method::POST, "/logout", &json!({}))
                .await;
            assert_redirect(&out, 302, "/");
        }
        let answer = slow.finish(late).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
        let set = answer.header_all("set-cookie");
        if sign_out {
            assert_eq!(set, Vec::<&str>::new());
            assert_eq!(signed_in_user(&mut client).await, Value::Null);
        } else {
            assert_eq!(set.len(), 2);
            for cookie in set {
                let (name, rest) = cookie.split_once('=').expect("a cookie");
                let value = rest.split(';').next().unwrap_or_default();
                client.set_cookie(name, value);
            }
            assert_eq!(signed_in_user(&mut client).await, "root");
        }
    }
}

/// AO3: signing out in the administration leads to a page with the public catalogue, which the
/// browser loads in full; the order to clear its history waits for that page.
#[corlith_db::test]
async fn the_order_to_clear_the_history_survives_a_change_of_catalogue(db: Db) {
    let app = app(db).await;
    admin(app.context()).await;
    let mut client = login(&app, "root").await;
    let version = client.inertia_get("/admin").await.page().version;
    assert!(version.contains('~'), "{version}");
    let out = client
        .inertia_json(Method::POST, "/logout", &json!({}))
        .await;
    assert_redirect(&out, 302, "/");
    let request = inertia_get("/", Some(&version)).body(Body::empty());
    let conflict = client.send(request.expect("request")).await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    let shown = client.get("/").await.page();
    assert!(shown.clear_history, "the order was lost on the way");
    assert!(!client.get("/").await.page().clear_history);
}
