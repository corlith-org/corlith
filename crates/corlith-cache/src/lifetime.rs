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
//! Outside any computation, declaring does nothing.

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

/// Run `work` in a scope of its own: its output, and the earliest time it declared.
pub(crate) async fn bounded<F: Future>(work: F) -> (F::Output, Option<DateTime<Utc>>) {
    UNTIL
        .scope(Cell::new(None), async {
            let output = work.await;
            (output, UNTIL.with(Cell::get))
        })
        .await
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
        let (value, until) = bounded(async {
            valid_until(now + TimeDelta::seconds(90));
            valid_until(now + TimeDelta::seconds(30));
            valid_until(now + TimeDelta::seconds(60));
            7
        })
        .await;
        assert_eq!(value, 7);
        assert_eq!(until, Some(now + TimeDelta::seconds(30)));
        // Outside a scope: no effect, no panic.
        valid_until(now);
        let ((), nothing) = bounded(async {}).await;
        assert_eq!(nothing, None);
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
