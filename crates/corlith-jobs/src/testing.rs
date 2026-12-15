//! Test support (feature `testing`): a controllable clock and an inline runner, so code that
//! enqueues jobs can be tested deterministically, without sleeping. Never use in production.
//!
//! ```ignore
//! let clock = ManualClock::starting_at(some_instant);
//! let (jobs, mint) = Jobs::builder(db).manual_time(clock.shared()).build();
//! jobs.register::<MyJob, _>(handler)?;
//! jobs.enqueue(NewJob::new(&mint.module("app", Grants::new().job::<MyJob>())?, &MyJob { .. })?.delay(Duration::from_secs(60))).await?;
//! let runner = InlineRunner::new(jobs.clone());
//! assert_eq!(runner.run_due().await?.succeeded, 0); // not due yet
//! clock.advance(Duration::from_secs(60));
//! assert_eq!(runner.run_due().await?.succeeded, 1);
//! ```

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::Result;
use uuid::Uuid;

use crate::clock::Clock;
use crate::job::JobState;
use crate::queue::{Jobs, Outcome, Supervision};

/// A clock that only moves when told to. Clones share the time.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now: Arc<Mutex<DateTime<Utc>>>,
}

impl ManualClock {
    pub fn starting_at(at: DateTime<Utc>) -> Self {
        Self {
            now: Arc::new(Mutex::new(at)),
        }
    }

    /// Starting at the current time, truncated to whole seconds.
    pub fn new() -> Self {
        let now = Utc::now();
        Self::starting_at(DateTime::from_timestamp(now.timestamp(), 0).unwrap_or(now))
    }

    /// This clock as the `Arc<dyn Clock>` the jobs system takes.
    pub fn shared(&self) -> Arc<dyn Clock> {
        Arc::new(self.clone())
    }

    pub fn set(&self, at: DateTime<Utc>) {
        *self.lock() = at;
    }

    pub fn advance(&self, by: Duration) {
        let by = TimeDelta::from_std(by).unwrap_or(TimeDelta::MAX);
        let mut now = self.lock();
        *now = now
            .checked_add_signed(by)
            .unwrap_or(DateTime::<Utc>::MAX_UTC);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, DateTime<Utc>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.lock()
    }
}

/// What [`InlineRunner::run_due`] did, by the state each attempt left its job in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunReport {
    pub succeeded: u64,
    /// Failed and scheduled for another attempt.
    pub retried: u64,
    /// Put back without counting the attempt ([`JobError::Defer`](crate::JobError::Defer)).
    pub deferred: u64,
    pub dead: u64,
    pub cancelled: u64,
    pub panicked: u64,
    pub timed_out: u64,
}

impl RunReport {
    /// Attempts made.
    pub fn attempts(&self) -> u64 {
        self.succeeded + self.retried + self.deferred + self.dead + self.cancelled
    }
}

/// Runs due jobs one at a time on the caller's task, through the same execution path as a
/// [`Worker`](crate::Worker) (handler in its own task, timeout, outcome recording, hooks),
/// without heartbeats or polling.
#[derive(Debug, Clone)]
pub struct InlineRunner {
    jobs: Jobs,
    worker: String,
    lease: Duration,
}

/// A guard against handlers that defer forever.
const MAX_RUNS: usize = 100_000;

impl InlineRunner {
    pub fn new(jobs: Jobs) -> Self {
        Self {
            jobs,
            worker: "inline".to_owned(),
            lease: Duration::from_secs(60),
        }
    }

    /// Lease claimed jobs for `lease` (by the jobs clock; default one minute).
    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease = lease;
        self
    }

    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Run every job due at the clock's current time, in claim order, until none is due
    /// (jobs that retry or defer into the future are left for later).
    pub async fn run_due(&self) -> Result<RunReport> {
        self.run(None).await
    }

    /// [`run_due`](Self::run_due) for one queue.
    pub async fn run_queue(&self, queue: &str) -> Result<RunReport> {
        self.run(Some(queue)).await
    }

    async fn run(&self, queue: Option<&str>) -> Result<RunReport> {
        let mut report = RunReport::default();
        for _ in 0..MAX_RUNS {
            let Some(job) = self
                .jobs
                .claim(&self.worker, queue, 1, self.lease)
                .await?
                .pop()
            else {
                return Ok(report);
            };
            let id = job.id;
            let outcome = self.jobs.execute(job, Supervision::default()).await;
            match outcome {
                Outcome::Panicked => report.panicked += 1,
                Outcome::TimedOut => report.timed_out += 1,
                _ => {}
            }
            let state = self.jobs.get(id).await?.map(|info| info.state);
            match (outcome, state) {
                (Outcome::Succeeded, _) => report.succeeded += 1,
                (_, Some(JobState::Dead)) => report.dead += 1,
                (_, Some(JobState::Cancelled)) => report.cancelled += 1,
                (Outcome::Failed(crate::JobError::Defer(_)), _) => report.deferred += 1,
                _ => report.retried += 1,
            }
        }
        Ok(report)
    }

    /// Fire due schedules (see [`Jobs::run_schedules`]).
    pub async fn run_schedules(&self) -> Result<usize> {
        self.jobs.run_schedules().await
    }

    /// Recover expired leases (see [`Jobs::recover_expired`]).
    pub async fn recover(&self) -> Result<u64> {
        self.jobs.recover_expired().await
    }

    /// Claim one due job of `queue` as worker `worker` and abandon it, as if that worker
    /// had crashed right after claiming. Returns the job's id.
    pub async fn abandon_one(&self, worker: &str, queue: &str) -> Result<Option<Uuid>> {
        Ok(self
            .jobs
            .claim(worker, Some(queue), 1, self.lease)
            .await?
            .pop()
            .map(|job| job.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_moves_only_when_told() {
        let clock = ManualClock::new();
        let start = clock.now();
        assert_eq!(start.timestamp_subsec_nanos(), 0);
        let shared = clock.shared();
        clock.advance(Duration::from_secs(5));
        assert_eq!(shared.now() - start, TimeDelta::seconds(5));
        clock.set(start);
        assert_eq!(clock.now(), start);
        clock.advance(Duration::MAX);
        assert_eq!(clock.now(), DateTime::<Utc>::MAX_UTC);
        assert_eq!(ManualClock::default().now().timestamp_subsec_nanos(), 0);
        let report = RunReport {
            succeeded: 1,
            retried: 2,
            deferred: 3,
            dead: 4,
            cancelled: 5,
            ..RunReport::default()
        };
        assert_eq!(report.attempts(), 15);
    }
}
