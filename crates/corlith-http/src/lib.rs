//! HTTP plumbing on axum: the Inertia protocol (v3) adapter, Vite asset integration,
//! sessions, CSRF, flash messages, error rendering and security headers.
//!
//! Everything user-specific (who is signed in, what is shared with every page) is
//! injected by the kernel through [`inertia::SharedProps`] and the [`session`] helpers.
//!
//! Layer order, outermost first (what [`stack`] assembles):
//!
//! 1. [`security`]: request id, body limit, security headers, CSP nonce;
//! 2. [`access_log`]: one log line per request;
//! 3. the session layer ([`session::layer`]) and the cookies set with it
//!    ([`csrf::with_sessions`]);
//! 4. [`inertia::middleware`]: version check, redirects, `Vary`, error rendering;
//! 5. [`csrf::middleware`].

pub mod access_log;
pub mod cookie;
pub mod csrf;
pub mod error;
pub mod finish;
pub mod headers;
pub mod html;
pub mod inertia;
pub mod pace;
pub mod security;
pub mod session;
pub mod static_assets;
#[cfg(feature = "testing")]
pub mod testing;
pub mod url;
pub mod vite;

use std::sync::Arc;

use axum::Router;
use axum::middleware::from_fn_with_state;
use tower_sessions::{SessionManagerLayer, SessionStore};

pub use crate::error::HttpError;
pub use crate::inertia::{
    DocumentLanguage, Inertia, InertiaConfig, PageCatalogue, PageStyles, Props, SharedProps,
};
pub use crate::security::SecurityConfig;
pub use crate::session::{Flash, FlashLevel, Session};
pub use crate::url::BaseUrl;

/// Wrap `router` with every layer of this crate in the right order: security (outermost),
/// sessions, Inertia, CSRF (innermost). CSRF checks use `inertia.base_url`.
pub fn stack<S, Store>(
    router: Router<S>,
    inertia: Arc<InertiaConfig>,
    sessions: SessionManagerLayer<Store>,
    security: SecurityConfig,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Store: SessionStore + Clone,
{
    let csrf = Arc::new(csrf::CsrfConfig {
        base_url: inertia.base_url.clone(),
    });
    let router = router
        .layer(from_fn_with_state(Arc::clone(&csrf), csrf::middleware))
        .layer(from_fn_with_state(inertia, inertia::middleware));
    let router = csrf::with_sessions(router, sessions, csrf).layer(access_log::layer());
    security::apply(router, security)
}
