//! The queue on every backend: the transactional outbox, ordering, deduplication, retries,
//! dead letters, redaction, quotas, administration and recovery.

mod common;

use std::time::Duration;

use common::{Action, Secretive, Task, count, fixture};
use corlith_core::Error;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Backend, Db};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{
    CancelOutcome, Grants, JobFilter, JobState, Jobs, NewJob, Producer, Purge, Quota, Retention,
    hooks,
};
use serde_json::json;

fn task(producer: &Producer, n: u32, action: Action) -> NewJob {
    NewJob::new(producer, &Task::new(n, action)).expect("serializes")
}

#[corlith_db::test]
async fn enqueue_in_commits_with_the_caller_and_rollback_leaves_nothing(db: Db) {
    let f = fixture(db).await;
    let mut tx = f.db.begin_write().await.expect("begin");
    f.jobs
        .enqueue_in(&mut tx, task(&f.app, 1, Action::Succeed))
        .await
        .expect("enqueues");
    tx.rollback().await.expect("rollback");
    assert_eq!(count(&f.db, None).await, 0, "rolled back with the caller");

    let mut tx = f.db.begin_write().await.expect("begin");
    let enqueued = f
        .jobs
        .enqueue_in(&mut tx, task(&f.app, 2, Action::Succeed))
        .await
        .expect("enqueues");
    assert!(!enqueued.deduplicated);
    // Not visible to other connections (workers) before the commit. (A claim would wait
    // for the open write transaction on SQLite, so this reads instead.)
    assert_eq!(count(&f.db, None).await, 0);
    tx.commit().await.expect("commit");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(f.log.ns(), [2]);
    let info = f
        .jobs
        .get(enqueued.id)
        .await
        .expect("reads")
        .expect("exists");
    assert_eq!(info.state, JobState::Succeeded);
    assert_eq!(info.summary, json!({ "n": 2 }));
    assert_eq!(info.attempts, 1);
    assert!(info.finished_at.is_some() && info.lease_expires_at.is_none());
}

#[corlith_db::test]
async fn due_jobs_run_by_priority_and_delayed_ones_wait(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .enqueue(task(&f.app, 1, Action::Succeed))
        .await
        .expect("enqueue");
    f.jobs
        .enqueue(task(&f.app, 2, Action::Succeed).priority(10))
        .await
        .expect("enqueue");
    f.jobs
        .enqueue(task(&f.app, 3, Action::Succeed).delay(Duration::from_secs(60)))
        .await
        .expect("enqueue");
    f.jobs
        .enqueue(
            task(&f.app, 4, Action::Succeed)
                .run_at(common::start() + chrono::TimeDelta::seconds(30)),
        )
        .await
        .expect("enqueue");
    f.jobs
        .enqueue(task(&f.app, 5, Action::Succeed).priority(-1))
        .await
        .expect("enqueue");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 3);
    assert_eq!(f.log.ns(), [2, 1, 5]);
    f.clock.advance(Duration::from_secs(30));
    f.runner.run_due().await.expect("runs");
    assert_eq!(f.log.ns(), [2, 1, 5, 4]);
    f.clock.advance(Duration::from_secs(30));
    f.runner.run_due().await.expect("runs");
    assert_eq!(f.log.ns(), [2, 1, 5, 4, 3]);
    // Queues are separate.
    f.jobs
        .enqueue(task(&f.app, 6, Action::Succeed).queue("other"))
        .await
        .expect("enqueue");
    assert_eq!(
        f.runner
            .run_queue("default")
            .await
            .expect("runs")
            .attempts(),
        0
    );
    assert_eq!(
        f.runner.run_queue("other").await.expect("runs").succeeded,
        1
    );
}

#[corlith_db::test]
async fn unique_keys_deduplicate_until_the_job_finishes(db: Db) {
    let f = fixture(db).await;
    let first = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Succeed).unique_key("user:42:welcome"))
        .await
        .expect("enqueue");
    let mut tx = f.db.begin_write().await.expect("begin");
    let second = f
        .jobs
        .enqueue_in(
            &mut tx,
            task(&f.app, 2, Action::Succeed).unique_key("user:42:welcome"),
        )
        .await
        .expect("deduplicated, not an error");
    // The caller's transaction is still usable after a duplicate (Postgres would have
    // aborted it had the insert failed).
    f.jobs
        .enqueue_in(&mut tx, task(&f.app, 3, Action::Succeed))
        .await
        .expect("transaction still usable");
    tx.commit().await.expect("commit");
    assert!(second.deduplicated);
    assert_eq!(second.id, first.id);
    assert_eq!(f.jobs.metrics().snapshot().deduplicated, 1);
    f.runner.run_due().await.expect("runs");
    assert_eq!(f.log.ns(), [1, 3]);
    // Finished: the key is free again.
    let third = f
        .jobs
        .enqueue(task(&f.app, 4, Action::Succeed).unique_key("user:42:welcome"))
        .await
        .expect("enqueue");
    assert!(!third.deduplicated && third.id != first.id);
    let info = f.jobs.get(first.id).await.expect("reads").expect("exists");
    assert_eq!(info.unique_key, None, "released on completion");
}

#[corlith_db::test]
async fn failures_back_off_then_die_with_a_redacted_bounded_error(db: Db) {
    let f = fixture(db).await;
    let id = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Retry))
        .await
        .expect("enqueue")
        .id;
    let report = f.runner.run_due().await.expect("runs");
    assert_eq!(report.retried, 1);
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Pending);
    assert_eq!(
        (info.run_at - common::start()).num_seconds(),
        10,
        "base delay"
    );
    let error = info.last_error.expect("error kept");
    assert!(!error.contains("secret-value-1"), "{error}");
    assert!(
        error.contains("[redacted]") && error.contains("[gone]"),
        "{error}"
    );
    // Not due yet.
    f.clock.advance(Duration::from_secs(9));
    assert_eq!(f.runner.run_due().await.expect("runs").attempts(), 0);
    f.clock.advance(Duration::from_secs(1));
    assert_eq!(f.runner.run_due().await.expect("runs").retried, 1);
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!((info.run_at - common::start()).num_seconds(), 30, "doubled");
    f.clock.advance(Duration::from_secs(20));
    assert_eq!(f.runner.run_due().await.expect("runs").dead, 1);
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Dead);
    assert_eq!(info.attempts, 3);
    assert!(!info.payload_erased, "only sensitive payloads are erased");
    assert_eq!(f.log.runs(), [(1, 1), (1, 2), (1, 3)]);
    assert_eq!(f.hooks.named(hooks::FAILED).len(), 2);
    let dead = f.hooks.named(hooks::DEAD);
    assert_eq!(dead.len(), 1);
    assert_eq!(dead[0]["id"], json!(id));
    assert!(
        !dead[0]["error"]
            .as_str()
            .expect("text")
            .contains("secret-value")
    );
    // No hook ever carries the payload.
    for (hook, payload) in f.hooks.all() {
        assert!(!payload.to_string().contains("secret-value"), "{hook}");
    }
    // Retry from the dead letter state.
    f.jobs.retry(id).await.expect("retries");
    assert_eq!(
        f.jobs.retry(id).await.expect_err("pending").code(),
        "conflict"
    );
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!((info.state, info.attempts), (JobState::Pending, 0));
}

#[corlith_db::test]
async fn permanent_errors_panics_timeouts_and_retry_after(db: Db) {
    let f = fixture(db).await;
    let permanent = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Permanent))
        .await
        .expect("enqueue")
        .id;
    let panics = f
        .jobs
        .enqueue(task(&f.app, 2, Action::Panic))
        .await
        .expect("enqueue")
        .id;
    let slow = f
        .jobs
        .enqueue(task(&f.app, 3, Action::Sleep(10_000)).timeout(Duration::from_millis(50)))
        .await
        .expect("enqueue")
        .id;
    let later = f
        .jobs
        .enqueue(task(&f.app, 4, Action::RetryAfter(30)))
        .await
        .expect("enqueue")
        .id;
    let report = f.runner.run_due().await.expect("runs despite the panic");
    assert_eq!(report.dead, 1);
    assert_eq!(report.retried, 3);
    assert_eq!((report.panicked, report.timed_out), (1, 1));
    let state = |id| {
        let jobs = f.jobs.clone();
        async move { jobs.get(id).await.expect("reads").expect("exists") }
    };
    let dead = state(permanent).await;
    assert_eq!((dead.state, dead.attempts), (JobState::Dead, 1));
    assert_eq!(dead.last_error.as_deref(), Some("rejected for good"));
    let panicked = state(panics).await;
    assert_eq!(panicked.last_error.as_deref(), Some("the handler panicked"));
    assert_eq!(panicked.state, JobState::Pending);
    let timed_out = state(slow).await;
    assert!(
        timed_out
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("timed out")),
        "{timed_out:?}"
    );
    let retry_after = state(later).await;
    assert_eq!((retry_after.run_at - common::start()).num_seconds(), 30);
    let metrics = f.jobs.metrics().snapshot();
    assert_eq!(
        (metrics.panicked, metrics.timed_out, metrics.dead),
        (1, 1, 1)
    );
}

#[corlith_db::test]
async fn deferring_does_not_spend_an_attempt(db: Db) {
    let f = fixture(db).await;
    let id = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Defer(60)))
        .await
        .expect("enqueue")
        .id;
    for _ in 0..5 {
        assert_eq!(f.runner.run_due().await.expect("runs").deferred, 1);
        f.clock.advance(Duration::from_secs(60));
    }
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!((info.state, info.attempts), (JobState::Pending, 0));
    assert_eq!(f.jobs.metrics().snapshot().deferred, 5);
}

#[corlith_db::test]
async fn sensitive_payloads_are_erased_once_final(db: Db) {
    let f = fixture(db).await;
    let job = NewJob::new(
        &f.app,
        &Secretive {
            token: "reset-token-abcdef".into(),
        },
    )
    .expect("serializes");
    let id = f.jobs.enqueue(job).await.expect("enqueue").id;
    let flagged = f
        .jobs
        .enqueue(task(&f.app, 7, Action::Succeed).sensitive())
        .await
        .expect("enqueue")
        .id;
    f.runner.run_due().await.expect("runs");
    for id in [id, flagged] {
        let info = f.jobs.get(id).await.expect("reads").expect("exists");
        assert!(info.payload_erased, "{info:?}");
        let (payload,): (Option<serde_json::Value>,) =
            f.db.fetch_one(
                &Query::select()
                    .column("payload")
                    .from("jobs")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .map(
                |(json,): (Option<corlith_db::sqlx::types::Json<serde_json::Value>>,)| {
                    (json.map(|json| json.0),)
                },
            )
            .expect("reads");
        assert_eq!(payload, None);
    }
    let error = f.jobs.retry(id).await.expect_err("cannot retry");
    assert!(matches!(error, Error::Conflict(ref m) if m.contains("erased")));
    let listed = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert!(!format!("{listed:?}").contains("reset-token"));
}

#[corlith_db::test]
async fn refuses_unknown_types_large_payloads_and_bad_options(db: Db) {
    let f = fixture(db.clone()).await;
    let bare = Jobs::new(db).0;
    let error = bare
        .enqueue(task(&f.app, 1, Action::Succeed))
        .await
        .expect_err("unregistered");
    assert!(matches!(error, Error::Validation(ref e) if !e.get("job_type").is_empty()));
    let big = NewJob::new(
        &f.app,
        &Task {
            n: 1,
            secret: "x".repeat(300 * 1024),
            action: Action::Succeed,
        },
    )
    .expect("serializes");
    let error = f.jobs.enqueue(big).await.expect_err("too large");
    assert!(matches!(error, Error::Validation(ref e) if !e.get("payload").is_empty()));
    for bad in [
        task(&f.app, 1, Action::Succeed).queue("Not Valid"),
        task(&f.app, 1, Action::Succeed).max_attempts(0),
        task(&f.app, 1, Action::Succeed).unique_key("a\r\nb"),
    ] {
        assert!(matches!(
            f.jobs.enqueue(bad).await,
            Err(Error::Validation(_))
        ));
    }
    assert_eq!(count(&f.db, None).await, 0);
    assert!(
        f.jobs
            .register::<Task, _>(|_: Task, _| async { Ok(()) })
            .is_err()
    );
    assert!(f.jobs.is_registered("test.task") && !bare.is_registered("test.task"));
}

#[corlith_db::test]
async fn package_quotas_are_exact_under_concurrency(db: Db) {
    let f = fixture(db).await;
    assert!(
        f.mint.package("UPPER", Grants::new()).is_err(),
        "producer names are checked"
    );
    let package = f
        .mint
        .package("calendar", Grants::new().job::<Task>())
        .expect("valid");
    assert_eq!(f.jobs.quota(&package), Quota::default());
    // Modules have the module default (fourth review: no unbounded producer).
    assert_eq!(
        f.jobs
            .quota(&f.mint.module("mail", Grants::new()).expect("valid")),
        Quota::MODULE
    );
    f.jobs.set_quota(
        &package,
        Quota {
            max_pending: 5,
            max_payload_bytes: 200,
            ..Quota::default()
        },
    );
    let attempts = (0..12).map(|n| {
        let jobs = f.jobs.clone();
        let job = task(&package, n, Action::Succeed);
        async move { jobs.enqueue(job).await }
    });
    let results = futures::future::join_all(attempts).await;
    let accepted = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(accepted, 5, "{results:?}");
    for refused in results.iter().filter_map(|r| r.as_ref().err()) {
        assert!(matches!(refused, Error::Validation(e) if !e.get("producer").is_empty()));
    }
    let big = NewJob::new(
        &package,
        &Task {
            n: 99,
            secret: "y".repeat(300),
            action: Action::Succeed,
        },
    )
    .expect("serializes");
    // Over the package's payload limit even though it is under the global one.
    f.runner.run_due().await.expect("runs");
    let error = f.jobs.enqueue(big).await.expect_err("too large");
    assert!(matches!(error, Error::Validation(ref e) if !e.get("payload").is_empty()));
    // Finished jobs no longer count.
    f.jobs
        .enqueue(task(&package, 100, Action::Succeed))
        .await
        .expect("room again");
    let listed = f
        .jobs
        .list(&JobFilter {
            producer: Some(package.key()),
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(listed.len(), 6);
}

#[corlith_db::test]
async fn administration(db: Db) {
    let f = fixture(db).await;
    let a = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Succeed))
        .await
        .expect("enqueue")
        .id;
    let b = f
        .jobs
        .enqueue(task(&f.app, 2, Action::Permanent))
        .await
        .expect("enqueue")
        .id;
    let c = f
        .jobs
        .enqueue(task(&f.app, 3, Action::Succeed).delay(Duration::from_secs(3600)))
        .await
        .expect("enqueue")
        .id;
    let d = f
        .jobs
        .enqueue(
            task(&f.app, 4, Action::Succeed)
                .queue("other")
                .delay(Duration::from_secs(3600)),
        )
        .await
        .expect("enqueue")
        .id;
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        f.jobs.cancel(c).await.expect("cancels"),
        CancelOutcome::Cancelled
    );
    assert_eq!(
        f.jobs.cancel(a).await.expect("finished"),
        CancelOutcome::AlreadyFinished
    );
    assert!(matches!(
        f.jobs.cancel(uuid::Uuid::now_v7()).await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(f.hooks.named(hooks::CANCELLED).len(), 1);
    let mut counts: Vec<(String, JobState, u64)> = f
        .jobs
        .counts()
        .await
        .expect("counts")
        .into_iter()
        .map(|c| (c.queue, c.state, c.count))
        .collect();
    counts.sort_by(|x, y| (x.0.as_str(), x.1.as_str()).cmp(&(y.0.as_str(), y.1.as_str())));
    assert_eq!(
        counts,
        [
            ("default".to_owned(), JobState::Cancelled, 1),
            ("default".to_owned(), JobState::Dead, 1),
            ("default".to_owned(), JobState::Succeeded, 1),
            ("other".to_owned(), JobState::Pending, 1),
        ]
    );
    let dead = f
        .jobs
        .list(&JobFilter {
            state: Some(JobState::Dead),
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(dead.iter().map(|j| j.id).collect::<Vec<_>>(), [b]);
    let paged = f
        .jobs
        .list(&JobFilter {
            limit: 2,
            offset: 1,
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(
        paged.iter().map(|j| j.id).collect::<Vec<_>>(),
        [c, b],
        "newest first"
    );
    let typed = f
        .jobs
        .list(&JobFilter {
            job_type: Some("test.task".into()),
            queue: Some("other".into()),
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(typed.iter().map(|j| j.id).collect::<Vec<_>>(), [d]);
    assert!(
        f.jobs
            .get(uuid::Uuid::now_v7())
            .await
            .expect("reads")
            .is_none()
    );
    // A cancelled job can be retried.
    f.jobs.retry(c).await.expect("retries cancelled");
    assert!(matches!(f.jobs.retry(a).await, Err(Error::Conflict(_))));
    assert!(matches!(
        f.jobs.retry(uuid::Uuid::now_v7()).await,
        Err(Error::NotFound(_))
    ));

    // Purge: only final states.
    assert!(matches!(
        f.jobs
            .purge(&Purge {
                state: JobState::Pending,
                finished_before: common::start(),
                queue: None,
            })
            .await,
        Err(Error::Validation(_))
    ));
    f.clock.advance(Duration::from_secs(10));
    let purged = f
        .jobs
        .purge(&Purge {
            state: JobState::Dead,
            finished_before: f.jobs.now().await.expect("now"),
            queue: Some("default".into()),
        })
        .await
        .expect("purges");
    assert_eq!(purged, 1);
    assert!(f.jobs.get(b).await.expect("reads").is_none());

    // Retention: the succeeded job is pruned after a day, not before.
    let retention = Retention::default();
    assert_eq!(f.jobs.prune(&retention).await.expect("prunes"), 0);
    f.clock.advance(Duration::from_secs(24 * 3600));
    assert_eq!(f.jobs.prune(&retention).await.expect("prunes"), 1);
    assert!(f.jobs.get(a).await.expect("reads").is_none());
    assert_eq!(f.jobs.metrics().snapshot().pruned, 1);
}

#[corlith_db::test]
async fn pruning_works_in_batches(db: Db) {
    let f = fixture(db).await;
    for n in 0..1100 {
        f.jobs
            .enqueue(task(&f.app, n, Action::Succeed))
            .await
            .expect("enqueue");
    }
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1100);
    f.clock.advance(Duration::from_secs(2 * 24 * 3600));
    assert_eq!(
        f.jobs.prune(&Retention::default()).await.expect("prunes"),
        1100
    );
    assert_eq!(count(&f.db, None).await, 0);
}

#[corlith_db::test]
async fn expired_leases_are_recovered(db: Db) {
    let f = fixture(db).await;
    let runner = f.runner.clone().lease(Duration::from_secs(60));
    let retry = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Succeed))
        .await
        .expect("enqueue")
        .id;
    let last = f
        .jobs
        .enqueue(task(&f.app, 2, Action::Succeed).max_attempts(1))
        .await
        .expect("enqueue")
        .id;
    let cancel = f
        .jobs
        .enqueue(task(&f.app, 3, Action::Succeed))
        .await
        .expect("enqueue")
        .id;
    for _ in 0..3 {
        runner
            .abandon_one("crashed-worker", "default")
            .await
            .expect("claims")
            .expect("a job");
    }
    assert_eq!(
        f.jobs.cancel(cancel).await.expect("requests"),
        CancelOutcome::Requested
    );
    let running = f.jobs.get(retry).await.expect("reads").expect("exists");
    assert_eq!(running.state, JobState::Running);
    assert_eq!(running.locked_by.as_deref(), Some("crashed-worker"));
    assert!(running.lease_expires_at.is_some());
    // Leases still valid: nothing to recover, nothing to run.
    f.clock.advance(Duration::from_secs(59));
    assert_eq!(runner.recover().await.expect("recovers"), 0);
    assert_eq!(runner.run_due().await.expect("runs").attempts(), 0);
    f.clock.advance(Duration::from_secs(2));
    assert_eq!(runner.recover().await.expect("recovers"), 3);
    let state = |id| {
        let jobs = f.jobs.clone();
        async move { jobs.get(id).await.expect("reads").expect("exists").state }
    };
    assert_eq!(state(retry).await, JobState::Pending);
    assert_eq!(state(last).await, JobState::Dead);
    assert_eq!(state(cancel).await, JobState::Cancelled);
    assert_eq!(f.hooks.named(hooks::RECOVERED), [json!({ "count": 3 })]);
    assert_eq!(runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(
        f.log.runs(),
        [(1, 2)],
        "the recovered attempt is the second"
    );
    assert_eq!(f.jobs.metrics().snapshot().recovered, 3);
}

#[corlith_db::test]
async fn a_job_without_a_local_handler_is_put_back(db: Db) {
    let f = fixture(db.clone()).await;
    let id = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Succeed))
        .await
        .expect("enqueue")
        .id;
    // Another instance, built from older code without this job type's handler.
    let old = Jobs::builder(db).manual_time(f.clock.shared()).build().0;
    let report = InlineRunner::new(old).run_due().await.expect("runs");
    assert_eq!(report.deferred, 1);
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!((info.state, info.attempts), (JobState::Pending, 0));
    assert_eq!((info.run_at - common::start()).num_seconds(), 60);
}

/// Postgres, MySQL and MariaDB skip a row another transaction has locked instead of waiting
/// for it; SQLite serializes claims on its write lock instead (the claimer waits, then
/// proceeds), so it never deadlocks.
#[corlith_db::test]
async fn claims_skip_locked_rows_or_wait_for_the_sqlite_write_lock(db: Db) {
    let f = fixture(db).await;
    let a = f
        .jobs
        .enqueue(task(&f.app, 1, Action::Succeed).priority(5))
        .await
        .expect("enqueue")
        .id;
    f.jobs
        .enqueue(task(&f.app, 2, Action::Succeed))
        .await
        .expect("enqueue");
    let lock_a = Query::select()
        .column("id")
        .from("jobs")
        .and_where(Expr::col("id").eq(a))
        .lock_exclusive()
        .to_owned();
    if f.db.backend() == Backend::Sqlite {
        let mut holder = f.db.begin_write().await.expect("write lock");
        let _: Vec<(uuid::Uuid,)> = holder.fetch_all(&lock_a).await.expect("reads");
        let runner = f.runner.clone();
        let claim = tokio::spawn(async move { runner.run_due().await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!claim.is_finished(), "the claimer waits for the write lock");
        holder.commit().await.expect("release");
        let report = claim.await.expect("joins").expect("runs after the lock");
        assert_eq!(report.succeeded, 2);
        assert_eq!(f.log.ns(), [1, 2]);
    } else {
        let mut holder = f.db.begin().await.expect("begin");
        let _: Vec<(uuid::Uuid,)> = holder.fetch_all(&lock_a).await.expect("locks row a");
        let report = tokio::time::timeout(Duration::from_secs(10), f.runner.run_due())
            .await
            .expect("not blocked by the locked row")
            .expect("runs");
        assert_eq!(report.succeeded, 1);
        assert_eq!(
            f.log.ns(),
            [2],
            "the locked higher-priority row was skipped"
        );
        holder.commit().await.expect("release");
        assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
        assert_eq!(f.log.ns(), [2, 1]);
    }
}
