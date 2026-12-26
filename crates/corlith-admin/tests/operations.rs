//! `Admin/Jobs/Index` and `Admin/Caches/Index` end to end: the page contract, filtering,
//! payloads never shown, retry, cancel and purge, the cache clear action, and that every
//! action is audited as the person who did it and refused to everyone without the restricted
//! permission.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::TestClient;
use corlith_kernel::governance::{Actor, AuditQuery, Bearer, Origin, audit_log, operations};
use corlith_kernel::jobs::Producer;
use corlith_kernel::jobs::{Job, JobContext, JobError, JobState, NewJob};
use corlith_kernel::{App, AppBuilder, AppContext, Module, Registrar};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const SECRET: &str = "s3cr3t-token-do-not-show";

/// A job whose payload holds a secret and whose summary does not.
#[derive(Debug, Serialize, Deserialize)]
struct Deliver {
    to: String,
    token: String,
}

impl Job for Deliver {
    const TYPE: &'static str = "ops.deliver";
    const QUEUE: &'static str = "mail";
    fn summary(&self) -> Value {
        json!({ "to": "a***@example.com" })
    }
}

/// A letter whose server answers with the address, spelled its own way.
#[derive(Debug, Serialize, Deserialize)]
struct Letter {
    to: String,
}

impl Job for Letter {
    const TYPE: &'static str = "ops.letter";
    const SENSITIVE: bool = true;
}

/// Keeps the producer the kernel hands the module (nothing else reaches one).
#[derive(Clone, Default)]
struct Ops {
    producer: std::sync::Arc<std::sync::OnceLock<Producer>>,
}

impl Module for Ops {
    fn name(&self) -> &'static str {
        "ops"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn job_producer(&self, producer: Producer) {
        self.producer.set(producer).expect("handed over once");
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<Deliver, _, _>(|_job, _context: JobContext, _app| async move {
            Ok::<_, JobError>(())
        });
        registrar.job::<Letter, _, _>(|letter, _context: JobContext, _app| async move {
            Err::<(), _>(JobError::permanent(format!(
                "550 <{}>: unknown",
                letter.to.to_uppercase()
            )))
        });
    }
}

async fn ops_app(db: Db) -> (App, Ops) {
    let ops = Ops::default();
    let app = AppBuilder::testing(db)
        .module(corlith_admin::AdminModule)
        .module(ops.clone())
        .build()
        .await
        .expect("app builds");
    (app, ops)
}

async fn deliver(ops: &Ops, ctx: &AppContext, to: &str) -> Uuid {
    let producer = ops
        .producer
        .get()
        .expect("the module was handed a producer");
    ctx.jobs
        .jobs()
        .enqueue(
            NewJob::new(
                producer,
                &Deliver {
                    to: to.into(),
                    token: SECRET.into(),
                },
            )
            .expect("job"),
        )
        .await
        .expect("enqueued")
        .id
}

async fn operator(app: &App) -> TestClient {
    let ctx = app.context();
    role(
        ctx,
        "ops",
        &["admin.access", "jobs.administer", "cache.administer"],
    )
    .await;
    user(ctx, "olga", &["ops"]).await;
    login(app, "olga").await
}

/// The records of one phase (`attempted` before the operation, `completed` or `failed` after:
/// fifth review V11) of an action family, newest first.
async fn phase(
    ctx: &AppContext,
    family: &str,
    phase: &str,
) -> Vec<corlith_kernel::governance::AuditEntry> {
    actions(ctx, family)
        .await
        .into_iter()
        .filter(|entry| entry.summary["phase"] == json!(phase))
        .collect()
}

async fn actions(ctx: &AppContext, family: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some(family.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
}

#[corlith_db::test]
async fn the_jobs_page_lists_counts_schedules_and_summaries_never_payloads(db: Db) {
    let (app, ops) = ops_app(db).await;
    let ctx = app.context();
    let id = deliver(&ops, ctx, "alice@example.com").await;
    let mut client = operator(&app).await;
    let response = client.inertia_get("/admin/jobs").await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(
        !response.text().contains(SECRET),
        "the payload is never sent to the page"
    );
    assert!(!response.text().contains("alice@example.com"));
    let page = assert_props_page(&response);
    assert_keys(
        &Value::Object(page.props.clone()),
        &[
            "site",
            "auth",
            "menu",
            "language",
            "errors",
            "counts",
            "queues",
            "pauses",
            "states",
            "jobs",
            "filters",
            "schedules",
            "metrics",
        ],
    );
    assert_keys(&page.props["jobs"], &PAGINATED_KEYS);
    assert_eq!(page.props["jobs"]["total"], json!(1));
    let job = &page.props["jobs"]["items"][0];
    assert_eq!(job["id"], json!(id));
    assert_eq!(job["job_type"], json!("ops.deliver"));
    assert_eq!(job["queue"], json!("mail"));
    assert_eq!(job["state"], json!("pending"));
    assert_eq!(job["producer"], json!("module:ops"));
    assert_eq!(job["summary"], json!({ "to": "a***@example.com" }));
    assert!(job.get("payload").is_none(), "{job}");
    assert_eq!(
        page.props["counts"],
        json!([{ "queue": "mail", "state": "pending", "count": 1 }])
    );
    assert_eq!(
        page.props["states"],
        json!(["pending", "running", "succeeded", "dead", "cancelled"])
    );
    let queues = page.props["queues"].as_array().expect("queues");
    for queue in ["default", "mail", "packages", "notifications"] {
        assert!(queues.contains(&json!(queue)), "{queues:?}");
    }
    let schedules = page.props["schedules"].as_array().expect("schedules");
    for expected in [
        "module:kernel/kernel.jobs_prune",
        "module:kernel/kernel.plugins_maintain",
        "module:kernel/kernel.cache_prune",
    ] {
        assert!(
            schedules.iter().any(|row| row["name"] == json!(expected)),
            "{expected} in {schedules:?}"
        );
    }
    assert_keys(
        &schedules[0],
        &[
            "name",
            "spec",
            "next_at",
            "last_fired_at",
            "registered",
            "package",
        ],
    );
}

fn assert_props_page(
    response: &corlith_http::testing::TestResponse,
) -> corlith_http::inertia::Page {
    corlith_http::testing::assert_inertia_component(response, "Admin/Jobs/Index")
}

#[corlith_db::test]
async fn the_job_list_is_filtered_and_paged(db: Db) {
    let (app, ops) = ops_app(db).await;
    let ctx = app.context();
    let first = deliver(&ops, ctx, "one@example.com").await;
    let second = deliver(&ops, ctx, "two@example.com").await;
    ctx.jobs.jobs().cancel(second).await.expect("cancelled");
    let mut client = operator(&app).await;
    let all = page(&mut client, "/admin/jobs", "Admin/Jobs/Index").await;
    assert_eq!(all.props["jobs"]["total"], json!(2));
    let pending = page(&mut client, "/admin/jobs?state=pending", "Admin/Jobs/Index").await;
    assert_eq!(pending.props["jobs"]["total"], json!(1));
    assert_eq!(pending.props["jobs"]["items"][0]["id"], json!(first));
    assert_eq!(
        pending.props["filters"],
        json!({ "state": "pending", "queue": "", "type": "" })
    );
    let cancelled = page(
        &mut client,
        "/admin/jobs?state=cancelled",
        "Admin/Jobs/Index",
    )
    .await;
    assert_eq!(cancelled.props["jobs"]["items"][0]["id"], json!(second));
    let none = page(&mut client, "/admin/jobs?queue=default", "Admin/Jobs/Index").await;
    assert_eq!(none.props["jobs"]["total"], json!(0));
    let typed = page(
        &mut client,
        "/admin/jobs?type=ops.deliver",
        "Admin/Jobs/Index",
    )
    .await;
    assert_eq!(typed.props["jobs"]["total"], json!(2));
    let other = page(
        &mut client,
        "/admin/jobs?type=other.thing",
        "Admin/Jobs/Index",
    )
    .await;
    assert_eq!(other.props["jobs"]["total"], json!(0));
    // A state nobody knows is no filter; a huge offset is an empty page, not an error.
    let unknown = page(&mut client, "/admin/jobs?state=bogus", "Admin/Jobs/Index").await;
    assert_eq!(unknown.props["jobs"]["total"], json!(2));
    let far = page(&mut client, "/admin/jobs?offset=99999", "Admin/Jobs/Index").await;
    assert_eq!(far.props["jobs"]["items"], json!([]));
    assert_eq!(far.props["jobs"]["offset"], json!(99999));
}

#[corlith_db::test]
async fn cancel_retry_and_purge_work_and_are_audited(db: Db) {
    let (app, ops) = ops_app(db).await;
    let ctx = app.context();
    let id = deliver(&ops, ctx, "alice@example.com").await;
    let mut client = operator(&app).await;

    // Cancel (audited).
    let response = client
        .inertia_json(
            Method::POST,
            &format!("/admin/jobs/{id}/cancel"),
            &json!({}),
        )
        .await;
    assert_redirect(&response, 302, "/admin/jobs");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["The job was cancelled."]
    );
    assert_eq!(state(ctx, id).await, JobState::Cancelled);
    // A second cancel is reported, not an error.
    let again = client
        .inertia_json(
            Method::POST,
            &format!("/admin/jobs/{id}/cancel"),
            &json!({}),
        )
        .await;
    assert_eq!(
        flash_after(&mut client, &again).await,
        ["The job had already finished."]
    );

    // Retry (audited).
    let response = client
        .inertia_json(Method::POST, &format!("/admin/jobs/{id}/retry"), &json!({}))
        .await;
    assert_redirect(&response, 302, "/admin/jobs");
    assert_eq!(state(ctx, id).await, JobState::Pending);
    // Only dead or cancelled jobs can be retried.
    let refused = client
        .inertia_json(Method::POST, &format!("/admin/jobs/{id}/retry"), &json!({}))
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text());

    // Unknown and malformed ids are simply not found.
    for path in [
        format!("/admin/jobs/{}/retry", Uuid::now_v7()),
        format!("/admin/jobs/{}/cancel", Uuid::now_v7()),
        "/admin/jobs/not-an-id/retry".to_owned(),
    ] {
        let response = client.inertia_json(Method::POST, &path, &json!({})).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }

    // Purge: cancel it again, then delete cancelled jobs.
    ctx.jobs.jobs().cancel(id).await.expect("cancelled");
    let response = client
        .inertia_json(
            Method::POST,
            "/admin/jobs/purge",
            &json!({ "state": "cancelled", "older_than_hours": 0, "queue": "" }),
        )
        .await;
    assert_redirect(&response, 302, "/admin/jobs");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Deleted 1 cancelled job."]
    );
    assert!(ctx.jobs.jobs().get(id).await.expect("reads").is_none());

    // Only finished jobs can be purged, and a made-up state is a validation error: nothing
    // unfinished is deleted.
    let keep = deliver(&ops, ctx, "keep@example.com").await;
    for state in ["pending", "running", "bogus", ""] {
        let response = client
            .inertia_json(
                Method::POST,
                "/admin/jobs/purge",
                &json!({ "state": state, "older_than_hours": 0 }),
            )
            .await;
        assert_ne!(response.status, StatusCode::OK, "{state}");
        assert!(
            response.status.is_redirection(),
            "{state}: {}",
            response.status
        );
    }
    assert_eq!(state(ctx, keep).await, JobState::Pending);
    let refused = client
        .inertia_json(
            Method::POST,
            "/admin/jobs/purge",
            &json!({ "state": "dead", "older_than_hours": 99999999 }),
        )
        .await;
    assert_ne!(refused.status, StatusCode::OK);

    // Each change is on the record, with who did it, what it was about and what came of it.
    let cancels = phase(ctx, "job.cancel", "completed").await;
    assert_eq!(
        cancels.len(),
        2,
        "one result record per cancel request: {cancels:?}"
    );
    assert_eq!(
        phase(ctx, "job.cancel", "attempted").await.len(),
        2,
        "and one record written before it ran"
    );
    let first = cancels.last().expect("the first");
    assert_eq!(first.actor_name, "olga");
    assert_eq!(first.source, "admin");
    assert_eq!(first.target_kind, "job");
    assert_eq!(first.target, id.to_string());
    assert_eq!(first.summary["outcome"], json!("cancelled"));
    assert_eq!(first.summary["job_type"], json!("ops.deliver"));
    let retries = phase(ctx, "job.retry", "completed").await;
    assert_eq!(retries.len(), 1);
    // A refused retry (the job was not in a state to retry) is attempted, then recorded failed.
    assert_eq!(
        phase(ctx, "job.retry", "attempted").await.len(),
        retries.len() + phase(ctx, "job.retry", "failed").await.len()
    );
    assert_eq!(retries[0].actor_name, "olga");
    let purges = phase(ctx, "job.purge", "completed").await;
    assert_eq!(purges.len(), 1);
    assert_eq!(phase(ctx, "job.purge", "attempted").await.len(), 1);
    assert_eq!(purges[0].target, "cancelled");
    assert_eq!(purges[0].summary["deleted"], json!(1));
    // The audit page offers the new families, and the record carries no payload.
    let audit = common_audit_text(&mut client).await;
    assert!(!audit.contains(SECRET));
}

async fn common_audit_text(client: &mut TestClient) -> String {
    let admin = client.inertia_get("/admin/audit").await;
    admin.text()
}

async fn state(ctx: &AppContext, id: Uuid) -> JobState {
    ctx.jobs
        .jobs()
        .get(id)
        .await
        .expect("reads")
        .expect("exists")
        .state
}

#[corlith_db::test]
async fn the_audit_page_filters_by_the_new_families(db: Db) {
    let (app, _ops) = ops_app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    let mut client = login(&app, "root").await;
    let page = page(&mut client, "/admin/audit", "Admin/Audit/Index").await;
    let families = page.props["actions"].as_array().expect("actions");
    for family in ["job.", "cache."] {
        assert!(families.contains(&json!(family)), "{families:?}");
    }
}

#[corlith_db::test]
async fn the_caches_page_reports_and_clears_every_cache(db: Db) {
    let (app, _ops) = ops_app(db).await;
    let ctx = app.context();
    article(ctx, "Hello", true, None).await;
    let mut anonymous = visitor(&app).await;
    page(&mut anonymous, "/", "Site/Home").await;
    page(&mut anonymous, "/", "Site/Home").await;
    let mut client = operator(&app).await;
    let page = page(&mut client, "/admin/caches", "Admin/Caches/Index").await;
    assert_keys(
        &Value::Object(page.props.clone()),
        &[
            "site", "auth", "menu", "language", "errors", "cache", "pages",
        ],
    );
    assert_keys(
        &page.props["cache"],
        &[
            "backend",
            "pages_enabled",
            "page_ttl_secs",
            "page_http_max_age_secs",
            "pending_invalidations",
        ],
    );
    assert_eq!(page.props["cache"]["backend"], json!("chain"));
    assert_eq!(page.props["cache"]["pending_invalidations"], json!(0));
    assert_eq!(
        page.props["pages"],
        json!({ "hits": 1, "misses": 1, "bypassed": 0 })
    );

    // Clearing drops every entry: the next anonymous request renders again.
    let response = client
        .inertia_json(Method::POST, "/admin/caches/clear", &json!({}))
        .await;
    assert_redirect(&response, 302, "/admin/caches");
    assert_eq!(
        flash_after(&mut client, &response).await,
        ["Every cache was cleared."]
    );
    let before = ctx.pages.stats();
    corlith_http::testing::assert_inertia_component(&anonymous.inertia_get("/").await, "Site/Home");
    let after = ctx.pages.stats();
    assert_eq!(after.misses, before.misses + 1, "{before:?} -> {after:?}");
    assert_eq!(after.hits, before.hits);
    // Audited.
    let cleared = phase(ctx, "cache.clear", "completed").await;
    assert_eq!(cleared.len(), 1);
    assert_eq!(phase(ctx, "cache.clear", "attempted").await.len(), 1);
    assert_eq!(cleared[0].actor_name, "olga");
    assert_eq!(cleared[0].target_kind, "cache");
}

#[corlith_db::test]
async fn nobody_without_the_restricted_permissions_gets_the_pages_or_the_actions(db: Db) {
    let (app, ops) = ops_app(db).await;
    let ctx = app.context();
    let id = deliver(&ops, ctx, "alice@example.com").await;
    role(ctx, "staff", &["admin.access", "audit.view"]).await;
    user(ctx, "stan", &["staff"]).await;
    let mut staffer = login(&app, "stan").await;
    for (method, path) in [
        (Method::GET, "/admin/jobs".to_owned()),
        (Method::GET, format!("/admin/jobs/{id}")),
        (Method::POST, "/admin/jobs/queues/packages/pause".to_owned()),
        (
            Method::POST,
            "/admin/jobs/queues/packages/resume".to_owned(),
        ),
        (Method::GET, "/admin/caches".to_owned()),
        (Method::POST, format!("/admin/jobs/{id}/cancel")),
        (Method::POST, format!("/admin/jobs/{id}/retry")),
        (Method::POST, "/admin/jobs/purge".to_owned()),
        (Method::POST, "/admin/caches/clear".to_owned()),
    ] {
        let response = staffer
            .inertia_json(method, &path, &json!({ "state": "dead" }))
            .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    // Nothing happened.
    assert_eq!(state(ctx, id).await, JobState::Pending);
    assert!(actions(ctx, "job.cancel").await.is_empty());
    assert!(actions(ctx, "cache.clear").await.is_empty());
    // The permissions are restricted: they cannot be given to anonymous visitors.
    for permission in ["jobs.administer", "cache.administer"] {
        let declared = ctx.permissions.get(permission).expect("declared");
        assert!(declared.restricted, "{permission}");
    }
}

/// One job has a page: how it stands, why it failed, and what may be done. A private one names
/// nobody there, not even once it failed.
#[corlith_db::test]
async fn a_job_has_a_page_that_says_why_it_failed_and_names_nobody(db: Db) {
    let (app, ops) = ops_app(db).await;
    let ctx = app.context();
    let open = deliver(&ops, ctx, "alice@example.com").await;
    let mut client = operator(&app).await;
    let path = format!("/admin/jobs/{open}");
    let shown = page(&mut client, &path, "Admin/Jobs/Show").await;
    assert_keys(
        &Value::Object(shown.props.clone()),
        &[
            "site",
            "auth",
            "menu",
            "language",
            "errors",
            "job",
            "attempts",
            "queue_paused",
            "can_retry",
            "can_cancel",
        ],
    );
    let job = &shown.props["job"];
    assert_eq!(job["id"], json!(open));
    assert_eq!(job["summary"], json!({ "to": "a***@example.com" }));
    assert!(job.get("payload").is_none() && job.get("unique_key").is_none());
    assert_eq!(shown.props["attempts"], json!([]));
    assert_eq!(shown.props["can_retry"], json!(false));
    assert_eq!(shown.props["can_cancel"], json!(true));
    let text = client.inertia_get(&path).await.text();
    assert!(!text.contains(SECRET) && !text.contains("alice@example.com"));

    let producer = ops.producer.get().expect("handed over");
    let letter = Letter {
        to: "bert@example.com".to_owned(),
    };
    let private = NewJob::new(producer, &letter).expect("job");
    let private = ctx.jobs.jobs().enqueue(private).await.expect("queued").id;
    corlith_jobs::testing::InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    let path = format!("/admin/jobs/{private}");
    let shown = page(&mut client, &path, "Admin/Jobs/Show").await;
    assert_eq!(shown.props["job"]["state"], json!("dead"));
    assert_eq!(shown.props["job"]["sensitive"], json!(true));
    let attempts = shown.props["attempts"].as_array().expect("attempts");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["outcome"], json!("failed"));
    assert_eq!(attempts[0]["error"], json!("550 <[redacted]>: unknown"));
    assert_eq!(shown.props["can_retry"], json!(false), "it was erased");
    for path in [path.as_str(), "/admin/jobs"] {
        let text = client.inertia_get(path).await.text().to_lowercase();
        assert!(!text.contains("bert"), "{path}");
    }
    let gone = format!("/admin/jobs/{}", Uuid::nil());
    let gone = client.inertia_get(&gone).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

/// Pausing takes the permission and the step-up, is recorded once, and is refused for what must
/// not wait.
#[corlith_db::test]
async fn a_queue_is_paused_and_resumed_by_who_may_and_confirmed_it(db: Db) {
    let (app, _ops) = ops_app(db).await;
    let ctx = app.context();
    operator(&app).await;
    let mut client = sign_in(&app, "olga").await;
    let set = async |client: &mut TestClient, queue: &str, what: &str| {
        let path = format!("/admin/jobs/queues/{queue}/{what}");
        send(client, Method::POST, &path, json!({}), "/admin/jobs").await
    };
    let paused = async || {
        let paused = ctx.jobs.jobs().paused().await.expect("reads");
        paused.into_iter().map(|p| p.queue).collect::<Vec<_>>()
    };
    set(&mut client, "packages", "pause").await;
    assert!(paused().await.is_empty(), "it is not confirmed yet");
    step_up(&mut client).await;
    client.inertia_get(corlith_admin::two_step::SECURITY).await;
    let done = set(&mut client, "packages", "pause").await;
    assert_eq!(
        flash_after(&mut client, &done).await,
        ["The queue packages is paused. Jobs that run go on to their end."]
    );
    assert_eq!(paused().await, ["packages"]);
    set(&mut client, "packages", "pause").await;
    let records = actions(ctx, "job.queue.pause").await;
    assert_eq!(records.len(), 1, "what changes nothing is no record");
    assert_eq!(records[0].actor_name, "olga");
    assert_eq!(records[0].summary["queue"], json!("packages"));

    let shown = page(&mut client, "/admin/jobs", "Admin/Jobs/Index").await;
    let of = |queue: &str| {
        let pauses = shown.props["pauses"].as_array().expect("pauses");
        let found = pauses.iter().find(|row| row["queue"] == json!(queue));
        found.expect("listed").clone()
    };
    assert!(of("packages")["paused_at"].is_string());
    assert!(
        !of("packages")["waits"]
            .as_array()
            .expect("types")
            .is_empty()
    );
    assert!(of("default")["paused_at"].is_null());
    for queue in ["mail", "mail_resets", "notifications"] {
        assert_eq!(of(queue)["waits"], json!([]), "{queue}");
        set(&mut client, queue, "pause").await;
    }
    set(&mut client, "no_such_queue", "pause").await;
    assert_eq!(paused().await, ["packages"]);

    // The gate itself asks for the permission, whoever calls it.
    role(ctx, "staff", &["admin.access"]).await;
    let stan = user(ctx, "stan", &["staff"]).await;
    let stan = ctx.access.principal_for(Some(stan.id)).await;
    let stan = Actor::principal(&stan.expect("principal")).from_origin(
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
    );
    for refused in [
        operations::pause_queue(ctx, &stan, "default").await,
        operations::resume_queue(ctx, &stan, "packages").await,
    ] {
        let refused = refused.expect_err("refused");
        assert!(
            matches!(refused, corlith_core::Error::AccessDenied(_)),
            "{refused}"
        );
    }
    assert_eq!(paused().await, ["packages"]);

    let done = set(&mut client, "packages", "resume").await;
    assert_eq!(
        flash_after(&mut client, &done).await,
        ["The jobs of the queue packages run again."]
    );
    assert!(paused().await.is_empty());
    assert_eq!(actions(ctx, "job.queue.resume").await.len(), 1);
}

/// Eighty-second review BW7: which queue may be paused is said by the gate itself, each time for
/// its own reason, and letting one run again takes the step-up as pausing it does.
#[corlith_db::test]
async fn only_a_queue_where_something_may_wait_is_paused(db: Db) {
    let app = AppBuilder::testing(db)
        .module(corlith_admin::AdminModule)
        .settings(|settings| {
            settings.jobs.queues.insert("extra".to_owned(), 1);
        })
        .build()
        .await
        .expect("app builds");
    let ctx = app.context();
    role(ctx, "ops", &["admin.access", "jobs.administer"]).await;
    let olga = user(ctx, "olga", &["ops"]).await;
    let olga = ctx.access.principal_for(Some(olga.id)).await;
    let olga = olga.expect("principal");
    let actor = |stepped_up| {
        Actor::principal(&olga).from_origin(
            Origin::testing(Bearer::Session, stepped_up)
                .with_session("0123456789abcdef".to_owned()),
        )
    };
    let paused = async || {
        let paused = ctx.jobs.jobs().paused().await.expect("reads");
        paused.into_iter().map(|p| p.queue).collect::<Vec<_>>()
    };
    for (queue, why) in [
        ("mail", "what must not wait"),
        ("mail_resets", "what must not wait"),
        ("notifications", "what must not wait"),
        ("elsewhere", "There is no queue"),
        ("extra", "Nothing in the queue"),
    ] {
        let refused = operations::pause_queue(ctx, &actor(true), queue).await;
        let refused = format!("{:?}", refused.expect_err("refused"));
        assert!(refused.contains(why), "{queue}: {refused}");
    }
    assert!(paused().await.is_empty());

    let done = operations::pause_queue(ctx, &actor(true), "packages").await;
    assert!(done.expect("pauses"));
    for refused in [
        operations::pause_queue(ctx, &actor(false), "default").await,
        operations::resume_queue(ctx, &actor(false), "packages").await,
    ] {
        let refused = refused.expect_err("refused");
        assert!(
            matches!(&refused, corlith_core::Error::Validation(errors)
                if !errors.get(corlith_kernel::governance::STEP_UP_FIELD).is_empty()),
            "{refused:?}"
        );
    }
    assert_eq!(paused().await, ["packages"]);
    let done = operations::resume_queue(ctx, &actor(true), "packages").await;
    assert!(done.expect("resumes"));
    assert!(paused().await.is_empty());
}
