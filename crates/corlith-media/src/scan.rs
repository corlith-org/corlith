//! The scan hook point: where an antivirus or content scanner plugs in. No engine is
//! bundled.
//!
//! Two ways in, both run on every upload after validation and before anything is stored:
//!
//! * a native [`Scanner`] (a module wrapping e.g. a local daemon), which gets the file's
//!   bytes on disk;
//! * the [`HOOK_SCAN`] hook on the hook bus, whose handlers see the file's metadata (not
//!   its bytes) and may veto it.
//!
//! Verdicts are monotonic: every hook handler receives the same subject (they are not
//! chained, so none sees or can overwrite another's answer), and the upload is accepted
//! only if every one answers `clean`. Both fail closed: a scanner error, a handler error,
//! a missing verdict or a closed hook bus refuses the upload.

use std::fmt::Debug;
use std::path::Path;

use async_trait::async_trait;
use corlith_core::{Error, HookBus, Result, msg};
use serde_json::{Value, json};

/// The hook fired for every upload: payload `{"sha256", "mime", "size", "verdict": "clean"}`
/// — what the content is, never who uploaded it or what they called it (the hook is open to
/// plugins, which are given no account or file data otherwise). Each handler replies for
/// itself: `"verdict": "clean"` accepts, `"verdict": "infected"` (with an optional
/// `"reason"`) refuses, anything else refuses, and so does a handler that fails. The kernel
/// classifies this hook as a veto for plugins (every handler sees the original payload, a
/// failure refuses), never as a filter chain.
pub const HOOK_SCAN: &str = "file.scan";

/// What a scanner sees.
#[derive(Debug, Clone, Copy)]
pub struct ScanSubject<'a> {
    /// The uploaded bytes, as received (before image normalisation).
    pub path: &'a Path,
    pub mime: &'a str,
    pub size: u64,
    pub sha256: &'a str,
    pub filename: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanVerdict {
    Clean,
    /// Refused, with a reason for the uploader.
    Infected(String),
}

/// A native content scanner.
#[async_trait]
pub trait Scanner: Send + Sync + Debug {
    async fn scan(&self, subject: &ScanSubject<'_>) -> Result<ScanVerdict>;
}

fn refused(reason: &str) -> Error {
    Error::invalid("file", msg!("media-scan-refused", reason = reason))
}

/// Run the native scanner (if any) and the hook. `Ok(())` only if every one says clean.
pub(crate) async fn run(
    scanner: Option<&dyn Scanner>,
    hooks: Option<&HookBus>,
    subject: &ScanSubject<'_>,
) -> Result<()> {
    if let Some(scanner) = scanner {
        match scanner.scan(subject).await {
            Ok(ScanVerdict::Clean) => {}
            Ok(ScanVerdict::Infected(reason)) => return Err(refused(&reason)),
            Err(error) => {
                tracing::warn!(%error, "the content scanner failed; refusing the upload");
                return Err(refused("the scanner is unavailable"));
            }
        }
    }
    let Some(hooks) = hooks else {
        return Ok(());
    };
    // One reading of the bus (forty-seventh review AN1): a closed bus has dropped its handlers,
    // and answers an error, never "nobody objects".
    match hooks.idle([HOOK_SCAN]) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(_) => return Err(refused("the scanner is unavailable")),
    }
    let payload = json!({
        "sha256": subject.sha256,
        "mime": subject.mime,
        "size": subject.size,
        "verdict": "clean",
    });
    // Every handler sees the same subject and answers for itself: none sees, and so none
    // can overwrite, another's verdict. Any refusal wins; any failure refuses.
    // The bus's own check (forty-fourth review AK1): a closed bus — also one closed after the
    // handlers were seen — answers an error, never "no verdict".
    let Ok(outcomes) = hooks.dispatch_checked(HOOK_SCAN, &payload).await else {
        return Err(refused("the scanner is unavailable"));
    };
    if outcomes.is_empty() {
        // Removed (a plugin disabled) after they were seen: no scanner answered.
        return Err(refused("the scanner is unavailable"));
    }
    let mut refusal = None;
    for outcome in outcomes {
        let verdict = match outcome.result {
            Ok(reply) => verdict(&reply),
            Err(error) => {
                tracing::warn!(%error, provider = %outcome.provider, "a file.scan handler failed; refusing the upload");
                Err(refused("the scanner is unavailable"))
            }
        };
        if let Err(error) = verdict {
            refusal.get_or_insert(error);
        }
    }
    refusal.map_or(Ok(()), Err)
}

/// One handler's reply: `clean`, or why not.
fn verdict(reply: &Value) -> Result<()> {
    match reply.get("verdict").and_then(Value::as_str) {
        Some("clean") => Ok(()),
        Some("infected") => Err(refused(
            reply
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("infected"),
        )),
        _ => Err(refused("the scanner gave no verdict")),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use corlith_core::handler_fn;

    use super::*;

    fn subject() -> ScanSubject<'static> {
        ScanSubject {
            path: Path::new("upload"),
            mime: "text/plain",
            size: 1,
            sha256: "00",
            filename: "a.txt",
        }
    }

    /// Forty-seventh review AN1 (exploit): the scan asked whether the bus was closed, then
    /// whether a handler was there; a bus closing between the two (on another thread: there is
    /// no await between them) had no handler any more and the upload was accepted unseen. Here a
    /// refusing handler is registered and the bus closes at any moment around the scan: whatever
    /// the order, no scan ever accepts. The other direction: on an open bus without a handler the
    /// scan accepts.
    #[test]
    fn a_bus_closing_around_a_scan_never_accepts() {
        const ROUNDS: usize = 20_000;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let empty = HookBus::new();
        runtime
            .block_on(run(None, Some(&empty), &subject()))
            .expect("no scanner, an open bus: accepted");
        let buses: Arc<Vec<HookBus>> = Arc::new((0..ROUNDS).map(|_| HookBus::new()).collect());
        for bus in buses.iter() {
            bus.register(
                HOOK_SCAN,
                "scanner",
                0,
                handler_fn(|_| async { Ok(json!({ "verdict": "infected" })) }),
            );
        }
        let together = Arc::new(Barrier::new(2));
        let closer = {
            let (buses, together) = (Arc::clone(&buses), Arc::clone(&together));
            std::thread::spawn(move || {
                for (round, bus) in buses.iter().enumerate() {
                    together.wait();
                    for _ in 0..round % 64 {
                        std::hint::spin_loop();
                    }
                    bus.close();
                }
            })
        };
        let mut accepted = 0;
        for bus in buses.iter() {
            together.wait();
            if runtime.block_on(run(None, Some(bus), &subject())).is_ok() {
                accepted += 1;
            }
        }
        closer.join().expect("the closing thread");
        assert_eq!(accepted, 0, "uploads accepted that no scanner saw");
    }
}
