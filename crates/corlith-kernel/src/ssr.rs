//! Server-side rendering of public pages (`ssr` settings).
//!
//! Routes declared with [`Routes::page`](crate::Routes::page) are posted to the render
//! service (the frontend's SSR bundle, `frontend/src/ssr.tsx`) on full visits; the admin is
//! never rendered on the server. Rendering is optional: whenever the service is down,
//! slow or answers something unexpected, the page is rendered in the browser instead (see
//! [`corlith_http::inertia::HttpSsrRenderer`]), and the health check reports the service
//! as unavailable without failing.

use std::sync::Arc;
use std::time::Duration;

use corlith_core::settings::SsrSettings;
use corlith_core::{Error, Result};
use corlith_http::inertia::{HttpSsrRenderer, SsrRenderer};

/// Longest wait for the render service's health endpoint.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// State of the render service, as the health check reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsrStatus {
    /// Server-side rendering is not configured.
    Disabled,
    /// The render service answers its health endpoint.
    Ok,
    /// The render service does not answer; pages render in the browser.
    Unavailable,
}

impl SsrStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Ok => "ok",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The configured render service: the renderer Inertia uses and a health probe.
#[derive(Clone)]
pub struct ServerRendering {
    renderer: Arc<HttpSsrRenderer>,
    client: reqwest::Client,
    health_url: String,
    timeout: Duration,
}

impl std::fmt::Debug for ServerRendering {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerRendering")
            .field("health_url", &self.health_url)
            .finish_non_exhaustive()
    }
}

impl ServerRendering {
    /// The render service the settings describe, or `None` when `ssr.enabled` is off.
    pub fn from_settings(settings: &SsrSettings) -> Result<Option<Self>> {
        let Some(renderer) = HttpSsrRenderer::from_settings(settings)? else {
            return Ok(None);
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| Error::internal(format!("cannot build HTTP client: {error}")))?;
        Ok(Some(Self {
            renderer: Arc::new(renderer),
            client,
            health_url: format!("{}/health", settings.url.trim().trim_end_matches('/')),
            timeout: Duration::from_millis(settings.timeout_ms).min(PROBE_TIMEOUT),
        }))
    }

    /// The renderer to hand to [`corlith_http::InertiaConfig::with_ssr`].
    pub fn renderer(&self) -> Arc<dyn SsrRenderer> {
        self.renderer.clone()
    }

    /// Ask the render service's health endpoint whether it is up.
    pub async fn status(&self) -> SsrStatus {
        let answer = self
            .client
            .get(&self.health_url)
            .timeout(self.timeout)
            .send()
            .await;
        match answer {
            Ok(response) if response.status().is_success() => SsrStatus::Ok,
            Ok(response) => {
                tracing::warn!(status = %response.status(), "health check: render service unhealthy");
                SsrStatus::Unavailable
            }
            Err(error) => {
                tracing::warn!(%error, "health check: render service unreachable");
                SsrStatus::Unavailable
            }
        }
    }
}

/// The status of `rendering`, [`SsrStatus::Disabled`] when there is none.
pub async fn status(rendering: Option<&ServerRendering>) -> SsrStatus {
    match rendering {
        Some(rendering) => rendering.status().await,
        None => SsrStatus::Disabled,
    }
}

/// A stand-in render service for end-to-end tests, speaking the real wire protocol
/// (`POST /render`, `GET /health`) on a loopback port.
#[cfg(feature = "testing")]
pub mod testing {
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use axum::Json;
    use axum::Router;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use serde_json::{Value, json};
    use tokio::task::JoinHandle;

    /// A running fake render service. It renders `<h1>{component}</h1><p>{url}</p>`, a
    /// `<title>` of `SSR {component}`, a description `<meta>` and a `<script>` head element
    /// (which the server must drop). Dropping it stops the service.
    #[derive(Debug)]
    pub struct FakeRenderService {
        address: SocketAddr,
        state: Arc<Counters>,
        task: Option<JoinHandle<()>>,
    }

    #[derive(Debug, Default)]
    struct Counters {
        renders: AtomicUsize,
        stopped: AtomicBool,
    }

    async fn health(State(state): State<Arc<Counters>>) -> Response {
        if state.stopped.load(Ordering::SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        Json(json!({ "status": "OK" })).into_response()
    }

    async fn render(State(state): State<Arc<Counters>>, Json(page): Json<Value>) -> Response {
        // Connections the server kept alive outlive the listener; they get an error too.
        if state.stopped.load(Ordering::SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        state.renders.fetch_add(1, Ordering::SeqCst);
        let component = page["component"].as_str().unwrap_or_default().to_owned();
        let url = page["url"].as_str().unwrap_or_default().to_owned();
        Json(json!({
            "head": [
                format!("<title data-inertia=\"\">SSR {component}</title>"),
                "<meta name=\"description\" content=\"rendered on the server\" data-inertia>",
                "<script>alert(1)</script>",
            ],
            "body": format!(
                "<script data-page=\"app\" type=\"application/json\">{page}</script>\
                 <div data-server-rendered=\"true\" id=\"app\"><h1>{component}</h1><p>{url}</p></div>"
            ),
        }))
        .into_response()
    }

    impl FakeRenderService {
        /// Start on a free loopback port.
        pub async fn start() -> std::io::Result<Self> {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let address = listener.local_addr()?;
            let state = Arc::new(Counters::default());
            let router = Router::new()
                .route("/render", post(render))
                .route("/health", get(health))
                .with_state(Arc::clone(&state));
            let task = tokio::spawn(async move {
                if let Err(error) = axum::serve(listener, router).await {
                    tracing::warn!(%error, "fake render service stopped");
                }
            });
            Ok(Self {
                address,
                state,
                task: Some(task),
            })
        }

        /// The origin to put in `ssr.url`.
        pub fn url(&self) -> String {
            format!("http://{}", self.address)
        }

        /// How many pages it has rendered.
        pub fn renders(&self) -> usize {
            self.state.renders.load(Ordering::SeqCst)
        }

        /// Stop answering: the port is closed and kept-alive connections get errors.
        pub async fn stop(&mut self) {
            self.state.stopped.store(true, Ordering::SeqCst);
            if let Some(task) = self.task.take() {
                task.abort();
                let _ = task.await;
            }
        }
    }

    impl Drop for FakeRenderService {
        fn drop(&mut self) {
            if let Some(task) = self.task.take() {
                task.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_unless_enabled_and_unreachable_is_reported() {
        let mut settings = SsrSettings::default();
        assert!(
            ServerRendering::from_settings(&settings)
                .expect("ok")
                .is_none()
        );
        assert_eq!(status(None).await, SsrStatus::Disabled);
        // A port nothing listens on: bind one, then free it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        settings.enabled = true;
        settings.url = format!("http://127.0.0.1:{port}/");
        let rendering = ServerRendering::from_settings(&settings)
            .expect("ok")
            .expect("enabled");
        assert_eq!(
            rendering.health_url,
            format!("http://127.0.0.1:{port}/health")
        );
        assert!(format!("{rendering:?}").contains("/health"));
        assert_eq!(status(Some(&rendering)).await, SsrStatus::Unavailable);
        let _renderer = rendering.renderer();
        assert_eq!(
            [SsrStatus::Disabled, SsrStatus::Ok, SsrStatus::Unavailable].map(SsrStatus::as_str),
            ["disabled", "ok", "unavailable"]
        );
    }
}
