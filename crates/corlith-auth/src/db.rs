//! Storage helpers shared by the services in this crate.

use chrono::{DateTime, Utc};
use corlith_core::{Error, Message};
use corlith_db::{Timestamp, unique_violation};

/// A unique constraint that should surface as a form-field error.
pub(crate) struct UniqueField {
    pub constraint: &'static str,
    pub field: &'static str,
    pub message: Message,
}

/// Turn a unique violation on one of `fields` into a validation error on that field; any
/// other error is returned as it is. Constraint names are the same on every backend (see
/// `corlith_db::map_error`).
pub(crate) fn map_unique(error: Error, fields: &[UniqueField]) -> Error {
    if let Some(constraint) = unique_violation(&error)
        && let Some(field) = fields.iter().find(|f| f.constraint == constraint)
    {
        return Error::invalid(field.field, field.message.clone());
    }
    error
}

/// Whether `error` is a violation of the unique constraint `constraint`.
pub(crate) fn is_unique(error: &Error, constraint: &str) -> bool {
    unique_violation(error) == Some(constraint)
}

/// A computed instant as stored: clamped into the storable range (a "never" expiry or a
/// "since the beginning" cutoff stays representable on every backend).
pub(crate) fn stamp(at: DateTime<Utc>) -> Timestamp {
    Timestamp::saturating(at)
}

/// Map a failure to build a statement (a value-count mismatch, which the code rules out).
pub(crate) fn built(error: impl std::fmt::Display) -> Error {
    Error::internal(format!("building a statement: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_the_listed_unique_constraints() {
        let fields = [UniqueField {
            constraint: "users_email_key",
            field: "email",
            message: corlith_core::msg!("auth-already-in-use"),
        }];
        let mapped = map_unique(Error::conflict("users_email_key already exists"), &fields);
        assert!(matches!(&mapped, Error::Validation(e) if e.get("email") == ["is already in use"]));
        let other = map_unique(Error::conflict("users_pkey already exists"), &fields);
        assert!(matches!(other, Error::Conflict(_)));
        assert!(is_unique(
            &Error::conflict("users_email_key already exists"),
            "users_email_key"
        ));
        assert!(!is_unique(
            &Error::NotFound("user".into()),
            "users_email_key"
        ));
        assert!(matches!(built("x"), Error::Internal(m) if m.contains('x')));
    }
}
