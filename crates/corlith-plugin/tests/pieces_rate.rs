//! How much a simple package draws for anonymous visitors. A measurement, not a check: run it by
//! hand on a quiet machine, `cargo test --release -p corlith-plugin --test pieces_rate --
//! --ignored --nocapture`; docs/plugins/authoring.md has the figures.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::{Fixture, id, manifest, wasm};
use corlith_plugin::Limits;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement of twenty seconds for each delay"]
async fn pieces_a_second() {
    for delay in [0, 5, 25] {
        let fixture = Fixture::new();
        let manager = Arc::new(fixture.manager_with(Limits::default()).await);
        let hello = manifest("hello");
        fixture
            .install_enabled(&manager, &hello, wasm("hello"), &["log", "kv"])
            .await;
        fixture.host.set_kv_delay(Duration::from_millis(delay));
        let (drawn, refused) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let end = Instant::now() + Duration::from_secs(20);
        let mut visitors = tokio::task::JoinSet::new();
        for _ in 0..8 {
            let (manager, drawn, refused) = (manager.clone(), drawn.clone(), refused.clone());
            visitors.spawn(async move {
                while Instant::now() < end {
                    let page = json!({ "principal_class": "anonymous" });
                    match manager.call_hook(&id("hello"), "page.props", page).await {
                        Ok(_) => drawn.fetch_add(1, Ordering::Relaxed),
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                            refused.fetch_add(1, Ordering::Relaxed)
                        }
                    };
                }
            });
        }
        while visitors.join_next().await.is_some() {}
        eprintln!(
            "store answers in {delay} ms: {} pieces a second, {} refused",
            drawn.load(Ordering::Relaxed) / 20,
            refused.load(Ordering::Relaxed)
        );
    }
}
