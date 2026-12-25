//! A change that was begun is carried out, whether or not the browser still waits for the answer.
//!
//! The server drops the handler of a request whose client went away, wherever it is: a page left
//! right after a button was pressed would cut a change off between two of its steps. So whatever
//! may change something runs on a task of its own ([`run_to_end`]), under the same limits as
//! before; only the answer is lost. Requests that read are still given up at once.
//!
//! A client that leaves gives its connection back while its request goes on, so how many go on
//! like that is bounded ([`MOST_LEFT`], [`MOST_LEFT_OF_ONE`]): one more is cut off as before. A server that stops waits
//! for them ([`Unfinished::finished`]).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use corlith_core::Error;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tracing::Instrument;

use crate::error::HttpError;

/// Requests that go on without their client at once, in one process.
pub const MOST_LEFT: usize = 256;
/// Of them those of one client address, so that nobody takes the places of all others.
pub const MOST_LEFT_OF_ONE: usize = 16;

/// Whose request it is, for [`MOST_LEFT_OF_ONE`]; all of `None` count as one.
type ClientOf = Arc<dyn Fn(&Request) -> Option<IpAddr> + Send + Sync>;

/// The changing requests of one server that have not ended.
#[derive(Clone)]
pub struct Unfinished(Arc<Inner>);

struct Inner {
    client_of: ClientOf,
    counts: Mutex<Counts>,
    ended: Notify,
}

#[derive(Debug, Default)]
struct Counts {
    running: usize,
    /// Those of them whose client went away.
    left: usize,
    /// And by client; none is kept at 0.
    left_by: HashMap<Option<IpAddr>, usize>,
}

impl Counts {
    fn has_room(&self, client: Option<IpAddr>) -> bool {
        let own = self.left_by.get(&client).copied().unwrap_or_default();
        self.left < MOST_LEFT && own < MOST_LEFT_OF_ONE
    }

    fn leave(&mut self, client: Option<IpAddr>) {
        self.left += 1;
        *self.left_by.entry(client).or_default() += 1;
    }

    fn end(&mut self, client: Option<IpAddr>) {
        self.left = self.left.saturating_sub(1);
        if let Some(own) = self.left_by.get_mut(&client) {
            *own = own.saturating_sub(1);
            if *own == 0 {
                self.left_by.remove(&client);
            }
        }
    }
}

impl std::fmt::Debug for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Unfinished").field(&*self.counts()).finish()
    }
}

impl Unfinished {
    /// `client_of`: the address a request comes from, as the server judges it.
    pub fn new(client_of: impl Fn(&Request) -> Option<IpAddr> + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner {
            client_of: Arc::new(client_of),
            counts: Mutex::default(),
            ended: Notify::new(),
        }))
    }

    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.0.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(&self, request: &Request) -> Running {
        let client = (self.0.client_of)(request);
        self.counts().running += 1;
        Running {
            all: self.clone(),
            client,
            stage: Arc::default(),
        }
    }

    /// Wait until none is running.
    pub async fn finished(&self) {
        loop {
            let ended = self.0.ended.notified();
            tokio::pin!(ended);
            // Heard from now on, so an end between the look and the wait is not missed.
            ended.as_mut().enable();
            if self.counts().running == 0 {
                return;
            }
            ended.await;
        }
    }
}

/// Where a request stands; read and written under the lock of the counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Awaited,
    /// Its client went away.
    Left,
    Ended,
}

/// One running request, until dropped.
struct Running {
    all: Unfinished,
    client: Option<IpAddr>,
    stage: Arc<Mutex<Stage>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut counts = self.all.counts();
        counts.running = counts.running.saturating_sub(1);
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::replace(&mut *stage, Stage::Ended) == Stage::Left {
            counts.end(self.client);
        }
        drop(stage);
        drop(counts);
        self.all.0.ended.notify_waiters();
    }
}

/// The client's side of a request: dropped before the answer when the client went away.
struct Awaited {
    all: Unfinished,
    client: Option<IpAddr>,
    stage: Arc<Mutex<Stage>>,
    task: JoinHandle<Response>,
}

impl Drop for Awaited {
    fn drop(&mut self) {
        let mut counts = self.all.counts();
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        if *stage == Stage::Ended {
            return;
        }
        if !counts.has_room(self.client) {
            tracing::warn!("too many requests go on without their client; one is cut off");
            self.task.abort();
            return;
        }
        counts.leave(self.client);
        *stage = Stage::Left;
    }
}

/// The outermost middleware of a server: see the module.
pub async fn run_to_end(State(all): State<Unfinished>, request: Request, next: Next) -> Response {
    if crate::csrf::is_safe(request.method()) {
        return next.run(request).await;
    }
    let running = all.begin(&request);
    let client = running.client;
    let stage = Arc::clone(&running.stage);
    let work = async move {
        let _running = running;
        next.run(request).await
    };
    let mut awaited = Awaited {
        task: tokio::spawn(work.in_current_span()),
        all,
        client,
        stage,
    };
    match (&mut awaited.task).await {
        Ok(response) => response,
        // As if it had run here.
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => HttpError::from(Error::internal(error)).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use axum::Router;
    use axum::body::Body;
    use axum::routing::any;
    use tower::ServiceExt;

    use super::*;

    const STEP: Duration = Duration::from_millis(50);

    fn server(steps: &Arc<AtomicUsize>, all: &Unfinished) -> Router {
        let steps = Arc::clone(steps);
        let handler = move || async move {
            steps.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(STEP).await;
            steps.fetch_add(1, Ordering::SeqCst);
        };
        Router::new()
            .route("/", any(handler))
            .layer(axum::middleware::from_fn_with_state(
                all.clone(),
                run_to_end,
            ))
    }

    /// Whose it is says a header.
    fn unfinished() -> Unfinished {
        Unfinished::new(|request| request.headers().get("from")?.to_str().ok()?.parse().ok())
    }

    fn open(all: &Unfinished) -> (usize, usize) {
        let counts = all.counts();
        (counts.left, counts.running)
    }

    /// Ask, and leave before the answer.
    async fn leave(router: &Router, method: &str) {
        leave_as(router, method, "192.0.2.1").await;
    }

    async fn leave_as(router: &Router, method: &str, from: &str) {
        let request = Request::builder()
            .method(method)
            .header("from", from)
            .body(Body::empty());
        let asked = router.clone().oneshot(request.expect("a request"));
        let left = tokio::time::timeout(STEP / 10, asked).await;
        assert!(left.is_err(), "answered before the client left");
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_is_carried_out_without_its_client_and_a_read_is_not() {
        let (steps, all) = (Arc::default(), unfinished());
        let router = server(&steps, &all);
        leave(&router, "GET").await;
        tokio::time::sleep(STEP * 2).await;
        assert_eq!(steps.swap(0, Ordering::SeqCst), 1);
        leave(&router, "POST").await;
        assert_eq!(all.counts().left, 1);
        all.finished().await;
        assert_eq!(steps.swap(0, Ordering::SeqCst), 2);
        assert_eq!(open(&all), (0, 0));
        let request = Request::builder().method("POST").body(Body::empty());
        let answer = router.oneshot(request.expect("a request")).await;
        assert!(answer.expect("answers").status().is_success());
        all.finished().await;
        assert_eq!(open(&all), (0, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn how_many_go_on_without_a_client_is_bounded() {
        let (steps, all) = (Arc::default(), unfinished());
        let router = server(&steps, &all);
        all.counts().left = MOST_LEFT;
        leave(&router, "POST").await;
        all.finished().await;
        assert_eq!(steps.load(Ordering::SeqCst), 1, "cut off as before");
        assert_eq!(all.counts().left, MOST_LEFT);
    }

    #[tokio::test(start_paused = true)]
    async fn one_client_does_not_take_the_places_of_the_others() {
        let (steps, all) = (Arc::default(), unfinished());
        let router = server(&steps, &all);
        let asked = (0..=MOST_LEFT_OF_ONE).map(|_| leave(&router, "POST"));
        futures::future::join_all(asked).await;
        assert_eq!(all.counts().left, MOST_LEFT_OF_ONE);
        leave_as(&router, "POST", "192.0.2.2").await;
        assert_eq!(all.counts().left, MOST_LEFT_OF_ONE + 1);
        all.finished().await;
        assert_eq!(steps.load(Ordering::SeqCst), 2 * (MOST_LEFT_OF_ONE + 1) + 1);
        assert_eq!(open(&all), (0, 0));
        assert!(all.counts().left_by.is_empty());
    }
}
