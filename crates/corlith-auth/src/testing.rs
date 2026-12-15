//! Test support (feature `testing`): an [`AccountNotifier`] that records notices in memory
//! so tests can read the tokens, and the [`HashProbe`] of
//! `PasswordHashing::probe_hashes`. Never use it in production.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use corlith_core::{Error, Result};

pub use crate::password::HashProbe;

use crate::notify::{AccountNotice, AccountNotifier};
use crate::token::{SecretToken, TokenPurpose};

/// Records every notice. Clones share the record.
#[derive(Debug, Clone, Default)]
pub struct RecordingNotifier {
    notices: Arc<Mutex<Vec<AccountNotice>>>,
    failing: Arc<AtomicBool>,
}

impl RecordingNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every notice delivered so far, oldest first.
    pub fn notices(&self) -> Vec<AccountNotice> {
        self.lock().clone()
    }

    /// Remove and return every notice delivered so far.
    pub fn take(&self) -> Vec<AccountNotice> {
        std::mem::take(&mut *self.lock())
    }

    /// The token of the most recent notice to `email` (compared case-insensitively) that
    /// carries one for `purpose`.
    pub fn token_for(&self, email: &str, purpose: TokenPurpose) -> Option<SecretToken> {
        self.lock()
            .iter()
            .rev()
            .find_map(|notice| match notice.token() {
                Some((found, token))
                    if found == purpose && notice.email().eq_ignore_ascii_case(email) =>
                {
                    Some(token.clone())
                }
                _ => None,
            })
    }

    /// Make later deliveries fail (after recording), to exercise error handling.
    pub fn set_failing(&self, failing: bool) {
        self.failing.store(failing, Ordering::Relaxed);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<AccountNotice>> {
        self.notices.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl AccountNotifier for RecordingNotifier {
    async fn notify(&self, notice: AccountNotice) -> Result<()> {
        self.lock().push(notice);
        if self.failing.load(Ordering::Relaxed) {
            return Err(Error::internal("delivery failed (simulated)"));
        }
        Ok(())
    }
}

/// A witness for raw authority changes in test fixtures (never in production: the
/// `testing` feature is only enabled by dev-dependencies).
pub fn authorized() -> crate::Authorized {
    crate::Authorized::internal()
}
