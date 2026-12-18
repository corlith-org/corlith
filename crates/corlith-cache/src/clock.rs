//! Injectable time. Every expiry, retention and sync decision in this crate reads a
//! [`Clock`], so tests move time explicitly instead of sleeping.
//!
//! A clock has two readings: the wall time ([`Clock::now`]: expiry, retention, what is
//! recorded) and a monotonic one ([`Clock::monotonic`]: how long ago something happened in
//! this process — when the chain backend last synced). The wall time can step back (an NTP
//! correction, a restored virtual machine); the monotonic reading never does, so an interval
//! measured with it never stretches by the size of the step (thirtieth review W2).

use std::fmt::Debug;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};

/// A source of the current time.
pub trait Clock: Send + Sync + Debug {
    /// The wall time.
    fn now(&self) -> DateTime<Utc>;

    /// Time since a fixed point of this clock that never goes back, whatever the wall time
    /// does: for measuring intervals.
    fn monotonic(&self) -> Duration;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn monotonic(&self) -> Duration {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }
}

/// A clock that only moves when told to; for tests (here and in other crates).
#[derive(Debug)]
pub struct ManualClock {
    now: Mutex<(DateTime<Utc>, Duration)>,
}

impl ManualClock {
    pub fn new(start: DateTime<Utc>) -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new((start, Duration::ZERO)),
        })
    }

    /// A clock starting at a fixed, arbitrary instant (2030-01-01T00:00:00Z).
    pub fn fixed() -> Arc<Self> {
        Self::new(DateTime::from_timestamp(1_893_456_000, 0).unwrap_or(DateTime::UNIX_EPOCH))
    }

    /// Set the wall time to `at`. A step forward moves the monotonic reading as far; a step
    /// back leaves it where it was, as a corrected system clock does.
    pub fn set(&self, at: DateTime<Utc>) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(forward) = (at - now.0).to_std() {
            now.1 = now.1.saturating_add(forward);
        }
        now.0 = at;
    }

    /// Move forward by `by`: the wall time and the monotonic reading.
    pub fn advance(&self, by: Duration) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        now.0 += delta(by);
        now.1 = now.1.saturating_add(by);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn monotonic(&self) -> Duration {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

/// `by` as a chrono delta, saturating at the largest representable delta.
pub(crate) fn delta(by: Duration) -> TimeDelta {
    TimeDelta::from_std(by).unwrap_or(TimeDelta::MAX)
}

/// `at + by`, or `None` when that is not representable (treated as "never").
pub(crate) fn after(at: DateTime<Utc>, by: Duration) -> Option<DateTime<Utc>> {
    at.checked_add_signed(delta(by))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_moves_only_when_told() {
        let clock = ManualClock::fixed();
        let start = clock.now();
        assert_eq!(clock.now(), start);
        clock.advance(Duration::from_secs(5));
        assert_eq!(clock.now(), start + TimeDelta::seconds(5));
        assert_eq!(clock.monotonic(), Duration::from_secs(5));
        // A step back moves the wall time only; a step forward moves both.
        clock.set(start);
        assert_eq!(clock.now(), start);
        assert_eq!(clock.monotonic(), Duration::from_secs(5));
        clock.set(start + TimeDelta::seconds(2));
        assert_eq!(clock.monotonic(), Duration::from_secs(7));
        clock.set(start);
        assert!(SystemClock.now() > start - TimeDelta::days(36_500));
        let first = SystemClock.monotonic();
        assert!(SystemClock.monotonic() >= first);
        assert_eq!(after(start, Duration::MAX), None);
        assert_eq!(
            after(start, Duration::from_secs(1)),
            Some(start + TimeDelta::seconds(1))
        );
    }
}
