//! Request budgets: one token bucket per key (a token, an account, a client address).
//!
//! A bucket holds up to `per_minute` requests and refills continuously at `per_minute` a
//! minute, the same shape as the text preview's per-account bucket in the kernel. Buckets
//! are kept per process (N instances allow N times the rate; recorded in the roadmap's open
//! items) and bounded in number: past [`MAX_KEYS`] the full buckets are forgotten first
//! (forgetting a full bucket changes nothing), then the oldest.
//!
//! Time is a monotonic reading the caller passes (`now`: time since a fixed point of its
//! clock that never goes back), so a limiter follows the clock of the site it serves — the
//! kernel's, which a test sets — and not a second one of its own.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Buckets kept at most per limiter.
pub const MAX_KEYS: usize = 50_000;

/// Token buckets keyed by `K`.
#[derive(Debug)]
pub struct Buckets<K> {
    capacity: f64,
    /// Requests regained per second.
    rate: f64,
    buckets: Mutex<HashMap<K, (f64, Duration)>>,
}

impl<K: Hash + Eq + Clone> Buckets<K> {
    /// Buckets of `per_minute` requests (at least 1).
    pub fn per_minute(per_minute: u32) -> Self {
        let capacity = f64::from(per_minute.max(1));
        Self {
            capacity,
            rate: capacity / 60.0,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Take one request from `key`'s bucket at `now` (a monotonic reading of the caller's
    /// clock); when it is empty, how long until it holds one again.
    pub fn admit(&self, key: &K, now: Duration) -> Result<(), Duration> {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if buckets.len() >= MAX_KEYS && !buckets.contains_key(key) {
            let (capacity, rate) = (self.capacity, self.rate);
            buckets.retain(|_, (tokens, at)| {
                *tokens + now.saturating_sub(*at).as_secs_f64() * rate < capacity
            });
            if buckets.len() >= MAX_KEYS
                && let Some(oldest) = buckets
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(key, _)| key.clone())
            {
                buckets.remove(&oldest);
            }
        }
        let (tokens, at) = buckets.entry(key.clone()).or_insert((self.capacity, now));
        *tokens = self.refilled(*tokens, *at, now);
        *at = now;
        if let Some(wait) = self.until_one(*tokens) {
            return Err(wait);
        }
        *tokens -= 1.0;
        Ok(())
    }

    /// How long until `key`'s bucket holds a request again at `now`; `None` while it holds one.
    /// Nothing is taken: for a caller that learns only later whether to charge.
    pub fn wait(&self, key: &K, now: Duration) -> Option<Duration> {
        let buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        let (tokens, at) = buckets.get(key)?;
        self.until_one(self.refilled(*tokens, *at, now))
    }

    /// What a bucket holding `tokens` at `at` holds at `now`.
    fn refilled(&self, tokens: f64, at: Duration, now: Duration) -> f64 {
        (tokens + now.saturating_sub(at).as_secs_f64() * self.rate).min(self.capacity)
    }

    /// How long until a bucket of `tokens` holds a whole request, unless it does.
    fn until_one(&self, tokens: f64) -> Option<Duration> {
        (tokens < 1.0).then(|| Duration::from_secs_f64(((1.0 - tokens) / self.rate).max(0.001)))
    }

    /// Give `key` back one request that turned out to count towards something else.
    pub fn give_back(&self, key: &K) {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((tokens, _)) = buckets.get_mut(key) {
            *tokens = (*tokens + 1.0).min(self.capacity);
        }
    }

    /// Buckets currently kept.
    pub fn len(&self) -> usize {
        self.buckets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_empties_and_refills() {
        let buckets = Buckets::per_minute(3);
        let start = Duration::from_secs(1000);
        for _ in 0..3 {
            assert!(buckets.admit(&"a", start).is_ok());
        }
        let wait = buckets.admit(&"a", start).expect_err("empty");
        // Asking how long takes nothing, of anybody.
        assert_eq!(buckets.wait(&"a", start), Some(wait));
        assert_eq!(buckets.wait(&"a", start + wait), None);
        assert_eq!(buckets.wait(&"nobody", start), None);
        assert!(
            wait <= Duration::from_secs(20) && wait > Duration::ZERO,
            "{wait:?}"
        );
        // One that is given back can be taken again, and no more than there were.
        buckets.give_back(&"a");
        assert!(buckets.admit(&"a", start).is_ok());
        assert!(buckets.admit(&"a", start).is_err());
        buckets.give_back(&"nobody");
        // Another key has its own bucket.
        assert!(buckets.admit(&"b", start).is_ok());
        // A third of a minute later one request is back (3 a minute).
        assert!(buckets.admit(&"a", start + Duration::from_secs(21)).is_ok());
        assert!(
            buckets
                .admit(&"a", start + Duration::from_secs(21))
                .is_err()
        );
        assert_eq!(buckets.len(), 2);
    }

    #[test]
    fn the_number_of_buckets_is_bounded() {
        let buckets = Buckets::per_minute(1);
        let now = Duration::ZERO;
        for key in 0..MAX_KEYS + 10 {
            let _ = buckets.admit(&key, now);
        }
        assert!(buckets.len() <= MAX_KEYS);
        // A key that spent its request keeps its empty bucket while others are dropped
        // first only if they are full; all are empty here, so the oldest go.
        assert!(!buckets.is_empty());
    }
}
