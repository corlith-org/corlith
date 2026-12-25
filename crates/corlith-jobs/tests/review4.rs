//! Exploit tests for the fourth security review (F10e, F10f), the jobs crate's own
//! adversarial pass, and concurrency checks of the T5/T9-related behaviour (quotas under
//! concurrent enqueues, side effects claimed by racing attempts), on every backend.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use common::{Action, Secretive, Task, fixture};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{
    EffectClaim, Grants, Job, JobContext, JobError, JobState, Jobs, NewJob, Producer, Quota,
};
use serde::{Deserialize, Serialize};

/// A package producer granted the test type packages may enqueue.
fn package(f: &common::Fixture, id: &str) -> Producer {
    f.mint
        .package(id, Grants::new().job::<Task>())
        .expect("valid")
}

async fn jobs_of(db: &Db, producer: &str) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("jobs")
                .and_where(Expr::col("producer").eq(producer))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// F10e: a package producer cannot enqueue a core job type (here `test.secretive`, a type
/// only core code may enqueue, standing in for `mail.send`) — not directly, and not through
/// a schedule.
#[corlith_db::test]
async fn f10e_a_package_cannot_enqueue_a_core_job_type(db: Db) {
    let f = fixture(db).await;
    // Even a package whose grants name the core type is refused: core types are never
    // enqueueable by packages.
    let squatter = f
        .mint
        .package(
            "squatter",
            Grants::new().job::<Task>().job_type(Secretive::TYPE),
        )
        .expect("valid");
    let direct = f
        .jobs
        .enqueue(NewJob::new(&squatter, &Secretive { token: "x".into() }).expect("serializes"))
        .await;
    assert!(direct.is_err(), "a package enqueued a core job type");
    let schedule = corlith_jobs::Schedule::with_job(
        "steal",
        corlith_jobs::Every::interval(Duration::from_secs(3600)).expect("valid"),
        NewJob::new(&squatter, &Secretive { token: "x".into() }).expect("serializes"),
    )
    .expect("valid");
    let _ = f.jobs.add_schedule(schedule);
    f.clock.advance(Duration::from_secs(7200));
    let _ = f.jobs.run_schedules().await;
    f.clock.advance(Duration::from_secs(3600));
    let _ = f.jobs.run_schedules().await;
    assert_eq!(jobs_of(&f.db, "package:squatter").await, 0);
}

/// F10e: a module producer enqueues only the job types and queues it was minted with.
#[corlith_db::test]
async fn f10e_a_module_enqueues_only_its_granted_types_and_queues(db: Db) {
    let f = fixture(db).await;
    let narrow = f
        .mint
        .module(
            "narrow",
            Grants::new().job::<Task>().queue(Secretive::QUEUE),
        )
        .expect("valid");
    let other_type = f
        .jobs
        .enqueue(NewJob::new(&narrow, &Secretive { token: "x".into() }).expect("serializes"))
        .await;
    assert!(other_type.is_err(), "a type it was not granted");
    let other_queue = f
        .jobs
        .enqueue(
            NewJob::new(&narrow, &Task::new(1, Action::Succeed))
                .expect("serializes")
                .queue("mail"),
        )
        .await;
    assert!(other_queue.is_err(), "a queue it was not granted");
    f.jobs
        .enqueue(NewJob::new(&narrow, &Task::new(2, Action::Succeed)).expect("serializes"))
        .await
        .expect("its own type and queue");
    assert_eq!(jobs_of(&f.db, "module:narrow").await, 1);
}

/// F10f: a mint obtained from another build cannot produce for this jobs system, so the
/// host's mint is the only source of producers that this system accepts.
#[corlith_db::test]
async fn f10f_a_second_mint_cannot_produce_for_this_jobs_system(db: Db) {
    let f = fixture(db.clone()).await;
    let (_other, second) = Jobs::builder(db).build();
    let forged = second
        .module("app", Grants::new().job::<Task>())
        .expect("valid");
    let result = f
        .jobs
        .enqueue(NewJob::new(&forged, &Task::new(1, Action::Succeed)).expect("serializes"))
        .await;
    assert!(
        matches!(result, Err(Error::AccessDenied(_))),
        "a producer from another mint was accepted: {result:?}"
    );
    assert_eq!(common::count(&f.db, None).await, 0);
}

/// Own pass: module producers have a quota by default (bounded queue growth), and it is
/// the configured module default, not unlimited.
#[corlith_db::test]
async fn own_modules_have_a_default_quota(db: Db) {
    let f = fixture(db).await;
    let quota = f.jobs.quota(&f.app);
    assert!(quota.max_pending <= 100_000, "{quota:?}");
    assert_eq!(quota, f.jobs.config().module_quota);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Late;

impl Job for Late {
    const TYPE: &'static str = "test.late";
}

/// Own pass (T9): an attempt whose lease has run out (not yet recovered: the worker
/// stalled) must not claim a side effect, because another instance may recover and run
/// the job at any moment.
#[corlith_db::test]
async fn own_an_attempt_past_its_lease_cannot_claim_an_effect(db: Db) {
    let f = fixture(db).await;
    let clock = f.clock.clone();
    let result = Arc::new(std::sync::Mutex::new(None));
    {
        let result = Arc::clone(&result);
        f.jobs
            .register::<Late, _>(move |_job: Late, ctx: JobContext| {
                let (clock, result) = (clock.clone(), Arc::clone(&result));
                async move {
                    // The worker stalls past its lease.
                    clock.advance(Duration::from_secs(120));
                    let claim = ctx.claim_effect("send").await;
                    *result.lock().expect("not poisoned") = Some(claim);
                    Ok(())
                }
            })
            .expect("registers");
    }
    let producer = f
        .mint
        .module("late", Grants::new().job::<Late>())
        .expect("valid");
    f.jobs
        .enqueue(NewJob::new(&producer, &Late).expect("serializes"))
        .await
        .expect("enqueues");
    InlineRunner::new(f.jobs.clone())
        .lease(Duration::from_secs(60))
        .run_due()
        .await
        .expect("runs");
    let claim = result.lock().expect("not poisoned").clone();
    assert!(
        matches!(claim, Some(Err(JobError::Retry(_)))),
        "an expired attempt claimed: {claim:?}"
    );
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Race;

impl Job for Race {
    const TYPE: &'static str = "test.race";
}

/// T9, under concurrency: a stalled attempt and the attempt that recovered its job claim
/// the same side effect at the same moment. Only the current lease holder may claim, and
/// the effect is claimed once, every time.
#[corlith_db::test]
async fn t9_racing_stale_and_current_attempts_claim_once(db: Db) {
    let f = fixture(db).await;
    let gate = Arc::new(tokio::sync::Barrier::new(3));
    let started = Arc::new(tokio::sync::Semaphore::new(0));
    let claims = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let (gate, started, claims) =
            (Arc::clone(&gate), Arc::clone(&started), Arc::clone(&claims));
        f.jobs
            .register::<Race, _>(move |_job: Race, ctx: JobContext| {
                let (gate, started, claims) =
                    (Arc::clone(&gate), Arc::clone(&started), Arc::clone(&claims));
                async move {
                    started.add_permits(1);
                    gate.wait().await;
                    let claim = ctx.claim_effect("send").await;
                    claims
                        .lock()
                        .expect("not poisoned")
                        .push((ctx.attempt(), claim));
                    Ok(())
                }
            })
            .expect("registers");
    }
    let producer = f
        .mint
        .module("race", Grants::new().job::<Race>())
        .expect("valid");
    for round in 0..8 {
        let id = f
            .jobs
            .enqueue(NewJob::new(&producer, &Race).expect("serializes"))
            .await
            .expect("enqueues")
            .id;
        let stale = InlineRunner::new(f.jobs.clone()).lease(Duration::from_secs(60));
        let first = tokio::spawn(async move { stale.run_due().await });
        started.acquire().await.expect("open").forget();
        // The first attempt stalls past its lease and is recovered; a second takes over.
        f.clock.advance(Duration::from_secs(120));
        assert_eq!(f.jobs.recover_expired().await.expect("recovers"), 1);
        let current = InlineRunner::new(f.jobs.clone()).lease(Duration::from_secs(600));
        let second = tokio::spawn(async move { current.run_due().await });
        started.acquire().await.expect("open").forget();
        gate.wait().await;
        first.await.expect("joined").expect("ran");
        second.await.expect("joined").expect("ran");
        let seen = std::mem::take(&mut *claims.lock().expect("not poisoned"));
        let claimed: Vec<u32> = seen
            .iter()
            .filter(|(_, claim)| matches!(claim, Ok(EffectClaim::Claimed)))
            .map(|(attempt, _)| *attempt)
            .collect();
        assert_eq!(claimed, [2], "round {round}: {seen:?}");
        let info = f.jobs.get(id).await.expect("reads").expect("exists");
        assert_eq!(info.state, JobState::Succeeded, "round {round}");
    }
}

/// T5-like, in jobs: a producer's quota is checked and charged in one locked step, so a
/// burst of concurrent enqueues (from several instances) cannot overshoot it.
#[corlith_db::test]
async fn t5_a_burst_of_concurrent_enqueues_cannot_overshoot_a_quota(db: Db) {
    let f = fixture(db.clone()).await;
    let (second, _) = Jobs::builder(db).build();
    common::register(&second, &f.log);
    let producer = package(&f, "burst");
    f.jobs.set_quota(
        &producer,
        Quota {
            max_pending: 7,
            ..Quota::default()
        },
    );
    let attempts = (0..40).map(|n| {
        // Half through this instance, half through another holding the same quota: the
        // count lives in the database, not in either process.
        let jobs = f.jobs.clone();
        let job = NewJob::new(&producer, &Task::new(n, Action::Succeed)).expect("serializes");
        async move { jobs.enqueue(job).await }
    });
    let results = futures::future::join_all(attempts).await;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 7);
    assert_eq!(jobs_of(&f.db, "package:burst").await, 7);
    drop(second);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counted {
    n: u32,
}

impl Job for Counted {
    const TYPE: &'static str = "test.counted";
}

/// T9, under concurrency: several instances claim, run and recover the same jobs at once
/// while leases expire; every job's side effect happens exactly once.
#[corlith_db::test]
async fn t9_concurrent_instances_perform_each_effect_once(db: Db) {
    let f = fixture(db).await;
    let performed = Arc::new(AtomicU32::new(0));
    let per_job = Arc::new(std::sync::Mutex::new(
        std::collections::HashMap::<u32, u32>::new(),
    ));
    {
        let (performed, per_job) = (Arc::clone(&performed), Arc::clone(&per_job));
        f.jobs
            .register::<Counted, _>(move |job: Counted, ctx: JobContext| {
                let (performed, per_job) = (Arc::clone(&performed), Arc::clone(&per_job));
                async move {
                    if ctx.claim_effect("once").await? == EffectClaim::Claimed {
                        performed.fetch_add(1, Ordering::SeqCst);
                        *per_job
                            .lock()
                            .expect("not poisoned")
                            .entry(job.n)
                            .or_default() += 1;
                    }
                    // Every third job "crashes" after its effect, so it is delivered again.
                    if job.n.is_multiple_of(3) && ctx.attempt() == 1 {
                        return Err(JobError::retry("lost after the effect"));
                    }
                    Ok(())
                }
            })
            .expect("registers");
    }
    let producer = f
        .mint
        .module("counted", Grants::new().job::<Counted>())
        .expect("valid");
    for n in 0..30 {
        f.jobs
            .enqueue(NewJob::new(&producer, &Counted { n }).expect("serializes"))
            .await
            .expect("enqueues");
    }
    for _ in 0..3 {
        let runners = (0..4).map(|_| {
            let runner = InlineRunner::new(f.jobs.clone());
            async move { runner.run_due().await }
        });
        for result in futures::future::join_all(runners).await {
            result.expect("runs");
        }
        f.clock.advance(Duration::from_secs(3600));
        f.jobs.recover_expired().await.expect("recovers");
    }
    assert_eq!(performed.load(Ordering::SeqCst), 30);
    let per_job = per_job.lock().expect("not poisoned").clone();
    assert!(per_job.values().all(|&times| times == 1), "{per_job:?}");
}

/// A producer may have a queue of its own and a limit on what its jobs hold together; pushing its
/// jobs back leaves those of others where they are.
#[corlith_db::test]
async fn a_producers_own_queue_bytes_and_postponement(db: Db) {
    let f = fixture(db).await;
    let (loud, quiet) = (package(&f, "loud"), package(&f, "quiet"));
    let quota = Quota {
        queue: Some("aside"),
        max_pending_bytes: 1_000,
        ..Quota::default()
    };
    f.jobs.set_quota(&loud, quota);
    f.jobs.set_quota(&quiet, quota);
    let task = |producer: &Producer, n: u32| {
        let task = Task {
            n,
            secret: "y".repeat(350),
            action: Action::Succeed,
        };
        NewJob::new(producer, &task).expect("serializes")
    };
    for n in 0..2 {
        f.jobs.enqueue(task(&loud, n)).await.expect("fits");
    }
    let error = f.jobs.enqueue(task(&loud, 2)).await.expect_err("too much");
    assert!(matches!(error, Error::Validation(ref e) if !e.get("producer").is_empty()));
    f.jobs
        .enqueue(task(&quiet, 3))
        .await
        .expect("its own share");
    let wait = Duration::from_secs(30);
    assert_eq!(f.jobs.push_back(&loud, wait).await.expect("pushes"), 2);
    assert_eq!(f.jobs.push_back(&loud, wait).await.expect("pushes"), 0);
    let run = async || f.runner.run_queue("aside").await.expect("runs").succeeded;
    assert_eq!(run().await, 1, "the quiet one's");
    f.clock.advance(wait);
    assert_eq!(run().await, 2);
    f.jobs.enqueue(task(&loud, 4)).await.expect("room again");
}
