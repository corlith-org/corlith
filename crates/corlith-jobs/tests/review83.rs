//! Attacks of the eighty-third review on the fixes of BW11, BW12 and BW15 of the eighty-second,
//! which no reviewer had read, and on jobs that are dropped: on every backend.

mod common;

use std::time::{Duration, Instant};

use common::{Action, Task, fixture};
use corlith_db::Db;
use corlith_jobs::{Grants, Job, JobContext, JobError, JobFilter, JobState, NewJob};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A job whose handler fails with a text of its own choosing.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Loud {
    words: Vec<String>,
    bytes: usize,
    letter: char,
}

impl Job for Loud {
    const TYPE: &'static str = "review.loud";
}

/// The same, with a payload that says who somebody is.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Hushed(Loud);

impl Job for Hushed {
    const TYPE: &'static str = "review.hushed";
    const SENSITIVE: bool = true;
}

/// A job that ends as dropped, with a reason that names somebody.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Unwanted {
    who: String,
}

impl Job for Unwanted {
    const TYPE: &'static str = "review.unwanted";
    const SENSITIVE: bool = true;
}

fn shout(job: &Loud) -> JobError {
    JobError::permanent(job.letter.to_string().repeat(job.bytes))
}

/// BW11: a payload and an error made to cost the most to redact. 512 payload strings that all
/// match everywhere, an error of a megabyte: bounding it takes no more than a moment and what is
/// stored is short.
#[corlith_db::test]
async fn bw11_a_hostile_error_and_payload_cost_little(db: Db) {
    let f = fixture(db).await;
    let grants = Grants::new().job::<Loud>().job::<Hushed>();
    let producer = f.mint.module("review", grants).expect("valid");
    f.jobs
        .register::<Loud, _>(|job: Loud, _: JobContext| async move { Err(shout(&job)) })
        .expect("registers");
    f.jobs
        .register::<Hushed, _>(|job: Hushed, _: JobContext| async move { Err(shout(&job.0)) })
        .expect("registers");
    // Strings of every length from 4 to 250, which all match a run of one letter at every place;
    // then the same in other letter case, which a sensitive job folds.
    let same = |letter: char| (4..250).map(move |length| letter.to_string().repeat(length));
    let words: Vec<String> = same('a').chain(same('A')).collect();
    let mut slowest = Duration::ZERO;
    for bytes in [32 * 1024, 256 * 1024, 1024 * 1024] {
        for letter in ['a', 'A', '@', '%'] {
            let job = Loud {
                words: words.clone(),
                bytes,
                letter,
            };
            let plain = NewJob::new(&producer, &job).expect("serializes");
            let sensitive = NewJob::new(&producer, &Hushed(job)).expect("serializes");
            f.jobs.enqueue(plain).await.expect("enqueues");
            f.jobs.enqueue(sensitive).await.expect("enqueues");
            let started = Instant::now();
            f.runner.run_due().await.expect("runs");
            slowest = slowest.max(started.elapsed());
        }
    }
    let jobs = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert_eq!(jobs.len(), 24);
    for job in jobs {
        assert_eq!(job.state, JobState::Dead);
        let stored = job.last_error.expect("an error");
        assert!(
            stored.chars().count() <= corlith_jobs::MAX_ERROR_CHARS,
            "{}",
            stored.len()
        );
    }
    // Two jobs a round, in a debug build, with the database: the old code took 48 s for one.
    eprintln!("the slowest round of two jobs: {slowest:?}");
    assert!(slowest < Duration::from_secs(8), "{slowest:?}");
}

/// BW15: whatever writes a `JobInfo` out, the unique key is not in it. Whoever queued the job
/// chose the key and may have put a name in it.
#[corlith_db::test]
async fn bw15_a_job_is_never_written_out_with_its_unique_key(db: Db) {
    let f = fixture(db).await;
    let job = NewJob::new(&f.app, &Task::new(1, Action::Succeed))
        .expect("serializes")
        .unique_key("reset:ann@example.com");
    let id = f.jobs.enqueue(job).await.expect("enqueues").id;
    let one = f.jobs.get(id).await.expect("reads").expect("there");
    assert!(one.unique_key.is_some(), "the code that needs it has it");
    let listed = f.jobs.list(&JobFilter::default()).await.expect("lists");
    for written in [
        serde_json::to_string(&one).expect("serializes"),
        serde_json::to_string(&listed).expect("serializes"),
    ] {
        assert!(!written.contains("unique_key"), "{written}");
        assert!(!written.contains("ann@example.com"), "{written}");
    }
}

/// BW12: several processes run what is due at the same moment, over the modules' queues and a
/// shared one, while jobs come in. No claim ends with an error of the storage, and every job
/// runs once.
#[corlith_db::test]
async fn bw12_claims_at_the_same_moment_end_without_an_error(db: Db) {
    let f = fixture(db).await;
    let shop = f
        .mint
        .package("shop", Grants::new().job::<Task>())
        .expect("valid");
    let books = f
        .mint
        .package("books", Grants::new().job::<Task>())
        .expect("valid");
    let total = 180_u32;
    let enqueuer = {
        let (jobs, app, shop, books) = (f.jobs.clone(), f.app.clone(), shop, books);
        tokio::spawn(async move {
            for n in 0..total {
                let producer = [&app, &shop, &books][n as usize % 3];
                let task = NewJob::new(producer, &Task::new(n, Action::Succeed));
                jobs.enqueue(task.expect("serializes"))
                    .await
                    .expect("enqueues");
            }
        })
    };
    let mut runners = Vec::new();
    for _ in 0..6 {
        let jobs = f.jobs.clone();
        runners.push(tokio::spawn(async move {
            let mut errors = Vec::new();
            for _ in 0..40 {
                if let Err(error) = jobs.run_due(8).await {
                    errors.push(error.to_string());
                }
                tokio::task::yield_now().await;
            }
            errors
        }));
    }
    enqueuer.await.expect("enqueued");
    let mut errors = Vec::new();
    for runner in runners {
        errors.extend(runner.await.expect("ran"));
    }
    // Whatever came in last.
    while f.jobs.run_due(50).await.expect("runs").more {}
    f.jobs.run_due(50).await.expect("runs");
    assert_eq!(errors, Vec::<String>::new());
    let mut ran = f.log.ns();
    ran.sort_unstable();
    assert_eq!(ran, (0..total).collect::<Vec<_>>(), "each once");
}

/// A job that is dropped ends cancelled, its reason without the address it named, its payload
/// gone, and the hook that tells of it carries neither.
#[corlith_db::test]
async fn a_dropped_job_tells_nobody_whom_it_was_about(db: Db) {
    let f = fixture(db).await;
    let producer = f
        .mint
        .module("review", Grants::new().job::<Unwanted>())
        .expect("valid");
    f.jobs
        .register::<Unwanted, _>(|job: Unwanted, _: JobContext| async move {
            Err(JobError::Dropped(format!(
                "{} asked too often; ANN.LEE@EXAMPLE.COM gets nothing",
                job.who
            )))
        })
        .expect("registers");
    let job = Unwanted {
        who: "ann.lee@example.com".to_owned(),
    };
    let job = NewJob::new(&producer, &job).expect("serializes");
    let id = f.jobs.enqueue(job).await.expect("enqueues").id;
    f.runner.run_due().await.expect("runs");
    let info = f.jobs.get(id).await.expect("reads").expect("there");
    assert_eq!(info.state, JobState::Cancelled);
    assert!(info.payload_erased && !info.can_retry());
    let why = info.last_error.expect("a reason");
    assert!(why.contains("asked too often"), "{why}");
    assert!(!why.to_lowercase().contains("ann"), "{why}");
    let attempts = f.jobs.attempts(id).await.expect("attempts");
    assert!(!format!("{attempts:?}").to_lowercase().contains("ann"));
    let told: Vec<(String, Value)> = f.hooks.all();
    for (hook, event) in told {
        let event = event.to_string().to_lowercase();
        assert!(!event.contains("ann"), "{hook}: {event}");
    }
}
