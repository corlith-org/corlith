//! Test support (feature `testing`): a transport that records messages in memory and can be
//! told to fail. Never use it in production.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
#[cfg(feature = "auth")]
use sha2::{Digest, Sha256};

use crate::message::Email;
use crate::transport::{SendError, Transport};

/// Records every message it accepts. Clones share the record.
#[derive(Debug, Clone, Default)]
pub struct MemoryTransport {
    sent: Arc<Mutex<Vec<Email>>>,
    failures: Arc<Mutex<VecDeque<SendError>>>,
    unreachable: Arc<AtomicBool>,
    tried: Arc<AtomicU32>,
}

impl MemoryTransport {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every message accepted so far, oldest first.
    pub fn sent(&self) -> Vec<Email> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Remove and return every message accepted so far.
    pub fn take(&self) -> Vec<Email> {
        std::mem::take(&mut *self.sent.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The most recent message to `address` (case-insensitive), if any.
    pub fn last_to(&self, address: &str) -> Option<Email> {
        let address = address.to_lowercase();
        self.sent()
            .into_iter()
            .rev()
            .find(|email| email.recipients().any(|m| m.folded() == address))
    }

    /// Make the next send fail with `error` (queued: one failure per call).
    pub fn fail_next(&self, error: SendError) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(error);
    }

    /// Whether the server cannot be reached from now on.
    pub fn set_unreachable(&self, unreachable: bool) {
        self.unreachable.store(unreachable, Ordering::SeqCst);
    }

    /// How often a message was given to it, taken or not.
    pub fn tried(&self) -> u32 {
        self.tried.load(Ordering::SeqCst)
    }

    /// Forget the failures that are still to come.
    pub fn recover(&self) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

#[async_trait]
impl Transport for MemoryTransport {
    async fn reach(&self) -> Result<(), SendError> {
        if self.unreachable.load(Ordering::SeqCst) {
            return Err(SendError::transient("the server cannot be reached"));
        }
        Ok(())
    }

    async fn send(&self, email: &Email) -> Result<(), SendError> {
        self.tried.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = self
            .failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
        {
            return Err(error);
        }
        email
            .validate()
            .map_err(|error| SendError::permanent(format!("invalid message: {error}")))?;
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(email.clone());
        Ok(())
    }
}

/// [`AccountFlows`](crate::AccountFlows) that run the auth flows on `users` directly, with the
/// test witness instead of an application's authority gate (features `testing` and `auth`;
/// tests only).
#[cfg(feature = "auth")]
pub fn ungated_flows(users: corlith_auth::UserService) -> Arc<dyn crate::AccountFlows> {
    Arc::new(UngatedFlows(users))
}

#[cfg(feature = "auth")]
struct UngatedFlows(corlith_auth::UserService);

#[cfg(feature = "auth")]
#[async_trait]
impl crate::AccountFlows for UngatedFlows {
    async fn request_password_reset(
        &self,
        email: &str,
        earlier: Option<&corlith_auth::Standing>,
    ) -> corlith_core::Result<corlith_auth::Requested> {
        self.0
            .start_password_reset(&corlith_auth::testing::authorized(), email, None, earlier)
            .await
    }

    async fn request_registration(
        &self,
        sign_up: corlith_auth::SignUp,
        earlier: Option<&corlith_auth::Standing>,
    ) -> corlith_core::Result<corlith_auth::Requested> {
        self.0
            .start_registration(&corlith_auth::testing::authorized(), sign_up, None, earlier)
            .await
    }

    async fn request_address(
        &self,
        ask: corlith_auth::AddressAsk,
        earlier: Option<&corlith_auth::Standing>,
    ) -> corlith_core::Result<corlith_auth::Requested> {
        self.0
            .start_address_confirmation(&corlith_auth::testing::authorized(), ask, earlier)
            .await
    }

    async fn stands(
        &self,
        kind: &crate::RequestKind,
        earlier: &corlith_auth::Standing,
    ) -> corlith_core::Result<bool> {
        crate::request_stands(&self.0, kind, earlier).await
    }

    /// Under a key everybody knows: tests have no site.
    async fn digest(&self, text: &str) -> corlith_core::Result<String> {
        let digest = Sha256::digest(format!("corlith-mail testing\0{text}").as_bytes());
        Ok(hex::encode(digest))
    }
}
