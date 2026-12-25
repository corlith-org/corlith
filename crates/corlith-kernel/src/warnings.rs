//! Configuration warnings: things that make the site less safe than its settings suggest and
//! that only a running site can tell (sixth review W6). Each is logged once per start, listed
//! on `/healthz` and shown on the admin dashboard.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use corlith_core::Result;
use corlith_core::settings::Settings;

/// The warning of requests that come through a proxy nobody configured.
pub const UNCONFIGURED_PROXY: &str = "unconfigured_proxy";

/// The warning of an adoption of the ledger key that waits for an operator.
pub const LEDGER_ADOPTION_PENDING: &str = "ledger_adoption_pending";

/// The warning of a publisher ledger whose key is missing.
pub const LEDGER_KEY_MISSING: &str = "ledger_key_missing";
pub const LEDGER_KEY_MISSING_TEXT: &str = "the key that protects the record of trusted plugin \
     publishers is missing, so all plugins are held: put the file .ledger-key back into the plugin \
     directory from your backup and restart. If there is no copy, run `corlith plugin ledger-key \
     generate --file`, restart, and decide on each entry with `corlith plugin ledger-adopt`";

/// The warning of stored objects of deleted files that storage has not confirmed removed for
/// a long time (thirty-third review Z2).
pub const FILE_REMOVALS_STUCK: &str = "file_removals_stuck";

/// The warning of originals found missing after a deletion of their key stopped while it ran
/// (thirty-ninth review AF8): files whose bytes a late deletion may have removed.
pub const FILE_ORIGINALS_LOST: &str = "file_originals_lost";

/// Every warning that stands: what this process noticed, and what the site's stored state says,
/// which is the same on every instance ([`crate::file_uses::standing_warnings`]; fifty-ninth review
/// AZ7).
pub async fn standing(ctx: &crate::AppContext) -> Vec<String> {
    let mut warnings = ctx.warnings.list();
    match crate::file_uses::standing_warnings(ctx).await {
        Ok(stored) => warnings.extend(stored),
        Err(error) => {
            tracing::warn!(%error, "the warnings about the record of file uses could not be read");
        }
    }
    match crate::plugin_kept::standing_warnings(ctx).await {
        Ok(stored) => warnings.extend(stored),
        Err(error) => {
            tracing::warn!(%error, "the plugins that missed notifications could not be read");
        }
    }
    warnings
}

/// How long [`StoredWarnings`] waits for the database before it answers with what it knows.
const STORED_WAIT: Duration = Duration::from_secs(1);
/// Said beside the last answer once a question failed or took too long, until one is answered
/// (sixty-seventh review BH6).
const STORED_UNKNOWN: &str = "The warnings about the record of file uses could not be read just now: \
     those shown may be out of date";
/// How long one question for them may take in all.
const STORED_LIMIT: Duration = Duration::from_secs(30);

/// The warnings from stored state for `/healthz`, which anyone may ask for as often as they like
/// (sixty-second review BC7): one call at a time asks the database for them, and none waits longer
/// than [`STORED_WAIT`]. The others, and one that waited in vain, get the last answer there was, with
/// [`STORED_UNKNOWN`] where a later question had none.
#[derive(Debug, Clone, Default)]
pub(crate) struct StoredWarnings {
    asking: Arc<tokio::sync::Mutex<()>>,
    last: Arc<Mutex<Vec<String>>>,
}

impl StoredWarnings {
    /// [`standing`], within these bounds.
    pub(crate) async fn standing(&self, ctx: &crate::AppContext) -> Vec<String> {
        let mut warnings = ctx.warnings.list();
        let asked = ctx.clone();
        let ask = async move { crate::file_uses::standing_warnings(&asked).await };
        warnings.extend(self.ask(ask).await);
        warnings
    }

    async fn ask(
        &self,
        ask: impl Future<Output = Result<Vec<String>>> + Send + 'static,
    ) -> Vec<String> {
        if let Ok(turn) = Arc::clone(&self.asking).try_lock_owned() {
            let last = Arc::clone(&self.last);
            // A task of its own: a question given up on would cost the pool its connection.
            let asked = tokio::spawn(async move {
                let _turn = turn;
                let found = tokio::time::timeout(STORED_LIMIT, ask).await;
                let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
                match found {
                    Ok(Ok(found)) => {
                        *last = found;
                        return;
                    }
                    Ok(Err(error)) => tracing::warn!(
                        %error,
                        "health check: the warnings about the record of file uses could not be read"
                    ),
                    Err(_) => tracing::warn!(
                        "health check: the warnings about the record of file uses took too long to \
                         read"
                    ),
                }
                if last.iter().all(|warning| warning != STORED_UNKNOWN) {
                    last.push(STORED_UNKNOWN.to_owned());
                }
            });
            if tokio::time::timeout(STORED_WAIT, asked).await.is_err() {
                tracing::warn!("health check: the database is slow to give the stored warnings");
            }
        }
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// BC7: a question the database is slow to answer holds up no call for longer than the limit,
    /// and is not asked again by others meanwhile; what is known is shown, and the answer once it is
    /// there.
    #[tokio::test(start_paused = true)]
    async fn stored_warnings_are_asked_for_once_at_a_time_and_not_waited_for_long() {
        let stored = StoredWarnings::default();
        let known = || async { Ok(vec!["known".to_owned()]) };
        assert_eq!(stored.ask(known()).await, ["known"]);
        let asked = Arc::new(AtomicU32::new(0));
        let slow = || {
            let asked = Arc::clone(&asked);
            async move {
                asked.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(10)).await;
                Ok(vec!["new".to_owned()])
            }
        };
        let start = tokio::time::Instant::now();
        for _ in 0..50 {
            assert_eq!(stored.ask(slow()).await, ["known"]);
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_secs(10)).await;
        // Each call that finds none under way asks again: nothing is shown longer than it stands.
        assert_eq!(stored.ask(async { Ok(Vec::new()) }).await, [""; 0]);
        // One that never answers does not keep the later ones from asking.
        assert_eq!(stored.ask(std::future::pending()).await, [""; 0]);
        tokio::time::sleep(STORED_LIMIT).await;
        assert_eq!(stored.ask(known()).await, ["known"]);
        // One that fails, or takes too long, leaves what is known, and says so until one succeeds.
        for _ in 0..2 {
            let fails = async { Err(corlith_core::Error::internal("a test's failure")) };
            assert_eq!(stored.ask(fails).await, ["known", STORED_UNKNOWN]);
        }
        assert_eq!(stored.ask(known()).await, ["known"]);
        stored.ask(std::future::pending()).await;
        tokio::time::sleep(STORED_LIMIT).await;
        assert_eq!(
            stored.ask(std::future::pending()).await,
            ["known", STORED_UNKNOWN]
        );
    }
}
