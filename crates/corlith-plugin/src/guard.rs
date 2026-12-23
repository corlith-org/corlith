//! The primitives admission control is built from (see [`crate::admission`]): a bounded
//! [`Gate`] (running + queued, refuses beyond), a wall-clock [`Budget`] per interval and a
//! circuit [`Breaker`]. Both time-based primitives read the time they are given, so the
//! site's injected clock drives them.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use corlith_core::{Error, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::admission::Clock;

/// Bounded concurrency with a bounded queue: `running + queued` callers are admitted, the
/// first `running` run and the rest wait their turn; anyone beyond that is refused at once
/// with `busy`.
#[derive(Debug)]
pub(crate) struct Gate {
    what: String,
    admitted: Arc<Semaphore>,
    running: Arc<Semaphore>,
}

/// Held for the duration of one call.
#[derive(Debug)]
pub(crate) struct Pass {
    _admitted: OwnedSemaphorePermit,
    _running: OwnedSemaphorePermit,
}

impl Gate {
    pub(crate) fn new(what: impl Into<String>, running: usize, queued: usize) -> Self {
        let running = running.max(1);
        Self {
            what: what.into(),
            admitted: Arc::new(Semaphore::new(running.saturating_add(queued))),
            running: Arc::new(Semaphore::new(running)),
        }
    }

    /// Enter, waiting in the queue if every slot is taken; refused when the queue is full.
    pub(crate) async fn enter(&self) -> Result<Pass> {
        let admitted = self.admitted.clone().try_acquire_owned().map_err(|_| {
            Error::plugin(format!(
                "busy: too many plugin calls are running or waiting ({})",
                self.what
            ))
        })?;
        let running = self
            .running
            .clone()
            .acquire_owned()
            .await
            .map_err(Error::internal)?;
        Ok(Pass {
            _admitted: admitted,
            _running: running,
        })
    }

    /// A running slot if one is free now.
    pub(crate) fn try_enter(&self) -> Option<Pass> {
        Some(Pass {
            _admitted: self.admitted.clone().try_acquire_owned().ok()?,
            _running: self.running.clone().try_acquire_owned().ok()?,
        })
    }
}

/// Time one plugin's calls (in one partition) may take per interval, on the wall clock. The time
/// of calls still running counts: a call is admitted only while the time already charged
/// plus the time the calls in flight have taken so far is below the allowance. What counts is
/// for whoever holds the [`Ticket`] to say: it can be stopped and started again.
#[derive(Debug)]
pub(crate) struct Budget {
    /// What it is for, as a refusal says.
    what: &'static str,
    allowance: Duration,
    interval: Duration,
    origin: Instant,
    state: Mutex<BudgetState>,
}

#[derive(Debug)]
struct BudgetState {
    window: Instant,
    spent: Duration,
    /// Calls whose time counts now, and the sum of their start times (since `origin`).
    inflight: u32,
    started_sum: Duration,
}

/// One admitted call; charges its time when stopped or dropped (also when the caller gives up).
#[derive(Debug)]
pub(crate) struct Ticket {
    budget: Arc<Budget>,
    clock: Arc<dyn Clock>,
    /// Since when its time counts; `None` while it does not.
    started: Option<Duration>,
}

impl Budget {
    pub(crate) fn new(
        what: &'static str,
        allowance: Duration,
        interval: Duration,
        now: Instant,
    ) -> Self {
        Self {
            what,
            allowance,
            interval: interval.max(Duration::from_millis(1)),
            origin: now,
            state: Mutex::new(BudgetState {
                window: now,
                spent: Duration::ZERO,
                inflight: 0,
                started_sum: Duration::ZERO,
            }),
        }
    }

    fn since_origin(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.origin)
    }

    fn current(&self, now: Instant) -> std::sync::MutexGuard<'_, BudgetState> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if now.saturating_duration_since(state.window) >= self.interval {
            state.window = now;
            state.spent = Duration::ZERO;
        }
        state
    }

    /// Refuse a call when this interval's allowance is used up, counting the calls in flight.
    fn check(&self, state: &BudgetState, plugin: &str, now: Instant) -> Result<()> {
        let running = (self.since_origin(now) * state.inflight).saturating_sub(state.started_sum);
        if state.spent.saturating_add(running) < self.allowance {
            return Ok(());
        }
        Err(Error::plugin(format!(
            "budget: plugin `{plugin}` used its {} ms of {} for this {} ms interval; its calls are \
             refused for another {} ms",
            self.allowance.as_millis(),
            self.what,
            self.interval.as_millis(),
            self.interval
                .saturating_sub(now.saturating_duration_since(state.window))
                .as_millis()
        )))
    }

    /// Whether a call would be admitted now.
    pub(crate) fn has_left(&self, plugin: &str, now: Instant) -> Result<()> {
        self.check(&self.current(now), plugin, now)
    }

    /// Admit one call, or refuse it as [`check`](Self::check) says; the returned ticket charges
    /// the call's time. Checked and counted in one step.
    pub(crate) fn reserve(
        self: &Arc<Self>,
        plugin: &str,
        clock: &Arc<dyn Clock>,
    ) -> Result<Ticket> {
        let now = clock.now();
        let mut state = self.current(now);
        self.check(&state, plugin, now)?;
        let started = self.count(&mut state, now);
        drop(state);
        Ok(Ticket {
            budget: Arc::clone(self),
            clock: Arc::clone(clock),
            started: Some(started),
        })
    }

    /// A ticket that charges from now, whatever is left.
    pub(crate) fn charge(self: &Arc<Self>, clock: &Arc<dyn Clock>) -> Ticket {
        let mut ticket = Ticket {
            budget: Arc::clone(self),
            clock: Arc::clone(clock),
            started: None,
        };
        ticket.start();
        ticket
    }

    fn count(&self, state: &mut BudgetState, now: Instant) -> Duration {
        let at = self.since_origin(now);
        state.inflight = state.inflight.saturating_add(1);
        state.started_sum = state.started_sum.saturating_add(at);
        at
    }
}

impl Ticket {
    /// Count from now, if it does not already.
    pub(crate) fn start(&mut self) {
        if self.started.is_some() {
            return;
        }
        let now = self.clock.now();
        self.started = Some(self.budget.count(&mut self.budget.current(now), now));
    }

    /// Charge what it took since it was started, and count no further.
    pub(crate) fn stop(&mut self) {
        let Some(started) = self.started.take() else {
            return;
        };
        let now = self.clock.now();
        let at = self.budget.since_origin(now);
        let mut state = self.budget.current(now);
        state.inflight = state.inflight.saturating_sub(1);
        state.started_sum = state.started_sum.saturating_sub(started);
        state.spent = state.spent.saturating_add(at.saturating_sub(started));
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A circuit breaker (one per plugin and partition).
///
/// It counts consecutive sandbox faults (trap, timeout, fuel, memory, resource or
/// host-call limit); at the threshold the partition is suspended for a cool-down, during
/// which its calls fail at once instead of each costing up to the full timeout. After the
/// cool-down one trial call is let through: success closes the breaker, another fault
/// re-opens it.
#[derive(Debug)]
pub(crate) struct Breaker {
    threshold: u32,
    cooldown: Duration,
    faults: AtomicU32,
    open_until: Mutex<Option<Instant>>,
}

impl Breaker {
    pub(crate) fn new(threshold: u32, cooldown: Duration) -> Self {
        Self {
            threshold: threshold.max(1),
            cooldown,
            faults: AtomicU32::new(0),
            open_until: Mutex::new(None),
        }
    }

    /// Refuse while suspended. After the cool-down the next call is a trial.
    pub(crate) fn check(&self, plugin: &str, now: Instant) -> Result<()> {
        let mut open = self
            .open_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match *open {
            Some(until) if now < until => Err(Error::plugin(format!(
                "suspended: plugin `{plugin}` failed {} times in a row and is suspended for \
                 another {} ms",
                self.threshold,
                until.saturating_duration_since(now).as_millis()
            ))),
            Some(_) => {
                // Half-open: one more fault re-opens at once.
                *open = None;
                self.faults
                    .store(self.threshold.saturating_sub(1), Ordering::SeqCst);
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Record the outcome of a call that ran.
    pub(crate) fn record_fault(&self, plugin: &str, fault: bool, now: Instant) {
        if !fault {
            self.faults.store(0, Ordering::SeqCst);
            return;
        }
        let faults = self.faults.fetch_add(1, Ordering::SeqCst).saturating_add(1);
        if faults >= self.threshold {
            self.faults.store(0, Ordering::SeqCst);
            *self
                .open_until
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(now + self.cooldown);
            tracing::error!(
                plugin,
                faults,
                cooldown_ms = self.cooldown.as_millis() as u64,
                "plugin suspended after repeated sandbox faults"
            );
        }
    }

    /// Whether calls are refused at `now`.
    pub(crate) fn is_open(&self, now: Instant) -> bool {
        self.open_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|until| now < until)
    }
}

/// Whether a failed call was a sandbox fault (as opposed to the guest returning an error,
/// a refused reply or an oversized payload). The prefixes are the ones
/// [`crate::runtime`] gives its faults.
pub(crate) fn is_fault(error: &Error) -> bool {
    const FAULTS: &[&str] = &[
        "out of fuel",
        "deadline exceeded",
        "memory limit",
        "resource limit",
        "host call limit",
        "trap",
    ];
    matches!(error, Error::Plugin(message) if FAULTS.iter().any(|fault| message.starts_with(fault)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::ManualClock;

    #[tokio::test]
    async fn gates_queue_then_refuse() {
        let gate = Arc::new(Gate::new("test", 1, 1));
        let first = gate.enter().await.expect("runs");
        let waiting = {
            let gate = gate.clone();
            tokio::spawn(async move { gate.enter().await.map(drop) })
        };
        tokio::task::yield_now().await;
        // One running, one queued: the third is refused at once.
        let refused = gate.enter().await.expect_err("full");
        assert!(refused.to_string().contains("busy"), "{refused}");
        drop(first);
        waiting.await.expect("joined").expect("the queued call ran");
        assert!(gate.enter().await.is_ok());
    }

    #[test]
    fn budgets_refuse_until_the_interval_ends_and_count_calls_in_flight() {
        let manual = Arc::new(ManualClock::new());
        let clock: Arc<dyn Clock> = manual.clone();
        let millis = Duration::from_millis;
        let budget = Arc::new(Budget::new(
            "call time",
            millis(30),
            millis(60),
            clock.now(),
        ));
        let ticket = budget.reserve("p", &clock).expect("admitted");
        manual.advance(millis(20));
        drop(ticket);
        assert!(budget.reserve("p", &clock).is_ok());
        // Two calls in flight for 6 ms each: 20 + 12 ≥ 30 refuses a third before either
        // finished.
        let first = budget.reserve("p", &clock).expect("admitted");
        let mut second = budget.reserve("p", &clock).expect("admitted");
        second.stop();
        manual.advance(millis(6));
        second.start();
        assert!(
            budget.reserve("p", &clock).is_ok(),
            "the second call was stopped: 20 + 6 + 0 < 30"
        );
        manual.advance(millis(3));
        let refused = budget.reserve("p", &clock).expect_err("over budget");
        assert!(refused.to_string().contains("budget"), "{refused}");
        // Stopping charges what was taken: it never gives time back, however often.
        second.stop();
        second.stop();
        manual.advance(millis(20));
        assert!(budget.reserve("p", &clock).is_err());
        drop((first, second));
        manual.advance(millis(60));
        assert!(
            budget.reserve("p", &clock).is_ok(),
            "a new interval starts afresh"
        );
    }

    #[test]
    fn breaker_opens_after_consecutive_faults_and_recovers() {
        let clock = ManualClock::new();
        let breaker = Breaker::new(3, Duration::from_millis(40));
        let record = |fault: bool| breaker.record_fault("p", fault, clock.now());
        record(true);
        record(true);
        record(false); // a guest error resets the count
        record(true);
        record(true);
        assert!(breaker.check("p", clock.now()).is_ok() && !breaker.is_open(clock.now()));
        record(true);
        assert!(breaker.is_open(clock.now()));
        let refused = breaker.check("p", clock.now()).expect_err("open");
        assert!(
            matches!(&refused, Error::Plugin(m) if m.starts_with("suspended")),
            "{refused}"
        );
        clock.advance(Duration::from_millis(50));
        // Half-open: a trial is let through, and one more fault re-opens at once.
        assert!(breaker.check("p", clock.now()).is_ok());
        record(true);
        assert!(breaker.is_open(clock.now()));
        clock.advance(Duration::from_millis(50));
        assert!(breaker.check("p", clock.now()).is_ok());
        record(false);
        record(true);
        assert!(!breaker.is_open(clock.now()), "a success closed it");
        for message in [
            "out of fuel: x",
            "deadline exceeded: x",
            "memory limit: x",
            "resource limit: x",
            "host call limit: x",
        ] {
            assert!(is_fault(&Error::plugin(message)), "{message}");
        }
        assert!(!is_fault(&Error::plugin("payload too large: x")));
        assert!(!is_fault(&Error::invalid("x", "y")));
    }
}
