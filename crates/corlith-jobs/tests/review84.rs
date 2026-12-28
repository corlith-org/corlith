//! Eighty-fourth review, part 1: jobs that take one unique key at the same moment
//! (`JobContext::take_unique_key`), on every backend.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::fixture;
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_jobs::testing::InlineRunner;
use corlith_jobs::{Grants, Job, JobContext, JobError, NewJob};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Step {
    name: String,
}

impl Job for Step {
    const TYPE: &'static str = "test.step";
}

/// Six jobs, each with a key of its own, take the key `running` at the same moment and then do
/// what the key stands for (a send, which takes a while). How many do it in that one round is
/// printed; none may be lost, charged an attempt or left waiting, and one holds the key in the end.
#[corlith_db::test]
async fn jobs_that_take_one_key_together(db: Db) {
    let f = fixture(db.clone()).await;
    let steps = f
        .mint
        .module("steps", Grants::new().job::<Step>())
        .expect("valid");
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (log, asks) = (Arc::clone(&seen), steps.clone());
    f.jobs
        .register::<Step, _>(move |job: Step, ctx: JobContext| {
            let (log, steps) = (Arc::clone(&log), asks.clone());
            async move {
                let taken = ctx.take_unique_key(&steps, "running").await?;
                if !taken {
                    log.lock()
                        .expect("log")
                        .push(format!("gave way {}", job.name));
                    return Err(JobError::Dropped("another took its place".to_owned()));
                }
                // The send.
                tokio::time::sleep(Duration::from_millis(150)).await;
                log.lock().expect("log").push(format!("sent {}", job.name));
                Ok(())
            }
        })
        .expect("registers");
    for n in 0..6 {
        let name = format!("job-{n}");
        let job = NewJob::new(&steps, &Step { name: name.clone() }).expect("builds");
        f.jobs.enqueue(job.unique_key(name)).await.expect("queued");
    }
    let mut rounds = Vec::new();
    for _ in 0..8 {
        let before = seen.lock().expect("log").len();
        let runs = (0..6).map(|_| {
            let runner = InlineRunner::new(f.jobs.clone());
            tokio::spawn(async move { runner.run_due().await.map(drop) })
        });
        for run in runs.collect::<Vec<_>>() {
            run.await.expect("ends").expect("runs");
        }
        let now = seen.lock().expect("log")[before..].to_vec();
        rounds.push(now);
        f.clock.advance(Duration::from_secs(2));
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
    let all = seen.lock().expect("log").clone();
    let sent = all.iter().filter(|line| line.starts_with("sent")).count();
    let first = rounds[0]
        .iter()
        .filter(|line| line.starts_with("sent"))
        .count();
    eprintln!(
        "REVIEW84A {:?}: sent {sent} of 6 ({first} in the first round), rounds {rounds:?}, left {left:?}",
        db.backend()
    );
    // None waits for ever, none is given up, none is charged for a race.
    assert!(
        left.iter().all(
            |(state, key, attempts)| (state == "succeeded" || state == "cancelled")
                && key.is_none()
                && *attempts <= 1
        ),
        "{left:?}"
    );
    // Not neither: at least one did it.
    assert!(sent >= 1, "{all:?}");
}
