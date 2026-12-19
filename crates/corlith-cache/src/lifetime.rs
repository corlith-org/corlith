//! Lifetimes that come from what a value is made of, not from its tags.
//!
//! Some inputs change with time alone, with no write to invalidate a tag: a listing of what
//! was created "within the last N days" loses an item as it ages. Whatever is computed from
//! such an input declares how long it holds ([`valid_until`]), and the cache stores the value
//! no longer than that. The bound travels outwards: a value computed from another one — read
//! from the cache or computed — expires no later than it, so a page holding a piece holding a
//! listing cannot outlive the listing (thirtieth review, the `within_days` rest).
//!
//! The bound is kept per task ([`tokio::task_local!`]): a computation the cache runs gets a
//! scope of its own, and what it declares is folded into the scope around it when it ends.
//! Outside any computation, declaring does nothing. Work that is not cached but answers with a
//! lifetime of its own (a page rendered for one visitor, a feed) runs in [`bounded`] and caps
//! what it answers with [`capped`].
//!
//! **A task-local does not cross `tokio::spawn` or `spawn_blocking`.** What runs on another task
//! declares nothing to this one (`a_declaration_on_a_spawned_task_is_not_seen`). Work that
//! needs another task returns its bound and the caller declares it ([`valid_until`]). The
//! kernel's tripwire `listing_work_never_leaves_its_task` fails if listing work is spawned.
//!
//! Bounds are wall-clock times (stored with the entry, compared by every instance): a wall
//! clock stepped back by Δ lengthens a bound compared across instances (the database tier) by
//! Δ, and instances whose clocks differ apply a bound that far apart. Within one process the
//! memory tiers measure what an entry has left on the monotonic clock (`memory::deadline`), so
//! a step back does not lengthen what this process serves from memory.

use std::cell::Cell;
use std::future::Future;
use std::time::Duration;

use chrono::{DateTime, Utc};

tokio::task_local! {
    static UNTIL: Cell<Option<DateTime<Utc>>>;
}

/// What is being computed now holds only until `at`: the cache stores it, and everything
/// computed from it, no longer. Outside a computation of the cache, nothing happens.
pub fn valid_until(at: DateTime<Utc>) {
    // Not inside a computation: nothing to bound.
    let _outside = UNTIL.try_with(|until| {
        until.set(Some(until.get().map_or(at, |known| known.min(at))));
    });
}

/// What a [`bounded`] scope collected: the earliest time its work declared.
#[derive(Debug, PartialEq, Eq)]
pub struct Bounded {
    until: Option<DateTime<Utc>>,
}

impl Bounded {
    /// Nothing declared: for what is computed from no input that changes with time alone.
    pub fn none() -> Self {
        Self { until: None }
    }

    /// The earliest time declared, if any.
    pub fn until(&self) -> Option<DateTime<Utc>> {
        self.until
    }

    /// How long is left of the bound at `now`; `None` without a bound.
    pub fn left(&self, now: DateTime<Utc>) -> Option<Duration> {
        let until = self.until?;
        Some((until - now).to_std().unwrap_or(Duration::ZERO))
    }
}

/// Run `work` in a scope of its own: its output, and what it declared.
pub async fn bounded<F: Future>(work: F) -> (F::Output, Bounded) {
    UNTIL
        .scope(Cell::new(None), async {
            let output = work.await;
            (
                output,
                Bounded {
                    until: UNTIL.with(Cell::get),
                },
            )
        })
        .await
}

/// `metadata` reused no longer than what `bound` leaves at `now`: its max-age capped by the
/// time left, in whole seconds (`Seconds(0)`, uncacheable, under one second).
pub fn capped(
    metadata: crate::CacheMetadata,
    bound: &Bounded,
    now: DateTime<Utc>,
) -> crate::CacheMetadata {
    match bound.left(now) {
        Some(left) => metadata.with_max_age(crate::MaxAge::Seconds(
            u32::try_from(left.as_secs()).unwrap_or(u32::MAX),
        )),
        None => metadata,
    }
}

/// `metadata` of an entry that expires at `expires_at`, read at `now`: its max-age capped by
/// the time the entry has left, so a hit never offers more reuse than remains.
pub(crate) fn left_of(
    metadata: crate::CacheMetadata,
    expires_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> crate::CacheMetadata {
    match expires_at {
        Some(at) => {
            let left = (at - now).to_std().unwrap_or(Duration::ZERO);
            metadata.with_max_age(crate::MaxAge::Seconds(
                u32::try_from(left.as_secs()).unwrap_or(u32::MAX),
            ))
        }
        None => metadata,
    }
}

/// The shorter of `ttl` and the time from `now` until `until`; `Some(ZERO)` when `until` has
/// passed (the value is not stored).
pub(crate) fn shorter(
    ttl: Option<Duration>,
    until: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<Duration> {
    let Some(until) = until else {
        return ttl;
    };
    let left = (until - now).to_std().unwrap_or(Duration::ZERO);
    Some(ttl.map_or(left, |ttl| ttl.min(left)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    #[tokio::test]
    async fn the_earliest_declaration_bounds_the_scope_and_nothing_leaks_out() {
        let now = Utc::now();
        let (value, bound) = bounded(async {
            valid_until(now + TimeDelta::seconds(90));
            valid_until(now + TimeDelta::seconds(30));
            valid_until(now + TimeDelta::seconds(60));
            7
        })
        .await;
        assert_eq!(value, 7);
        assert_eq!(bound.until(), Some(now + TimeDelta::seconds(30)));
        // Outside a scope: no effect, no panic.
        valid_until(now);
        let ((), nothing) = bounded(async {}).await;
        assert_eq!(nothing.until(), None);
        assert_eq!(nothing.left(now), None);
    }

    /// X5: what a scope declares on another task is not seen (task-locals do not cross a
    /// spawn): listing work must stay on its task (the kernel's tripwire).
    #[tokio::test]
    async fn a_declaration_on_a_spawned_task_is_not_seen() {
        let now = Utc::now();
        let ((), bound) = bounded(async {
            tokio::spawn(async move { valid_until(now) })
                .await
                .expect("joined");
        })
        .await;
        assert_eq!(bound.until(), None);
    }

    #[test]
    fn a_bound_caps_max_age_and_a_hit_offers_what_is_left() {
        let now = Utc::now();
        let bound = Bounded {
            until: Some(now + TimeDelta::seconds(30)),
        };
        assert_eq!(bound.left(now), Some(Duration::from_secs(30)));
        let metadata = capped(
            crate::CacheMetadata::new().with_max_age(crate::MaxAge::Seconds(300)),
            &bound,
            now,
        );
        assert_eq!(metadata.max_age, crate::MaxAge::Seconds(30));
        assert_eq!(
            capped(crate::CacheMetadata::new(), &Bounded::none(), now).max_age,
            crate::CacheMetadata::new().max_age
        );
        let entry = left_of(
            crate::CacheMetadata::new().with_max_age(crate::MaxAge::Seconds(58)),
            Some(now + TimeDelta::seconds(1)),
            now,
        );
        assert_eq!(entry.max_age, crate::MaxAge::Seconds(1));
        assert_eq!(
            left_of(
                crate::CacheMetadata::new(),
                Some(now - TimeDelta::seconds(1)),
                now
            )
            .max_age,
            crate::MaxAge::Seconds(0)
        );
    }

    #[test]
    fn the_shorter_lifetime_wins() {
        let now = Utc::now();
        let minute = Some(Duration::from_secs(60));
        assert_eq!(shorter(minute, None, now), minute);
        assert_eq!(
            shorter(minute, Some(now + TimeDelta::seconds(20)), now),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            shorter(None, Some(now + TimeDelta::seconds(20)), now),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            shorter(minute, Some(now - TimeDelta::seconds(1)), now),
            Some(Duration::ZERO)
        );
    }
}
