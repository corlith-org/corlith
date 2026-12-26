//! Delivery of account messages (verification links, reset links, notices).

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::Result;
use uuid::Uuid;

use crate::token::{SecretToken, TokenPurpose};

/// A message for the owner of an email address, produced by the self-service flows of
/// [`UserService`](crate::UserService). The application turns it into an email.
///
/// The flows answer every request the same way whether or not the address is known; the
/// difference shows only in which notice (if any) is sent to the address itself, which
/// only its owner can read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccountNotice {
    /// Confirm the address to finish signing up: link to a page that calls
    /// [`UserService::verify_email`](crate::UserService::verify_email) with `token`.
    VerifyEmail {
        user_id: Uuid,
        email: String,
        token: SecretToken,
        expires_at: DateTime<Utc>,
    },
    /// Someone tried to sign up with an address that already has an account. Suggest
    /// logging in or resetting the password; no token is issued.
    AlreadyRegistered { user_id: Uuid, email: String },
    /// Set a new password: link to a page that calls
    /// [`UserService::reset_password`](crate::UserService::reset_password) with `token`.
    PasswordReset {
        user_id: Uuid,
        email: String,
        token: SecretToken,
        expires_at: DateTime<Utc>,
    },
    /// The password of an account was changed: tell its owner where to go if it was not them.
    /// No token is issued. The application raises it after the change, not a flow.
    PasswordChanged { user_id: Uuid, email: String },
    /// Confirm this address for account `user_id`: link to a page that calls
    /// [`UserService::confirm_address`](crate::UserService::confirm_address) with `token`.
    /// **The address may be a stranger's** (mistyped, or meant to annoy), so the message says
    /// nothing of the account.
    ConfirmAddress {
        user_id: Uuid,
        email: String,
        token: SecretToken,
        expires_at: DateTime<Utc>,
    },
    /// Another account asked to use the address of account `user_id`. No token is sent.
    AddressInUse { user_id: Uuid, email: String },
}

impl AccountNotice {
    /// The address the notice is for.
    pub fn email(&self) -> &str {
        match self {
            Self::VerifyEmail { email, .. }
            | Self::AlreadyRegistered { email, .. }
            | Self::PasswordReset { email, .. }
            | Self::PasswordChanged { email, .. }
            | Self::ConfirmAddress { email, .. }
            | Self::AddressInUse { email, .. } => email,
        }
    }

    /// The token the notice carries, with its purpose.
    pub fn token(&self) -> Option<(TokenPurpose, &SecretToken)> {
        match self {
            Self::VerifyEmail { token, .. } => Some((TokenPurpose::VerifyEmail, token)),
            Self::PasswordReset { token, .. } => Some((TokenPurpose::PasswordReset, token)),
            Self::ConfirmAddress { token, .. } => Some((TokenPurpose::ConfirmAddress, token)),
            Self::AlreadyRegistered { .. }
            | Self::PasswordChanged { .. }
            | Self::AddressInUse { .. } => None,
        }
    }
}

/// Delivers [`AccountNotice`]s. The kernel implements it over its mailer.
///
/// Implementations must **enqueue and return promptly**: a flow notifies only for some
/// addresses, so a slow synchronous send would reveal through response time which
/// addresses have accounts. Errors are logged by the caller and never change the
/// response, for the same reason.
#[async_trait]
pub trait AccountNotifier: Send + Sync + fmt::Debug {
    async fn notify(&self, notice: AccountNotice) -> Result<()>;
}
