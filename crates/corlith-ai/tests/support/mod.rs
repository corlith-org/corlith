//! A scripted local HTTP server standing in for a model API. No real API is called.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use corlith_ai::RetryPolicy;
use serde_json::Value;

/// One scripted reply.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
    pub delay: Duration,
    /// When set, the body is sent as these chunks, and the connection is cut after them
    /// when `abort` is set.
    pub chunks: Option<Vec<String>>,
    pub abort: bool,
    /// When set, the body is `prefix`, then `chunk` repeated `count` times (`usize::MAX`:
    /// for ever), each after `pace`. For hostile-server tests.
    pub generated: Option<Generated>,
}

/// A generated (possibly endless) body; see [`generated`].
#[derive(Clone)]
pub struct Generated {
    pub prefix: String,
    pub chunk: String,
    pub count: usize,
    pub pace: Duration,
}

pub fn reply(status: u16, body: impl Into<String>) -> Reply {
    Reply {
        status,
        headers: Vec::new(),
        body: body.into(),
        delay: Duration::ZERO,
        chunks: None,
        abort: false,
        generated: None,
    }
}

/// A `text/event-stream` reply sending `prefix` and then `chunk` `count` times, `pace` apart.
pub fn generated(
    prefix: impl Into<String>,
    chunk: impl Into<String>,
    count: usize,
    pace: Duration,
) -> Reply {
    Reply {
        generated: Some(Generated {
            prefix: prefix.into(),
            chunk: chunk.into(),
            count,
            pace,
        }),
        ..reply(200, "")
    }
    .header("content-type", "text/event-stream")
}

impl Reply {
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub fn delayed(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// A `text/event-stream` reply carrying `events` (`(event name, data)`; empty name for
/// data-only events), sent one event per chunk.
pub fn sse(events: &[(&str, String)]) -> Reply {
    let chunks: Vec<String> = events
        .iter()
        .map(|(name, data)| {
            if name.is_empty() {
                format!("data: {data}\n\n")
            } else {
                format!("event: {name}\ndata: {data}\n\n")
            }
        })
        .collect();
    Reply {
        chunks: Some(chunks),
        ..reply(200, "")
    }
    .header("content-type", "text/event-stream")
}

pub struct Seen {
    pub path: String,
    pub headers: HeaderMap,
    pub body: Value,
}

#[derive(Default)]
struct Shared {
    replies: Mutex<VecDeque<Reply>>,
    seen: Mutex<Vec<Seen>>,
}

pub struct MockApi {
    pub base_url: String,
    shared: Arc<Shared>,
}

impl MockApi {
    pub async fn start(replies: Vec<Reply>) -> Self {
        let shared = Arc::new(Shared {
            replies: Mutex::new(replies.into()),
            seen: Mutex::default(),
        });
        let app = Router::new().fallback(handle).with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        Self {
            base_url: format!("http://{addr}"),
            shared,
        }
    }

    pub fn requests(&self) -> usize {
        self.shared.seen.lock().expect("lock").len()
    }

    pub fn nth<T>(&self, index: usize, read: impl FnOnce(&Seen) -> T) -> T {
        read(&self.shared.seen.lock().expect("lock")[index])
    }

    pub fn first<T>(&self, read: impl FnOnce(&Seen) -> T) -> T {
        self.nth(0, read)
    }
}

pub fn fast_retries(max_retries: u32) -> RetryPolicy {
    RetryPolicy {
        max_retries,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_secs(5),
    }
}

async fn handle(
    State(shared): State<Arc<Shared>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    shared.seen.lock().expect("lock").push(Seen {
        path: uri.path().to_owned(),
        headers,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    });
    let next = shared.replies.lock().expect("lock").pop_front();
    let Some(reply) = next else {
        return (StatusCode::IM_A_TEAPOT, "no reply scripted").into_response();
    };
    tokio::time::sleep(reply.delay).await;
    let status = StatusCode::from_u16(reply.status).expect("status");
    let mut response = match (reply.generated, reply.chunks) {
        (
            Some(Generated {
                prefix,
                chunk,
                count,
                pace,
            }),
            _,
        ) => {
            let first =
                futures::stream::once(async move { Ok::<_, std::io::Error>(Bytes::from(prefix)) });
            let chunk = Bytes::from(chunk);
            let rest = futures::stream::unfold(0usize, move |sent| {
                let chunk = chunk.clone();
                async move {
                    if sent >= count {
                        return None;
                    }
                    if !pace.is_zero() {
                        tokio::time::sleep(pace).await;
                    }
                    Some((Ok::<_, std::io::Error>(chunk), sent + 1))
                }
            });
            (
                status,
                Body::from_stream(futures::StreamExt::chain(first, rest)),
            )
                .into_response()
        }
        (None, chunks) => match chunks {
            Some(chunks) => {
                let mut items: Vec<Result<Bytes, std::io::Error>> = chunks
                    .into_iter()
                    .map(|chunk| Ok(Bytes::from(chunk)))
                    .collect();
                if reply.abort {
                    items.push(Err(std::io::Error::other("connection cut")));
                }
                // Pace the chunks so each is flushed before the next (and before a cut).
                let paced = futures::StreamExt::then(futures::stream::iter(items), |item| async {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                    item
                });
                (status, Body::from_stream(paced)).into_response()
            }
            None => (status, reply.body).into_response(),
        },
    };
    for (name, value) in reply.headers {
        response
            .headers_mut()
            .insert(name, value.parse().expect("header value"));
    }
    response
}
