//! Operational events through HTTP and the store, on every backend: who may see them (the
//! restricted `events.view`), what is kept of a message (no secrets, credentials, tokens,
//! session ids or addresses; no control or invisible characters; bounded), where they come
//! from (failed and dead jobs, throttled sign-ins), how floods and age are bounded, and the
//! page's filters.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::ThrottleConfig;
use corlith_db::Db;
use corlith_kernel::events::{
    EVENTS_VIEW, Event, EventQuery, MAX_AGE, PER_KEY_PER_MINUTE, Severity,
};
use serde_json::json;

#[corlith_db::test]
async fn the_events_page_needs_the_restricted_permission(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    assert!(
        ctx.permissions
            .get(EVENTS_VIEW)
            .expect("declared")
            .restricted
    );
    role(ctx, "clerk", &["admin.access", "audit.view"]).await;
    user(ctx, "carla", &["clerk"]).await;
    admin(ctx).await;
    ctx.events
        .record(Event::error("jobs", "job.dead", "A job failed for good."))
        .await;
    let mut carla = login(&app, "carla").await;
    assert_eq!(
        carla.inertia_get("/admin/events").await.status,
        StatusCode::FORBIDDEN
    );
    let mut root = login(&app, "root").await;
    let page = page(&mut root, "/admin/events", "Admin/Events/Index").await;
    assert_props(
        &page,
        &[
            "events",
            "filters",
            "severities",
            "sources",
            "ranges",
            "audit_url",
        ],
    );
    assert_eq!(page.props["audit_url"], json!("/admin/audit"));
    let id = page.props["events"]["items"][0]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    assert_eq!(
        carla
            .inertia_get(&format!("/admin/events/{id}"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let detail = common::page(
        &mut root,
        &format!("/admin/events/{id}"),
        "Admin/Events/Show",
    )
    .await;
    assert_eq!(detail.props["event"]["code"], json!("job.dead"));
    assert_eq!(
        root.inertia_get(&format!("/admin/events/{}", uuid::Uuid::now_v7()))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

/// Plugins and visitors influence what is logged: nothing secret is stored, and nothing that
/// could disguise text (control or bidirectional characters) survives.
#[corlith_db::test]
async fn stored_events_hold_no_secrets(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.events
        .record(
            Event::warning(
                "plugin",
                "log",
                "auth failed: password=hunter2 Authorization: Bearer abc.def.ghi \
                 postgres://corlith:topsecret@db/x mail to eve@example.com \u{202E}cod.exe \
                 session 9f8e7d6c5b4a39281706f5e4d3c2b1a0ffee <script>alert(1)</script>",
            )
            .with(
                "error",
                "token=0123456789abcdefghij cookie: corlith_session=zzz",
            )
            .with("password", "also-hunter2"),
        )
        .await;
    let page = ctx
        .events
        .list(&EventQuery {
            limit: 10,
            ..EventQuery::default()
        })
        .await
        .expect("listed");
    assert_eq!(page.total, 1);
    let stored = serde_json::to_string(&page.items[0]).expect("json");
    for secret in [
        "hunter2",
        "abc.def.ghi",
        "topsecret",
        "eve@example.com",
        "\u{202E}",
        "9f8e7d6c5b4a39281706f5e4d3c2b1a0ffee",
        "0123456789abcdefghij",
        "zzz",
    ] {
        assert!(!stored.contains(secret), "{secret} stored in {stored}");
    }
    // Markup is kept as text (the page renders it as text, never as markup).
    assert!(page.items[0].message.contains("<script>"));
}

#[corlith_db::test]
async fn failed_jobs_and_throttled_sign_ins_are_recorded(db: Db) {
    let app = app_with(db, |builder| {
        builder.throttle(ThrottleConfig {
            max_failures_per_identifier: 2,
            max_failures_per_ip: 100,
            window: Duration::from_secs(600),
            ..ThrottleConfig::default()
        })
    })
    .await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    // Jobs report their failures through their hooks; mail jobs are mail's.
    for (hook, job_type) in [
        (corlith_jobs::hooks::DEAD, "mail.send"),
        (corlith_jobs::hooks::FAILED, "paths.regenerate"),
    ] {
        ctx.hooks
            .dispatch(
                hook,
                &json!({
                    "id": uuid::Uuid::now_v7(), "job_type": job_type, "queue": "default",
                    "attempt": 3, "producer": "kernel",
                    "error": "relay refused: password=hunter2",
                }),
            )
            .await;
    }
    let mut client = visitor(&app).await;
    for _ in 0..3 {
        client
            .inertia_json(
                Method::POST,
                "/login",
                &json!({ "identifier": "alice", "password": "wrong password!!" }),
            )
            .await;
    }
    let all = ctx
        .events
        .list(&EventQuery {
            limit: 50,
            ..EventQuery::default()
        })
        .await
        .expect("listed");
    let codes: Vec<(&str, &str, Severity)> = all
        .items
        .iter()
        .map(|event| (event.source.as_str(), event.code.as_str(), event.severity))
        .collect();
    assert!(
        codes.contains(&("mail", "job.dead", Severity::Error)),
        "{codes:?}"
    );
    assert!(
        codes.contains(&("jobs", "job.failed", Severity::Warning)),
        "{codes:?}"
    );
    assert!(
        codes.contains(&("auth", "sign_in.throttled", Severity::Warning)),
        "{codes:?}"
    );
    let text = serde_json::to_string(&all.items).expect("json");
    assert!(!text.contains("hunter2"), "{text}");
    assert!(
        !text.contains("alice"),
        "the identifier tried is never recorded: {text}"
    );
}

#[corlith_db::test]
async fn floods_and_age_are_bounded(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    for index in 0..(PER_KEY_PER_MINUTE + 10) {
        ctx.events
            .record(Event::warning("plugin", "log", format!("fault {index}")))
            .await;
    }
    let flood = ctx
        .events
        .list(&EventQuery {
            source: Some("plugin".into()),
            limit: 200,
            ..EventQuery::default()
        })
        .await
        .expect("listed");
    assert_eq!(
        flood.total,
        u64::from(PER_KEY_PER_MINUTE),
        "a flood was not held back"
    );
    // Others still get through.
    ctx.events
        .record(Event::error("jobs", "job.dead", "A job failed."))
        .await;
    // The prune keeps the newest records only, of each source on its own (sixteenth review
    // G6: one source's flood never evicts another's records): the plugin's newest five and
    // the job's one.
    let deleted = ctx.events.prune(MAX_AGE, 5).await.expect("pruned");
    assert_eq!(deleted, u64::from(PER_KEY_PER_MINUTE) - 5);
    let kept = ctx
        .events
        .list(&EventQuery {
            limit: 50,
            ..EventQuery::default()
        })
        .await
        .expect("listed");
    assert_eq!(kept.total, 6);
    assert_eq!(kept.items[0].code, "job.dead", "the newest is kept");
    assert!(
        kept.items[1..].iter().all(|event| event.source == "plugin"
            && event
                .message
                .trim_start_matches("fault ")
                .parse::<u32>()
                .is_ok_and(|index| index >= PER_KEY_PER_MINUTE - 5)),
        "the plugin's newest five are kept"
    );
    assert_eq!(
        ctx.events.prune(Duration::ZERO, 100).await.expect("pruned"),
        6,
        "records older than the age bound go"
    );
}

#[corlith_db::test]
async fn the_page_filters_by_severity_source_time_and_text(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    ctx.events
        .record(Event::error(
            "jobs",
            "job.dead",
            "Delivery to the relay failed.",
        ))
        .await;
    ctx.events
        .record(Event::warning(
            "plugin",
            "log",
            "Plugin suspended after faults.",
        ))
        .await;
    ctx.events
        .record(Event::warning(
            "auth",
            "sign_in.throttled",
            "Sign-in attempts were throttled.",
        ))
        .await;
    let mut root = login(&app, "root").await;
    let codes = |page: &corlith_http::inertia::Page| -> Vec<String> {
        page.props["events"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|event| event["code"].as_str().expect("code").to_owned())
            .collect()
    };
    let errors = page(
        &mut root,
        "/admin/events?severity=error",
        "Admin/Events/Index",
    )
    .await;
    assert_eq!(codes(&errors), ["job.dead"]);
    let plugin = page(
        &mut root,
        "/admin/events?source=plugin",
        "Admin/Events/Index",
    )
    .await;
    assert_eq!(codes(&plugin), ["log"]);
    let text = page(&mut root, "/admin/events?q=RELAY", "Admin/Events/Index").await;
    assert_eq!(codes(&text), ["job.dead"]);
    let percent = page(&mut root, "/admin/events?q=%25", "Admin/Events/Index").await;
    assert!(
        codes(&percent).is_empty(),
        "`%` is a literal, not a wildcard"
    );
    let recent = page(&mut root, "/admin/events?since=1h", "Admin/Events/Index").await;
    assert_eq!(codes(&recent).len(), 3);
    assert_eq!(recent.props["filters"]["since"], json!("1h"));
    // Unknown filter values are ignored, never passed on.
    let unknown = page(
        &mut root,
        "/admin/events?severity=fatal&source=nowhere&since=99y",
        "Admin/Events/Index",
    )
    .await;
    assert_eq!(codes(&unknown).len(), 3);
    assert_eq!(
        unknown.props["filters"],
        json!({ "severity": "", "source": "", "since": "", "q": "" })
    );
}
