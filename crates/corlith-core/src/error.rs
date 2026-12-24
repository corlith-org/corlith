use crate::{Text, ValidationErrors, msg};

/// Convenience alias used across the framework.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The framework-wide error type.
///
/// Every layer converts its failures into one of these variants so that the HTTP layer,
/// the CLI and the plugin host can all map them the same way (see [`Error::status`] and
/// [`Error::code`]).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} not found")]
    NotFound(String),
    #[error("authentication required")]
    Unauthenticated,
    #[error("access denied: {0}")]
    AccessDenied(String),
    #[error("{0}")]
    Validation(#[from] ValidationErrors),
    #[error("conflict: {0}")]
    Conflict(String),
    /// A budget is used up: refused now, allowed again in `retry_after` seconds.
    #[error("{message}")]
    RateLimited { message: String, retry_after: u64 },
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("plugin error: {0}")]
    Plugin(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl Error {
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound(what.into())
    }

    pub fn access_denied(why: impl Into<String>) -> Self {
        Self::AccessDenied(why.into())
    }

    pub fn conflict(why: impl Into<String>) -> Self {
        Self::Conflict(why.into())
    }

    /// Refused for now: `message`, and allowed again in `retry_after` seconds.
    pub fn rate_limited(message: impl Into<String>, retry_after: u64) -> Self {
        Self::RateLimited {
            message: message.into(),
            retry_after,
        }
    }

    pub fn config(why: impl Into<String>) -> Self {
        Self::Config(why.into())
    }

    pub fn plugin(why: impl std::fmt::Display) -> Self {
        Self::Plugin(why.to_string())
    }

    pub fn storage(why: impl std::fmt::Display) -> Self {
        Self::Storage(why.to_string())
    }

    pub fn internal(why: impl std::fmt::Display) -> Self {
        Self::Internal(why.to_string())
    }

    /// A single-field validation failure.
    pub fn invalid(field: impl Into<String>, message: impl Into<corlith_i18n::Text>) -> Self {
        let mut errors = ValidationErrors::new();
        errors.add(field, message);
        Self::Validation(errors)
    }

    /// Stable machine-readable code, safe to expose to clients and plugins.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::Unauthenticated => "unauthenticated",
            Self::AccessDenied(_) => "access_denied",
            Self::Validation(_) => "validation",
            Self::Conflict(_) => "conflict",
            Self::RateLimited { .. } => "rate_limited",
            Self::Config(_) => "config",
            Self::Plugin(_) => "plugin",
            Self::Storage(_) => "storage",
            Self::Internal(_) => "internal",
        }
    }

    /// The HTTP status this error maps to.
    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound(_) => 404,
            Self::Unauthenticated => 401,
            Self::AccessDenied(_) => 403,
            Self::Validation(_) => 422,
            Self::Conflict(_) => 409,
            Self::RateLimited { .. } => 429,
            Self::Config(_) | Self::Plugin(_) | Self::Storage(_) | Self::Internal(_) => 500,
        }
    }

    /// Whether the message may be shown to an end user. Server-side faults are not: their
    /// detail belongs in logs only.
    pub fn is_public(&self) -> bool {
        self.status() < 500
    }

    /// Message suitable for an untrusted audience.
    pub fn public_message(&self) -> String {
        if self.is_public() {
            self.to_string()
        } else {
            Text::from(msg!("core-something-went-wrong")).current()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_statuses_are_consistent() {
        let cases = [
            (Error::not_found("page"), "not_found", 404),
            (Error::Unauthenticated, "unauthenticated", 401),
            (Error::access_denied("nope"), "access_denied", 403),
            (Error::invalid("title", "required"), "validation", 422),
            (Error::rate_limited("later", 5), "rate_limited", 429),
            (Error::conflict("dup"), "conflict", 409),
            (Error::config("bad"), "config", 500),
            (Error::plugin("trap"), "plugin", 500),
            (Error::storage("down"), "storage", 500),
            (Error::internal("boom"), "internal", 500),
        ];
        for (error, code, status) in cases {
            assert_eq!(error.code(), code);
            assert_eq!(error.status(), status);
            assert_eq!(error.is_public(), status < 500);
        }
    }

    #[test]
    fn server_faults_do_not_leak_detail() {
        assert_eq!(
            Error::storage("password=hunter2").public_message(),
            "Something went wrong."
        );
        assert_eq!(Error::not_found("page").public_message(), "page not found");
    }
}
