//! Exploit tests for the third security review (T7, T9) and the jobs crate's own
//! adversarial pass, on every backend.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use common::{Action, Task, fixture, start};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{
    Clock, EffectClaim, Every, Grants, Job, JobContext, JobError, JobFilter, JobState, Jobs,
    NewJob, Producer, ProducerMint, QueueConfig, Schedule, Worker, WorkerConfig,
};
use serde::{Deserialize, Serialize};

fn package(mint: &ProducerMint) -> Producer {
    mint.package("squatter", Grants::new().job::<Task>())
        .expect("valid")
}

fn core(mint: &ProducerMint) -> Producer {
    mint.module("system", common::app_grants()).expect("valid")
}

fn task(producer: &Producer, n: u32) -> NewJob {
    NewJob::new(producer, &Task::new(n, Action::Succeed)).expect("serializes")
}

/// T7: a package squats the predictable unique keys of a core schedule's next ticks with
/// far-future jobs, so the core job never runs.
#[corlith_db::test]
async fn t7_a_package_cannot_squat_a_core_schedule_tick(db: Db) {
    let f = fixture(db).await;
    let every = Every::interval(Duration::from_secs(3600)).expect("valid");
    let tick = every.next_after(start()).expect("next tick");
    let schedule =
        Schedule::with_job("system.cleanup", every, task(&core(&f.mint), 7)).expect("valid");
    f.jobs.add_schedule(schedule).expect("registers");
    f.jobs
        .run_schedules()
        .await
        .expect("first run stores the row");
    // The squatter enqueues the core schedule's next unique key, six days out (within
    // what a package may schedule).
    let squat = format!("schedule:system.cleanup:{}", tick.timestamp_micros());
    let _ = f
        .jobs
        .enqueue(
            task(&package(&f.mint), 666)
                .unique_key(squat)
                .run_at(start() + TimeDelta::days(6)),
        )
        .await;
    f.clock.set(tick);
    f.jobs.run_schedules().await.expect("fires");
    f.runner.run_due().await.expect("runs");
    assert_eq!(f.log.ns(), [7], "the core job ran on its tick");
}

/// T7: keys are per producer, so one producer cannot make another's enqueue a no-op.
#[corlith_db::test]
async fn t7_unique_keys_are_namespaced_by_producer(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .enqueue(
            task(&package(&f.mint), 1)
                .unique_key("reindex")
                .run_at(start() + TimeDelta::days(6)),
        )
        .await
        .expect("enqueues");
    let mine = f
        .jobs
        .enqueue(task(&core(&f.mint), 2).unique_key("reindex"))
        .await
        .expect("enqueues");
    assert!(!mine.deduplicated, "another producer's key is not mine");
}

/// T7: a package cannot pick the mail queue, the top priority, a far-future `run_at` or
/// an unbounded number of attempts.
#[corlith_db::test]
async fn t7_a_package_cannot_choose_queue_priority_or_far_future(db: Db) {
    let f = fixture(db).await;
    let far = f
        .jobs
        .enqueue(task(&package(&f.mint), 1).run_at(start() + TimeDelta::days(3650)))
        .await;
    assert!(far.is_err(), "run_at beyond the package bound is refused");
    let id = f
        .jobs
        .enqueue(
            task(&package(&f.mint), 2)
                .queue("mail")
                .priority(i32::MAX)
                .max_attempts(1_000_000),
        )
        .await
        .expect("enqueues")
        .id;
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_ne!(info.queue, "mail", "packages use their own queue");
    assert!(info.priority <= 0, "package priority is clamped");
    assert!(info.max_attempts <= 5, "package attempts are clamped");
}

/// T7: a package's schedule cannot take a core schedule's name (and so its row), and a
/// package cannot register schedules without limit.
#[corlith_db::test]
async fn t7_package_schedules_are_namespaced_and_counted(db: Db) {
    let f = fixture(db).await;
    let hourly = || Every::interval(Duration::from_secs(3600)).expect("valid");
    f.jobs
        .add_schedule(
            Schedule::with_job("system.cleanup", hourly(), task(&package(&f.mint), 1))
                .expect("valid"),
        )
        .expect("a package may use any name in its own namespace");
    f.jobs
        .add_schedule(
            Schedule::with_job("system.cleanup", hourly(), task(&core(&f.mint), 2)).expect("valid"),
        )
        .expect("the core schedule still registers");
    let mut refused = false;
    for n in 0..64 {
        let schedule = Schedule::with_job(format!("p.s{n}"), hourly(), task(&package(&f.mint), n))
            .expect("valid");
        if f.jobs.add_schedule(schedule).is_err() {
            refused = true;
            break;
        }
    }
    assert!(refused, "a package's schedule count is bounded");
}

/// A wall clock five minutes ahead: another instance with a skewed clock.
#[derive(Debug)]
struct Skewed;

impl Clock for Skewed {
    fn now(&self) -> DateTime<Utc> {
        Utc::now() + TimeDelta::minutes(5)
    }
}

/// T9 / roadmap: an instance whose wall clock runs ahead must not recover a job whose
/// lease is still live, so the job does not run twice. Lease decisions use database time.
#[corlith_db::test]
async fn t9_a_skewed_instance_does_not_recover_a_live_lease(db: Db) {
    common::migrate(&db).await;
    let (a, mint) = Jobs::builder(db.clone()).build();
    let log = common::Log::default();
    common::register(&a, &log);
    a.enqueue(task(&core(&mint), 1)).await.expect("enqueues");
    InlineRunner::new(a.clone())
        .lease(Duration::from_secs(60))
        .abandon_one("live-worker", "default")
        .await
        .expect("claims")
        .expect("a job");
    let (b, _) = Jobs::builder(db).clock(Arc::new(Skewed)).build();
    assert_eq!(
        b.recover_expired().await.expect("recovers"),
        0,
        "a live lease is not recovered by a fast clock"
    );
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Effect;

impl Job for Effect {
    const TYPE: &'static str = "test.effect";
}

/// T9: when the lease cannot be renewed (here the renewal hangs on a row lock), the
/// handler is cancelled before the lease runs out, so it never completes its side effect
/// while another instance may already have recovered the job.
#[corlith_db::test]
async fn t9_a_failed_renewal_cancels_the_handler(db: Db) {
    common::migrate(&db).await;
    let (jobs, mint) = Jobs::builder(db.clone()).build();
    let started = Arc::new(AtomicBool::new(false));
    let effect = Arc::new(AtomicU32::new(0));
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let (started, effect, cancelled) = (
            Arc::clone(&started),
            Arc::clone(&effect),
            Arc::clone(&cancelled),
        );
        jobs.register::<Effect, _>(move |_job: Effect, mut ctx: JobContext| {
            let (started, effect, cancelled) = (
                Arc::clone(&started),
                Arc::clone(&effect),
                Arc::clone(&cancelled),
            );
            async move {
                started.store(true, Ordering::SeqCst);
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(4)) => {
                        effect.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                    () = ctx.cancelled() => {
                        cancelled.store(true, Ordering::SeqCst);
                        Err(JobError::retry("cancelled"))
                    }
                }
            }
        })
        .expect("registers");
    }
    let id = jobs
        .enqueue(NewJob::new(&core(&mint), &Effect).expect("serializes"))
        .await
        .expect("enqueues")
        .id;
    let worker = Worker::start(
        jobs.clone(),
        WorkerConfig {
            queues: vec![QueueConfig::new("default", 1)],
            poll_interval: Duration::from_millis(20),
            heartbeat: Duration::from_millis(200),
            lease: Duration::from_millis(1000),
            recovery_interval: Duration::from_secs(3600),
            schedule_interval: None,
            prune_interval: None,
            ..WorkerConfig::default()
        },
    )
    .expect("starts");
    for _ in 0..500 {
        if started.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(started.load(Ordering::SeqCst), "the handler started");
    // Hold the job's row (on SQLite: the write lock), so renewals block.
    let mut lock = db.begin_write().await.expect("begin");
    lock.execute(
        &Query::update()
            .table("jobs")
            .value("priority", 1)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("locks the row");
    tokio::time::sleep(Duration::from_millis(4500)).await;
    let completed = effect.load(Ordering::SeqCst);
    lock.rollback().await.expect("rollback");
    drop(worker);
    assert_eq!(
        completed, 0,
        "the handler did not finish after losing its lease"
    );
    assert!(cancelled.load(Ordering::SeqCst), "it was told to stop");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Spinner;

impl Job for Spinner {
    const TYPE: &'static str = "test.spinner";
}

/// Own pass: a handler that defers by zero spins the worker (and the database) in a hot
/// loop, because a deferral spends no attempt.
#[corlith_db::test]
async fn own_a_zero_deferral_does_not_spin(db: Db) {
    let f = fixture(db).await;
    let runs = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&runs);
    f.jobs
        .register::<Spinner, _>(move |_job: Spinner, _ctx: JobContext| {
            let runs = Arc::clone(&counter);
            async move {
                if runs.fetch_add(1, Ordering::SeqCst) < 20 {
                    Err(JobError::Defer(Duration::ZERO))
                } else {
                    Ok(())
                }
            }
        })
        .expect("registers");
    f.jobs
        .enqueue(NewJob::new(&f.app, &Spinner).expect("serializes"))
        .await
        .expect("enqueues");
    f.runner.run_due().await.expect("runs");
    assert_eq!(runs.load(Ordering::SeqCst), 1, "deferred into the future");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BadRedactor {
    pin: u64,
}

impl Job for BadRedactor {
    const TYPE: &'static str = "test.bad_redactor";

    fn redact_error(&self, _message: &str) -> String {
        panic!("redaction bug");
    }
}

/// Own pass: a panic in a job type's `redact_error` must not escape the worker (stranding
/// the job as running until its lease expires, again and again).
#[corlith_db::test]
async fn own_a_panicking_redactor_does_not_strand_the_job(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .register::<BadRedactor, _>(|job: BadRedactor, _ctx: JobContext| async move {
            Err(JobError::retry(format!("wrong pin {}", job.pin)))
        })
        .expect("registers");
    let id = f
        .jobs
        .enqueue(NewJob::new(&f.app, &BadRedactor { pin: 482_913 }).expect("serializes"))
        .await
        .expect("enqueues")
        .id;
    let runner = f.runner.clone();
    let outcome = tokio::spawn(async move { runner.run_due().await }).await;
    assert!(outcome.is_ok(), "the runner survived the redactor's panic");
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Pending, "retried, not stranded");
    let error = info.last_error.expect("an error is recorded");
    assert!(!error.contains("482913"), "{error}");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pin {
    pin: u64,
}

impl Job for Pin {
    const TYPE: &'static str = "test.pin";
}

/// Own pass: numbers in the payload (a one-time code) are secrets too; an error that
/// quotes one must not store it in the dead-letter record.
#[corlith_db::test]
async fn own_numeric_payload_values_are_redacted_from_errors(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .register::<Pin, _>(|job: Pin, _ctx: JobContext| async move {
            Err(JobError::permanent(format!("code {} rejected", job.pin)))
        })
        .expect("registers");
    let id = f
        .jobs
        .enqueue(NewJob::new(&f.app, &Pin { pin: 739_204 }).expect("serializes"))
        .await
        .expect("enqueues")
        .id;
    f.runner.run_due().await.expect("runs");
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Dead);
    let error = info.last_error.expect("an error");
    assert!(!error.contains("739204"), "{error}");
    let listed = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert!(!format!("{listed:?}").contains("739204"));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mail {
    release_first: bool,
}

impl Job for Mail {
    const TYPE: &'static str = "test.mail";
}

/// T9: a side effect claimed by one attempt is not repeated by the next one (at-least-once
/// delivery, at-most-once effect), unless the attempt released it because it certainly did
/// not happen.
#[corlith_db::test]
async fn t9_a_claimed_side_effect_is_performed_once(db: Db) {
    let f = fixture(db).await;
    let sent = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&sent);
    f.jobs
        .register::<Mail, _>(move |job: Mail, ctx: JobContext| {
            let sent = Arc::clone(&counter);
            async move {
                match ctx.claim_effect("send").await? {
                    EffectClaim::AlreadyClaimed => return Ok(()),
                    EffectClaim::Claimed => {}
                }
                if job.release_first && ctx.attempt() == 1 {
                    // Refused before anything went out: a retry may send.
                    ctx.release_effect("send").await?;
                    return Err(JobError::retry("connection refused"));
                }
                sent.fetch_add(1, Ordering::SeqCst);
                // The send succeeded but recording the job failed (a crash, a lost lease):
                // the job is delivered again.
                if ctx.attempt() == 1 {
                    return Err(JobError::retry("lost after sending"));
                }
                Ok(())
            }
        })
        .expect("registers");
    let once = f
        .jobs
        .enqueue(
            NewJob::new(
                &f.app,
                &Mail {
                    release_first: false,
                },
            )
            .expect("serializes"),
        )
        .await
        .expect("enqueues")
        .id;
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(3600));
    f.runner.run_due().await.expect("runs again");
    assert_eq!(
        sent.load(Ordering::SeqCst),
        1,
        "sent once across two attempts"
    );
    let info = f.jobs.get(once).await.expect("reads").expect("exists");
    assert_eq!((info.state, info.attempts), (JobState::Succeeded, 2));

    f.jobs
        .enqueue(
            NewJob::new(
                &f.app,
                &Mail {
                    release_first: true,
                },
            )
            .expect("serializes"),
        )
        .await
        .expect("enqueues");
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(3600));
    f.runner.run_due().await.expect("runs again");
    assert_eq!(
        sent.load(Ordering::SeqCst),
        2,
        "a released claim is taken again"
    );
    // Pruning removes the claims with their jobs.
    f.clock.advance(Duration::from_secs(40 * 24 * 3600));
    assert_eq!(
        f.jobs
            .prune(&corlith_jobs::Retention::default())
            .await
            .expect("prunes"),
        2
    );
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Fenced;

impl Job for Fenced {
    const TYPE: &'static str = "test.fenced";
}

/// T9: an attempt whose lease was taken over (here: another instance recovered the job
/// and claimed it with a new token) can no longer claim a side effect.
#[corlith_db::test]
async fn t9_an_attempt_without_its_lease_cannot_claim(db: Db) {
    common::migrate(&db).await;
    let (jobs, mint) = Jobs::builder(db.clone()).build();
    let go = Arc::new(tokio::sync::Notify::new());
    let result = Arc::new(std::sync::Mutex::new(None));
    {
        let (go, result) = (Arc::clone(&go), Arc::clone(&result));
        jobs.register::<Fenced, _>(move |_job: Fenced, ctx: JobContext| {
            let (go, result) = (Arc::clone(&go), Arc::clone(&result));
            async move {
                go.notified().await;
                let claim = ctx.claim_effect("send").await;
                *result.lock().expect("not poisoned") = Some(claim);
                Ok(())
            }
        })
        .expect("registers");
    }
    let id = jobs
        .enqueue(NewJob::new(&core(&mint), &Fenced).expect("serializes"))
        .await
        .expect("enqueues")
        .id;
    let worker = Worker::start(
        jobs.clone(),
        WorkerConfig {
            queues: vec![QueueConfig::new("default", 1)],
            poll_interval: Duration::from_millis(20),
            heartbeat: Duration::from_secs(30),
            lease: Duration::from_secs(60),
            recovery_interval: Duration::from_secs(3600),
            schedule_interval: None,
            prune_interval: None,
            ..WorkerConfig::default()
        },
    )
    .expect("starts");
    for _ in 0..500 {
        if jobs.get(id).await.expect("reads").expect("exists").state == JobState::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Another instance took the job over.
    db.execute(
        &Query::update()
            .table("jobs")
            .value("lease_token", uuid::Uuid::now_v7())
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("takes over");
    go.notify_one();
    for _ in 0..500 {
        if result.lock().expect("not poisoned").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    worker.shutdown().await;
    let claim = result.lock().expect("not poisoned").clone();
    assert!(
        matches!(claim, Some(Err(JobError::Retry(_)))),
        "the stale attempt was refused: {claim:?}"
    );
}
