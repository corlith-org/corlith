//! Mail and jobs of plugins (interface 0.3) through a real guest: what is sent and what is not,
//! one-click unsubscribing, quotas and keys per package; jobs retried once and never run twice
//! at a time, schedules, and what an uninstall leaves of them.

use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use corlith_cache::ManualClock;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_db::{Db, Timestamp};
use corlith_http::testing::{TestClient, request};
use corlith_jobs::testing::{InlineRunner, RunReport};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::{disable, uninstall};
use corlith_kernel::jobs::{JobFilter, JobInfo, JobState};
use corlith_kernel::plugin_mail_jobs::run_schedules;
use corlith_kernel::{App, AppContext};
use corlith_mail::SuppressionReason;
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

fn runner(ctx: &AppContext) -> InlineRunner {
    InlineRunner::new(ctx.jobs.jobs().clone())
}

async fn run(ctx: &AppContext, queue: &str) -> RunReport {
    runner(ctx).run_queue(queue).await.expect("runs")
}

struct Post {
    app: App,
    sent: MemoryTransport,
    clock: Arc<ManualClock>,
}

async fn post(db: Db, per_hour: u64) -> Post {
    let (sent, clock) = (MemoryTransport::new(), ManualClock::fixed());
    let (transport, shared) = (sent.clone(), Arc::clone(&clock));
    let app = app_with(db, move |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .clock(shared)
            .settings(move |settings| settings.plugins.quotas.mail_per_hour = per_hour)
    })
    .await;
    for name in ["clerk", "rival"] {
        hire(app.context(), name).await;
    }
    Post { app, sent, clock }
}

fn letter(to: &str, key: Option<&str>) -> Value {
    let mut mail = json!({ "to": to, "subject": "Your order", "body": [
        {"type": "heading", "text": "Thank <you>"},
        {"type": "button", "text": "See it", "href": "/orders/1"},
    ]});
    if let Some(key) = key {
        mail["key"] = json!(key);
    }
    json!({ "do": "mail", "mail": mail })
}

#[corlith_db::test]
async fn mail_is_sent_from_the_site_once_and_never_to_the_suppressed(db: Db) {
    let post = post(db, 100).await;
    let ctx = post.app.context();
    let first = done(ctx, "clerk", letter("ann@example.com", Some("order-1"))).await;
    let again = done(ctx, "clerk", letter("ann@example.com", Some("order-1"))).await;
    assert_eq!(first, again, "a key is sent once");
    // The key is the package's own.
    let other = done(ctx, "rival", letter("ann@example.com", Some("order-1"))).await;
    assert_ne!(first, other);
    let mailer = ctx.mail.mailer();
    mailer
        .suppress("bob@example.com", SuppressionReason::Complaint)
        .await
        .expect("suppressed");
    // The plugin is told nothing of it: the answer is one like any other.
    let quiet = done(ctx, "clerk", letter("bob@example.com", None)).await;
    assert_eq!(
        quiet.as_str().map(str::len),
        first.as_str().map(str::len),
        "an id"
    );
    run(ctx, "mail").await;
    let sent = post.sent.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    for email in &sent {
        assert_eq!(email.to[0].canonical(), "ann@example.com");
        assert_eq!(email.from, mailer.config().from);
        assert_eq!(email.list_unsubscribe, None);
        let html = email.html.as_deref().expect("html");
        assert!(html.contains("Thank &lt;you&gt;"), "{html}");
        let text = email.text.as_deref().expect("text");
        assert!(text.contains("http://localhost:8080/orders/1"), "{text}");
    }
    // Delivered, the key still holds.
    done(ctx, "clerk", letter("ann@example.com", Some("order-1"))).await;
    run(ctx, "mail").await;
    assert_eq!(post.sent.sent().len(), 2);
}

#[corlith_db::test]
async fn the_hourly_mail_quota_holds_per_package(db: Db) {
    let post = post(db, 3).await;
    let ctx = post.app.context();
    ctx.mail
        .mailer()
        .suppress("bob@example.com", SuppressionReason::Bounce)
        .await
        .expect("suppressed");
    let calls: Vec<_> = (0..8)
        .map(|n| {
            // Those to a suppressed address count like the others.
            let to = if n % 2 == 0 {
                "bob@example.com"
            } else {
                "ann@example.com"
            };
            letter(to, None)
        })
        .collect();
    let answers = together(calls.into_iter().map(|call| tell(ctx, "clerk", call))).await;
    let queued = answers.iter().filter(|a| a["ok"].is_string()).count();
    let refused_ = answers.iter().filter(|a| a["error"] == "limit").count();
    assert_eq!((queued, refused_), (3, 5), "{answers:?}");
    done(ctx, "rival", letter("ann@example.com", None)).await;
    post.clock.advance(Duration::from_secs(3_500));
    let late = letter("ann@example.com", None);
    assert_eq!(refused(ctx, "clerk", late.clone()).await, "limit");
    post.clock.advance(Duration::from_secs(200));
    done(ctx, "clerk", late).await;
}

#[corlith_db::test]
async fn bulk_mail_is_stopped_with_one_click_and_not_by_a_look(db: Db) {
    let post = post(db, 100).await;
    let ctx = post.app.context();
    let mut bulk = letter("ann@example.com", None);
    bulk["mail"]["bulk"] = json!(true);
    assert_eq!(refused(ctx, "clerk", bulk.clone()).await, "invalid");
    bulk["mail"]["unsubscribe"] = json!("call");
    assert_eq!(
        refused(ctx, "clerk", bulk.clone()).await,
        "invalid",
        "a route that is not public"
    );
    bulk["mail"]["unsubscribe"] = json!("leave/ann");
    done(ctx, "clerk", bulk).await;
    run(ctx, "mail").await;
    let email = post.sent.sent().remove(0);
    let address = email.list_unsubscribe.clone().expect("announced");
    assert!(email.text.as_deref().is_some_and(|t| t.contains(&address)));
    let path = address
        .strip_prefix("http://localhost:8080")
        .expect("this site's")
        .to_owned();
    let left = json!({"do": "get", "in": "runs", "id": "left:ann"});

    let mut client = TestClient::new(post.app.router());
    let look = client
        .send(
            request(Method::GET, &path)
                .body(axum::body::Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(look.status, StatusCode::OK);
    assert!(look.headers.get("set-cookie").is_none());
    assert_eq!(done(ctx, "clerk", left.clone()).await, Value::Null);

    // As a mail program does it: no cookie, no token, from nowhere.
    let click = |path: String| {
        request(Method::POST, &path)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from("List-Unsubscribe=One-Click"))
            .expect("request")
    };
    let clicked = client.send(click(path.clone())).await;
    assert_eq!(clicked.status, StatusCode::OK);
    assert!(clicked.headers.get("set-cookie").is_none());
    assert_ne!(done(ctx, "clerk", left.clone()).await, Value::Null);
    assert_eq!(done(ctx, "rival", left).await, Value::Null);
    let guess = format!("{}{}", &path[..path.len() - 3], "AAA");
    assert_eq!(
        client.send(click(guess)).await.status,
        StatusCode::NOT_FOUND
    );
}

/// Every job of the packages' type, whatever its state.
async fn plugin_jobs(ctx: &AppContext) -> Vec<JobInfo> {
    let filter = JobFilter {
        job_type: Some("plugin.job".to_owned()),
        ..JobFilter::default()
    };
    ctx.jobs.jobs().list(&filter).await.expect("lists")
}

/// Let every waiting job be due, and every lease be over.
async fn wait_long(ctx: &AppContext) {
    let past = Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    for (column, state) in [("run_at", "pending"), ("lease_expires_at", "running")] {
        let update = Sql::update()
            .table("jobs")
            .value(column, past)
            .and_where(Expr::col("state").eq(state))
            .to_owned();
        ctx.db.execute(&update).await.expect("updated");
    }
}

fn job(name: &str, options: Value) -> Value {
    json!({"do": "enqueue", "name": name, "payload": {"n": 1}, "options": options})
}

async fn runs(ctx: &AppContext, plugin: &str, name: &str) -> Value {
    let get = json!({"do": "get", "in": "runs", "id": name});
    done(ctx, plugin, get).await["value"]["runs"].take()
}

#[corlith_db::test]
async fn a_crashed_job_is_retried_once_and_never_beside_itself(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    done(ctx, "clerk", job("crash_once", json!({}))).await;
    assert_eq!(run(ctx, "packages").await.retried, 1);
    assert_eq!(runs(ctx, "clerk", "crash_once").await, json!(1));
    // Not at once: later.
    assert_eq!(run(ctx, "packages").await.attempts(), 0);
    wait_long(ctx).await;
    // Many workers want it: one gets it.
    let runners: Vec<_> = (0..5).map(|_| runner(ctx)).collect();
    let reports = together(runners.iter().map(|runner| runner.run_queue("packages"))).await;
    let done_ = reports
        .into_iter()
        .map(|report| report.expect("runs").succeeded)
        .sum::<u64>();
    assert_eq!(done_, 1);
    assert_eq!(runs(ctx, "clerk", "crash_once").await, json!(2));
    wait_long(ctx).await;
    assert_eq!(run(ctx, "packages").await.attempts(), 0, "it is over");

    // A worker that dies with a job keeps it until its lease is over; then it is run again.
    done(ctx, "clerk", job("tidy", json!({}))).await;
    runner(ctx)
        .abandon_one("gone", "packages")
        .await
        .expect("claims")
        .expect("a job");
    runner(ctx).recover().await.expect("recovers");
    assert_eq!(run(ctx, "packages").await.attempts(), 0, "leased");
    wait_long(ctx).await;
    assert_eq!(runner(ctx).recover().await.expect("recovers"), 1);
    assert_eq!(run(ctx, "packages").await.succeeded, 1);
    assert_eq!(runs(ctx, "clerk", "tidy").await, json!(1));

    // One that never works is given up after its attempts.
    done(ctx, "clerk", job("fail", json!({"max_attempts": 2}))).await;
    assert_eq!(run(ctx, "packages").await.retried, 1);
    wait_long(ctx).await;
    assert_eq!(run(ctx, "packages").await.dead, 1);
    assert_eq!(runs(ctx, "clerk", "fail").await, json!(2));
}

#[corlith_db::test]
async fn jobs_keys_and_quotas_are_each_packages_own(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.jobs.quotas.package_max_pending = 2)
    })
    .await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    hire(ctx, "rival").await;
    let keyed = || job("tidy", json!({"key": "night", "delay_secs": 3600}));
    let first = done(ctx, "clerk", keyed()).await;
    assert_eq!(done(ctx, "clerk", keyed()).await, first, "it waits already");
    let cancel = json!({"do": "cancel", "key": "night"});
    assert_eq!(done(ctx, "rival", cancel.clone()).await, json!(false));
    assert_ne!(done(ctx, "rival", keyed()).await, first);
    assert_eq!(done(ctx, "clerk", cancel.clone()).await, json!(true));
    assert_eq!(done(ctx, "clerk", cancel).await, json!(false));
    wait_long(ctx).await;
    assert_eq!(run(ctx, "packages").await.succeeded, 1, "the rival's");
    assert_eq!(runs(ctx, "rival", "tidy").await, json!(1));
    assert_eq!(runs(ctx, "clerk", "tidy").await, Value::Null);

    for _ in 0..2 {
        done(ctx, "clerk", job("tidy", json!({}))).await;
    }
    let more = job("tidy", json!({}));
    assert_eq!(refused(ctx, "clerk", more.clone()).await, "limit");
    done(ctx, "rival", more.clone()).await;
    run(ctx, "packages").await;
    done(ctx, "clerk", more).await;
    // What administrators see of a job is whose it is, not what it is about.
    let shown = format!("{:?}", plugin_jobs(ctx).await);
    assert!(
        shown.contains("clerk") && !shown.contains("\"n\""),
        "{shown}"
    );
}

#[corlith_db::test]
async fn schedules_run_while_the_plugin_does(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    assert_eq!(run_schedules(ctx).await.expect("runs"), 0, "first seen");
    let due = || async {
        let update = Sql::update()
            .table("job_schedules")
            .value(
                "next_at",
                Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::minutes(2)),
            )
            .and_where(Expr::col("name").eq("package:clerk/nightly"))
            .to_owned();
        assert_eq!(ctx.db.execute(&update).await.expect("updated"), 1);
    };
    due().await;
    // Every server looks; one queues it.
    let looks = together((0..4).map(|_| run_schedules(ctx))).await;
    let fired: usize = looks.into_iter().map(|look| look.expect("runs")).sum();
    assert_eq!(fired, 1);
    assert_eq!(run(ctx, "packages").await.succeeded, 1);
    assert_eq!(runs(ctx, "clerk", "nightly").await, json!(1));

    // Queued, then disabled: given up, and nothing new is queued.
    due().await;
    assert_eq!(run_schedules(ctx).await.expect("runs"), 1);
    disable(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("disables");
    assert_eq!(run(ctx, "packages").await.dead, 1);
    due().await;
    assert_eq!(run_schedules(ctx).await.expect("runs"), 0);
}

#[corlith_db::test]
async fn an_uninstalled_plugin_leaves_no_jobs_and_no_messages(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for name in ["clerk", "rival"] {
        hire(ctx, name).await;
        done(ctx, name, job("tidy", json!({"delay_secs": 60}))).await;
        done(ctx, name, letter("ann@example.com", Some("k"))).await;
    }
    run_schedules(ctx).await.expect("runs");
    uninstall(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("uninstalls");
    let left = plugin_jobs(ctx).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].producer, "package:rival");
    assert_eq!(left[0].state, JobState::Pending);
    let schedules = ctx.jobs.schedules().await.expect("lists");
    let named = |name: &str| schedules.iter().any(|schedule| schedule.name == name);
    assert!(named("package:rival/nightly") && !named("package:clerk/nightly"));
    let messages = Sql::select()
        .column("plugin")
        .from("plugin_messages")
        .to_owned();
    let messages: Vec<(String,)> = ctx.db.fetch_all(&messages).await.expect("reads");
    assert_eq!(messages, [("rival".to_owned(),)]);
}
