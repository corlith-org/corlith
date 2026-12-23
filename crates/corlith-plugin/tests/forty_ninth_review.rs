//! The forty-ninth review (docs/security/reviews): what a plugin takes from others by waiting in
//! the host. Each test asserts what should hold; without the fix of its finding it fails.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{Fixture, id, minimal, test_limits, wasm};
use corlith_core::{Identifier, Result};
use corlith_plugin::capability::HostName;
use corlith_plugin::testing::MemoryHost;
use corlith_plugin::{
    Host, JsonFileStateStore, Limits, LogLevel, OutboundRequest, OutboundResponse, PluginManager,
    PluginServices, Runtime,
};
use serde_json::{Value, json};

/// A host whose store is slow, or busy, for the plugins `slow` and `slow_too` alone: a heavy query
/// of their own, or their own row's lock.
struct Uneven {
    inner: Arc<MemoryHost>,
    /// What each `kv` call of `slow` waits.
    waits: Duration,
    /// What each `kv` call of `slow` computes in the host, on the caller's thread.
    computes: Duration,
}

impl Uneven {
    async fn work(&self, plugin: &Identifier) {
        if !plugin.as_str().starts_with("slow") {
            return;
        }
        let started = Instant::now();
        while started.elapsed() < self.computes {
            std::hint::spin_loop();
        }
        if !self.waits.is_zero() {
            // As a database does that is told how long the call has; not so for the `deaf` ones:
            // MySQL's writes, and whatever else is not told.
            let left =
                corlith_core::deadline::time_left().filter(|_| !plugin.as_str().contains("deaf"));
            let waits = left.map_or(self.waits, |left| left.min(self.waits));
            tokio::time::sleep(waits).await;
        }
    }
}

#[async_trait]
impl Host for Uneven {
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.inner.log(plugin, level, message).await;
    }
    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        self.work(plugin).await;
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
    manager: Arc<PluginManager>,
}

/// `slow` and the like, and `innocent`, all the hello guest: one read of the store in each call. `guard`, the
/// hostile guest's spy: with a `receipt`, two writes one after another.
async fn site(waits: Duration, computes: Duration, limits: Limits) -> Site {
    let fixture = Fixture::new();
    let services = PluginServices {
        runtime: Runtime::shared().expect("runtime"),
        host: Arc::new(Uneven {
            inner: fixture.host.clone(),
            waits,
            computes,
        }),
        hooks: fixture.hooks.clone(),
        permissions: fixture.permissions.clone(),
        state: Arc::new(JsonFileStateStore::new(
            fixture.root.path().join("plugins.json"),
        )),
    };
    let manager = PluginManager::open_with_limits(&fixture.settings(), limits, services)
        .await
        .expect("manager opens");
    for name in ["slow", "slow_too", "slow_deaf", "slow_deaf_too", "innocent"] {
        let manifest = minimal(name, "1.0.0", &[]);
        fixture
            .install_enabled(&manager, &manifest, wasm("hello"), &["log", "kv"])
            .await;
    }
    let guard = minimal("guard", "1.0.0", &[]).replace("page.props", "guard.work");
    fixture
        .install_enabled(&manager, &guard, wasm("hostile"), &["log", "kv"])
        .await;
    Site {
        _fixture: fixture,
        manager: Arc::new(manager),
    }
}

async fn draw(manager: &PluginManager, plugin: &str, class: &str) -> Result<Value> {
    let payload = json!({ "principal_class": class });
    manager.call_hook(&id(plugin), "page.props", payload).await
}

/// `callers` callers that call `slow` for `class` again and again until the flag is set.
fn keep_calling(
    site: &Site,
    callers: usize,
    class: &'static str,
) -> (Arc<AtomicBool>, tokio::task::JoinSet<()>) {
    let over = Arc::new(AtomicBool::new(false));
    let mut calls = tokio::task::JoinSet::new();
    for _ in 0..callers {
        let (over, manager) = (Arc::clone(&over), Arc::clone(&site.manager));
        calls.spawn(async move {
            while !over.load(Ordering::SeqCst) {
                if draw(&manager, "slow", class).await.is_err() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        });
    }
    (over, calls)
}

/// Ten calls of `plugin` for `class` while `callers` callers keep `slow` busy for `load`, each of
/// its calls waiting `waits` in the store: all are served.
async fn served_beside(
    (load, callers, waits): (&'static str, usize, Duration),
    (plugin, hook, class): (&str, &str, &str),
    limits: Limits,
) {
    let site = site(waits, Duration::ZERO, limits).await;
    let call = async |n: u32| {
        let payload = json!({ "principal_class": class, "receipt": n });
        site.manager.call_hook(&id(plugin), hook, payload).await
    };
    call(0).await.expect("served alone");
    let (over, mut calls) = keep_calling(&site, callers, load);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut failed = Vec::new();
    for n in 1..=10 {
        if let Err(error) = call(n).await {
            failed.push(error.to_string());
        }
    }
    let stats = |name: &str| site.manager.admission_stats(&id(name)).expect("stats");
    let (innocent, slow) = (stats(plugin), stats("slow"));
    over.store(true, Ordering::SeqCst);
    while calls.join_next().await.is_some() {}
    eprintln!("{load} against {class}: {plugin} {innocent:?}\nslow {slow:?}\n{failed:#?}");
    assert!(
        failed.is_empty(),
        "{} of 10 calls of a plugin that did nothing wrong failed: {}",
        failed.len(),
        failed[0]
    );
}

/// Eight callers, as many as the gate of one plugin lets run, whose calls each read once for 0.4
/// seconds: with two turns a read waits for some 1.6 seconds, so each of their calls ends in time.
const STEADY: (usize, Duration) = (8, Duration::from_millis(400));

/// What an innocent plugin sees beside one that keeps the turns of a class busy: nothing. When
/// turns were first come, first served and free of charge, its calls that need more than one ran
/// into their deadline, which counted as its own fault.
#[tokio::test(flavor = "multi_thread")]
async fn ap1_a_plugins_slow_store_never_fails_another_plugin() {
    let load = ("anonymous", STEADY.0, STEADY.1);
    let guard = ("guard", "guard.work", "anonymous");
    served_beside(load, guard, Limits::default()).await;
}

/// The same for administrators, by calls made for the system, which share their class.
#[tokio::test(flavor = "multi_thread")]
async fn ap1_a_plugins_work_for_the_system_never_fails_an_administrators_call() {
    let load = ("system", STEADY.0, STEADY.1);
    let guard = ("guard", "guard.work", "administrator");
    served_beside(load, guard, Limits::default()).await;
}

/// The control of both: with a turn for everybody the same load fails nobody, so it is the turns
/// that do it, not the machine.
#[tokio::test(flavor = "multi_thread")]
async fn ap1_with_turns_to_spare_the_same_load_fails_nobody() {
    let limits = Limits {
        max_database_calls: 256,
        ..Limits::default()
    };
    let load = ("anonymous", STEADY.0, STEADY.1);
    let guard = ("guard", "guard.work", "anonymous");
    served_beside(load, guard, limits).await;
}

/// What the host computes for a plugin is the processor's time all the same.
#[tokio::test(flavor = "multi_thread")]
async fn ap2_what_the_host_computes_for_a_plugin_is_charged() {
    let limits = Limits {
        call_budget: Duration::from_secs(1),
        call_budget_interval: Duration::from_secs(3_600),
        ..test_limits()
    };
    let site = site(Duration::ZERO, Duration::from_millis(100), limits).await;
    let mut served = 0;
    while served < 20 && draw(&site.manager, "slow", "anonymous").await.is_ok() {
        served += 1;
    }
    assert!(
        served < 20,
        "two seconds of the processor on a budget of 0.4 seconds"
    );
}

/// "A quarter for each class" with fewer than five connections: every class still gets one turn
/// of its own, but there are fewer than four in all.
#[tokio::test(flavor = "multi_thread")]
async fn ap4_with_four_connections_an_administrator_has_a_turn() {
    let limits = Limits::default().sharing_connections(4);
    let site = site(Duration::from_millis(1_500), Duration::ZERO, limits).await;
    let mut calls = Vec::new();
    for class in ["anonymous", "unattributed", "authenticated"] {
        let manager = Arc::clone(&site.manager);
        calls.push(tokio::spawn(async move {
            // An unknown class counts as anonymous; no class at all is unattributed.
            let payload = match class {
                "unattributed" => json!({}),
                class => json!({ "principal_class": class }),
            };
            manager.call_hook(&id("slow"), "page.props", payload).await
        }));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = Instant::now();
    draw(&site.manager, "innocent", "administrator")
        .await
        .expect("served");
    let waited = started.elapsed();
    for call in calls {
        call.await.expect("joined").expect("served");
    }
    assert!(waited < Duration::from_millis(500), "{waited:?}");
}

// The second part of the review: the fixes of AP1 to AP6. Tests of open findings are ignored.

/// AP1 again with statements that take more than half a call's time, and callers in the queue.
#[tokio::test(flavor = "multi_thread")]
async fn ap1_nor_do_statements_of_more_than_half_a_calls_time() {
    let load = ("anonymous", 4, Duration::from_millis(1_300));
    let guard = ("guard", "guard.work", "anonymous");
    served_beside(load, guard, Limits::default()).await;
}

/// Eight calls of `guard`, one after another, that each use the store once and then sleep past
/// their deadline, while `accomplices` callers keep `slow` at the database.
async fn wasted_calls(accomplices: usize) -> (Vec<String>, corlith_plugin::AdmissionStats) {
    let limits = Limits {
        // Not what this is about.
        call_budget: Duration::from_secs(600),
        ..Limits::default()
    };
    let site = site(Duration::from_millis(900), Duration::ZERO, limits).await;
    let (over, mut calls) = keep_calling(&site, accomplices, "anonymous");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (guard, mut errors) = (id("guard"), Vec::new());
    for _ in 0..8 {
        let payload = json!({ "principal_class": "anonymous", "sleep_after_ms": 60_000 });
        let called = site.manager.call_hook(&guard, "guard.work", payload);
        errors.push(called.await.expect_err("sleeps too long").to_string());
    }
    let stats = site.manager.admission_stats(&guard).expect("stats");
    over.store(true, Ordering::SeqCst);
    while calls.join_next().await.is_some() {}
    eprintln!("{accomplices} accomplices: {stats:?}\n{errors:#?}");
    (errors, stats)
}

/// The control: alone such a plugin is suspended after five faults.
#[tokio::test(flavor = "multi_thread")]
async fn ap7_a_plugin_that_wastes_its_time_is_suspended() {
    let (_, stats) = wasted_calls(0).await;
    assert_eq!(stats.refused_suspended, 3, "{stats:?}");
}

/// A moment in the queue does not excuse a call that wasted the rest of its time itself.
#[tokio::test(flavor = "multi_thread")]
async fn ap7_an_accomplice_never_keeps_a_breaker_closed() {
    let (errors, stats) = wasted_calls(2).await;
    assert!(stats.refused_suspended > 0, "{stats:?} {errors:#?}");
}

/// Waiting for one's own calls is not waiting behind others because another plugin was served in
/// between.
#[tokio::test(flavor = "multi_thread")]
async fn ap7_a_plugins_own_queue_is_not_other_plugins_doing() {
    let site = site(
        Duration::from_millis(1_500),
        Duration::ZERO,
        Limits::default(),
    )
    .await;
    let mut own = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let manager = Arc::clone(&site.manager);
        own.spawn(async move { draw(&manager, "slow", "anonymous").await });
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    // One read of a store that answers it at once.
    draw(&site.manager, "innocent", "anonymous")
        .await
        .expect("served");
    let mut excused = 0;
    while let Some(call) = own.join_next().await {
        if let Err(error) = call.expect("joined") {
            eprintln!("{error}");
            excused += u32::from(error.to_string().contains("behind other plugins"));
        }
    }
    assert_eq!(excused, 0, "calls that waited for their own plugin's");
}

/// Statements that `holders` left behind, for as long as the database lets them wait (here eight
/// seconds), and an anonymous call of another plugin meanwhile.
async fn beside_what_was_left_behind(holders: &[&'static str]) {
    let site = site(Duration::from_secs(8), Duration::ZERO, Limits::default()).await;
    let mut calls = tokio::task::JoinSet::new();
    for class in ["anonymous", "unattributed", "authenticated", "system"] {
        for holder in holders {
            let (manager, holder) = (Arc::clone(&site.manager), *holder);
            calls.spawn(async move {
                let payload = match class {
                    "unattributed" => json!({}),
                    class => json!({ "principal_class": class }),
                };
                manager.call_hook(&id(holder), "page.props", payload).await
            });
        }
    }
    while let Some(call) = calls.join_next().await {
        call.expect("joined")
            .expect_err("longer than a call may take");
    }
    let started = Instant::now();
    let served = draw(&site.manager, "innocent", "anonymous").await;
    eprintln!("{holders:?}: {:?} {served:?}", started.elapsed());
    served.expect("another plugin is served");
}

/// The control: one plugin leaves turns for others.
#[tokio::test(flavor = "multi_thread")]
async fn ap8_what_one_plugin_left_behind_fails_nobody() {
    beside_what_was_left_behind(&["slow"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ap8_what_two_plugins_left_behind_fails_nobody() {
    beside_what_was_left_behind(&["slow", "slow_too"]).await;
}

// The third part of the review: the fixes of AP7 to AP9.

/// The same two for a store that does not keep to the time it is told: what bounds one plugin
/// there is its share of the turns alone.
#[tokio::test(flavor = "multi_thread")]
async fn ap8_on_a_deaf_database_one_plugin_still_fails_nobody() {
    beside_what_was_left_behind(&["slow_deaf"]).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "AP8: open for statements the database is not told to end"]
async fn ap8_on_a_deaf_database_nor_do_two_plugins() {
    beside_what_was_left_behind(&["slow_deaf", "slow_deaf_too"]).await;
}

/// `callers` callers that call `hook` of `plugin` with `payload` until the set is dropped.
fn load(
    site: &Site,
    calls: &mut tokio::task::JoinSet<()>,
    callers: usize,
    (plugin, hook, payload): (&'static str, &'static str, Value),
) {
    for _ in 0..callers {
        let (manager, payload) = (Arc::clone(&site.manager), payload.clone());
        calls.spawn(async move {
            loop {
                let called = manager.call_hook(&id(plugin), hook, payload.clone()).await;
                if called.is_err() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        });
    }
}

/// How ten calls of `guard`, each with two uses of the store, end beside what `site` is doing.
async fn ten_calls(site: &Site) -> Vec<String> {
    let (guard, mut failed) = (id("guard"), Vec::new());
    for n in 1..=10 {
        let payload = json!({ "principal_class": "anonymous", "receipt": n });
        let called = site.manager.call_hook(&guard, "guard.work", payload);
        if let Err(error) = called.await {
            failed.push(error.to_string());
        }
    }
    for name in ["slow", "slow_too", "guard"] {
        let stats = site.manager.admission_stats(&id(name)).expect("stats");
        eprintln!("{name} {stats:?}");
    }
    failed
}

/// Two plugins hold one turn each, all a class has: the turn kept for a call that goes on is kept
/// from a plugin's second, not from another plugin's first.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "AP10: open"]
async fn ap10_two_slow_plugins_never_fail_a_third() {
    let site = site(
        Duration::from_millis(1_300),
        Duration::ZERO,
        Limits::default(),
    )
    .await;
    let mut calls = tokio::task::JoinSet::new();
    let anonymous = json!({ "principal_class": "anonymous" });
    for plugin in ["slow", "slow_too"] {
        load(
            &site,
            &mut calls,
            2,
            (plugin, "page.props", anonymous.clone()),
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let failed = ten_calls(&site).await;
    assert!(failed.is_empty(), "{} of 10: {failed:#?}", failed.len());
}

/// A plugin whose calls use the store once and then only stay keeps others from a second turn at
/// most: whoever holds none is served.
#[tokio::test(flavor = "multi_thread")]
async fn ap10_calls_that_only_stay_fail_nobody() {
    let site = site(
        Duration::from_millis(400),
        Duration::ZERO,
        Limits::default(),
    )
    .await;
    let mut calls = tokio::task::JoinSet::new();
    let anonymous = json!({ "principal_class": "anonymous" });
    let stays = json!({ "principal_class": "anonymous", "sleep_after_ms": 1_500 });
    load(&site, &mut calls, 3, ("guard", "guard.work", stays));
    load(
        &site,
        &mut calls,
        2,
        ("slow", "page.props", anonymous.clone()),
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut failed = Vec::new();
    for _ in 0..20 {
        if let Err(error) = draw(&site.manager, "innocent", "anonymous").await {
            failed.push(error.to_string());
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The most an accomplice can do for a plugin that sleeps past its deadline: hold every turn for
/// nearly a whole call. How many calls are excused before the plugin is suspended.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "AP7: what is left"]
async fn ap7_an_accomplice_with_long_statements_keeps_no_breaker_closed() {
    let limits = Limits {
        call_budget: Duration::from_secs(600),
        ..Limits::default()
    };
    let site = site(Duration::from_millis(1_950), Duration::ZERO, limits).await;
    let mut calls = tokio::task::JoinSet::new();
    let anonymous = json!({ "principal_class": "anonymous" });
    load(&site, &mut calls, 2, ("slow", "page.props", anonymous));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    let (guard, mut ran) = (id("guard"), 0);
    while started.elapsed() < Duration::from_secs(75) {
        let payload = json!({ "principal_class": "anonymous", "sleep_after_ms": 60_000 });
        let called = site.manager.call_hook(&guard, "guard.work", payload);
        let error = called.await.expect_err("sleeps too long").to_string();
        eprintln!("{:?} {error}", started.elapsed());
        if error.contains("suspended") {
            break;
        }
        ran += 1;
    }
    assert!(ran <= 5, "{ran} calls ran");
}

/// AP11: a hook that runs within another plugin's call is told its own time, not what its caller has
/// left: a statement cut off for that would be put down to it.
#[tokio::test(flavor = "multi_thread")]
async fn ap11_a_hook_keeps_its_own_time_within_a_callers() {
    let takes = Duration::from_millis(400);
    let site = site(takes, Duration::ZERO, Limits::default()).await;
    let started = Instant::now();
    let caller = started + Duration::from_millis(100);
    let hook = draw(&site.manager, "slow", "anonymous");
    let answer = corlith_core::deadline::within(caller, hook).await;
    answer.expect("answers");
    assert!(started.elapsed() >= takes, "its statement was cut off");
}
