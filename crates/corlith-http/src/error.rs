//! `Error` → HTTP response.
//!
//! Handlers return `Result<Response, HttpError>`. [`HttpError::into_response`] produces a
//! self-contained JSON error and attaches an [`ErrorReport`] to the response; the Inertia
//! middleware (which knows the request) then turns that into the right response for the
//! client:
//!
//! * validation failure from an Inertia/form request → `303` back with flashed errors and
//!   old input;
//! * `Unauthenticated` → redirect to the login path, remembering the intended URL;
//! * anything else → the Inertia `Error` page (`{ status, message }`), or for
//!   `Accept: application/json` requests without `X-Inertia`, the JSON body
//!   `{ "error": { "code", "message" } }`.
//!
//! Detail of 5xx errors is logged with `tracing` and never sent.

use std::fmt;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, ValidationErrors};
use serde_json::json;

/// The error type HTTP handlers return.
#[derive(Debug)]
pub enum HttpError {
    /// A framework error.
    App(Error),
    /// The CSRF token or `Origin` check failed.
    Csrf,
}

impl HttpError {
    /// Code of a CSRF failure.
    pub const CSRF_CODE: &str = "csrf";
    const CSRF_MESSAGE: &str =
        "Your session expired or the request was not trusted. Reload the page and try again.";

    pub fn status(&self) -> StatusCode {
        match self {
            Self::App(error) => {
                StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            }
            Self::Csrf => StatusCode::FORBIDDEN,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::App(error) => error.code(),
            Self::Csrf => Self::CSRF_CODE,
        }
    }

    /// Safe for the client. Every "not found" reads the same (`page not found`), whatever it
    /// was about: no page tells a missing id from a thing hidden from its visitor by the
    /// message (twenty-third review P2).
    pub fn public_message(&self) -> String {
        match self {
            Self::App(Error::NotFound(_)) => Error::not_found("page").public_message(),
            Self::App(error) => error.public_message(),
            Self::Csrf => Self::CSRF_MESSAGE.to_owned(),
        }
    }

    fn report(&self) -> ErrorReport {
        ErrorReport {
            status: self.status(),
            code: self.code(),
            message: self.public_message(),
            validation: match self {
                Self::App(Error::Validation(errors)) => Some(errors.clone()),
                _ => None,
            },
        }
    }
}

impl From<Error> for HttpError {
    fn from(error: Error) -> Self {
        Self::App(error)
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::App(error) => error.fmt(f),
            Self::Csrf => f.write_str("CSRF check failed"),
        }
    }
}

impl std::error::Error for HttpError {}

/// What the Inertia middleware needs to render an error for the current request. Attached
/// to the response extensions by [`HttpError::into_response`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorReport {
    pub status: StatusCode,
    pub code: &'static str,
    /// Safe for the client (see [`Error::public_message`]).
    pub message: String,
    pub validation: Option<ValidationErrors>,
}

impl ErrorReport {
    /// The JSON error response: `{ "error": { "code", "message", "fields"? } }`.
    pub fn json_response(&self) -> Response {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(fields) = &self.validation {
            error["fields"] = json!(fields);
        }
        (self.status, Json(json!({ "error": error }))).into_response()
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let report = self.report();
        if report.status.is_server_error() {
            tracing::error!(code = report.code, error = %self, "request failed");
        }
        let mut response = report.json_response();
        response.extensions_mut().insert(report);
        response
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn body(response: Response) -> serde_json::Value {
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        serde_json::from_slice(&bytes).expect("json")
    }

    #[tokio::test]
    async fn server_errors_hide_detail() {
        let error = HttpError::from(Error::storage("password=hunter2"));
        assert_eq!(error.to_string(), "storage error: password=hunter2");
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let report = response.extensions().get::<ErrorReport>().cloned();
        assert_eq!(report.map(|r| r.code), Some("storage"));
        let json = body(response).await;
        assert_eq!(
            json,
            json!({ "error": { "code": "storage", "message": "Something went wrong." } })
        );
    }

    #[tokio::test]
    async fn every_not_found_reads_the_same() {
        for what in ["page", "entity 0190", "content entity", "alias"] {
            let json = body(HttpError::from(Error::not_found(what)).into_response()).await;
            assert_eq!(
                json,
                json!({ "error": { "code": "not_found", "message": "page not found" } })
            );
        }
    }

    #[tokio::test]
    async fn validation_carries_fields_and_csrf_has_its_own_code() {
        let response = HttpError::from(Error::invalid("title", "is required")).into_response();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let json = body(response).await;
        assert_eq!(json["error"]["fields"], json!({ "title": ["is required"] }));

        let csrf = HttpError::Csrf;
        assert_eq!(csrf.to_string(), "CSRF check failed");
        assert_eq!(csrf.status(), StatusCode::FORBIDDEN);
        assert_eq!(csrf.code(), "csrf");
        let json = body(csrf.into_response()).await;
        assert_eq!(json["error"]["code"], "csrf");
    }
}
