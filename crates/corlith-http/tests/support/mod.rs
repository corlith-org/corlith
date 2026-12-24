//! A small application assembled from this crate's pieces, used by the integration tests.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use axum::Router;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use corlith_core::settings::AssetSettings;
use corlith_core::{Error, ValidationErrors};
use corlith_http::inertia::{Merge, RootTemplate, ScrollMeta, SsrRenderer, enable_ssr};
use corlith_http::session::{self, SessionConfig};
use corlith_http::vite::Vite;
use corlith_http::{
    BaseUrl, Flash, HttpError, Inertia, InertiaConfig, Props, SecurityConfig, Session, SharedProps,
    static_assets,
};
use serde_json::{Map, Value, json};
use tower_sessions::{SessionManagerLayer, SessionStore};

pub const BASE: &str = "http://app.test";
pub const XSS: &str = "</script><script>alert(1)</script><!-- \u{2028}\u{2029} & \"'";

pub fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Shares `site` and `auth.user` (read from the session), counting invocations.
pub struct TestShared {
    pub calls: Arc<AtomicUsize>,
}

#[async_trait]
impl SharedProps for TestShared {
    async fn shared(&self, parts: &Parts) -> corlith_core::Result<Map<String, Value>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let user = match parts.extensions.get::<Session>() {
            Some(session) => session::current_user_id(session).await?,
            None => None,
        };
        let Value::Object(map) =
            json!({ "site": { "name": "Test Site" }, "auth": { "user": user } })
        else {
            unreachable!("literal object")
        };
        Ok(map)
    }
}

/// Counters observable from tests.
#[derive(Debug, Clone, Default)]
pub struct Probes {
    pub lazy_calls: Arc<AtomicUsize>,
    pub shared_calls: Arc<AtomicUsize>,
    /// Evaluations of the once prop on `/feed`.
    pub once_calls: Arc<AtomicUsize>,
}

impl Probes {
    pub fn lazy(&self) -> usize {
        self.lazy_calls.load(Ordering::SeqCst)
    }
}

/// Options for building the app.
#[derive(Clone)]
pub struct Options {
    pub base: &'static str,
    pub dev_server: Option<&'static str>,
    pub body_limit: Option<usize>,
    pub entry: &'static str,
    pub ssr: Option<Arc<dyn SsrRenderer>>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("base", &self.base)
            .field("ssr", &self.ssr.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            base: BASE,
            dev_server: None,
            body_limit: None,
            entry: "src/main.tsx",
            ssr: None,
        }
    }
}

pub fn app() -> (Router, Probes) {
    app_with(Options::default())
}

pub fn app_with(options: Options) -> (Router, Probes) {
    app_with_store(options, session::MemoryStore::default())
}

fn validate_item(input: &Value) -> Result<(), Error> {
    let mut errors = ValidationErrors::new();
    if input["title"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        errors.add("title", "is required");
        errors.add("title", "second message is not sent");
    }
    errors.into_result()
}

pub fn app_with_store<Store: SessionStore + Clone>(
    options: Options,
    store: Store,
) -> (Router, Probes) {
    let probes = Probes::default();
    let base = BaseUrl::parse(options.base).expect("base URL");
    let vite = Vite::from_settings(
        &AssetSettings {
            build_dir: fixtures().join("build"),
            dev_server_url: options.dev_server.map(str::to_owned),
        },
        "/build",
    )
    .expect("vite");
    let mut config = InertiaConfig::new(base.clone(), Arc::new(vite), options.entry);
    if let Some(renderer) = options.ssr.clone() {
        config = config.with_ssr(renderer);
    }
    let inertia = Arc::new(
        config
            .with_template(RootTemplate {
                title: "Test <Site>".into(),
                ..RootTemplate::default()
            })
            .with_shared(Arc::new(TestShared {
                calls: Arc::clone(&probes.shared_calls),
            })),
    );
    let mut security = SecurityConfig::new(base.clone(), options.dev_server);
    if let Some(limit) = options.body_limit {
        security.body_limit = limit;
    }
    let sessions: SessionManagerLayer<Store> = session::layer(store, &SessionConfig::new(base));

    let lazy_calls = Arc::clone(&probes.lazy_calls);
    let home = move |inertia: Inertia| {
        let lazy_calls = Arc::clone(&lazy_calls);
        async move {
            let props = Props::new()
                .value("title", "Home")
                .lazy("expensive", move || async move {
                    lazy_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(json!([1, 2, 3]))
                })
                .optional("extra", || async { Ok("extra!") })
                .deferred("stats", "sidebar", || async { Ok(json!({ "views": 7 })) });
            inertia.render("Home", props).await
        }
    };

    let router = Router::new()
        .route("/", get(home))
        // A public page that says it holds no form.
        .route(
            "/plain",
            get(|inertia: Inertia| async move {
                inertia.without_forms().render("Plain", json!({})).await
            }),
        )
        .route(
            "/xss",
            get(|inertia: Inertia| async move {
                inertia.render("Xss", json!({ "payload": XSS })).await
            }),
        )
        .route(
            "/items/new",
            get(|inertia: Inertia| async move { inertia.render("Items/Create", json!({})).await }),
        )
        .route("/items", post(create_item))
        .route(
            "/items/{id}",
            axum::routing::put(|inertia: Inertia| async move { inertia.redirect("/") })
                .patch(|inertia: Inertia| async move { inertia.redirect("/") })
                .delete(|inertia: Inertia| async move { inertia.redirect("/") })
                .post(|inertia: Inertia| async move { inertia.redirect("/") }),
        )
        .route(
            "/external",
            post(
                |inertia: Inertia| async move { inertia.location("https://pay.example/checkout") },
            ),
        )
        .route(
            "/external-redirect",
            get(|| async { Redirect::to("https://pay.example/") }),
        )
        .route(
            "/fragment",
            get(|inertia: Inertia| async move { inertia.redirect("/items/new#details") }),
        )
        .route(
            "/back",
            post(|inertia: Inertia| async move { inertia.back() }),
        )
        .route("/login", get(login_page).post(login))
        // The first step of a sign-in that has a second one: nobody is signed in meanwhile.
        .route(
            "/login/first-step",
            post(|inertia: Inertia, session: Session| async move {
                session::start_over(&session).await?;
                let kept = session.insert("pending", true).await;
                kept.map_err(Error::internal)?;
                Ok::<_, HttpError>(inertia.redirect("/login"))
            }),
        )
        .route("/logout", post(logout))
        .route("/sign-out", post(sign_out))
        // A page that finds its session's sign-in ended, and itself stores nothing.
        .route(
            "/ended",
            get(|inertia: Inertia, session: Session| async move {
                session::logout(&session).await?;
                inertia.without_forms().render("Plain", json!({})).await
            }),
        )
        .route("/dashboard", get(dashboard))
        .route("/me", get(me))
        .route(
            "/missing",
            get(|| async { Err::<Response, _>(HttpError::from(Error::not_found("page"))) }),
        )
        .route(
            "/boom",
            get(|| async { Err::<Response, _>(HttpError::from(Error::storage("secret detail"))) }),
        )
        .route(
            "/history",
            get(|inertia: Inertia| async move {
                inertia
                    .clear_history()
                    .encrypt_history(true)
                    .render("History", json!({}))
                    .await
            }),
        )
        .route(
            "/override",
            get(|inertia: Inertia| async move {
                inertia
                    .render(
                        "Override",
                        json!({ "site": "page wins", "errors": { "custom": "kept" } }),
                    )
                    .await
            }),
        )
        .route("/echo", post(|body: String| async move { body }))
        // A handler that marks a response shared-cacheable while the session layer may add a
        // cookie to it (seventh review X9 remainder).
        .route(
            "/careless",
            get(|session: Session| async move {
                let _ = session.insert("visited", true).await;
                (
                    [(axum::http::header::CACHE_CONTROL, "public, max-age=600")],
                    "careless",
                )
            }),
        )
        // Writes to the session, then fails.
        .route(
            "/careless-boom",
            get(|session: Session| async move {
                let _ = session.insert("visited", true).await;
                Err::<Response, _>(HttpError::from(Error::storage("secret detail")))
            }),
        )
        .route("/feed", {
            let once_calls = Arc::clone(&probes.once_calls);
            get(move |inertia: Inertia| feed(inertia, once_calls))
        })
        .route(
            "/public",
            get(|inertia: Inertia| async move {
                inertia
                    .server_rendered()
                    .render("Public", json!({ "title": "Public" }))
                    .await
            }),
        )
        .route(
            "/section",
            get(|inertia: Inertia| async move {
                inertia
                    .preserve_fragment()
                    .render("Section", json!({}))
                    .await
            }),
        )
        .nest(
            "/site",
            Router::new()
                .route(
                    "/about",
                    get(|inertia: Inertia| async move {
                        inertia.render("About", json!({ "title": "About" })).await
                    }),
                )
                .route(
                    "/boom",
                    get(|| async { Err::<Response, _>(HttpError::from(Error::not_found("page"))) }),
                )
                .layer(axum::middleware::from_fn(enable_ssr)),
        )
        .fallback(|| async { HttpError::from(Error::Unauthenticated) })
        .nest_service("/build", static_assets::service(fixtures().join("build")));

    (
        corlith_http::stack(router, inertia, sessions, security),
        probes,
    )
}

async fn create_item(
    inertia: Inertia,
    session: Session,
    form: axum::body::Bytes,
) -> Result<Response, HttpError> {
    // Accept either JSON (Inertia client) or a urlencoded form.
    let input: Value = serde_json::from_slice(&form).unwrap_or_else(|_| {
        let text = String::from_utf8_lossy(&form);
        let mut map = Map::new();
        for pair in text.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            map.insert(key.to_owned(), Value::String(value.replace('+', " ")));
        }
        Value::Object(map)
    });
    validate_item(&input)?;
    session::flash(&session, Flash::success("Item created")).await?;
    Ok(inertia.redirect("/"))
}

async fn feed(inertia: Inertia, once_calls: Arc<AtomicUsize>) -> Result<Response, HttpError> {
    let page: u64 = inertia
        .parts()
        .uri
        .query()
        .and_then(|query| query.strip_prefix("page="))
        .and_then(|page| page.parse().ok())
        .unwrap_or(1);
    let props = Props::new()
        .merge("posts", json!([{ "id": page * 10 }]))
        .match_on("posts", "id")
        .prepend("messages", json!(["new"]))
        .deep_merge("stats", json!({ "views": { "today": page } }))
        .value(
            "user",
            json!({ "name": "Ada", "permissions": { "edit": true, "delete": false }, "teams": ["a"] }),
        )
        .once("plans", move || async move {
            once_calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!(["basic", "pro"]))
        })
        .once_until(
            "rates",
            std::time::UNIX_EPOCH + std::time::Duration::from_millis(4_102_444_800_000),
            || async { Ok(1.5) },
        )
        .scroll(
            "items",
            ScrollMeta::new(page, page.checked_sub(1).filter(|p| *p > 0), Some(page + 1)),
            move || async move { Ok(json!({ "data": [page] })) },
        )
        .lazy("comments", || async { Ok(json!([1])) })
        .merged("comments", Merge::Append);
    inertia.render("Feed", props).await
}

async fn login_page(inertia: Inertia) -> Result<Response, HttpError> {
    inertia.render("Auth/Login", json!({})).await
}

async fn login(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    session::login(&session, uuid::Uuid::now_v7()).await?;
    inertia.redirect_intended("/home").await
}

async fn logout(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    session::logout(&session).await?;
    Ok(inertia.redirect("/"))
}

async fn sign_out(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    session::sign_out(&session).await?;
    Ok(inertia.redirect("/"))
}

async fn dashboard(inertia: Inertia, session: Session) -> Result<Response, HttpError> {
    if session::current_user_id(&session).await?.is_none() {
        return Err(Error::Unauthenticated.into());
    }
    inertia.render("Dashboard", json!({})).await
}

async fn me(session: Session) -> Result<Response, HttpError> {
    let user = session::current_user_id(&session).await?;
    Ok(axum::Json(json!({ "user": user })).into_response())
}
