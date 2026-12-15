//! Coarse, jittered clocks for guests (timing side-channel mitigation).
//!
//! A plugin could use precise clocks to time host operations (how long a key lookup, an
//! access check or a fetch takes) or, with a fine enough timer, to mount cache-timing
//! attacks. Guests have no threads and cannot read their fuel, so the WASI clocks are their
//! only timers. Both are replaced here:
//!
//! * readings are whole multiples of [`GUEST_CLOCK_RESOLUTION`] (1 ms) and the reported
//!   resolution says so;
//! * the moment a reading steps to the next multiple is moved by a secret, per-call,
//!   pseudo-random offset within the step. Without that, a guest could find an exact step
//!   edge by spinning, then count loop iterations to the next edge and recover fine timing
//!   ("edge thresholding"). With it, two edges are a random 0–2 ms apart.
//! * the monotonic clock counts from the start of the call, so it says nothing about how
//!   long the host has been up.
//!
//! Residual channel (accepted, documented in `docs/ARCHITECTURE.md`): averaging many
//! measurements still reduces the noise, roughly by the square root of the number of
//! samples. Each call is bounded by its deadline, fuel and host-call budget, so a single
//! call gets about a thousand samples (tens of microseconds); more needs many calls, which
//! an administrator-granted plugin can make only as often as hooks and requests reach it.
//! Plugins see only data their capabilities already grant, so the remaining channel can at
//! most reveal *timing* of operations they could perform anyway.

use std::time::{Duration, Instant, SystemTime};

use wasmtime_wasi::{HostMonotonicClock, HostWallClock};

/// Granularity of every clock reading a guest can make.
pub const GUEST_CLOCK_RESOLUTION: Duration = Duration::from_millis(1);
const RESOLUTION_NANOS: u64 = 1_000_000;

/// SplitMix64: a well-mixed, keyed position of each step edge.
fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// `nanos` rounded down to the resolution, where the step into each interval `k` happens
/// at a keyed pseudo-random point inside it. Never decreases as `nanos` grows.
pub(crate) fn coarsen(nanos: u64, key: u64) -> u64 {
    let step = nanos / RESOLUTION_NANOS;
    let edge = (step * RESOLUTION_NANOS).saturating_add(mix(key ^ step) % RESOLUTION_NANOS);
    if nanos >= edge {
        step * RESOLUTION_NANOS
    } else {
        step.saturating_sub(1) * RESOLUTION_NANOS
    }
}

/// Monotonic time since the start of the call, coarsened.
pub(crate) struct CoarseMonotonic {
    origin: Instant,
    key: u64,
}

impl CoarseMonotonic {
    pub(crate) fn new(key: u64) -> Self {
        Self {
            origin: Instant::now(),
            key,
        }
    }
}

impl HostMonotonicClock for CoarseMonotonic {
    fn resolution(&self) -> u64 {
        RESOLUTION_NANOS
    }

    fn now(&self) -> u64 {
        let elapsed = u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
        coarsen(elapsed, self.key)
    }
}

/// Wall-clock time, coarsened.
pub(crate) struct CoarseWall {
    key: u64,
}

impl CoarseWall {
    pub(crate) fn new(key: u64) -> Self {
        Self { key }
    }
}

impl HostWallClock for CoarseWall {
    fn resolution(&self) -> Duration {
        GUEST_CLOCK_RESOLUTION
    }

    fn now(&self) -> Duration {
        let since_epoch = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let nanos = u64::try_from(since_epoch.as_nanos()).unwrap_or(u64::MAX);
        Duration::from_nanos(coarsen(nanos, self.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_whole_steps_and_never_decrease() {
        for key in [0, 1, 0xdead_beef, u64::MAX] {
            let mut last = 0;
            // Walk across several steps in 7 µs increments.
            for nanos in (0..10 * RESOLUTION_NANOS).step_by(7_000) {
                let reading = coarsen(nanos, key);
                assert_eq!(reading % RESOLUTION_NANOS, 0);
                assert!(reading >= last, "went backwards at {nanos}");
                assert!(reading <= nanos, "ahead of real time at {nanos}");
                assert!(
                    nanos - reading < 2 * RESOLUTION_NANOS,
                    "lags too far at {nanos}"
                );
                last = reading;
            }
        }
        assert_eq!(coarsen(u64::MAX, 3) % RESOLUTION_NANOS, 0);
    }

    #[test]
    fn step_edges_are_jittered_per_key() {
        // Where inside interval 5 the reading steps up, for many keys.
        let edge = |key: u64| {
            (5 * RESOLUTION_NANOS..6 * RESOLUTION_NANOS)
                .step_by(1_000)
                .find(|&nanos| coarsen(nanos, key) == 5 * RESOLUTION_NANOS)
                .expect("steps within the interval")
        };
        let edges: std::collections::BTreeSet<u64> = (0..64).map(edge).collect();
        assert!(edges.len() > 32, "edges are not spread: {edges:?}");
        // And within one key, consecutive intervals step at different offsets.
        let offsets: std::collections::BTreeSet<u64> = (1..32)
            .map(|step| {
                (step * RESOLUTION_NANOS..(step + 1) * RESOLUTION_NANOS)
                    .step_by(1_000)
                    .find(|&nanos| coarsen(nanos, 42) == step * RESOLUTION_NANOS)
                    .expect("steps")
                    - step * RESOLUTION_NANOS
            })
            .collect();
        assert!(offsets.len() > 16, "{offsets:?}");
    }

    #[test]
    fn clocks_report_the_coarse_resolution() {
        let monotonic = CoarseMonotonic::new(7);
        assert_eq!(monotonic.resolution(), RESOLUTION_NANOS);
        assert_eq!(monotonic.now() % RESOLUTION_NANOS, 0);
        let wall = CoarseWall::new(7);
        assert_eq!(wall.resolution(), GUEST_CLOCK_RESOLUTION);
        assert_eq!(wall.now().as_nanos() % u128::from(RESOLUTION_NANOS), 0);
        assert!(wall.now() > Duration::from_secs(1_600_000_000));
    }
}
