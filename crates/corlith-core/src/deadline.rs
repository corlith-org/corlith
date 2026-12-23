//! How long the work of the current task may take. Whoever starts work that must not outlive it says
//! so ([`within`]); whoever asks another server to do something hands the time on ([`time_left`]):
//! dropping a future ends nothing on a database server.

use std::cell::Cell;
use std::future::Future;
use std::pin::pin;
use std::time::{Duration, Instant};

thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Sets the deadline of the thread for one poll, and what it was before back.
struct Restore(Option<Instant>);

impl Drop for Restore {
    fn drop(&mut self) {
        DEADLINE.set(self.0);
    }
}

/// `work`, for which [`time_left`] answers until `deadline`; the earlier one where it is within
/// another. The work is not stopped by this.
pub async fn within<T>(deadline: Instant, work: impl Future<Output = T>) -> T {
    let earlier = |outer: Option<Instant>| outer.map_or(deadline, |outer| outer.min(deadline));
    told(|outer| Some(earlier(outer)), work).await
}

/// `work` that has a time of its own, or none: what it is within does not count for it. For what
/// answers for itself if it takes too long, and must not for its caller's having no time left.
pub async fn apart<T>(work: impl Future<Output = T>) -> T {
    told(|_| None, work).await
}

async fn told<T>(
    deadline: impl Fn(Option<Instant>) -> Option<Instant>,
    work: impl Future<Output = T>,
) -> T {
    let mut work = pin!(work);
    std::future::poll_fn(|cx| {
        let outer = DEADLINE.get();
        let _restore = Restore(outer);
        DEADLINE.set(deadline(outer));
        work.as_mut().poll(cx)
    })
    .await
}

/// How long the current work may still take; zero when its time is over. `None`: nobody said.
pub fn time_left() -> Option<Duration> {
    let deadline = DEADLINE.get()?;
    Some(deadline.saturating_duration_since(Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    #[test]
    fn it_holds_for_the_work_alone_and_the_earlier_one_wins() {
        let (soon, late) = (Duration::from_secs(10), Duration::from_secs(1000));
        let start = Instant::now();
        let left = || async { time_left().expect("said") };
        let work = within(start + soon, async {
            // Between two polls the thread does something else.
            let mut polled = false;
            std::future::poll_fn(|_| {
                if std::mem::replace(&mut polled, true) {
                    return Poll::Ready(());
                }
                Poll::Pending
            })
            .await;
            (left().await, within(start + late, left()).await)
        });
        let mut work = pin!(work);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(work.as_mut().poll(&mut cx).is_pending());
        assert_eq!(time_left(), None, "not the rest of the thread's");
        let Poll::Ready((own, inner)) = work.as_mut().poll(&mut cx) else {
            panic!("ready");
        };
        assert!(own <= soon && inner <= soon, "{own:?} {inner:?}");
        assert_eq!(time_left(), None);
        let own = within(start + soon, apart(async { time_left() }));
        assert_eq!(pin!(own).as_mut().poll(&mut cx), Poll::Ready(None));
        let mut over = pin!(within(start, left()));
        assert_eq!(over.as_mut().poll(&mut cx), Poll::Ready(Duration::ZERO));
    }
}
