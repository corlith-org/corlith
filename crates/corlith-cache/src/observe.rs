//! What the cache did for one task (feature `observe`, for tests only; production builds carry
//! no counter): every read it answered from an entry ([`Observed::hits`]) and every value it
//! computed or rendered ([`Observed::computed`]), by bin and key as the caller wrote them. A test
//! shows with it that a surface's second read was served from the cache — that the surface
//! goes through the cache at all — and that nothing was computed again.

use std::cell::RefCell;
use std::future::Future;

/// One bin (its storage name: a confined bin's starts with `~`) and key.
pub type Use = (String, String);

/// What the cache did while [`observe`] ran its work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observed {
    /// Reads answered from a stored entry (a value or a negative entry).
    pub hits: Vec<Use>,
    /// Values computed (`get_or_compute*`) or output rendered (`get_or_render`).
    pub computed: Vec<Use>,
}

impl Observed {
    /// Whether some read of bin `bin` with a key starting with `prefix` was a hit.
    pub fn hit(&self, bin: &str, prefix: &str) -> bool {
        self.hits
            .iter()
            .any(|(found, key)| found == bin && key.starts_with(prefix))
    }
}

tokio::task_local! {
    static OBSERVED: RefCell<Observed>;
}

/// Run `work`, noting what the cache does for it from this task (tasks it spawns are not
/// observed).
pub async fn observe<F: Future>(work: F) -> (F::Output, Observed) {
    OBSERVED
        .scope(RefCell::new(Observed::default()), async {
            let output = work.await;
            (output, OBSERVED.with(|observed| observed.borrow().clone()))
        })
        .await
}

pub(crate) fn hit(bin: &str, key: &str) {
    let _ = OBSERVED.try_with(|observed| {
        observed
            .borrow_mut()
            .hits
            .push((bin.to_owned(), key.to_owned()));
    });
}

pub(crate) fn computed(bin: &str, key: &str) {
    let _ = OBSERVED.try_with(|observed| {
        observed
            .borrow_mut()
            .computed
            .push((bin.to_owned(), key.to_owned()));
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use corlith_core::Identifier;

    use super::*;
    use crate::{Cache, Computed, ManualClock, MemoryBackend, MemoryLimits};

    #[tokio::test]
    async fn a_task_sees_its_own_hits_and_computations() {
        let clock = ManualClock::fixed();
        let cache = Cache::new(
            Arc::new(MemoryBackend::new(MemoryLimits::default(), clock.clone())),
            clock,
        );
        let bin = cache.bin(Identifier::new("probe").expect("name"));
        let read = || async {
            bin.get_or_compute_json("k", || async { Ok(Computed::value(1_u8, Vec::new())) })
                .await
                .expect("read")
        };
        let (first, observed) = observe(read()).await;
        assert_eq!(first, Some(1));
        assert_eq!(observed.computed, [("probe".to_owned(), "k".to_owned())]);
        assert!(observed.hits.is_empty());
        let (_, observed) = observe(read()).await;
        assert!(observed.computed.is_empty());
        assert!(observed.hit("probe", "k"));
        assert!(!observed.hit("other", "k"));
        // Outside `observe`, nothing is noted and nothing fails.
        assert_eq!(read().await, Some(1));
    }
}
