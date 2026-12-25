//! What a plugin's call waits for in the host is not charged to it, and still takes nothing from
//! anybody else (`corlith_plugin::admission`, "Waiting"): no running slot, not every database
//! connection, and nothing of another class of principal.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{Fixture, id, manifest, minimal, test_limits, wasm, with_capabilities};
use corlith_core::{Identifier, Result};
use corlith_plugin::capability::HostName;
use corlith_plugin::testing::MemoryHost;
use corlith_plugin::{
    Host, JsonFileStateStore, Limits, LogLevel, OutboundRequest, OutboundResponse, PluginManager,
    PluginServices, Runtime,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

/// A host whose store takes `delay` for each value read; with `one_by_one`, the next read waits
/// for the one before, as writers of one row do.
struct SlowHost {
    inner: Arc<MemoryHost>,
    delay: Duration,
    one_by_one: bool,
    row: Mutex<()>,
    /// Reads at once: now, and the most there were. Each stands for a connection.
    now: AtomicUsize,
    most: AtomicUsize,
}

struct Counted<'a>(&'a AtomicUsize);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl Host for SlowHost {
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.inner.log(plugin, level, message).await;
    }
    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        let _counted = Counted(&self.now);
        self.most.fetch_max(now, Ordering::SeqCst);
        let _row = match self.one_by_one {
            true => Some(self.row.lock().await),
            false => None,
        };
        tokio::time::sleep(self.delay).await;
        self.inner.kv_get(plugin, key).await
    }
    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()> {
        self.inner.kv_set(plugin, key, value).await
    }
    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()> {
        self.inner.kv_delete(plugin, key).await
    }
    async fn kv_list(
        &self,
        plugin: &Identifier,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.inner.kv_list(plugin, prefix, limit).await
    }
    async fn entity_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>> {
        self.inner.entity_get(plugin, entity_type, id).await
    }
    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        query: Value,
    ) -> Result<Value> {
        self.inner.entity_query(plugin, entity_type, query).await
    }
    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value> {
        tokio::time::sleep(self.delay).await;
        self.inner.entity_save(plugin, entity_type, entity).await
    }
    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()> {
        self.inner.entity_delete(plugin, entity_type, id).await
    }
    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>> {
        self.inner.config_get(plugin, key).await
    }
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.inner.resolve(host).await
    }
    async fn http_fetch(
        &self,
        plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.inner.http_fetch(plugin, request).await
    }
}

struct Site {
    _fixture: Fixture,
    host: Arc<SlowHost>,
    manager: Arc<PluginManager>,
}

/// `shop` (the hello guest: one read a call), `hostile`, and `quiet`, which asks the host for
/// nothing, on a store that takes `delay`.
async fn site(delay: Duration, one_by_one: bool, limits: Limits) -> Site {
    let fixture = Fixture::new();
    let host = Arc::new(SlowHost {
        inner: fixture.host.clone(),
        delay,
        one_by_one,
        row: Mutex::new(()),
        now: AtomicUsize::new(0),
        most: AtomicUsize::new(0),
    });
    let services = PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: host.clone(),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(JsonFileStateStore::new(
            fixture.root.path().join("plugins.json"),
        )),
    };
    let manager = PluginManager::open_with_limits(&fixture.settings(), limits, services)
        .await
        .expect("manager opens");
    let shop = minimal("shop", "1.0.0", &[]);
    fixture
        .install_enabled(&manager, &shop, wasm("hello"), &["log", "kv"])
        .await;
    // Hooks of its own are the only ones that no module has to describe.
    let may = ["log", "kv", "entity:write:content"];
    let hostile = with_capabilities(&manifest("hostile"), &may)
        + "\n[[hooks]]\nname = \"hostile.entity_save\"\n";
    fixture
        .install_enabled(&manager, &hostile, wasm("hostile"), &may)
        .await;
    let quiet = minimal("quiet", "1.0.0", &[]).replace("page.props", "quiet.ping");
    fixture
        .install_enabled(&manager, &quiet, wasm("hello"), &["log", "kv"])
        .await;
    Site {
        _fixture: fixture,
        host,
        manager: Arc::new(manager),
    }
}

impl Site {
    async fn save(&self, class: &str) -> Result<Value> {
        let payload = json!({ "principal_class": class, "entity": { "id": "1" } });
        self.manager
            .call_hook(&id("hostile"), "hostile.entity_save", payload)
            .await
    }

    async fn call(&self, plugin: &str, hook: &str, class: &str) -> Result<Value> {
        self.manager
            .call_hook(&id(plugin), hook, json!({ "principal_class": class }))
            .await
    }

    /// `count` calls at once that go on by themselves.
    fn begin(
        &self,
        count: usize,
        plugin: &'static str,
        hook: &'static str,
        class: &'static str,
    ) -> tokio::task::JoinSet<Result<Value>> {
        let mut calls = tokio::task::JoinSet::new();
        for _ in 0..count {
            let manager = Arc::clone(&self.manager);
            calls.spawn(async move {
                let payload = json!({ "principal_class": class });
                manager.call_hook(&id(plugin), hook, payload).await
            });
        }
        calls
    }

    fn refused_for_budget(&self, plugin: &str) -> u64 {
        let stats = self.manager.admission_stats(&id(plugin)).expect("stats");
        stats.refused_budget
    }
}

on_both_runtimes! {
    /// Twenty people order at once, each waiting for the one before: 1.2 seconds of a slow
    /// database for all, some 8 seconds of waiting added up, with 0.4 seconds to spend.
    async fn a_rush_on_a_slow_database_is_served() {
        let limits = Limits {
            call_budget: Duration::from_secs(1),
            call_budget_interval: Duration::from_secs(3_600),
            timeout: Duration::from_secs(30),
            ..test_limits()
        };
        let site = site(Duration::from_millis(60), true, limits).await;
        let mut orders = site.begin(20, "shop", "page.props", "anonymous");
        while let Some(order) = orders.join_next().await {
            order.expect("joined").expect("served");
        }
        assert_eq!(site.refused_for_budget("shop"), 0);
    }

    /// An administrator saves one thing after another on a slow machine: 2 seconds of waiting for
    /// the site, with 0.2 seconds to spend.
    async fn saving_on_a_slow_machine_is_not_the_plugins_time() {
        let limits = Limits {
            call_budget: Duration::from_secs(1),
            call_budget_interval: Duration::from_secs(3_600),
            ..test_limits()
        };
        let site = site(Duration::from_millis(250), false, limits).await;
        for _ in 0..8 {
            site.save("administrator").await.expect("saved");
        }
        assert_eq!(site.refused_for_budget("hostile"), 0);
    }

    /// But it is not free either: a plugin that keeps the site busy with saving is refused itself.
    async fn who_keeps_the_site_busy_with_saving_is_refused_itself() {
        let limits = Limits {
            database_budget: Duration::from_millis(300),
            database_budget_interval: Duration::from_secs(3_600),
            ..test_limits()
        };
        let site = site(Duration::from_millis(200), false, limits).await;
        let mut served = 0;
        let refused = loop {
            match site.save("anonymous").await {
                Ok(_) => served += 1,
                Err(error) => break error.to_string(),
            }
            assert!(served < 5, "0.6 seconds were never used up by saves of 0.2");
        };
        assert!(refused.contains("of time at the database"), "{refused}");
        site.save("administrator").await.expect("another class");
        site.call("shop", "page.props", "anonymous").await.expect("another plugin");
    }

    /// What a guest does itself is charged as before, and to its class of principal alone.
    async fn a_guest_that_burns_its_own_time_is_refused_for_its_class_only() {
        let limits = Limits {
            call_budget: Duration::from_secs(1),
            call_budget_interval: Duration::from_secs(3_600),
            timeout: Duration::from_millis(300),
            fuel: u64::MAX,
            breaker_threshold: 100,
            ..test_limits()
        };
        let site = site(Duration::ZERO, false, limits).await;
        let mut ran = 0;
        let refused = loop {
            let error = site.call("hostile", "hostile.loop", "anonymous").await.expect_err("never answers");
            if error.to_string().contains("budget") {
                break error;
            }
            assert!(error.to_string().contains("deadline exceeded"), "{error}");
            ran += 1;
            assert!(ran < 5, "0.4 seconds were never used up by calls of 0.3");
        };
        assert!(refused.to_string().contains("400 ms"), "{refused}");
        let others = site.call("hostile", "hostile.static", "administrator").await;
        others.expect("an administrator is served");
        site.call("shop", "page.props", "anonymous").await.expect("another plugin is served");
    }

    /// The attack of N4 and T4 by waiting alone: every call of the plugin waits as long as it may.
    async fn a_guest_that_only_waits_holds_neither_all_slots_nor_all_connections() {
        let limits = Limits {
            // One running slot in each lane.
            max_concurrent_calls: 6,
            max_database_calls: 4,
            timeout: Duration::from_secs(4),
            fuel: u64::MAX,
            ..test_limits()
        };
        let site = site(Duration::from_secs(2), false, limits).await;
        let mut waiting = Vec::new();
        for class in ["anonymous", "authenticated"] {
            waiting.push(site.begin(8, "hostile", "hostile.spam", class));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let started = Instant::now();
        // The slot of that lane is free though eight calls are in it, ...
        site.call("quiet", "quiet.ping", "anonymous").await.expect("runs");
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        // ... and an administrator's call has a connection of its own to wait for.
        site.call("shop", "page.props", "administrator").await.expect("answers");
        assert!(started.elapsed() < Duration::from_millis(3_500), "{:?}", started.elapsed());
        assert!(site.host.most.load(Ordering::SeqCst) <= 3, "one for each class");
        for mut calls in waiting {
            while let Some(call) = calls.join_next().await {
                call.expect("joined").expect_err("never answers");
            }
        }
    }

    /// Without a waiting place a call keeps its slot and pays for it: plugins that fill the
    /// places by waiting are bounded as they always were.
    async fn who_waits_in_a_running_slot_is_charged() {
        let limits = Limits {
            max_waiting_calls: 0,
            call_budget: Duration::from_secs(1),
            call_budget_interval: Duration::from_secs(3_600),
            ..test_limits()
        };
        let site = site(Duration::from_millis(250), false, limits).await;
        let mut served = 0;
        while let Ok(_answer) = site.call("shop", "page.props", "anonymous").await {
            served += 1;
            assert!(served < 5, "0.4 seconds were never used up by calls of 0.25");
        }
        assert!(site.refused_for_budget("shop") > 0);
    }

    /// Turns are not free: a plugin that is at the database all the time is refused itself, for
    /// its class of principal alone.
    async fn who_keeps_the_database_busy_is_refused_itself() {
        let limits = Limits {
            // Two turns for a class: 0.6 seconds.
            database_budget: Duration::from_millis(300),
            database_budget_interval: Duration::from_secs(3_600),
            ..test_limits()
        };
        let site = site(Duration::from_millis(200), false, limits).await;
        let mut served = 0;
        let refused = loop {
            match site.call("shop", "page.props", "anonymous").await {
                Ok(_) => served += 1,
                Err(error) => break error.to_string(),
            }
            assert!(served < 5, "0.6 seconds were never used up by reads of 0.2");
        };
        assert!(refused.contains("600 ms of time at the database"), "{refused}");
        site.call("shop", "page.props", "administrator").await.expect("another class");
        site.call("quiet", "quiet.ping", "anonymous").await.expect("another plugin");
    }

    /// Six calls run out of time, one more than a breaker bears, because another plugin holds
    /// both turns: the breaker stays closed.
    async fn waiting_behind_another_plugin_is_never_a_fault() {
        let limits = Limits {
            timeout: Duration::from_secs(1),
            fuel: u64::MAX,
            ..test_limits()
        };
        let site = site(Duration::from_millis(2_500), false, limits).await;
        let mut holding = site.begin(2, "hostile", "hostile.spam", "anonymous");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut waiting = site.begin(6, "shop", "page.props", "anonymous");
        while let Some(call) = waiting.join_next().await {
            let error = call.expect("joined").expect_err("no time is left").to_string();
            assert!(error.contains("behind other plugins"), "{error}");
            // It ran: a kept notification that ends like this is not given to it again.
            let failure = corlith_plugin::Failure::of(&corlith_core::Error::plugin(error.trim_start_matches("plugin error: ")));
            assert_eq!(failure, Some(corlith_plugin::Failure::Behind), "{error}");
        }
        let stats = site.manager.admission_stats(&id("shop")).expect("stats");
        assert!(stats.open_breakers.is_empty() && stats.refused_suspended == 0, "{stats:?}");
        while let Some(call) = holding.join_next().await {
            let error = call.expect("joined").expect_err("its own time").to_string();
            assert!(error.contains("deadline exceeded"), "{error}");
        }
    }
}
