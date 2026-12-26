//! Producers that take turns in a queue packages share, queues that are paused, and what is kept
//! of attempts that failed, on every backend.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Action, Fixture, Task, count, fixture, register};
use corlith_core::hooks::acting_class;
use corlith_core::{Error, HookBus, handler_fn};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{
    AttemptOutcome, Every, Grants, Job, JobContext, JobError, JobState, Jobs, JobsConfig, NewJob,
    PACKAGE_QUEUE, Producer, ProducerMint, Purge, QueueConfig, Schedule, Worker, WorkerConfig,
    hooks,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn package(mint: &ProducerMint, id: &str) -> Producer {
    mint.package(id, Grants::new().job::<Task>())
        .expect("valid")
}

fn task(producer: &Producer, n: u32, action: Action) -> NewJob {
    NewJob::new(producer, &Task::new(n, action)).expect("serializes")
}

async fn enqueue(jobs: &Jobs, job: NewJob) -> Uuid {
    jobs.enqueue(job).await.expect("enqueues").id
}

async fn attempt_rows(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("job_attempts")
                .to_owned(),
        )
        .await
        .expect("counts");
    count
}

async fn pause(jobs: &Jobs, queue: &str) -> corlith_core::Result<bool> {
    let mut tx = jobs.db().begin_write().await.expect("begins");
    let paused = jobs.pause_in(&mut tx, queue).await?;
    tx.commit().await.expect("commits");
    Ok(paused)
}

async fn resume(jobs: &Jobs, queue: &str) -> bool {
    let mut tx = jobs.db().begin_write().await.expect("begins");
    let resumed = jobs.resume_in(&mut tx, queue).await.expect("resumes");
    tx.commit().await.expect("commits");
    resumed
}

/// The loud package's jobs were all there first; each of the others has its turn in every round,
/// and each package's own go by priority, then due time.
#[corlith_db::test]
async fn a_package_with_many_due_jobs_delays_no_other(db: Db) {
    let f = fixture(db).await;
    let loud = package(&f.mint, "loud");
    for n in 0..30 {
        // The last of them first: their priority rises.
        let priority = i32::try_from(n).expect("small") - 100;
        enqueue(&f.jobs, task(&loud, n, Action::Succeed).priority(priority)).await;
    }
    f.clock.advance(Duration::from_secs(10));
    for (id, first) in [("alpha", 100), ("zeta", 200)] {
        let producer = package(&f.mint, id);
        for n in first..first + 3 {
            enqueue(&f.jobs, task(&producer, n, Action::Succeed)).await;
            f.clock.advance(Duration::from_secs(1));
        }
    }
    f.runner.run_queue(PACKAGE_QUEUE).await.expect("runs");
    let order = f.log.ns();
    assert_eq!(
        order[..9],
        [100, 29, 200, 101, 28, 201, 102, 27, 202],
        "in turn: {order:?}"
    );
    assert_eq!(order[9..], (0..27).rev().collect::<Vec<_>>());

    // The turn is remembered, not begun anew by each worker: after `loud` comes `zeta`.
    enqueue(
        &f.jobs,
        task(&package(&f.mint, "alpha"), 1, Action::Succeed),
    )
    .await;
    enqueue(&f.jobs, task(&package(&f.mint, "zeta"), 2, Action::Succeed)).await;
    let other = InlineRunner::new(f.jobs.clone());
    other.run_due().await.expect("runs");
    assert_eq!(f.log.ns()[36..], [2, 1]);
}

/// A claim of several takes one of each producer before a second of any.
#[corlith_db::test]
async fn a_claim_of_several_is_shared_out(db: Db) {
    let f = fixture(db).await;
    for (id, jobs) in [("loud", 20), ("quiet", 1), ("shy", 1)] {
        let producer = package(&f.mint, id);
        for n in 0..jobs {
            enqueue(&f.jobs, task(&producer, n, Action::Sleep(60_000))).await;
        }
    }
    let worker = Worker::start(
        f.jobs.clone(),
        WorkerConfig {
            queues: vec![QueueConfig::new(PACKAGE_QUEUE, 5)],
            shutdown_grace: Duration::ZERO,
            ..WorkerConfig::default()
        },
    )
    .expect("starts");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while f.log.runs().len() < 5 {
        assert!(tokio::time::Instant::now() < deadline, "five start");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut running: BTreeMap<String, usize> = BTreeMap::new();
    for info in f.jobs.list(&Default::default()).await.expect("lists") {
        if info.state == JobState::Running {
            *running.entry(info.producer).or_default() += 1;
        }
    }
    worker.shutdown().await;
    assert_eq!(
        running.into_iter().collect::<Vec<_>>(),
        [
            ("package:loud".to_owned(), 3),
            ("package:quiet".to_owned(), 1),
            ("package:shy".to_owned(), 1)
        ]
    );
}

/// Two workers of two processes: nothing runs twice, nothing is lost, and the packages with few
/// jobs are done long before the one with many.
#[corlith_db::test]
async fn two_workers_run_each_job_once_and_starve_no_package(db: Db) {
    const LOUD: u32 = 150;
    const QUIET: u32 = 10;
    let f = fixture(db.clone()).await;
    let started = Arc::new(Mutex::new(Vec::<(String, u32)>::new()));
    let mut processes = Vec::new();
    for _ in 0..2 {
        let (jobs, mint) = Jobs::builder(db.clone())
            .manual_time(f.clock.shared())
            .build();
        let started = Arc::clone(&started);
        jobs.register_package_type::<Task, _>(move |task: Task, _: JobContext| {
            let started = Arc::clone(&started);
            async move {
                started
                    .lock()
                    .expect("not poisoned")
                    .push((task.secret, task.n));
                tokio::time::sleep(Duration::from_millis(3)).await;
                Ok(())
            }
        })
        .expect("registers");
        processes.push((jobs, mint));
    }
    let (jobs, mint) = &processes[0];
    let mut all = BTreeSet::new();
    for (id, many) in [
        ("loud", LOUD),
        ("one", QUIET),
        ("three", QUIET),
        ("two", QUIET),
    ] {
        let producer = package(mint, id);
        for n in 0..many {
            let job = Task {
                n,
                secret: id.to_owned(),
                action: Action::Succeed,
            };
            enqueue(jobs, NewJob::new(&producer, &job).expect("serializes")).await;
            all.insert((id.to_owned(), n));
        }
    }
    let workers: Vec<Worker> = processes
        .iter()
        .map(|(jobs, _)| {
            Worker::start(
                jobs.clone(),
                WorkerConfig {
                    queues: vec![QueueConfig::new(PACKAGE_QUEUE, 2)],
                    poll_interval: Duration::from_millis(20),
                    ..WorkerConfig::default()
                },
            )
            .expect("starts")
        })
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    while count(&db, Some("succeeded")).await < i64::try_from(all.len()).expect("few") {
        assert!(tokio::time::Instant::now() < deadline, "all are run");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for worker in workers {
        worker.shutdown().await;
    }
    let started = started.lock().expect("not poisoned").clone();
    assert_eq!(started.len(), all.len(), "none twice");
    assert_eq!(started.iter().cloned().collect::<BTreeSet<_>>(), all);
    let last_quiet = started
        .iter()
        .rposition(|(id, _)| id != "loud")
        .expect("they ran");
    // Ten rounds of four; two claims at the same turn may give one package a turn too many.
    assert!(
        last_quiet < 90,
        "the last of the few was number {last_quiet}"
    );
}

/// Claims at the same moment never take the same job.
#[corlith_db::test]
async fn claims_at_the_same_moment_take_different_jobs(db: Db) {
    let f = fixture(db).await;
    for id in ["a", "b", "c"] {
        let producer = package(&f.mint, id);
        for n in 0..8 {
            enqueue(&f.jobs, task(&producer, n, Action::Succeed)).await;
        }
    }
    let mut taken = Vec::new();
    for round in 0..3 {
        let claims = (0..8).map(|worker| {
            let runner = f.runner.clone();
            async move {
                runner
                    .abandon_one(&format!("w{round}-{worker}"), PACKAGE_QUEUE)
                    .await
            }
        });
        for claim in futures::future::join_all(claims).await {
            taken.push(claim.expect("claims").expect("there is one for each"));
        }
    }
    let different: BTreeSet<Uuid> = taken.iter().copied().collect();
    assert_eq!(different.len(), 24, "{taken:?}");
    assert_eq!(
        f.runner
            .abandon_one("late", PACKAGE_QUEUE)
            .await
            .expect("claims"),
        None
    );
}

/// A backup carries the jobs without `job_producers`: a worker enters who is missing.
#[corlith_db::test]
async fn a_producer_that_is_missing_after_a_restore_gets_its_turn(db: Db) {
    let f = fixture(db).await;
    enqueue(&f.jobs, task(&package(&f.mint, "back"), 1, Action::Succeed)).await;
    f.db.execute(&Query::delete().from_table("job_producers").to_owned())
        .await
        .expect("deletes");
    assert_eq!(f.jobs.enter_producers().await.expect("enters"), 1);
    assert_eq!(f.jobs.enter_producers().await.expect("enters"), 0);
    f.db.execute(&Query::delete().from_table("job_producers").to_owned())
        .await
        .expect("deletes");
    assert_eq!(f.jobs.run_due(10).await.expect("runs").succeeded, 1);
    enqueue(&f.jobs, task(&package(&f.mint, "back"), 2, Action::Succeed)).await;
    f.db.execute(&Query::delete().from_table("job_producers").to_owned())
        .await
        .expect("deletes");
    let worker = Worker::start(
        f.jobs.clone(),
        WorkerConfig {
            queues: vec![QueueConfig::new(PACKAGE_QUEUE, 1)],
            poll_interval: Duration::from_millis(20),
            ..WorkerConfig::default()
        },
    )
    .expect("starts");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while f.log.ns() != [1, 2] {
        assert!(tokio::time::Instant::now() < deadline, "the worker runs it");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    worker.shutdown().await;
}

/// Work that may come late.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Late;

impl Job for Late {
    const TYPE: &'static str = "test.late";
    const WAITS_WHILE_PAUSED: bool = true;
}

/// Work nobody said that of.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Duty;

impl Job for Duty {
    const TYPE: &'static str = "test.duty";
}

/// The jobs system of one process of a site whose queue `vital` cannot be paused, and what ran.
fn process(f: &Fixture) -> (Jobs, Producer, Arc<Mutex<Vec<&'static str>>>) {
    let (jobs, mint) = Jobs::builder(f.db.clone())
        .config(JobsConfig {
            never_paused: vec!["vital".to_owned()],
            ..JobsConfig::default()
        })
        .manual_time(f.clock.shared())
        .build();
    let ran = Arc::new(Mutex::new(Vec::new()));
    let note = |what: &'static str| {
        let ran = Arc::clone(&ran);
        move || ran.lock().expect("not poisoned").push(what)
    };
    let (late, duty) = (note("late"), note("duty"));
    jobs.register::<Late, _>(move |_: Late, _: JobContext| {
        late();
        async { Ok(()) }
    })
    .expect("registers");
    jobs.register::<Duty, _>(move |_: Duty, _: JobContext| {
        duty();
        async { Ok(()) }
    })
    .expect("registers");
    register(&jobs, &f.log);
    let grants = Grants::new()
        .job::<Late>()
        .job::<Duty>()
        .job::<Task>()
        .queue("vital");
    let app = mint.module("app", grants).expect("valid");
    (jobs, app, ran)
}

#[corlith_db::test]
async fn a_pause_holds_what_may_wait_in_every_process_and_nothing_else(db: Db) {
    let f = fixture(db).await;
    let (here, app, _) = process(&f);
    let (there, _, ran) = process(&f);
    assert_eq!(here.held_in("default"), ["test.late"]);
    assert_eq!(here.held_in(PACKAGE_QUEUE), ["test.task"]);
    assert!(pause(&here, "default").await.expect("pauses"));
    assert!(!pause(&here, "default").await.expect("is paused already"));
    let paused = there.paused().await.expect("reads");
    assert_eq!(paused.len(), 1);
    assert_eq!(
        (paused[0].queue.as_str(), paused[0].paused_at),
        ("default", common::start())
    );

    for _ in 0..2 {
        enqueue(&here, NewJob::new(&app, &Late).expect("serializes")).await;
        enqueue(&here, NewJob::new(&app, &Duty).expect("serializes")).await;
    }
    // The other process, by queue as its workers do and by whatever is due.
    let runner = InlineRunner::new(there.clone());
    assert_eq!(
        runner.run_queue("default").await.expect("runs").succeeded,
        2
    );
    assert_eq!(there.run_due(10).await.expect("runs").succeeded, 0);
    assert_eq!(*ran.lock().expect("not poisoned"), ["duty", "duty"]);
    // The same type in another queue is not held.
    enqueue(
        &here,
        NewJob::new(&app, &Late).expect("serializes").queue("vital"),
    )
    .await;
    assert_eq!(there.run_due(10).await.expect("runs").succeeded, 1);

    assert!(resume(&here, "default").await);
    assert!(!resume(&here, "default").await);
    assert_eq!(there.run_due(10).await.expect("runs").succeeded, 2);
    assert!(there.paused().await.expect("reads").is_empty());
}

#[corlith_db::test]
async fn paused_packages_wait_and_keep_their_turn(db: Db) {
    let f = fixture(db).await;
    let producer = package(&f.mint, "shop");
    enqueue(&f.jobs, task(&producer, 1, Action::Succeed)).await;
    assert!(pause(&f.jobs, PACKAGE_QUEUE).await.expect("pauses"));
    let queued = f.runner.run_queue(PACKAGE_QUEUE).await.expect("runs");
    assert_eq!(queued.succeeded, 0);
    assert_eq!(f.jobs.run_due(10).await.expect("runs").succeeded, 0);
    assert!(resume(&f.jobs, PACKAGE_QUEUE).await);
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
}

/// What must not wait cannot be paused, and is not when the database says so.
#[corlith_db::test]
async fn a_queue_that_must_not_wait_cannot_be_paused(db: Db) {
    let f = fixture(db).await;
    let (jobs, app, _) = process(&f);
    let refused = pause(&jobs, "vital").await.expect_err("refused");
    assert!(matches!(refused, Error::Validation(_)), "{refused}");
    assert!(pause(&jobs, "Not A Queue").await.is_err());
    // Another jobs system, which knows of no such queue, writes the row.
    assert!(pause(&f.jobs, "vital").await.expect("pauses"));
    assert!(jobs.paused().await.expect("reads").is_empty());
    enqueue(
        &jobs,
        NewJob::new(&app, &Late).expect("serializes").queue("vital"),
    )
    .await;
    let runner = InlineRunner::new(jobs.clone());
    assert_eq!(runner.run_queue("vital").await.expect("runs").succeeded, 1);
}

/// However long the pause, a schedule leaves one job behind, not one for every tick.
#[corlith_db::test]
async fn a_schedule_of_a_paused_queue_waits_with_it(db: Db) {
    let f = fixture(db).await;
    let producer = package(&f.mint, "shop");
    let hourly = Schedule::with_job(
        "look",
        Every::interval(Duration::from_secs(3600)).expect("valid"),
        task(&producer, 1, Action::Succeed),
    )
    .expect("valid");
    f.jobs.run_schedule(&hourly).await.expect("first seen");
    assert!(pause(&f.jobs, PACKAGE_QUEUE).await.expect("pauses"));
    for _ in 0..5 {
        f.clock.advance(Duration::from_secs(3600));
        assert!(!f.jobs.run_schedule(&hourly).await.expect("looks"));
    }
    assert_eq!(count(&f.db, None).await, 0);
    assert!(resume(&f.jobs, PACKAGE_QUEUE).await);
    assert!(f.jobs.run_schedule(&hourly).await.expect("fires"));
    assert!(!f.jobs.run_schedule(&hourly).await.expect("not twice"));
    assert_eq!(count(&f.db, None).await, 1);
}

#[corlith_db::test]
async fn each_failed_attempt_says_why(db: Db) {
    let f = fixture(db).await;
    let id = enqueue(
        &f.jobs,
        task(&f.app, 1, Action::Retry).timeout(Duration::from_millis(500)),
    )
    .await;
    f.runner.run_due().await.expect("runs");
    // The second is lost with its worker.
    f.clock.advance(Duration::from_secs(3600));
    let lost = f
        .runner
        .abandon_one("gone", "default")
        .await
        .expect("claims");
    assert_eq!(lost, Some(id));
    f.clock.advance(Duration::from_secs(61));
    assert_eq!(f.jobs.recover_expired().await.expect("recovers"), 1);
    f.runner.run_due().await.expect("runs");
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.state, JobState::Dead);
    let attempts = f.jobs.attempts(id).await.expect("reads");
    assert_eq!(
        attempts
            .iter()
            .map(|a| (a.attempt, a.outcome, a.worker.as_deref()))
            .collect::<Vec<_>>(),
        [
            (1, AttemptOutcome::Failed, Some("inline")),
            (2, AttemptOutcome::Lost, Some("gone")),
            (3, AttemptOutcome::Failed, Some("inline")),
        ]
    );
    assert_eq!(attempts[0].error, "could not reach [redacted] ([gone])");
    assert!(attempts[1].error.contains("lease"), "{}", attempts[1].error);
    assert_eq!(
        (attempts[1].ended_at - attempts[1].started_at).num_seconds(),
        61
    );
    // Tried again by hand: what was before is still told.
    f.jobs.retry(id).await.expect("retries");
    f.runner.run_due().await.expect("runs");
    let again = f.jobs.attempts(id).await.expect("reads");
    assert_eq!((again.len(), again[3].attempt), (4, 1));

    for (action, outcome) in [
        (Action::Panic, AttemptOutcome::Panicked),
        (Action::Sleep(60_000), AttemptOutcome::TimedOut),
        (Action::Permanent, AttemptOutcome::Failed),
    ] {
        let job = task(&f.app, 2, action).timeout(Duration::from_millis(200));
        let id = enqueue(&f.jobs, job.max_attempts(1)).await;
        f.runner.run_due().await.expect("runs");
        let attempts = f.jobs.attempts(id).await.expect("reads");
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].outcome, outcome);
    }
    // One that did not fail writes nothing.
    let before = attempt_rows(&f.db).await;
    for action in [Action::Succeed, Action::Defer(60)] {
        enqueue(&f.jobs, task(&f.app, 3, action)).await;
    }
    f.runner.run_due().await.expect("runs");
    assert_eq!(attempt_rows(&f.db).await, before);
}

/// Attempts go with their job, however it goes.
#[corlith_db::test]
async fn attempts_go_with_their_job(db: Db) {
    let f = fixture(db).await;
    let shop = package(&f.mint, "shop");
    let mut ids = Vec::new();
    for producer in [&f.app, &f.app, &shop, &f.app] {
        ids.push(enqueue(&f.jobs, task(producer, 1, Action::Permanent)).await);
    }
    f.runner.run_due().await.expect("runs");
    assert_eq!(attempt_rows(&f.db).await, 4);
    assert_eq!(
        f.jobs.forget_jobs(&f.db, &ids[..1]).await.expect("forgets"),
        1
    );
    assert_eq!(attempt_rows(&f.db).await, 3);
    f.jobs.forget_producer(&f.db, &shop).await.expect("forgets");
    assert_eq!(attempt_rows(&f.db).await, 2);
    let payload = serde_json::to_value(Task::new(9, Action::Succeed)).expect("serializes");
    assert!(
        f.jobs
            .rewrite_job(&f.db, ids[1], payload, false)
            .await
            .expect("rewrites")
    );
    assert_eq!(attempt_rows(&f.db).await, 1);
    f.clock.advance(Duration::from_secs(1));
    let purge = Purge {
        state: JobState::Dead,
        finished_before: common::start() + chrono::TimeDelta::seconds(1),
        queue: None,
    };
    assert_eq!(f.jobs.purge(&purge).await.expect("purges"), 2);
    assert_eq!(attempt_rows(&f.db).await, 0);
}

/// Fails with what a mail server might answer: the address, spelt its own way.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Letter {
    to: String,
}

impl Job for Letter {
    const TYPE: &'static str = "test.letter";
    const SENSITIVE: bool = true;
}

#[corlith_db::test]
async fn a_sensitive_job_names_nobody_also_once_it_failed(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .register::<Letter, _>(|letter: Letter, _: JobContext| async move {
            Err(JobError::retry(format!(
                "550 {} (<{}>): unknown",
                letter.to,
                letter.to.to_uppercase()
            )))
        })
        .expect("registers");
    let post = f
        .mint
        .module("post", Grants::new().job::<Letter>())
        .expect("valid");
    let letter = Letter {
        to: "ann@example.com".to_owned(),
    };
    let job = NewJob::new(&post, &letter)
        .expect("serializes")
        .max_attempts(2);
    let id = enqueue(&f.jobs, job).await;
    for state in [JobState::Pending, JobState::Dead] {
        f.runner.run_due().await.expect("runs");
        let info = f.jobs.get(id).await.expect("reads").expect("exists");
        assert_eq!((info.state, info.sensitive), (state, true));
        let shown = format!(
            "{} {}",
            serde_json::to_string(&info).expect("serializes"),
            serde_json::to_string(&f.jobs.attempts(id).await.expect("reads")).expect("serializes")
        );
        assert!(!shown.to_lowercase().contains("ann@"), "{shown}");
        assert!(!shown.to_lowercase().contains("example.com"), "{shown}");
        assert!(shown.contains("550"), "{shown}");
        f.clock.advance(Duration::from_secs(3600));
    }
    let stored =
        f.db.fetch_all::<(Option<String>,)>(
            &Query::select().column("last_error").from("jobs").to_owned(),
        )
        .await
        .expect("reads");
    assert!(!format!("{stored:?}").to_lowercase().contains("example"));
    // One an older version stored.
    f.db.execute(
        &Query::update()
            .table("jobs")
            .value("last_error", "550 <ANN@EXAMPLE.COM>")
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("writes");
    let info = f.jobs.get(id).await.expect("reads").expect("exists");
    assert_eq!(info.last_error.as_deref(), Some("550 <[redacted]>"));
}

/// A job does what it does as the system, and so do the hooks that tell of it.
#[corlith_db::test]
async fn jobs_and_their_hooks_act_as_the_system(db: Db) {
    let f = fixture(db).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let bus = Arc::new(HookBus::new());
    let told = Arc::clone(&seen);
    bus.register(
        hooks::SUCCEEDED,
        "test",
        0,
        handler_fn(move |payload| {
            let told = Arc::clone(&told);
            async move {
                told.lock().expect("not poisoned").push(acting_class());
                Ok(payload)
            }
        }),
    );
    let (jobs, mint) = Jobs::builder(f.db.clone())
        .manual_time(f.clock.shared())
        .hooks(bus)
        .build();
    let within = Arc::clone(&seen);
    jobs.register::<Duty, _>(move |_: Duty, _: JobContext| {
        let within = Arc::clone(&within);
        async move {
            within.lock().expect("not poisoned").push(acting_class());
            Ok(())
        }
    })
    .expect("registers");
    let app = mint
        .module("app", Grants::new().job::<Duty>())
        .expect("valid");
    enqueue(&jobs, NewJob::new(&app, &Duty).expect("serializes")).await;
    jobs.run_due(1).await.expect("runs");
    assert_eq!(
        *seen.lock().expect("not poisoned"),
        [Some("system"), Some("system")]
    );
}
