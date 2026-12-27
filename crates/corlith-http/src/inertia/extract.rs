use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::{LOCATION, REFERER};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_core::Error;

use super::middleware::SsrOptIn;
use super::{InertiaConfig, PageOptions, Props, is_inertia, render, snapshot};
use crate::error::HttpError;
use crate::headers::{X_CORLITH_FROM, X_INERTIA_LOCATION, is_refresh};
use crate::session::{self, Session};
use crate::url::local_path;

/// Marker inserted by the middleware so the extractor can find the configuration.
#[derive(Clone)]
pub(crate) struct InertiaState(pub Arc<InertiaConfig>);

/// Renders Inertia pages and issues Inertia-aware redirects.
///
/// ```ignore
/// async fn index(inertia: Inertia) -> Result<Response, HttpError> {
///     inertia.render("Content/Index", Props::new().value("items", items)).await
/// }
/// ```
pub struct Inertia {
    config: Arc<InertiaConfig>,
    parts: Parts,
    options: PageOptions,
}

impl std::fmt::Debug for Inertia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inertia")
            .field("uri", &self.parts.uri)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Inertia {
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let InertiaState(config) = parts
            .extensions
            .get::<InertiaState>()
            .cloned()
            .ok_or_else(|| Error::internal("the Inertia middleware is not installed"))?;
        let options = PageOptions {
            server_render: parts.extensions.get::<SsrOptIn>().is_some(),
            ..PageOptions::default()
        };
        Ok(Self {
            config,
            parts: snapshot(parts),
            options,
        })
    }
}

fn redirect_response(status: StatusCode, location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(value) => (status, [(LOCATION, value)]).into_response(),
        Err(_) => HttpError::from(Error::internal(format!(
            "invalid redirect target {location:?}"
        )))
        .into_response(),
    }
}

impl Inertia {
    /// Whether this is an Inertia (XHR) request rather than a full page load.
    pub fn is_inertia(&self) -> bool {
        is_inertia(&self.parts.headers)
    }

    /// The request's session, when the session layer is installed.
    pub fn session(&self) -> Option<&Session> {
        self.parts.extensions.get::<Session>()
    }

    /// The request head (method, URI, headers, extensions).
    pub fn parts(&self) -> &Parts {
        &self.parts
    }

    /// Override `encryptHistory` for this page.
    pub fn encrypt_history(mut self, encrypt: bool) -> Self {
        self.options.encrypt_history = Some(encrypt);
        self
    }

    /// Keep the URL fragment of the visit that led here (`preserveFragment`), e.g. after a
    /// redirect to a page section.
    pub fn preserve_fragment(mut self) -> Self {
        self.options.preserve_fragment = true;
        self
    }

    /// Render this page on the server when it is a full visit and a renderer is configured
    /// (public pages, for search engines). Any rendering failure falls back to the browser.
    /// Routes behind [`super::enable_ssr`] are opted in already.
    pub fn server_rendered(mut self) -> Self {
        self.options.server_render = true;
        self
    }

    /// This page holds no form that posts for a visitor without a session, so it starts none
    /// and sets no cookie for them. For public pages. Any other page starts the visitor's
    /// session and issues its CSRF token, so that the forms on it work: a page is only
    /// declared without forms, never the other way round. (Someone who has a session keeps it
    /// and its token on every page, this one included.)
    pub fn without_forms(mut self) -> Self {
        self.options.without_forms = true;
        self
    }

    /// Tell the client to clear its encrypted history (e.g. after logout).
    pub fn clear_history(mut self) -> Self {
        self.options.clear_history = true;
        self
    }

    /// Render `component` with `props` (plus shared props, `errors` and flash data).
    pub async fn render(
        self,
        component: &str,
        props: impl Into<Props>,
    ) -> Result<Response, HttpError> {
        let response = render(
            &self.config,
            &self.parts,
            component,
            props.into(),
            StatusCode::OK,
            self.options,
        )
        .await?;
        // After the page is made: making it can end the session (an account since blocked),
        // and the form needs the token of the one that follows.
        if !self.options.without_forms
            && !is_refresh(&self.parts.method, &self.parts.headers)
            && let Some(session) = self.session()
        {
            crate::csrf::ensure(session).await?;
        }
        Ok(response)
    }

    /// Redirect within the site (`302`; the middleware turns it into `303` after
    /// `PUT`/`PATCH`/`DELETE`).
    pub fn redirect(&self, to: &str) -> Response {
        redirect_response(StatusCode::FOUND, to)
    }

    /// Redirect to the page the request comes from ([`X_CORLITH_FROM`], else a same-origin
    /// `Referer`), else `/`.
    pub fn back(&self) -> Response {
        self.redirect(&back_target(&self.config, &self.parts))
    }

    /// Redirect to where the visitor was going before being sent to log in, else
    /// `default`.
    pub async fn redirect_intended(&self, default: &str) -> Result<Response, HttpError> {
        let intended = match self.session() {
            Some(session) => session::take_intended(session).await?,
            None => None,
        };
        let target = intended.as_deref().unwrap_or(default);
        // `/oauth/` is answered by the OpenID provider, not an Inertia page. A 302
        // would make the login visit follow that provider on to another host, which
        // the Inertia client reports as no response. A full visit lets the browser
        // continue to the hosted-site flow.
        if target.starts_with("/oauth/") {
            Ok(self.location(target))
        } else {
            Ok(self.redirect(target))
        }
    }

    /// Full page visit to `url`, which may be external: `409` + `X-Inertia-Location` for
    /// Inertia requests, a plain redirect otherwise.
    pub fn location(&self, url: &str) -> Response {
        if !self.is_inertia() {
            return self.redirect(url);
        }
        match HeaderValue::from_str(url) {
            Ok(value) => (StatusCode::CONFLICT, [(X_INERTIA_LOCATION, value)]).into_response(),
            Err(_) => redirect_response(StatusCode::FOUND, url),
        }
    }
}

/// The page a request comes from as a local path: what the frontend says ([`X_CORLITH_FROM`]), else
/// the same-origin `Referer`, else `/`.
pub(crate) fn back_target(config: &InertiaConfig, parts: &Parts) -> String {
    let header = |name: &HeaderName| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    header(&X_CORLITH_FROM)
        .and_then(local_path)
        .map(str::to_owned)
        .or_else(|| header(&REFERER).and_then(|referer| config.base_url.local_target(referer)))
        .unwrap_or_else(|| "/".to_owned())
}

#[cfg(test)]
mod tests {
    use axum::http::Request;

    use super::*;

    #[tokio::test]
    async fn rejects_without_middleware() {
        let (mut parts, ()) = Request::new(()).into_parts();
        let error = Inertia::from_request_parts(&mut parts, &())
            .await
            .expect_err("no middleware");
        assert!(matches!(error, HttpError::App(Error::Internal(_))));
    }

    #[test]
    fn invalid_redirect_target_is_a_server_error() {
        let response = redirect_response(StatusCode::FOUND, "/a\nb");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
