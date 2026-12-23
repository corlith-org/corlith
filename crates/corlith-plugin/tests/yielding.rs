//! A guest that never stops, in the middle of a hook chain on the only thread there is: what else
//! runs there goes on (timers, as I/O, need the executor's driver), the guest ends by its own
//! limit, and the rest of its chain is still asked. The runtime's own test has a guest called
//! directly (`runtime::tests::endless_guests_leave_the_executor_to_others`).

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Fixture, id, minimal, test_limits, wasm};
use corlith_plugin::Limits;
use serde_json::json;

const LIMIT: Duration = Duration::from_secs(5);

#[tokio::test(flavor = "current_thread")]
async fn an_endless_guest_in_a_hook_chain_leaves_the_executor_to_others() {
    for chains in [1, 3] {
        let fixture = Fixture::new();
        let limits = Limits {
            timeout: LIMIT,
            fuel: u64::MAX,
            ..test_limits()
        };
        let manager = Arc::new(fixture.manager_with(limits).await);
        for (name, guest) in [
            ("before", "hello"),
            ("endless", "hostile"),
            ("after", "hello"),
        ] {
            let manifest = minimal(name, "1.0.0", &[]);
            fixture
                .install_enabled(&manager, &manifest, wasm(guest), &["log", "kv"])
                .await;
        }
        let aside = minimal("aside", "1.0.0", &[]).replace("page.props", "aside.ping");
        fixture
            .install_enabled(&manager, &aside, wasm("hello"), &["log", "kv"])
            .await;
        let asked = |plugin: &str| fixture.host.calls_by(plugin).len();
        let (before, after) = (asked("before"), asked("after"));

        let started = Instant::now();
        let mut pages = tokio::task::JoinSet::new();
        for _ in 0..chains {
            let hooks = fixture.hooks.clone();
            pages.spawn(async move { hooks.filter("page.props", json!({ "spin": true })).await });
        }
        while asked("before") < before + chains {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let measured = Instant::now();
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let timers = measured.elapsed();
        manager
            .call_hook(&id("aside"), "aside.ping", json!({}))
            .await
            .expect("another guest answers");
        let others = started.elapsed();
        eprintln!("{chains} chains: 20 timers {timers:?}, all else done after {others:?}");
        assert!(others < LIMIT, "{chains}: held up for {others:?}");
        assert!(timers < Duration::from_secs(2), "{chains}: {timers:?}");
        // All that while the chain stood in its middle.
        assert_eq!(asked("after"), after, "{chains}");
        assert!(pages.try_join_next().is_none(), "{chains}");

        while let Some(page) = pages.join_next().await {
            let props = page.expect("joined");
            assert_eq!(props["hello"], "Hello, world!", "{props}");
        }
        let took = started.elapsed();
        assert!(took >= LIMIT && took < LIMIT * 3, "{chains}: {took:?}");
        assert_eq!(asked("after"), after + chains, "{chains}");
    }
}
