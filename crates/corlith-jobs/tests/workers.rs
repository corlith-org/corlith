//! Workers on every backend: many workers in several simulated instances run every job
//! exactly once and never concurrently; concurrency limits, graceful shutdown, cancellation
//! of running jobs, lease loss and panics.
//!
//! These run real workers in real time (polling, heartbeats). The jobs clock is a frozen
//! manual clock, so leases never expire by themselves here; recovery and backoff are
//! covered deterministically in `queue.rs`.

mod common;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use common::{Action, Task, count, fixture};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::{
    CancelOutcome, Job, JobContext, JobError, JobState, Jobs, NewJob, QueueConfig, ShutdownReport,
    Worker, WorkerConfig,
};
use serde::{Deserialize, Serialize};

/// Poll `check` every 10 ms for up to 60 s.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..6000 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

fn config(queues: Vec<QueueConfig>) -> WorkerConfig {
    WorkerConfig {
        queues,
        poll_interval: Duration::from_millis(20),
        heartbeat: Duration::from_millis(50),
        lease: Duration::from_secs(60),
        shutdown_grace: Duration::from_secs(10),
        ..WorkerConfig::default()
    }
}

/// A job that tracks how often and how concurrently each id runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tracked {
    id: u32,
    sleep_ms: u64,
}

impl Job for Tracked {
    const TYPE: &'static str = "test.tracked";
}

#[derive(Debug, Default)]
struct Tracker {
    running: Mutex<HashSet<u32>>,
    runs: Mutex<HashMap<u32, u32>>,
    by_instance: Mutex<HashMap<usize, u32>>,
    overlaps: AtomicUsize,
    current: AtomicUsize,
    peak: AtomicUsize,
}

impl Tracker {
    async fn run(&self, instance: usize, job: Tracked) -> Result<(), JobError> {
        if !self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(job.id)
        {
            self.overlaps.fetch_add(1, Ordering::SeqCst);
        }
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(job.sleep_ms)).await;
        self.current.fetch_sub(1, Ordering::SeqCst);
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&job.id);
        *self
            .runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(job.id)
            .or_default() += 1;
        *self
            .by_instance
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(instance)
            .or_default() += 1;
        Ok(())
    }
}

fn track(jobs: &Jobs, tracker: &Arc<Tracker>, instance: usize) {
    let tracker = Arc::clone(tracker);
    jobs.register::<Tracked, _>(move |job: Tracked, _ctx: JobContext| {
        let tracker = Arc::clone(&tracker);
        async move { tracker.run(instance, job).await }
    })
    .expect("registers");
}

#[corlith_db::test]
async fn many_workers_in_several_instances_run_each_job_exactly_once(db: Db) {
    const JOBS: u32 = 200;
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("corlith_jobs=warn")
        .try_init();
    let f = fixture(db.clone()).await;
    let tracker = Arc::new(Tracker::default());
    let mut workers = Vec::new();
    let mut instances = Vec::new();
    for instance in 0..3 {
        let (jobs, mint) = Jobs::builder(db.clone())
            .manual_time(f.clock.shared())
            .build();
        track(&jobs, &tracker, instance);
        // Each instance enqueues with a producer from its own mint.
        let app = mint
            .module("app", common::app_grants())
            .expect("valid producer");
        instances.push((jobs.clone(), app));
        // Two workers per instance, each with its own concurrency.
        for _ in 0..2 {
            workers.push(
                Worker::start(jobs.clone(), config(vec![QueueConfig::new("default", 4)]))
                    .expect("starts"),
            );
        }
    }
    for id in 0..JOBS {
        let (jobs, app) = &instances[id as usize % 3];
        let job = NewJob::new(
            app,
            &Tracked {
                id,
                sleep_ms: u64::from(id % 5),
            },
        )
        .expect("serializes");
        jobs.enqueue(job).await.expect("enqueue");
    }
    eventually("every job to succeed", || {
        let db = f.db.clone();
        async move { count(&db, Some("succeeded")).await == i64::from(JOBS) }
    })
    .await;
    let mut reports = Vec::new();
    for worker in workers {
        reports.push(worker.shutdown().await);
    }
    assert_eq!(
        tracker.overlaps.load(Ordering::SeqCst),
        0,
        "never concurrently twice"
    );
    let runs = tracker
        .runs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(runs.len(), JOBS as usize, "none lost");
    assert!(runs.values().all(|&n| n == 1), "each exactly once");
    assert_eq!(count(&f.db, None).await, i64::from(JOBS));
    assert!(reports.iter().all(|r| r.released == 0));
    let by_instance = tracker
        .by_instance
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(!by_instance.is_empty());
}

#[corlith_db::test]
async fn a_queue_never_runs_more_than_its_concurrency(db: Db) {
    let f = fixture(db).await;
    let tracker = Arc::new(Tracker::default());
    track(&f.jobs, &tracker, 0);
    for id in 0..12 {
        f.jobs
            .enqueue(NewJob::new(&f.app, &Tracked { id, sleep_ms: 40 }).expect("serializes"))
            .await
            .expect("enqueue");
    }
    let worker = Worker::start(f.jobs.clone(), config(vec![QueueConfig::new("default", 3)]))
        .expect("starts");
    eventually("every job to succeed", || {
        let db = f.db.clone();
        async move { count(&db, Some("succeeded")).await == 12 }
    })
    .await;
    worker.shutdown().await;
    assert_eq!(tracker.peak.load(Ordering::SeqCst), 3);
}

#[corlith_db::test]
async fn shutdown_lets_jobs_finish_then_hands_back_the_rest(db: Db) {
    let f = fixture(db).await;
    let quick = f
        .jobs
        .enqueue(NewJob::new(&f.app, &Task::new(1, Action::Sleep(200))).expect("serializes"))
        .await
        .expect("enqueue")
        .id;
    let slow = f
        .jobs
        .enqueue(NewJob::new(&f.app, &Task::new(2, Action::Sleep(60_000))).expect("serializes"))
        .await
        .expect("enqueue")
        .id;
    let worker = Worker::start(
        f.jobs.clone(),
        WorkerConfig {
            shutdown_grace: Duration::from_millis(1500),
            ..config(vec![QueueConfig::new("default", 2)])
        },
    )
    .expect("starts");
    assert!(worker.id().starts_with("worker-"));
    eventually("both jobs to start", || {
        let db = f.db.clone();
        async move { count(&db, Some("running")).await == 2 }
    })
    .await;
    let report = worker.shutdown().await;
    assert_eq!(
        report,
        ShutdownReport {
            finished: 1,
            released: 1
        }
    );
    // Forty-fifth review AL11: a job is handed back only once its aborted handler has stopped.
    let mut stopped = f
        .log
        .stopped
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    stopped.sort_unstable();
    assert_eq!(stopped, [1, 2], "the released handler has stopped");
    let quick = f.jobs.get(quick).await.expect("reads").expect("exists");
    assert_eq!(quick.state, JobState::Succeeded);
    let slow = f.jobs.get(slow).await.expect("reads").expect("exists");
    assert_eq!(
        (slow.state, slow.attempts),
        (JobState::Pending, 0),
        "not penalized"
    );
    assert_eq!(f.jobs.metrics().snapshot().released, 1);
}

/// Forty-seventh review AN7: a job released while its handler works without reaching an await is
/// handed back only once that handler has stopped: when its row is first seen pending, the
/// handler has said it stopped. The worker runs on threads of its own, so the row is read while
/// the handler blocks one of them. The other direction: a handler that finishes its work in that
/// time has succeeded, and its job is not run again.
#[corlith_db::test]
async fn a_released_job_is_handed_back_only_once_its_handler_has_stopped(db: Db) {
    // The one that succeeds first: it leaves nothing for the second worker to run.
    for finishes in [true, false] {
        let f = fixture(db.clone()).await;
        let (started, stopped) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (at_start, at_stop) = (Arc::clone(&started), Arc::clone(&stopped));
        f.jobs
            .register::<Stalled, _>(move |_job: Stalled, _ctx: JobContext| {
                let (started, stopped) = (Arc::clone(&at_start), Arc::clone(&at_stop));
                async move {
                    started.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(700));
                    stopped.store(true, Ordering::SeqCst);
                    if !finishes {
                        std::future::pending::<()>().await;
                    }
                    Ok(())
                }
            })
            .expect("registers");
        let id = f
            .jobs
            .enqueue(NewJob::new(&f.app, &Stalled).expect("serializes"))
            .await
            .expect("enqueue")
            .id;
        let threads = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("a runtime");
        let worker = {
            let _on = threads.enter();
            Worker::start(
                f.jobs.clone(),
                WorkerConfig {
                    shutdown_grace: Duration::ZERO,
                    ..config(vec![QueueConfig::new("default", 1)])
                },
            )
            .expect("starts")
        };
        eventually("the handler to start", || {
            let started = Arc::clone(&started);
            async move { started.load(Ordering::SeqCst) }
        })
        .await;
        let shutdown = threads.spawn(worker.shutdown());
        let (after, had_stopped) = loop {
            let info = f.jobs.get(id).await.expect("reads").expect("exists");
            let had_stopped = stopped.load(Ordering::SeqCst);
            if info.state != JobState::Running {
                break (info, had_stopped);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        let report = shutdown.await.expect("shut down");
        // Kept to the end of the process: the pool holds connections opened on this runtime, which
        // are dead once it is gone, and the next round may be handed one.
        std::mem::forget(threads);
        assert!(had_stopped, "handed back while its handler still ran");
        let expected = if finishes {
            (JobState::Succeeded, 1, 0)
        } else {
            (JobState::Pending, 0, 1)
        };
        assert_eq!((after.state, after.attempts, report.released), expected);
    }
}

#[corlith_db::test]
async fn cancelling_a_running_job_stops_it(db: Db) {
    let f = fixture(db).await;
    let id = f
        .jobs
        .enqueue(NewJob::new(&f.app, &Task::new(1, Action::UntilCancelled)).expect("serializes"))
        .await
        .expect("enqueue")
        .id;
    let worker = Worker::start(f.jobs.clone(), config(vec![QueueConfig::new("default", 1)]))
        .expect("starts");
    eventually("the job to start", || {
        let db = f.db.clone();
        async move { count(&db, Some("running")).await == 1 }
    })
    .await;
    assert_eq!(
        f.jobs.cancel(id).await.expect("cancels"),
        CancelOutcome::Requested
    );
    eventually("the job to be cancelled", || {
        let db = f.db.clone();
        async move { count(&db, Some("cancelled")).await == 1 }
    })
    .await;
    worker.shutdown().await;
    assert_eq!(f.log.ns(), [1], "ran once, stopped cooperatively");
    assert_eq!(f.hooks.named(corlith_jobs::hooks::CANCELLED).len(), 1);
}

/// A job that must never finish: if its lease is taken over, the worker aborts it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stalled;

impl Job for Stalled {
    const TYPE: &'static str = "test.stalled";
}

#[corlith_db::test]
async fn a_worker_that_loses_its_lease_abandons_the_attempt(db: Db) {
    let f = fixture(db).await;
    let finished = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&finished);
    f.jobs
        .register::<Stalled, _>(move |_job: Stalled, _ctx: JobContext| {
            let flag = Arc::clone(&flag);
            async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                flag.store(true, Ordering::SeqCst);
                Ok(())
            }
        })
        .expect("registers");
    let id = f
        .jobs
        .enqueue(NewJob::new(&f.app, &Stalled).expect("serializes"))
        .await
        .expect("enqueue")
        .id;
    let worker = Worker::start(f.jobs.clone(), config(vec![QueueConfig::new("default", 1)]))
        .expect("starts");
    eventually("the job to start", || {
        let db = f.db.clone();
        async move { count(&db, Some("running")).await == 1 }
    })
    .await;
    // Another worker recovered and re-claimed it meanwhile: the lease token changed.
    f.db.execute(
        &Query::update()
            .table("jobs")
            .value("lease_token", uuid::Uuid::now_v7())
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("steals the lease");
    eventually("the worker to notice", || {
        let jobs = f.jobs.clone();
        async move { jobs.metrics().snapshot().lease_lost == 1 }
    })
    .await;
    worker.shutdown().await;
    assert!(!finished.load(Ordering::SeqCst), "the handler was aborted");
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Running, "left to its new owner");
}

#[corlith_db::test]
async fn a_panicking_handler_does_not_stop_the_worker(db: Db) {
    let f = fixture(db).await;
    for (n, action) in [
        (1, Action::Panic),
        (2, Action::Succeed),
        (3, Action::Panic),
        (4, Action::Succeed),
    ] {
        f.jobs
            .enqueue(
                NewJob::new(&f.app, &Task::new(n, action))
                    .expect("serializes")
                    .max_attempts(1),
            )
            .await
            .expect("enqueue");
    }
    let worker = Worker::start(f.jobs.clone(), config(vec![QueueConfig::new("default", 1)]))
        .expect("starts");
    eventually("every job to finish", || {
        let db = f.db.clone();
        async move {
            count(&db, Some("succeeded")).await == 2 && count(&db, Some("dead")).await == 2
        }
    })
    .await;
    worker.shutdown().await;
    assert_eq!(f.jobs.metrics().snapshot().panicked, 2);
}

#[corlith_db::test]
async fn the_worker_runs_maintenance(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .add_schedule(
            corlith_jobs::Schedule::new(
                &f.app,
                "tick.tock",
                corlith_jobs::Every::interval(Duration::from_secs(60)).expect("valid"),
                &Task::new(5, Action::Succeed),
            )
            .expect("valid"),
        )
        .expect("registers");
    // The schedule row exists and its first tick is due: the worker fires and runs it.
    f.jobs.run_schedules().await.expect("initializes");
    f.clock.advance(Duration::from_secs(60));
    let worker = Worker::start(
        f.jobs.clone(),
        WorkerConfig {
            schedule_interval: Some(Duration::from_millis(20)),
            recovery_interval: Duration::from_millis(20),
            prune_interval: Some(Duration::from_millis(20)),
            ..config(vec![QueueConfig::new("default", 1)])
        },
    )
    .expect("starts");
    eventually("the scheduled job to run", || {
        let log = f.log.clone();
        async move { log.ns() == [5] }
    })
    .await;
    worker.shutdown().await;
    assert_eq!(f.jobs.metrics().snapshot().schedules_fired, 1);
    assert!(matches!(
        Worker::start(f.jobs.clone(), config(vec![QueueConfig::new("default", 0)])),
        Err(Error::Config(_))
    ));
}
