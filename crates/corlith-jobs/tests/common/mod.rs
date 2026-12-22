//! Shared fixtures for the jobs integration tests.
#![allow(dead_code)] // each test binary uses a different subset

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{HookBus, HookHandler};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_jobs::testing::{InlineRunner, ManualClock};
use corlith_jobs::{
    Grants, Job, JobContext, JobError, Jobs, JobsConfig, Producer, ProducerMint, hooks,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a [`Task`] does when it runs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Action {
    Succeed,
    /// Fail transiently, with an error that quotes the task's secret.
    Retry,
    RetryAfter(u64),
    Permanent,
    Panic,
    /// Sleep this many milliseconds (real time), then succeed.
    Sleep(u64),
    /// Wait for cancellation, then return an error.
    UntilCancelled,
    Defer(u64),
    /// Fail on the first `n` attempts, then succeed.
    FailTimes(u32),
}

/// The test job: records its `n` and does what `action` says.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub n: u32,
    pub secret: String,
    pub action: Action,
}

impl Task {
    pub fn new(n: u32, action: Action) -> Self {
        Self {
            n,
            secret: format!("secret-value-{n}"),
            action,
        }
    }
}

impl Job for Task {
    const TYPE: &'static str = "test.task";

    fn summary(&self) -> Value {
        serde_json::json!({ "n": self.n })
    }

    fn redact_error(&self, message: &str) -> String {
        message.replace("TOP-SECRET", "[gone]")
    }
}

/// A second type, in its own queue, sensitive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Secretive {
    pub token: String,
}

impl Job for Secretive {
    const TYPE: &'static str = "test.secretive";
    const QUEUE: &'static str = "secrets";
    const SENSITIVE: bool = true;
}

/// Everything the handlers observed, shared with the test.
#[derive(Debug, Clone, Default)]
pub struct Log {
    pub runs: Arc<Mutex<Vec<(u32, u32)>>>,
    /// The `n` of every run whose handler has stopped (returned, or been dropped).
    pub stopped: Arc<Mutex<Vec<u32>>>,
}

/// Pushes its run's `n` to [`Log::stopped`] when the handler stops, however it stops.
struct Stopping(Arc<Mutex<Vec<u32>>>, u32);

impl Drop for Stopping {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.1);
    }
}

impl Log {
    /// `(n, attempt)` of every run, in order.
    pub fn runs(&self) -> Vec<(u32, u32)> {
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn ns(&self) -> Vec<u32> {
        self.runs().into_iter().map(|(n, _)| n).collect()
    }
}

pub async fn run_task(log: Log, task: Task, mut ctx: JobContext) -> Result<(), JobError> {
    log.runs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((task.n, ctx.attempt()));
    let _stopping = Stopping(Arc::clone(&log.stopped), task.n);
    match task.action {
        Action::Succeed => Ok(()),
        Action::Retry => Err(JobError::retry(format!(
            "could not reach {} (TOP-SECRET)",
            task.secret
        ))),
        Action::RetryAfter(secs) => Err(JobError::RetryAfter {
            after: Duration::from_secs(secs),
            message: "later".into(),
        }),
        Action::Permanent => Err(JobError::permanent("rejected for good")),
        Action::Panic => panic!("handler panicked with {}", task.secret),
        Action::Sleep(ms) => {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Ok(())
        }
        Action::UntilCancelled => {
            ctx.cancelled().await;
            Err(JobError::retry("stopped"))
        }
        Action::Defer(secs) => Err(JobError::Defer(Duration::from_secs(secs))),
        Action::FailTimes(n) if ctx.attempt() <= n => Err(JobError::retry("not yet")),
        Action::FailTimes(_) => Ok(()),
    }
}

/// Records every lifecycle hook.
#[derive(Debug, Clone, Default)]
pub struct HookLog(pub Arc<Mutex<Vec<(String, Value)>>>);

#[async_trait]
impl HookHandler for HookLog {
    async fn call(&self, hook: &str, payload: Value) -> corlith_core::Result<Value> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((hook.to_owned(), payload.clone()));
        Ok(payload)
    }
}

impl HookLog {
    pub fn named(&self, hook: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(name, _)| name == hook)
            .map(|(_, payload)| payload.clone())
            .collect()
    }

    pub fn all(&self) -> Vec<(String, Value)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

pub struct Fixture {
    pub db: Db,
    pub jobs: Jobs,
    pub mint: ProducerMint,
    /// `module:app`.
    pub app: Producer,
    pub clock: ManualClock,
    pub log: Log,
    pub hooks: HookLog,
    pub runner: InlineRunner,
}

/// A fixed starting instant, so tests are reproducible.
pub fn start() -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000, 0).expect("valid instant")
}

pub async fn migrate(db: &Db) {
    db.migrate(corlith_jobs::SCHEMA)
        .await
        .expect("migrations apply");
}

/// A jobs system on a migrated database with a manual clock, both test types registered
/// and every hook recorded. Backoff has no jitter (exact delays).
pub async fn fixture(db: Db) -> Fixture {
    fixture_with(db, ManualClock::starting_at(start())).await
}

pub async fn fixture_with(db: Db, clock: ManualClock) -> Fixture {
    migrate(&db).await;
    let hooks = HookLog::default();
    let bus = Arc::new(HookBus::new());
    for hook in hooks::ALL {
        bus.register(hook, "test", 0, Arc::new(hooks.clone()));
    }
    let mut config = JobsConfig::default();
    config.backoff.jitter = false;
    config.max_attempts = 3;
    let (jobs, mint) = Jobs::builder(db.clone())
        .config(config)
        .manual_time(clock.shared())
        .hooks(bus)
        .build();
    let app = mint.module("app", app_grants()).expect("valid producer");
    let log = Log::default();
    register(&jobs, &log);
    let runner = InlineRunner::new(jobs.clone());
    Fixture {
        db,
        jobs,
        mint,
        app,
        clock,
        log,
        hooks,
        runner,
    }
}

/// What `module:app` may enqueue: every test type, in the queues the tests use.
pub fn app_grants() -> Grants {
    let mut grants = Grants::new().job::<Task>().job::<Secretive>();
    for job_type in [
        "test.effect",
        "test.spinner",
        "test.bad_redactor",
        "test.pin",
        "test.mail",
        "test.fenced",
        "test.tracked",
        "test.stalled",
    ] {
        grants = grants.job_type(job_type);
    }
    for queue in ["other", "nightly"] {
        grants = grants.queue(queue);
    }
    grants
}

/// Register the handlers of both test types on `jobs`. `Task` is a package type (packages
/// granted it may enqueue it); `Secretive` is a core type.
pub fn register(jobs: &Jobs, log: &Log) {
    let task_log = log.clone();
    jobs.register_package_type::<Task, _>(move |task: Task, ctx: JobContext| {
        run_task(task_log.clone(), task, ctx)
    })
    .expect("registers");
    jobs.register::<Secretive, _>(|_job: Secretive, _ctx: JobContext| async {
        Err(JobError::permanent("no"))
    })
    .expect("registers");
}

/// `SELECT COUNT(*) FROM jobs [WHERE state = ?]`.
pub async fn count(db: &Db, state: Option<&str>) -> i64 {
    let mut select = Query::select();
    select.expr(Func::count(Expr::col(Asterisk))).from("jobs");
    if let Some(state) = state {
        select.and_where(Expr::col("state").eq(state));
    }
    let (count,): (i64,) = db.fetch_one(&select).await.expect("count");
    count
}
