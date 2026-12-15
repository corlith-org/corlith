use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

/// Monotonic counters of what this process's jobs system did, for a metrics exporter.
/// Database-wide numbers (jobs per state and queue) come from [`Jobs::counts`](crate::Jobs::counts).
#[derive(Debug, Default)]
pub struct Metrics {
    enqueued: AtomicU64,
    deduplicated: AtomicU64,
    claimed: AtomicU64,
    succeeded: AtomicU64,
    retried: AtomicU64,
    deferred: AtomicU64,
    dead: AtomicU64,
    cancelled: AtomicU64,
    panicked: AtomicU64,
    timed_out: AtomicU64,
    lease_lost: AtomicU64,
    released: AtomicU64,
    recovered: AtomicU64,
    schedules_fired: AtomicU64,
    pruned: AtomicU64,
}

/// A point-in-time copy of [`Metrics`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MetricsSnapshot {
    pub enqueued: u64,
    pub deduplicated: u64,
    pub claimed: u64,
    pub succeeded: u64,
    /// Attempts that failed and were rescheduled.
    pub retried: u64,
    pub deferred: u64,
    pub dead: u64,
    pub cancelled: u64,
    /// Attempts whose handler panicked (also counted as retried or dead).
    pub panicked: u64,
    /// Attempts that hit their timeout (also counted as retried or dead).
    pub timed_out: u64,
    /// Attempts abandoned because the lease was taken over.
    pub lease_lost: u64,
    /// Jobs handed back unfinished at shutdown.
    pub released: u64,
    /// Jobs recovered from workers whose lease expired.
    pub recovered: u64,
    pub schedules_fired: u64,
    pub pruned: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Counter {
    Enqueued,
    Deduplicated,
    Claimed,
    Succeeded,
    Retried,
    Deferred,
    Dead,
    Cancelled,
    Panicked,
    TimedOut,
    LeaseLost,
    Released,
    Recovered,
    SchedulesFired,
    Pruned,
}

impl Metrics {
    pub(crate) fn add(&self, counter: Counter, by: u64) {
        let cell = match counter {
            Counter::Enqueued => &self.enqueued,
            Counter::Deduplicated => &self.deduplicated,
            Counter::Claimed => &self.claimed,
            Counter::Succeeded => &self.succeeded,
            Counter::Retried => &self.retried,
            Counter::Deferred => &self.deferred,
            Counter::Dead => &self.dead,
            Counter::Cancelled => &self.cancelled,
            Counter::Panicked => &self.panicked,
            Counter::TimedOut => &self.timed_out,
            Counter::LeaseLost => &self.lease_lost,
            Counter::Released => &self.released,
            Counter::Recovered => &self.recovered,
            Counter::SchedulesFired => &self.schedules_fired,
            Counter::Pruned => &self.pruned,
        };
        cell.fetch_add(by, Ordering::Relaxed);
    }

    pub(crate) fn bump(&self, counter: Counter) {
        self.add(counter, 1);
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        let read = |cell: &AtomicU64| cell.load(Ordering::Relaxed);
        MetricsSnapshot {
            enqueued: read(&self.enqueued),
            deduplicated: read(&self.deduplicated),
            claimed: read(&self.claimed),
            succeeded: read(&self.succeeded),
            retried: read(&self.retried),
            deferred: read(&self.deferred),
            dead: read(&self.dead),
            cancelled: read(&self.cancelled),
            panicked: read(&self.panicked),
            timed_out: read(&self.timed_out),
            lease_lost: read(&self.lease_lost),
            released: read(&self.released),
            recovered: read(&self.recovered),
            schedules_fired: read(&self.schedules_fired),
            pruned: read(&self.pruned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_every_counter() {
        let metrics = Metrics::default();
        let all = [
            Counter::Enqueued,
            Counter::Deduplicated,
            Counter::Claimed,
            Counter::Succeeded,
            Counter::Retried,
            Counter::Deferred,
            Counter::Dead,
            Counter::Cancelled,
            Counter::Panicked,
            Counter::TimedOut,
            Counter::LeaseLost,
            Counter::Released,
            Counter::Recovered,
            Counter::SchedulesFired,
            Counter::Pruned,
        ];
        for (n, counter) in all.into_iter().enumerate() {
            metrics.add(counter, n as u64 + 1);
        }
        metrics.bump(Counter::Enqueued);
        let s = metrics.snapshot();
        let values = [
            s.enqueued,
            s.deduplicated,
            s.claimed,
            s.succeeded,
            s.retried,
            s.deferred,
            s.dead,
            s.cancelled,
            s.panicked,
            s.timed_out,
            s.lease_lost,
            s.released,
            s.recovered,
            s.schedules_fired,
            s.pruned,
        ];
        assert_eq!(values, [2, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    }
}
