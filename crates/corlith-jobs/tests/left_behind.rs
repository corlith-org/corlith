//! What an attempt that is gone left behind, and jobs that take each other's place (eighty-third
//! review BX1, BX2): on every backend.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Fixture, fixture};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{
    AbandonedEffect, EffectClaim, Enqueued, Grants, Job, JobContext, JobError, JobState, NewJob,
    Producer,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const SETTLED: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Step {
    name: String,
    note: String,
}

impl Job for Step {
    const TYPE: &'static str = "test.step";
}

fn step(name: &str) -> Step {
    Step {
        name: name.to_owned(),
        note: String::new(),
    }
}

type Seen = Arc<Mutex<Vec<String>>>;

fn producer(f: &Fixture) -> Producer {
    let module = f.mint.module("steps", Grants::new().job::<Step>());
    module.expect("valid")
}

async fn queue(f: &Fixture, producer: &Producer, name: &str, key: &str) -> Enqueued {
    let job = NewJob::new(producer, &step(name)).expect("builds");
    let queued = f.jobs.enqueue(job.unique_key(key)).await;
    queued.expect("queued")
}

async fn state(f: &Fixture, id: Uuid) -> JobState {
    let job = f.jobs.get(id).await.expect("reads").expect("exists");
    job.state
}

/// A claim that an attempt left is cleared by a later one: not before what it began must be over,
/// with the payload, and once.
#[corlith_db::test]
async fn an_abandoned_effect_is_cleared_once_it_has_settled(db: Db) {
    let f = fixture(db).await;
    let producer = producer(&f);
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    f.jobs
        .register::<Step, _>(move |job: Step, ctx: JobContext| {
            let log = Arc::clone(&log);
            async move {
                let say = |what: String| log.lock().expect("log").push(what);
                let mut after = job.clone();
                after.note.push('+');
                match ctx.clear_abandoned_effect("send", SETTLED, &after).await? {
                    AbandonedEffect::Settling(left) => {
                        say(format!("settling{} {}", job.note, left.as_secs()));
                        return Err(JobError::Defer(left));
                    }
                    found => say(format!("{found:?}{}", job.note)),
                }
                assert_eq!(ctx.claim_effect("send").await?, EffectClaim::Claimed);
                // What this attempt claimed itself is not abandoned.
                let own = ctx.clear_abandoned_effect("send", Duration::ZERO, &after);
                assert_eq!(own.await?, AbandonedEffect::None);
                Err(JobError::Defer(Duration::from_secs(20)))
            }
        })
        .expect("registers");
    queue(&f, &producer, "one", "one").await;
    for advance in [20, 40, 20, 40] {
        f.runner.run_due().await.expect("runs");
        f.clock.advance(Duration::from_secs(advance));
    }
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        *seen.lock().expect("log"),
        ["None", "settling 40", "Cleared", "settling+ 40", "Cleared+"]
    );
}

/// An attempt that lost its lease clears nothing and takes no key.
#[corlith_db::test]
async fn an_attempt_without_its_lease_changes_nothing(db: Db) {
    let f = fixture(db.clone()).await;
    let steps = producer(&f);
    let clock = f.clock.clone();
    let asks = steps.clone();
    f.jobs
        .register::<Step, _>(move |job: Step, ctx: JobContext| {
            let (clock, steps) = (clock.clone(), asks.clone());
            async move {
                if ctx.attempt() == 1 && job.note.is_empty() {
                    ctx.claim_effect("send").await?;
                    let mut second = job.clone();
                    second.note = "second".to_owned();
                    ctx.keep(&second).await?;
                    return Err(JobError::Defer(Duration::ZERO));
                }
                clock.advance(Duration::from_secs(3600));
                let mut stolen = job.clone();
                stolen.note = "stolen".to_owned();
                let cleared = ctx
                    .clear_abandoned_effect("send", Duration::ZERO, &stolen)
                    .await;
                assert!(matches!(cleared, Err(JobError::Retry(_))), "{cleared:?}");
                let taken = ctx.take_unique_key(&steps, "other").await;
                assert!(matches!(taken, Err(JobError::Retry(_))), "{taken:?}");
                // Nobody has taken the job up since, so it can still be put off.
                Err(JobError::Defer(Duration::ZERO))
            }
        })
        .expect("registers");
    let id = queue(&f, &steps, "one", "one").await.id;
    let read = || async {
        let query = Query::select()
            .columns(["payload", "unique_key"])
            .from("jobs")
            .and_where(Expr::col("id").eq(id))
            .to_owned();
        let row: (serde_json::Value, Option<String>) = db.fetch_one(&query).await.expect("reads");
        row
    };
    let (_, queued_with) = read().await;
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(5));
    f.runner.run_due().await.expect("runs");
    let (payload, key) = read().await;
    assert_eq!(payload["note"], "second");
    assert!(key.is_some());
    assert_eq!(key, queued_with);
    let (left,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("name")))
                .from("job_effects")
                .to_owned(),
        )
        .await
        .expect("counts");
    assert_eq!(left, 1);
}

/// A job sees who holds a key and takes it; the one it took it from finds out.
#[corlith_db::test]
async fn a_job_takes_the_place_of_another(db: Db) {
    let f = fixture(db).await;
    let steps = producer(&f);
    let seen = Seen::default();
    let (log, asks) = (Arc::clone(&seen), steps.clone());
    f.jobs
        .register::<Step, _>(move |job: Step, ctx: JobContext| {
            let (log, steps) = (Arc::clone(&log), asks.clone());
            async move {
                let holder = ctx.key_holder(&steps, "running").await?;
                assert!(!format!("{holder:?}").contains("name"), "shows no payload");
                let holder = holder.map(|holder| (holder.running, holder.payload["name"].clone()));
                let taken = ctx.take_unique_key(&steps, "running").await?;
                let line = format!("{} {holder:?} {taken}", job.name);
                log.lock().expect("log").push(line);
                if taken {
                    Err(JobError::Defer(Duration::from_secs(10)))
                } else {
                    Err(JobError::Dropped("another took its place".to_owned()))
                }
            }
        })
        .expect("registers");
    let first = queue(&f, &steps, "first", "waiting").await;
    assert!(queue(&f, &steps, "joins", "waiting").await.id == first.id);
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(5));
    // The key it was queued with is free again.
    let second = queue(&f, &steps, "second", "waiting").await;
    assert_ne!(second.id, first.id);
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(5));
    f.runner.run_due().await.expect("runs");
    f.clock.advance(Duration::from_secs(5));
    f.runner.run_due().await.expect("runs");
    assert_eq!(
        *seen.lock().expect("log"),
        [
            "first None true",
            "second Some((false, String(\"first\"))) true",
            "first Some((false, String(\"second\"))) false",
            "second None true",
        ]
    );
    assert_eq!(state(&f, first.id).await, JobState::Cancelled);
    assert_eq!(state(&f, second.id).await, JobState::Pending);
}

/// Jobs that take one key at the same moment: one has it, and none is lost, nor
/// charged an attempt, because another was quicker.
#[corlith_db::test]
async fn many_take_one_key_at_once(db: Db) {
    let f = fixture(db.clone()).await;
    let steps = producer(&f);
    let asks = steps.clone();
    f.jobs
        .register::<Step, _>(move |_: Step, ctx: JobContext| {
            let steps = asks.clone();
            async move {
                if ctx.take_unique_key(&steps, "running").await? {
                    Err(JobError::Defer(Duration::from_secs(86_400)))
                } else {
                    Ok(())
                }
            }
        })
        .expect("registers");
    for n in 0..8 {
        let name = format!("job-{n}");
        queue(&f, &steps, &name, &name).await;
    }
    for _ in 0..6 {
        let runs = (0..4).map(|_| {
            let runner = InlineRunner::new(f.jobs.clone());
            tokio::spawn(async move { runner.run_due().await.map(drop) })
        });
        for run in runs.collect::<Vec<_>>() {
            run.await.expect("ends").expect("runs");
        }
        f.clock.advance(Duration::from_secs(600));
    }
    let left: Vec<(String, Option<String>, i32)> = db
        .fetch_all(
            &Query::select()
                .columns(["state", "unique_key", "attempts"])
                .from("jobs")
                .to_owned(),
        )
        .await
        .expect("reads");
    let holds = left.iter().filter(|(_, key, _)| key.is_some()).count();
    assert_eq!(holds, 1, "{left:?}");
    assert!(
        left.iter()
            .all(|(state, _, attempts)| state == "pending" && *attempts == 0),
        "{left:?}"
    );
}
