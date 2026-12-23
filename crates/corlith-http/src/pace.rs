//! A body has to keep arriving. Whoever opens a request and then sends nothing, or a byte now and
//! then, would hold what the server keeps for it for as long as they like, before anybody asked
//! whether the request may be made at all.
//!
//! Of somebody the site knows, or who fills in a form it drew, more patience is due: a telephone
//! in a tunnel is silent for a while and goes on ([`Pace::be_patient`]).
//!
//! Only time spent waiting for the client counts, never the server's own work between two parts.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use tokio::time::{Instant, Sleep};

/// Over so much waiting it is judged.
const WINDOW: Duration = Duration::from_secs(5);
/// What has to arrive in it, of a body that is as small as an ordinary form's so far.
const LEAST: usize = 1024;
/// And of a larger one: 8 KiB a second.
const LEAST_OF_LARGE: usize = 40 * 1024;
const LARGE: usize = 64 * 1024;

/// With patience: over so much waiting, 4 KiB a second, half of a line of 64 kbit/s.
const PATIENT_WINDOW: Duration = Duration::from_secs(30);
const PATIENT_LEAST_OF_LARGE: usize = 120 * 1024;

/// How the body of a request is judged; among the request's extensions ([`keep_pace`]).
#[derive(Debug, Clone, Default)]
pub struct Pace(Arc<AtomicBool>);

impl Pace {
    /// Judge it by its average over half a minute from now on, no longer by every five seconds.
    pub fn be_patient(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn is_patient(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Over what, and what has to arrive in it of a body of which `total` did.
    fn bounds(&self, total: usize) -> (Duration, usize) {
        match (self.is_patient(), total > LARGE) {
            (false, false) => (WINDOW, LEAST),
            (false, true) => (WINDOW, LEAST_OF_LARGE),
            (true, false) => (PATIENT_WINDOW, LEAST),
            (true, true) => (PATIENT_WINDOW, PATIENT_LEAST_OF_LARGE),
        }
    }
}

/// The error of a body that arrived too slowly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooSlow;

impl fmt::Display for TooSlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the request arrived too slowly")
    }
}

impl std::error::Error for TooSlow {}

/// Whether `error`, of reading a body, is [`TooSlow`].
pub fn is_too_slow(error: &axum::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if current.is::<TooSlow>() {
            return true;
        }
        source = current.source();
    }
    false
}

struct Paced {
    body: Body,
    pace: Pace,
    /// All that arrived, and what did since it was last judged.
    total: usize,
    lately: usize,
    waited: Duration,
    /// Since when it waits, if it does.
    since: Option<Instant>,
    alarm: Pin<Box<Sleep>>,
}

impl HttpBody for Paced {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        if let Poll::Ready(frame) = Pin::new(&mut this.body).poll_frame(context) {
            if let Some(since) = this.since.take() {
                this.waited += since.elapsed();
            }
            if let Some(Ok(frame)) = &frame {
                let size = frame.data_ref().map_or(0, Bytes::len);
                this.total += size;
                this.lately += size;
            }
            return Poll::Ready(frame);
        }
        loop {
            let since = *this.since.get_or_insert_with(Instant::now);
            let (window, least) = this.pace.bounds(this.total);
            let left = window.saturating_sub(this.waited + since.elapsed());
            if left.is_zero() {
                if this.lately < least {
                    return Poll::Ready(Some(Err(axum::Error::new(TooSlow))));
                }
                (this.lately, this.waited) = (0, Duration::ZERO);
                this.since = None;
                continue;
            }
            this.alarm.as_mut().reset(Instant::now() + left);
            if this.alarm.as_mut().poll(context).is_pending() {
                return Poll::Pending;
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

/// `body`, ending with [`TooSlow`] once it stops arriving.
pub fn paced(body: Body, pace: Pace) -> Body {
    if body.is_end_stream() {
        return body;
    }
    Body::new(Paced {
        body,
        pace,
        total: 0,
        lately: 0,
        waited: Duration::ZERO,
        since: None,
        alarm: Box::pin(tokio::time::sleep(WINDOW)),
    })
}

/// Middleware: every request's body has to keep arriving, whoever reads it. Outside every layer
/// that reads one.
pub async fn keep_pace(mut request: Request, next: Next) -> Response {
    let pace = Pace::default();
    request.extensions_mut().insert(pace.clone());
    next.run(request.map(|body| paced(body, pace))).await
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn all(body: Body) -> Result<Bytes, axum::Error> {
        body.collect().await.map(|all| all.to_bytes())
    }

    /// `parts` of so many bytes, each after so long.
    fn arriving(parts: Vec<(u64, usize)>) -> Body {
        let next = |mut parts: std::vec::IntoIter<(u64, usize)>| async move {
            let (seconds, size) = parts.next()?;
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            Some((
                Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; size])),
                parts,
            ))
        };
        Body::from_stream(futures::stream::unfold(parts.into_iter(), next))
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_that_stops_arriving_ends() {
        for parts in [
            vec![(3_600, 1)],
            vec![(0, 60_000), (3_600, 1)],
            // A byte a second, and a large one that trickles.
            vec![(1, 1); 100],
            [vec![(0, 200_000)], vec![(1, 4_000); 100]].concat(),
        ] {
            let began = Instant::now();
            let ended = all(paced(arriving(parts), Pace::default()))
                .await
                .expect_err("too slow");
            assert!(is_too_slow(&ended), "{ended}");
            assert!(began.elapsed() <= 2 * WINDOW, "{:?}", began.elapsed());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_line_is_enough() {
        for (parts, size) in [
            (vec![(4, 100), (0, 0)], 100),
            // A telephone far from everything: 2 KiB a second, and a photograph at 10.
            (vec![(1, 2_048); 20], 40_960),
            (vec![(1, 10_240); 100], 1_024_000),
        ] {
            let arrived = all(paced(arriving(parts), Pace::default()))
                .await
                .expect("arrives");
            assert_eq!(arrived.len(), size);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn somebody_known_may_pause() {
        let patient = |parts| {
            let pace = Pace::default();
            pace.be_patient();
            all(paced(arriving(parts), pace))
        };
        // 3 MB at 40 KiB a second with tunnels of 12 seconds, and 8 MiB at 64 kbit/s.
        let mut train = vec![(1, 40 * 1024); 75];
        for at in [70, 45, 20] {
            train.insert(at, (12, 1));
        }
        for parts in [train, vec![(1, 8 * 1000); 1_049]] {
            patient(parts).await.expect("arrives");
        }
        // Not for ever.
        for parts in [vec![(0, 200_000), (3_600, 1)], vec![(1, 1_000); 3_600]] {
            let began = Instant::now();
            let ended = patient(parts).await.expect_err("too slow");
            assert!(is_too_slow(&ended));
            assert!(
                began.elapsed() <= 4 * PATIENT_WINDOW,
                "{:?}",
                began.elapsed()
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_servers_own_work_does_not_count() {
        let mut body = paced(arriving(vec![(1, 10), (1, 10), (1, 10)]), Pace::default());
        for _ in 0..3 {
            body.frame().await.expect("a part").expect("in time");
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        assert!(body.frame().await.is_none());
    }
}
