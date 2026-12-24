//! The error envelope: every failed request answers
//! `{"error": {"code": "<code>", "message": "<text>", "fields": {"<key>": ["<problem>"]}}}`
//! (`fields` only for validation failures). Codes are stable: clients branch on them, never
//! on the message.

use std::collections::BTreeMap;
use std::fmt;

use corlith_core::{Error, Text, msg};
use serde::Serialize;
use serde_json::{Value, json};

/// A stable error code, with the HTTP status it is sent with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// 400: the body is not JSON, is nested too deeply, has a member the operation does not
    /// take, or a member of the wrong type.
    InvalidBody,
    /// 400: a query parameter is unknown, repeated, malformed or over a bound.
    InvalidQuery,
    /// 400: the `cursor` does not belong to this query (or is not a cursor).
    InvalidCursor,
    /// 422: the values were read but break a rule; `fields` says which.
    ValidationFailed,
    /// 401: no usable credentials (missing, unknown, expired or revoked token; blocked
    /// owner). Never says which.
    Unauthenticated,
    /// 403: the caller may not do this (also a scope that does not cover it).
    Forbidden,
    /// 403: a cookie-authenticated write without the session's CSRF token or from another
    /// origin.
    CsrfFailed,
    /// 404: nothing here, or nothing the caller may see (the two answers are identical).
    NotFound,
    /// 404: no operation has this path (or the method is not one of the path's).
    RouteNotFound,
    /// 404: the site has the API turned off (`[api] enabled`).
    ApiDisabled,
    /// 409: the change conflicts with the stored state (something references the item).
    Conflict,
    /// 409: a create with this `Idempotency-Key` is still running.
    IdempotencyInProgress,
    /// 422: this `Idempotency-Key` was used for a different request.
    IdempotencyMismatch,
    /// 412: `If-Match` names a revision that is no longer current.
    PreconditionFailed,
    /// 428: an update without `If-Match`.
    PreconditionRequired,
    /// 413: the body is over the API's size limit.
    PayloadTooLarge,
    /// 415: a body that is not `application/json`.
    UnsupportedMediaType,
    /// 429: over a rate limit; `Retry-After` says when to try again.
    RateLimited,
    /// 500: a fault on the server (detail only in its logs).
    Internal,
    /// 503: the site is in maintenance; `Retry-After` says when to try again.
    Maintenance,
}

impl Code {
    /// Every code, in declaration order (the OpenAPI document lists them).
    pub const ALL: [Self; 20] = [
        Self::InvalidBody,
        Self::InvalidQuery,
        Self::InvalidCursor,
        Self::ValidationFailed,
        Self::Unauthenticated,
        Self::Forbidden,
        Self::CsrfFailed,
        Self::NotFound,
        Self::RouteNotFound,
        Self::ApiDisabled,
        Self::Conflict,
        Self::IdempotencyInProgress,
        Self::IdempotencyMismatch,
        Self::PreconditionFailed,
        Self::PreconditionRequired,
        Self::PayloadTooLarge,
        Self::UnsupportedMediaType,
        Self::RateLimited,
        Self::Internal,
        Self::Maintenance,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidBody => "invalid_body",
            Self::InvalidQuery => "invalid_query",
            Self::InvalidCursor => "invalid_cursor",
            Self::ValidationFailed => "validation_failed",
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden => "forbidden",
            Self::CsrfFailed => "csrf_failed",
            Self::NotFound => "not_found",
            Self::RouteNotFound => "route_not_found",
            Self::ApiDisabled => "api_disabled",
            Self::Conflict => "conflict",
            Self::IdempotencyInProgress => "idempotency_in_progress",
            Self::IdempotencyMismatch => "idempotency_mismatch",
            Self::PreconditionFailed => "precondition_failed",
            Self::PreconditionRequired => "precondition_required",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::RateLimited => "rate_limited",
            Self::Internal => "internal",
            Self::Maintenance => "maintenance",
        }
    }

    /// The HTTP status the code is sent with.
    pub fn status(self) -> u16 {
        match self {
            Self::InvalidBody | Self::InvalidQuery | Self::InvalidCursor => 400,
            Self::Unauthenticated => 401,
            Self::Forbidden | Self::CsrfFailed => 403,
            Self::NotFound | Self::RouteNotFound | Self::ApiDisabled => 404,
            Self::Conflict | Self::IdempotencyInProgress => 409,
            Self::PreconditionFailed => 412,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedMediaType => 415,
            Self::ValidationFailed | Self::IdempotencyMismatch => 422,
            Self::PreconditionRequired => 428,
            Self::RateLimited => 429,
            Self::Internal => 500,
            Self::Maintenance => 503,
        }
    }

    /// The message sent when the caller gives none.
    pub fn default_message(self) -> Text {
        match self {
            Self::InvalidBody => msg!("api-invalid-body"),
            Self::InvalidQuery => msg!("api-invalid-query"),
            Self::InvalidCursor => msg!("api-invalid-cursor"),
            Self::ValidationFailed => msg!("api-validation-failed"),
            Self::Unauthenticated => msg!("api-unauthenticated"),
            Self::Forbidden => msg!("api-forbidden"),
            Self::CsrfFailed => msg!("api-csrf-failed"),
            Self::NotFound => msg!("api-not-found"),
            Self::RouteNotFound => msg!("api-route-not-found"),
            Self::ApiDisabled => msg!("api-disabled"),
            Self::Conflict => msg!("api-conflict"),
            Self::IdempotencyInProgress => msg!("api-idempotency-in-progress"),
            Self::IdempotencyMismatch => msg!("api-idempotency-mismatch"),
            Self::PreconditionFailed => msg!("api-precondition-failed"),
            Self::PreconditionRequired => msg!("api-precondition-required"),
            Self::PayloadTooLarge => msg!("api-payload-too-large"),
            Self::UnsupportedMediaType => msg!("api-unsupported-media-type"),
            Self::RateLimited => msg!("api-rate-limited"),
            Self::Internal => msg!("api-internal"),
            Self::Maintenance => msg!("api-maintenance"),
        }
        .into()
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A failed request: its code, a message for people, per-field problems and, for
/// [`Code::RateLimited`] and [`Code::Maintenance`], when to try again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: Code,
    /// Boxed: a [`Text`] carries its message and keeps an error small.
    pub message: Box<Text>,
    pub fields: Option<BTreeMap<String, Vec<String>>>,
    /// Seconds (for `Retry-After`).
    pub retry_after: Option<u64>,
}

impl ApiError {
    /// `code` with its default message.
    pub fn new(code: Code) -> Self {
        Self {
            code,
            message: Box::new(code.default_message()),
            fields: None,
            retry_after: None,
        }
    }

    /// `code` with `message` (which must be safe to show anyone who may send the request).
    pub fn with_message(code: Code, message: impl Into<Text>) -> Self {
        Self {
            message: Box::new(message.into()),
            ..Self::new(code)
        }
    }

    /// A validation failure of one key.
    pub fn field(key: impl Into<String>, problem: impl Into<Text>) -> Self {
        Self {
            fields: Some(BTreeMap::from([(
                key.into(),
                vec![problem.into().current()],
            )])),
            ..Self::new(Code::ValidationFailed)
        }
    }

    pub fn query(message: impl Into<Text>) -> Self {
        Self::with_message(Code::InvalidQuery, message)
    }

    pub fn not_found() -> Self {
        Self::new(Code::NotFound)
    }

    pub fn rate_limited(retry_after_secs: u64) -> Self {
        Self {
            retry_after: Some(retry_after_secs.max(1)),
            ..Self::new(Code::RateLimited)
        }
    }

    /// The site is in maintenance: try again in `retry_after_secs`.
    pub fn maintenance(retry_after_secs: u64) -> Self {
        Self {
            retry_after: Some(retry_after_secs.max(1)),
            ..Self::new(Code::Maintenance)
        }
    }

    pub fn status(&self) -> u16 {
        self.code.status()
    }

    /// The JSON body.
    pub fn envelope(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(fields) = &self.fields {
            error["fields"] = json!(fields);
        }
        json!({ "error": error })
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<Code> for ApiError {
    fn from(code: Code) -> Self {
        Self::new(code)
    }
}

/// The framework's errors as the API reports them. Not-found answers never name what was
/// looked for (an unknown item and one the caller may not see are the same answer), and
/// server faults never carry their detail.
impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound(_) => Self::not_found(),
            Error::Unauthenticated => Self::new(Code::Unauthenticated),
            Error::AccessDenied(message) => Self::with_message(Code::Forbidden, message),
            Error::Validation(errors) => {
                let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for (key, messages) in errors.iter() {
                    fields
                        .entry(key.to_owned())
                        .or_default()
                        .extend(messages.iter().map(corlith_core::Text::current));
                }
                Self {
                    fields: Some(fields),
                    ..Self::new(Code::ValidationFailed)
                }
            }
            Error::Conflict(message) => Self::with_message(Code::Conflict, message),
            Error::RateLimited {
                message,
                retry_after,
            } => Self {
                message: Box::new(message.into()),
                ..Self::rate_limited(retry_after)
            },
            Error::Config(_) | Error::Plugin(_) | Error::Storage(_) | Error::Internal(_) => {
                Self::new(Code::Internal)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn codes_are_distinct_and_have_statuses() {
        let names: BTreeSet<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
        assert_eq!(names.len(), Code::ALL.len());
        for code in Code::ALL {
            assert!((400..600).contains(&code.status()), "{code}");
            assert_eq!(
                serde_json::to_value(code).expect("json"),
                json!(code.as_str())
            );
            assert!(!code.default_message().is_empty());
        }
    }

    #[test]
    fn framework_errors_map_without_detail_where_it_matters() {
        let missing = ApiError::from(Error::not_found("content entity 1234"));
        assert_eq!(missing, ApiError::not_found());
        assert!(!missing.message.contains("1234"));
        let storage = ApiError::from(Error::storage("password=hunter2"));
        assert_eq!(storage.code, Code::Internal);
        assert!(!storage.envelope().to_string().contains("hunter2"));
        let invalid = ApiError::from(Error::invalid("title", "is required"));
        assert_eq!(invalid.status(), 422);
        assert_eq!(
            invalid.envelope(),
            json!({ "error": {
                "code": "validation_failed",
                "message": "Some values are not valid.",
                "fields": { "title": ["is required"] }
            } })
        );
        assert_eq!(
            ApiError::from(Error::Unauthenticated).code,
            Code::Unauthenticated
        );
        assert_eq!(
            ApiError::from(Error::access_denied("no")).code,
            Code::Forbidden
        );
        assert_eq!(ApiError::from(Error::conflict("x")).status(), 409);
        assert_eq!(ApiError::rate_limited(0).retry_after, Some(1));
        let limited = ApiError::from(Error::rate_limited("used up", 42));
        assert_eq!((limited.status(), limited.retry_after), (429, Some(42)));
        assert_eq!(limited.message.to_string(), "used up");
        assert_eq!(ApiError::from(Code::Conflict).code, Code::Conflict);
        assert_eq!(ApiError::query("x").to_string(), "invalid_query: x");
    }
}
