use std::time::Duration;

/// Delay before a failed job runs again: exponential in the attempt number, capped, with
/// "equal jitter" so that jobs which failed together (a mail server outage) do not all
/// retry at the same instant.
///
/// The ceiling for attempt `n` (1 after the first failure) is `base · 2ⁿ⁻¹`, capped at
/// `max`. With jitter the delay is drawn from `[ceiling / 2, ceiling]`; without it, it is
/// the ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
    pub jitter: bool,
}

impl Default for Backoff {
    /// 10 s, 20 s, 40 s, … up to one hour, with jitter.
    fn default() -> Self {
        Self {
            base: Duration::from_secs(10),
            max: Duration::from_secs(3600),
            jitter: true,
        }
    }
}

impl Backoff {
    /// The capped exponential delay for retry `attempt` (counted from 1).
    pub fn ceiling(&self, attempt: u32) -> Duration {
        let exponent = attempt.saturating_sub(1).min(63);
        let factor = 1_u64 << exponent;
        let factor = u32::try_from(factor).unwrap_or(u32::MAX);
        self.base.saturating_mul(factor).min(self.max)
    }

    /// The delay for `attempt` given a uniform sample `unit` in `[0, 1)` (values outside
    /// are clamped).
    pub fn delay_with(&self, attempt: u32, unit: f64) -> Duration {
        let ceiling = self.ceiling(attempt);
        if !self.jitter {
            return ceiling;
        }
        let unit = if unit.is_finite() {
            unit.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let half = ceiling / 2;
        half + (ceiling - half).mul_f64(unit)
    }

    /// The delay for `attempt`, with a random jitter sample.
    pub fn delay(&self, attempt: u32) -> Duration {
        self.delay_with(attempt, rand::random::<f64>())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn doubles_until_the_cap() {
        let backoff = Backoff {
            base: Duration::from_secs(1),
            max: Duration::from_secs(10),
            jitter: false,
        };
        let delays: Vec<u64> = (1..=6).map(|n| backoff.delay(n).as_secs()).collect();
        assert_eq!(delays, [1, 2, 4, 8, 10, 10]);
        assert_eq!(backoff.ceiling(0), Duration::from_secs(1));
        assert_eq!(backoff.ceiling(u32::MAX), Duration::from_secs(10));
    }

    #[test]
    fn jitter_stays_in_the_upper_half() {
        let backoff = Backoff::default();
        assert_eq!(backoff.delay_with(1, 0.0), Duration::from_secs(5));
        assert_eq!(backoff.delay_with(1, 1.0), Duration::from_secs(10));
        assert_eq!(backoff.delay_with(1, f64::NAN), Duration::from_secs(5));
        assert_eq!(backoff.delay_with(1, -3.0), Duration::from_secs(5));
        let random = backoff.delay(2);
        assert!(random >= Duration::from_secs(10) && random <= Duration::from_secs(20));
    }

    proptest! {
        #[test]
        fn delay_is_bounded_and_monotone_in_its_ceiling(
            base_ms in 1_u64..100_000,
            max_ms in 1_u64..10_000_000,
            attempt in 0_u32..200,
            unit in 0.0_f64..1.0,
        ) {
            let backoff = Backoff {
                base: Duration::from_millis(base_ms),
                max: Duration::from_millis(max_ms),
                jitter: true,
            };
            let ceiling = backoff.ceiling(attempt);
            let delay = backoff.delay_with(attempt, unit);
            prop_assert!(ceiling <= backoff.max);
            prop_assert!(delay <= ceiling);
            prop_assert!(delay >= ceiling / 2);
            prop_assert!(backoff.ceiling(attempt + 1) >= ceiling);
            if attempt >= 1 {
                prop_assert!(ceiling >= backoff.base.min(backoff.max));
            }
        }
    }
}
