//! Header and cookie names used by this crate, defined once.

use axum::http::{HeaderMap, HeaderName, Method};

/// Marks an Inertia request and an Inertia JSON response.
pub const X_INERTIA: HeaderName = HeaderName::from_static("x-inertia");
/// Asset version the client last saw (request) / the server's version on a 409 (response).
pub const X_INERTIA_VERSION: HeaderName = HeaderName::from_static("x-inertia-version");
/// Full URL for a `window.location` visit on a 409.
pub const X_INERTIA_LOCATION: HeaderName = HeaderName::from_static("x-inertia-location");
/// Full URL (with fragment) for an Inertia GET visit on a 409.
pub const X_INERTIA_REDIRECT: HeaderName = HeaderName::from_static("x-inertia-redirect");
/// Component name of a partial reload.
pub const X_INERTIA_PARTIAL_COMPONENT: HeaderName =
    HeaderName::from_static("x-inertia-partial-component");
/// Comma-separated prop keys to include in a partial reload.
pub const X_INERTIA_PARTIAL_DATA: HeaderName = HeaderName::from_static("x-inertia-partial-data");
/// Comma-separated prop keys to exclude from a partial reload.
pub const X_INERTIA_PARTIAL_EXCEPT: HeaderName =
    HeaderName::from_static("x-inertia-partial-except");
/// Comma-separated props to send without merge instructions (the client resets them).
pub const X_INERTIA_RESET: HeaderName = HeaderName::from_static("x-inertia-reset");
/// Comma-separated once-props the client already holds (skipped on non-partial visits).
pub const X_INERTIA_EXCEPT_ONCE_PROPS: HeaderName =
    HeaderName::from_static("x-inertia-except-once-props");
/// `prepend` when an infinite-scroll request loads earlier items, else `append`.
pub const X_INERTIA_INFINITE_SCROLL_MERGE_INTENT: HeaderName =
    HeaderName::from_static("x-inertia-infinite-scroll-merge-intent");
/// Name of the error bag validation errors are nested under.
pub const X_INERTIA_ERROR_BAG: HeaderName = HeaderName::from_static("x-inertia-error-bag");
/// The site's own frontend asks for part of a page that is open (a region of a plugin's
/// document), not for a page: `refresh` when the region does so by itself, `answer` when somebody
/// used a form or button. Anyone can send it, so it may only ever take something away from a
/// request.
pub const X_CORLITH_REGION: HeaderName = HeaderName::from_static("x-corlith-region");
/// The path and query of the page a form of the site is sent from, as the site's own frontend says
/// it: a page whose policy is to send no `Referer` still gets its visitor back
/// ([`local_path`](crate::url::local_path) alone is believed).
pub const X_CORLITH_FROM: HeaderName = HeaderName::from_static("x-corlith-from");
/// The CSRF token echoed by the client on unsafe requests.
pub const X_XSRF_TOKEN: HeaderName = HeaderName::from_static("x-xsrf-token");
/// Where a request comes from, as the browser says it (`same-origin`, `cross-site`, …).
pub const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
/// `Purpose: prefetch` marks prefetch requests.
pub const PURPOSE: HeaderName = HeaderName::from_static("purpose");
/// Request id, generated when absent and echoed on the response.
pub const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// JS-readable cookie mirroring the session's CSRF token.
pub const XSRF_COOKIE: &str = "XSRF-TOKEN";
/// The session cookie.
pub const SESSION_COOKIE: &str = "corlith_session";

/// Whether a region asks for itself again: nobody did anything, so the answer renews no session,
/// takes nothing out of it that waits for the next page, and starts none.
pub fn is_refresh(method: &Method, headers: &HeaderMap) -> bool {
    method == Method::GET
        && headers
            .get(X_CORLITH_REGION)
            .is_some_and(|why| why == "refresh")
}
