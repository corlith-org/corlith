//! Configuration warnings: things that make the site less safe than its settings suggest and
//! that only a running site can tell (sixth review W6). Each is logged once per start, listed
//! on `/healthz` and shown on the admin dashboard.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use corlith_core::settings::Settings;

/// The warning of requests that come through a proxy nobody configured.
pub const UNCONFIGURED_PROXY: &str = "unconfigured_proxy";

/// The warning of an adoption of the ledger key that waits for an operator.
pub const LEDGER_ADOPTION_PENDING: &str = "ledger_adoption_pending";

/// The warning of stored places whose file uses could not be recorded: nothing is collected
/// meanwhile (thirty-third review Z4).
pub const FILE_USES_UNREADABLE: &str = "file_uses_unreadable";

/// The warning of text formats that changed since the items were last read for the files they
/// name: nothing is collected until they have been read again (fifty-seventh review AX1).
pub const FILE_USES_FORMATS: &str = "file_uses_formats";

/// The warning of stored objects of deleted files that storage has not confirmed removed for
/// a long time (thirty-third review Z2).
pub const FILE_REMOVALS_STUCK: &str = "file_removals_stuck";

/// The warning of originals found missing after a deletion of their key stopped while it ran
/// (thirty-ninth review AF8): files whose bytes a late deletion may have removed.
pub const FILE_ORIGINALS_LOST: &str = "file_originals_lost";

/// What this process has noticed (shared by every clone).
#[derive(Debug, Clone, Default)]
pub struct ConfigWarnings(Arc<Mutex<BTreeMap<&'static str, String>>>);

impl ConfigWarnings {
    /// The warnings the settings alone give.
    pub fn from_settings(settings: &Settings) -> Self {
        let warnings = Self::default();
        if settings.app.environment.is_production()
            && settings.plugins.ledger_key.is_none()
            && settings.plugins.allow_unauthenticated_ledger
        {
            warnings.note(
                "unauthenticated_ledger",
                "plugins.allow_unauthenticated_ledger is set and plugins.ledger_key is not: the \
                 publisher ledger is not authenticated (unsafe). Generate a key with `corlith \
                 plugin ledger-key generate`.",
            );
        }
        warnings
    }

    /// Record `message` under `key`; logged as a warning the first time only. Returns
    /// whether it was new.
    pub fn note(&self, key: &'static str, message: &str) -> bool {
        let mut warnings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if warnings.contains_key(key) {
            return false;
        }
        tracing::warn!(warning = key, "{message}");
        warnings.insert(key, message.to_owned());
        true
    }

    /// Forget the warning under `key` (what it warned about is resolved).
    pub fn clear(&self, key: &'static str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    /// Whether the warning under `key` is standing.
    pub fn has(&self, key: &'static str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(key)
    }

    /// The warnings so far, in a stable order.
    pub fn list(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }
}
