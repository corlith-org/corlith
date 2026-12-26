//! What the eighty-second review found in the queue, on every backend: cancellations that race with
//! recovery (BW2), the turn of packages where one process after another runs what is due (BW3),
//! addresses in what is stored of a failure (BW4), and guards that had no test (BW7).

mod common;

use std::time::Duration;

use common::{Action, Fixture, Log, Task, fixture, register};
use corlith_db::sea_query::Query;
use corlith_db::{Backend, Db};
use corlith_jobs::{
    CancelOutcome, Every, Grants, Job, JobContext, JobError, JobState, Jobs, JobsConfig, NewJob,
    PACKAGE_QUEUE, Producer, ProducerMint, Quota, Schedule,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn task(producer: &Producer, n: u32) -> NewJob {
    NewJob::new(producer, &Task::new(n, Action::Succeed)).expect("serializes")
}

async fn enqueue(jobs: &Jobs, job: NewJob) -> Uuid {
    jobs.enqueue(job).await.expect("enqueues").id
}

/// Recovery and cancellation at the same moment, as often as shows every order of them. (Each
/// order by itself, without luck: `src/queue_tests.rs`.)
#[corlith_db::test]
async fn a_cancellation_asked_while_leases_are_recovered_is_not_lost(db: Db) {
    let f = fixture(db).await;
    for n in 0..60 {
        let id = enqueue(&f.jobs, task(&f.app, n)).await;
        let claimed = f.runner.abandon_one("gone", "default").await;
        assert_eq!(claimed.expect("claims"), Some(id));
        f.clock.advance(Duration::from_secs(600));
        let (recovered, cancel) = tokio::join!(f.jobs.recover_expired(), f.jobs.cancel(id));
        recovered.expect("recovers");
        // Asked of a running job, or of one that was put back: it finished in neither case.
        let cancel = cancel.expect("cancels");
        assert_ne!(cancel, CancelOutcome::AlreadyFinished);
        let state = f.jobs.get(id).await.expect("reads").expect("there").state;
        assert_eq!(state, JobState::Cancelled, "{cancel:?}");
        f.runner.run_due().await.expect("runs");
    }
    assert!(f.log.ns().is_empty(), "{:?}", f.log.ns());
}

/// Whoever cancels a job that is being put back waits for that and cancels what waits then. (On
/// SQLite there is one writer at a time, so there is no such moment.)
#[corlith_db::test]
async fn a_job_put_back_while_it_is_cancelled_is_not_called_finished(db: Db) {
    if db.backend() == Backend::Sqlite {
        return;
    }
    let f = fixture(db).await;
    let id = enqueue(&f.jobs, task(&f.app, 1)).await;
    f.runner
        .abandon_one("gone", "default")
        .await
        .expect("claims")
        .expect("there is one");
    let mut recovery = f.db.begin().await.expect("begins");
    recovery
        .execute(
            &Query::update()
                .table("jobs")
                .value("state", "pending")
                .value("lease_token", Option::<Uuid>::None)
                .to_owned(),
        )
        .await
        .expect("puts it back");
    let jobs = f.jobs.clone();
    let cancel = tokio::spawn(async move { jobs.cancel(id).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!cancel.is_finished(), "it waits for the row");
    recovery.commit().await.expect("commits");
    assert_eq!(
        cancel.await.expect("joins").expect("cancels"),
        CancelOutcome::Cancelled
    );
    f.runner.run_due().await.expect("runs");
    assert!(f.log.ns().is_empty());
}

/// A process of a site without workers, as `corlith jobs run-due` is one: nothing of it lasts but
/// the database. Its queue `notices` is shared by packages, as `notifications` is.
fn process(f: &Fixture, log: &Log) -> (Jobs, ProducerMint) {
    let (jobs, mint) = Jobs::builder(f.db.clone())
        .config(JobsConfig {
            shared_queues: vec!["notices".to_owned()],
            ..JobsConfig::default()
        })
        .manual_time(f.clock.shared())
        .build();
    register(&jobs, log);
    (jobs, mint)
}

fn package(mint: &ProducerMint, id: &str) -> Producer {
    mint.package(id, Grants::new().job::<Task>())
        .expect("valid")
}

/// The modules have three jobs before every run, which runs three.
#[corlith_db::test]
async fn a_package_has_its_turn_though_the_modules_always_have_work(db: Db) {
    let f = fixture(db).await;
    let shop = package(&f.mint, "shop");
    enqueue(&f.jobs, task(&shop, 999)).await;
    for round in 0..3 {
        f.clock.advance(Duration::from_secs(60));
        for n in 0..3 {
            enqueue(&f.jobs, task(&f.app, round * 10 + n)).await;
        }
        let (jobs, _mint) = process(&f, &f.log);
        assert_eq!(jobs.run_due(3).await.expect("runs").succeeded, 3);
    }
    assert_eq!(f.log.ns(), [0, 1, 2, 999, 10, 11, 12, 20, 21]);
}

/// However many jobs packages have, however long due and of whatever priority, the modules' queues
/// get three of four places while they have work; the queues packages share take turns at the
/// fourth; and what remains is run once the modules have nothing.
#[corlith_db::test]
async fn packages_do_not_outrank_the_modules(db: Db) {
    let f = fixture(db).await;
    let (jobs, mint) = process(&f, &f.log);
    let (loud, told) = (package(&mint, "loud"), package(&mint, "told"));
    let high = Quota {
        max_priority: 1000,
        ..Quota::default()
    };
    jobs.set_quota(&loud, high);
    jobs.set_quota(
        &told,
        Quota {
            queue: Some("notices"),
            ..high
        },
    );
    for n in 0..10 {
        enqueue(&jobs, task(&loud, 100 + n).priority(1000)).await;
    }
    for n in 0..2 {
        enqueue(&jobs, task(&told, 200 + n).priority(1000)).await;
    }
    f.clock.advance(Duration::from_secs(3600));
    for n in 0..9 {
        let queue = if n % 2 == 0 { "other" } else { "default" };
        enqueue(&f.jobs, task(&f.app, n).queue(queue).priority(-100)).await;
        f.clock.advance(Duration::from_secs(1));
    }
    // One job for each process.
    for _ in 0..12 {
        let (jobs, _mint) = process(&f, &f.log);
        assert_eq!(jobs.run_due(1).await.expect("runs").succeeded, 1);
    }
    assert_eq!(f.log.ns(), [0, 1, 2, 100, 3, 4, 5, 200, 6, 7, 8, 101]);
    let (jobs, _mint) = process(&f, &f.log);
    assert_eq!(jobs.run_due(3).await.expect("runs").succeeded, 3);
    assert_eq!(f.log.ns()[12..], [201, 102, 103]);
    // Work of a module that comes then waits for none of theirs.
    enqueue(&f.jobs, task(&f.app, 9)).await;
    assert_eq!(jobs.run_due(100).await.expect("runs").succeeded, 7);
    assert_eq!(f.log.ns()[15], 9);

    // What it is remembered in is no queue.
    assert!(jobs.paused().await.expect("reads").is_empty());
    let mut tx = jobs.db().begin_write().await.expect("begins");
    assert!(jobs.pause_in(&mut tx, "*").await.is_err());
}

/// Fails with what a server might answer, of a job nobody called sensitive.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Call {
    to: String,
}

impl Job for Call {
    const TYPE: &'static str = "test.call";
}

/// The same of one that is.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Letter {
    to: String,
}

impl Job for Letter {
    const TYPE: &'static str = "test.letter";
    const SENSITIVE: bool = true;
}

/// What is stored, read past the queue's own functions, names no address, whoever's job it is.
#[corlith_db::test]
async fn what_is_stored_of_a_failure_names_no_address(db: Db) {
    let f = fixture(db).await;
    let answer = |to: &str| {
        JobError::retry(format!(
            "550 {} unknown; see /u?to=bob%2540example.org",
            to.to_uppercase()
        ))
    };
    f.jobs
        .register::<Call, _>(move |call: Call, _: JobContext| async move { Err(answer(&call.to)) })
        .expect("registers");
    f.jobs
        .register::<Letter, _>(move |letter: Letter, _: JobContext| async move {
            Err(answer(&letter.to))
        })
        .expect("registers");
    let post = f
        .mint
        .module("post", Grants::new().job::<Call>().job::<Letter>())
        .expect("valid");
    let to = "ann.lee@example.com".to_owned();
    let call = NewJob::new(&post, &Call { to: to.clone() }).expect("serializes");
    let letter = NewJob::new(&post, &Letter { to }).expect("serializes");
    let ids = [enqueue(&f.jobs, call).await, enqueue(&f.jobs, letter).await];
    f.runner.run_due().await.expect("runs");
    let left = "550 [redacted] unknown; see [redacted]";
    for (table, column) in [("jobs", "last_error"), ("job_attempts", "error")] {
        let stored: Vec<(String,)> =
            f.db.fetch_all(&Query::select().column(column).from(table).to_owned())
                .await
                .expect("reads");
        assert_eq!(stored, [(left.to_owned(),), (left.to_owned(),)], "{table}");
    }
    // One an older version stored, of either.
    f.db.execute(
        &Query::update()
            .table("jobs")
            .value("last_error", "550 <ANN@EXAMPLE.COM>")
            .to_owned(),
    )
    .await
    .expect("writes");
    for id in ids {
        let info = f.jobs.get(id).await.expect("reads").expect("there");
        assert_eq!(info.last_error.as_deref(), Some("550 <[redacted]>"));
    }
}

/// Work that nobody said may wait.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Duty;

impl Job for Duty {
    const TYPE: &'static str = "test.duty";
}

/// A pause holds back the schedules of the types that may wait, and no other.
#[corlith_db::test]
async fn a_schedule_of_what_must_not_wait_fires_in_a_paused_queue(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .register::<Duty, _>(|_: Duty, _: JobContext| async { Ok(()) })
        .expect("registers");
    let app = f
        .mint
        .module("duties", Grants::new().job::<Duty>().job::<Task>())
        .expect("valid");
    let every = || Every::interval(Duration::from_secs(3600)).expect("valid");
    let duty = NewJob::new(&app, &Duty).expect("serializes");
    let duty = Schedule::with_job("duty", every(), duty).expect("valid");
    // Of a type packages may enqueue too, which waits.
    let may_wait = Schedule::with_job("may_wait", every(), task(&app, 1)).expect("valid");
    for schedule in [&duty, &may_wait] {
        f.jobs.run_schedule(schedule).await.expect("first seen");
    }
    for queue in ["default", PACKAGE_QUEUE] {
        let mut tx = f.db.begin_write().await.expect("begins");
        assert!(f.jobs.pause_in(&mut tx, queue).await.expect("pauses"));
        tx.commit().await.expect("commits");
    }
    f.clock.advance(Duration::from_secs(3600));
    assert!(f.jobs.run_schedule(&duty).await.expect("fires"));
    assert!(!f.jobs.run_schedule(&may_wait).await.expect("waits"));
    assert_eq!(f.jobs.run_due(10).await.expect("runs").succeeded, 1);
}
