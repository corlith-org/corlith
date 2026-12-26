//! Running what is due once, in the calling process, without a worker: for an operator's
//! command. Jobs are claimed, supervised and recorded as a [`Worker`](crate::Worker)'s are, so
//! it runs beside workers without doing anything twice.

use std::time::Duration;

use corlith_core::Result;
use serde::Serialize;

use crate::job::JobState;
use crate::queue::{Jobs, Outcome, Supervision};

/// How a claimed job's lease is held while it runs: renewed every [`HEARTBEAT`] for [`LEASE`].
const LEASE: Duration = Duration::from_secs(60);
const HEARTBEAT: Duration = Duration::from_secs(15);

/// What [`Jobs::run_due`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DueReport {
    /// Schedules whose time had come and that were fired.
    pub schedules: u64,
    pub succeeded: u64,
    /// Failed, timed out or put off: they run again later.
    pub again_later: u64,
    /// Failed for good, or cancelled.
    pub ended: u64,
    /// Whether it stopped at its limit with jobs that may still be due.
    pub more: bool,
}

impl Jobs {
    /// Fire every registered schedule that is due and recover jobs whose worker went away, then
    /// run due jobs one after another until none is due or `limit` have run: the modules' first,
    /// with one of the packages' among them now and then, also across calls of other processes
    /// (the `claim` module), then the packages' in turn. What a paused queue holds back is left.
    pub async fn run_due(&self, limit: u64) -> Result<DueReport> {
        self.recover_expired().await?;
        self.enter_producers().await?;
        let mut report = DueReport {
            schedules: u64::try_from(self.run_schedules().await?).unwrap_or(u64::MAX),
            ..DueReport::default()
        };
        for _ in 0..limit {
            let Some(job) = self.claim("run-due", None, 1, LEASE).await?.pop() else {
                return Ok(report);
            };
            let id = job.id;
            let supervision = Supervision {
                heartbeat: Some((HEARTBEAT, LEASE)),
                release: None,
            };
            if matches!(self.execute(job, supervision).await, Outcome::Succeeded) {
                report.succeeded += 1;
                continue;
            }
            match self.get(id).await?.map(|info| info.state) {
                Some(JobState::Dead | JobState::Cancelled) => report.ended += 1,
                _ => report.again_later += 1,
            }
        }
        report.more = true;
        Ok(report)
    }
}
