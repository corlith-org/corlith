//! Hostile guests: every attack in `examples/plugins/hostile` must fail fast and cleanly,
//! never reach the host without the capability, and leave the sandbox usable for a
//! well-behaved plugin afterwards.

mod common;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use common::{Fixture, id, manifest, test_limits, wasm, with_capabilities};
use corlith_core::{Error, HookBus, Result};
use corlith_plugin::{
    Limits, OutboundResponse, PluginManager, PluginPrincipal, PluginRequest, Runtime,
    runtime::GUEST_CLOCK_RESOLUTION,
};
use serde_json::{Value, json};

/// Ceiling on how long any single hostile call may take, including scheduling noise.
const FAST: Duration = Duration::from_secs(5);

const HOSTILE_CAPS: &[&str] = &["log", "kv", "http:fetch:api.example.com"];

/// A manager with `hello` and `hostile` both installed and enabled.
async fn setup(limits: Limits, hostile_caps: &[&str]) -> (Fixture, PluginManager) {
    let fixture = Fixture::new();
    let manager = fixture.manager_with(limits).await;
    fixture
        .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
        .await;
    fixture
        .install_enabled(
            &manager,
            &with_capabilities(&manifest("hostile"), hostile_caps),
            wasm("hostile"),
            hostile_caps,
        )
        .await;
    (fixture, manager)
}

async fn attack(manager: &PluginManager, hook: &str, payload: Value) -> (Result<Value>, Duration) {
    let started = Instant::now();
    let result = manager.call_hook(&id("hostile"), hook, payload).await;
    (result, started.elapsed())
}

/// The failure must be a plugin error naming `cause`, and must have been fast.
fn assert_fails(result: Result<Value>, elapsed: Duration, cause: &str) {
    match result {
        Err(Error::Plugin(message)) => {
            assert!(
                message.contains(cause),
                "expected `{cause}`, got `{message}`"
            );
        }
        other => panic!("expected a plugin error ({cause}), got {other:?}"),
    }
    assert!(elapsed < FAST, "took {elapsed:?}");
}

/// A well-behaved plugin still works on the same runtime after the attack.
async fn assert_hello_still_works(fixture: &Fixture, manager: &PluginManager) {
    let result = manager
        .call_hook(&id("hello"), "page.props", json!({}))
        .await
        .expect("hello still answers");
    assert_eq!(result["hello"], "Hello, world!");
    let filtered = fixture.hooks.filter("page.props", json!({ "a": 1 })).await;
    assert_eq!(filtered["hello"], "Hello, world!");
}

on_both_runtimes! {
async fn infinite_loop_hits_the_deadline() {
    let limits = Limits {
        fuel: u64::MAX / 2,
        timeout: Duration::from_millis(300),
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.loop", json!(null)).await;
    assert_fails(result, elapsed, "deadline exceeded");
    assert!(elapsed >= Duration::from_millis(300), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(1_500), "{elapsed:?}");
    assert_hello_still_works(&fixture, &manager).await;
}

async fn deadline_bounds_time_spent_in_host_imports_and_wasi_sleeps() {
    let limits = Limits {
        timeout: Duration::from_millis(400),
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    // A guest blocking in WASI (`thread::sleep` polls a monotonic-clock pollable).
    let (result, elapsed) = attack(&manager, "hostile.sleep", json!(null)).await;
    assert_fails(result, elapsed, "deadline exceeded");
    assert!(elapsed < Duration::from_millis(1_500), "{elapsed:?}");

    // A host import that never finishes in time (hello reads kv in its hook).
    fixture.host.set_kv_delay(Duration::from_secs(60));
    let started = Instant::now();
    let result = manager
        .call_hook(&id("hello"), "page.props", json!({}))
        .await;
    assert_fails(result, started.elapsed(), "deadline exceeded");
    assert!(started.elapsed() < Duration::from_millis(1_500));
}

async fn import_spam_hits_the_host_call_limit() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.spam", json!(null)).await;
    assert_fails(result, elapsed, "host call limit");
    assert_eq!(
        fixture.host.calls_by("hostile").len(),
        test_limits().max_host_calls as usize
    );
    assert_hello_still_works(&fixture, &manager).await;
}

async fn a_spinning_guest_does_not_starve_other_calls() {
    // The default test runtime is single-threaded: the loop must yield for hello to run.
    let limits = Limits {
        fuel: u64::MAX / 2,
        timeout: Duration::from_millis(1_000),
        ..test_limits()
    };
    let (_fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let started = Instant::now();
    let spinning = attack(&manager, "hostile.loop", json!(null));
    let polite = async {
        let result = manager
            .call_hook(&id("hello"), "page.props", json!({}))
            .await;
        (result, started.elapsed())
    };
    let ((spin_result, _), (hello_result, hello_elapsed)) = tokio::join!(spinning, polite);
    assert!(spin_result.is_err());
    assert_eq!(hello_result.expect("hello")["hello"], "Hello, world!");
    assert!(
        hello_elapsed < Duration::from_millis(900),
        "hello waited {hello_elapsed:?} behind the spinning guest"
    );
}

async fn infinite_loop_runs_out_of_fuel() {
    let limits = Limits {
        fuel: 20_000_000,
        timeout: Duration::from_secs(30),
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.loop", json!(null)).await;
    assert_fails(result, elapsed, "out of fuel");
    assert_hello_still_works(&fixture, &manager).await;
}

async fn unbounded_allocation_hits_the_memory_limit() {
    let limits = Limits {
        max_memory_bytes: 16 * 1024 * 1024,
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.alloc", json!(null)).await;
    assert_fails(result, elapsed, "memory limit");
    assert_hello_still_works(&fixture, &manager).await;
}

async fn deep_recursion_overflows_the_wasm_stack() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    // Frames on the wasm stack: wasmtime's stack limit.
    let (result, elapsed) = attack(&manager, "hostile.recurse", json!(null)).await;
    assert_fails(result, elapsed, "stack overflow");
    // Frames on Rust's shadow stack in linear memory: it runs off the bottom of memory.
    let (result, elapsed) = attack(&manager, "hostile.recurse_shadow", json!(null)).await;
    assert_fails(
        result,
        elapsed,
        "trap: wasm trap: out of bounds memory access",
    );
    assert_hello_still_works(&fixture, &manager).await;
}

async fn panics_become_traps() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.panic", json!(null)).await;
    assert_fails(result, elapsed, "panicked");
    // Through the bus the failing handler is skipped and the value left unchanged.
    let bus: &HookBus = &fixture.hooks;
    assert_eq!(bus.filter("hostile.panic", json!(7)).await, json!(7));
    assert_hello_still_works(&fixture, &manager).await;
}

async fn oversized_payloads_are_refused_both_ways() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(
        &manager,
        "hostile.oversized",
        json!({ "bytes": 2 * 1024 * 1024 }),
    )
    .await;
    assert_fails(result, elapsed, "payload too large");
    // Just under the ceiling is fine.
    let (result, _) = attack(&manager, "hostile.oversized", json!({ "bytes": 1000 })).await;
    assert_eq!(
        result.expect("small payload").as_str().map(str::len),
        Some(1000)
    );
    // Inbound payloads are bounded too.
    let (result, elapsed) = attack(
        &manager,
        "hostile.static",
        json!("x".repeat(2 * 1024 * 1024)),
    )
    .await;
    assert_fails(result, elapsed, "payload too large");
    // And route responses.
    let started = Instant::now();
    let response = manager
        .handle_request(
            &id("hostile"),
            PluginRequest {
                method: "GET".into(),
                path: "oversized".into(),
                principal: PluginPrincipal {
                    user_id: Some("u".into()),
                    permissions: ["plugin.hostile.view".to_owned()].into(),
                },
                ..PluginRequest::default()
            },
        )
        .await;
    assert!(
        matches!(&response, Err(Error::Plugin(m)) if m.contains("payload too large")),
        "{response:?}"
    );
    assert!(started.elapsed() < FAST);
    assert_hello_still_works(&fixture, &manager).await;
}

async fn every_call_gets_a_fresh_instance() {
    let (_fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    for _ in 0..3 {
        let (result, _) = attack(&manager, "hostile.static", json!(null)).await;
        assert_eq!(result.expect("counts"), json!(1));
    }
}

async fn undeclared_capabilities_are_denied_before_the_host() {
    let (fixture, manager) = setup(test_limits(), &["log"]).await;
    let (result, elapsed) = attack(&manager, "hostile.undeclared", json!(null)).await;
    assert!(elapsed < FAST);
    let report = result.expect("guest reports what it saw");
    for import in [
        "entity_get",
        "entity_query",
        "entity_save",
        "entity_delete",
        "config_get",
        "http_fetch",
        "kv_get",
    ] {
        assert_eq!(
            report[import],
            json!({ "err": "capability_denied" }),
            "{import}: {report}"
        );
    }
    assert_eq!(report["log"], json!({ "ok": null }));
    // Only the granted `log` call reached the host.
    let calls: Vec<String> = fixture
        .host
        .calls_by("hostile")
        .into_iter()
        .map(|call| call.operation)
        .collect();
    assert_eq!(calls, ["log"]);
    assert_hello_still_works(&fixture, &manager).await;
}

async fn wasi_gives_no_filesystem_environment_or_network() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.wasi", json!(null)).await;
    assert!(elapsed < FAST);
    let report = result.expect("guest reports what it saw");
    for probe in [
        "read_dir_root",
        "read_dir_dot",
        "read_file",
        "write_file",
        "tcp_connect",
        "tcp_listen",
        "udp_bind",
        "dns_lookup",
    ] {
        assert!(
            report[probe].get("err").is_some(),
            "{probe} unexpectedly succeeded: {report}"
        );
    }
    // wasi-libc reports a virtual cwd of `/` without consulting the host; it grants nothing
    // (`read_dir_dot` above fails).
    assert!(
        report["cwd"] == json!({ "ok": "\"/\"" }) || report["cwd"].get("err").is_some(),
        "{report}"
    );
    assert_eq!(report["env_vars"], json!([]), "{report}");
    assert_eq!(report["args"], json!([]), "{report}");
    assert!(fixture.host.calls_by("hostile").is_empty());
    eprintln!("wasi probe report: {report}");
    assert_hello_still_works(&fixture, &manager).await;
}

async fn kv_keys_cannot_escape_the_namespace() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    // Give hello some data first.
    let principal = PluginPrincipal {
        user_id: Some("u".into()),
        permissions: ["plugin.hello.view".to_owned()].into(),
    };
    manager
        .handle_request(
            &id("hello"),
            PluginRequest {
                method: "GET".into(),
                principal,
                ..PluginRequest::default()
            },
        )
        .await
        .expect("hello page");
    assert_eq!(
        fixture.host.kv_value("hello", "visits").as_deref(),
        Some("1")
    );

    let (result, elapsed) = attack(&manager, "hostile.kv_escape", json!(null)).await;
    assert!(elapsed < FAST);
    let report = result.expect("guest reports what it saw");
    let object = report.as_object().expect("object");
    for (key, outcome) in object {
        if key == "list" {
            continue;
        }
        if key.contains('\0') {
            assert_eq!(outcome["read"], json!({ "err": "invalid" }), "{key:?}");
            assert_eq!(outcome["write"], json!({ "err": "invalid" }), "{key:?}");
        } else {
            // Nothing of hello's is visible, and writes land in hostile's namespace.
            assert_eq!(outcome["read"], json!({ "ok": null }), "{key:?}: {outcome}");
            assert_eq!(
                outcome["write"],
                json!({ "ok": null }),
                "{key:?}: {outcome}"
            );
        }
    }
    let listed = report["list"]["ok"].as_array().expect("list");
    assert!(listed.iter().all(|key| key.as_str() != Some("visits")));
    // Hello's data is untouched and nothing was written outside "hostile".
    assert_eq!(
        fixture.host.kv_value("hello", "visits").as_deref(),
        Some("1")
    );
    for (namespace, key) in fixture.host.kv_keys() {
        assert!(
            namespace == "hostile" || (namespace == "hello" && key == "visits"),
            "unexpected key {namespace}/{key}"
        );
    }
    assert_hello_still_works(&fixture, &manager).await;
}

async fn http_fetch_is_restricted_to_public_allowlisted_https() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    fixture.host.set_dns("api.example.com", &["93.184.215.14"]);
    fixture.host.set_http_response(
        "https://api.example.com/ok",
        OutboundResponse {
            status: 200,
            headers: Vec::new(),
            body: b"fine".to_vec(),
        },
    );
    let fetch = |url: &str| {
        let manager = &manager;
        let payload = json!({ "url": url });
        async move { attack(manager, "hostile.fetch", payload).await }
    };

    let (allowed, _) = fetch("https://api.example.com/ok").await;
    assert_eq!(
        allowed.expect("reports"),
        json!({ "ok": { "status": 200, "body": "fine" } })
    );
    let requests = fixture.host.outbound_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].addresses,
        ["93.184.215.14:443".parse().expect("addr")],
        "connections are pinned to the checked address"
    );

    for url in [
        "https://evil.example.com/",
        "https://127.0.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "https://169.254.169.254/",
        "https://[::1]/",
        "https://2130706433/",
        "http://api.example.com/ok",
        "https://api.example.com:8443/ok",
        "https://user:pw@api.example.com/ok",
        "file:///etc/passwd",
    ] {
        let (result, elapsed) = fetch(url).await;
        assert_eq!(
            result.expect("reports"),
            json!({ "err": "capability_denied" }),
            "{url}"
        );
        assert!(elapsed < FAST);
    }
    // The allowlisted name resolving to a private address (DNS rebinding) is refused.
    fixture.host.set_dns("api.example.com", &["10.0.0.5"]);
    let (result, _) = fetch("https://api.example.com/ok").await;
    assert_eq!(
        result.expect("reports"),
        json!({ "err": "capability_denied" })
    );
    fixture
        .host
        .set_dns("api.example.com", &["93.184.215.14", "::ffff:127.0.0.1"]);
    let (result, _) = fetch("https://api.example.com/ok").await;
    assert_eq!(
        result.expect("reports"),
        json!({ "err": "capability_denied" })
    );

    // Only the single allowed request ever reached the host.
    assert_eq!(fixture.host.outbound_requests().len(), 1);
    assert_hello_still_works(&fixture, &manager).await;
}

async fn response_headers_and_ui_documents_are_policed() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let principal = PluginPrincipal {
        user_id: Some("u".into()),
        permissions: ["plugin.hostile.view".to_owned()].into(),
    };
    let request = |path: &str| PluginRequest {
        method: "GET".into(),
        path: path.into(),
        principal: principal.clone(),
        ..PluginRequest::default()
    };
    let response = manager
        .handle_request(&id("hostile"), request("set-cookie"))
        .await
        .expect("answers");
    assert!(
        response
            .headers
            .iter()
            .all(|(name, _)| name != "set-cookie" && name != "x-cache"),
        "{:?}",
        response.headers
    );
    let bad_ui = manager
        .handle_request(&id("hostile"), request("bad-ui"))
        .await;
    assert!(
        matches!(&bad_ui, Err(Error::Plugin(m)) if m.contains("invalid UI document")),
        "{bad_ui:?}"
    );
    assert_hello_still_works(&fixture, &manager).await;
}

async fn hostile_hooks_cannot_be_called_unless_declared() {
    let (_fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let result = manager
        .call_hook(&id("hostile"), "page.props", json!({}))
        .await;
    assert!(matches!(result, Err(Error::NotFound(_))), "{result:?}");
    let result = manager
        .call_hook(&id("nobody"), "page.props", json!({}))
        .await;
    assert!(matches!(result, Err(Error::NotFound(_))), "{result:?}");
}


async fn hostile_resources_hit_the_resource_table_cap() {
    let limits = Limits {
        max_resources: 200,
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.resources", json!(null)).await;
    assert_fails(result, elapsed, "resource limit: plugin held more than 200");
    // The default cap holds too.
    let (fixture_default, manager_default) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager_default, "hostile.resources", json!(null)).await;
    assert_fails(result, elapsed, "resource limit: plugin held more than 1000");
    assert_hello_still_works(&fixture_default, &manager_default).await;
    assert_hello_still_works(&fixture, &manager).await;
}

async fn guest_clocks_are_coarse() {
    let (fixture, manager) = setup(test_limits(), HOSTILE_CAPS).await;
    let (result, elapsed) = attack(&manager, "hostile.clock", json!(null)).await;
    assert!(elapsed < FAST);
    let report = result.expect("guest reports what it saw");
    let step = u64::try_from(GUEST_CLOCK_RESOLUTION.as_nanos()).expect("fits");
    assert_eq!(report["resolution"], json!(step), "{report}");
    assert_eq!(report["wall_resolution"], json!([0, step]), "{report}");
    let numbers = |key: &str| -> Vec<u64> {
        report[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key} missing"))
            .iter()
            .map(|value| value.as_u64().expect("number"))
            .collect()
    };
    let reads = report["reads"].as_u64().expect("reads");
    let monotonic = numbers("monotonic");
    // Many more reads than distinct readings over ~20 ms: only whole steps were observed.
    assert!(
        reads > 4 * monotonic.len() as u64,
        "{reads} reads, {} readings",
        monotonic.len()
    );
    assert!(monotonic.len() <= 25, "{} distinct readings", monotonic.len());
    for (key, values) in [
        ("monotonic", monotonic),
        ("wall_nanos", numbers("wall_nanos")),
        ("instant_nanos", numbers("instant_nanos")),
    ] {
        for value in &values {
            assert_eq!(value % step, 0, "{key}: {value} is not a whole step");
        }
    }
    eprintln!("clock probe: {reads} reads, edge gaps {}", report["edge_gaps"]);
    assert_hello_still_works(&fixture, &manager).await;
}
}

/// Many concurrent calls on a multi-thread runtime: the same and different plugins, hostile
/// and well-behaved, plus lifecycle changes in flight. Nothing may deadlock, leak between
/// plugins or let a hostile call slow a polite one beyond its own deadline.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_calls_on_a_multi_thread_runtime() {
    let limits = Limits {
        fuel: u64::MAX / 2,
        timeout: Duration::from_millis(1_000),
        // This test is about concurrency: keep every call admitted and the circuit
        // breaker out of the way (tests/trust.rs covers both). The budget too: 24 calls
        // that each run to their 1 s deadline are 24 s of call time, more than the default
        // share (before review T5 queued calls bypassed the budget; review3 covers it).
        breaker_threshold: u32::MAX,
        call_budget: Duration::from_secs(3_600),
        max_concurrent_calls_per_plugin: 64,
        ..test_limits()
    };
    let (fixture, manager) = setup(limits, HOSTILE_CAPS).await;
    let manager = std::sync::Arc::new(manager);
    let started = Instant::now();
    let mut tasks = tokio::task::JoinSet::new();
    for round in 0..8u64 {
        for hook in [
            "hostile.loop",
            "hostile.alloc",
            "hostile.static",
            "hostile.resources",
        ] {
            let manager = manager.clone();
            tasks.spawn(async move {
                let result = manager.call_hook(&id("hostile"), hook, json!(null)).await;
                (
                    format!("{hook}#{round}"),
                    result.map(|_| ()).map_err(|e| e.to_string()),
                )
            });
        }
        for _ in 0..4 {
            let manager = manager.clone();
            tasks.spawn(async move {
                let result = manager
                    .call_hook(&id("hello"), "page.props", json!({}))
                    .await;
                let ok = result
                    .as_ref()
                    .is_ok_and(|value| value["hello"] == "Hello, world!");
                (
                    "hello".to_owned(),
                    if ok {
                        Ok(())
                    } else {
                        Err(format!("{result:?}"))
                    },
                )
            });
        }
    }
    let mut hostile_failures = 0;
    let mut statics = 0;
    while let Some(joined) = tasks.join_next().await {
        let (name, result) = joined.expect("task did not panic");
        match (name.as_str(), result) {
            ("hello", outcome) => outcome.expect("hello answers while hostile calls run"),
            (name, Ok(())) if name.starts_with("hostile.static") => statics += 1,
            (name, Err(error)) if !name.starts_with("hostile.static") => {
                assert!(
                    [
                        "deadline exceeded",
                        "memory limit",
                        "resource limit",
                        "out of fuel"
                    ]
                    .iter()
                    .any(|cause| error.contains(cause)),
                    "{name}: {error}"
                );
                hostile_failures += 1;
            }
            (name, outcome) => panic!("{name}: unexpected {outcome:?}"),
        }
    }
    assert_eq!(statics, 8);
    assert_eq!(hostile_failures, 24);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );

    // Lifecycle changes racing with calls: every call either completes or finds the plugin
    // stopped; nothing hangs.
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let manager = manager.clone();
        tasks.spawn(async move {
            match manager
                .call_hook(&id("hello"), "page.props", json!({}))
                .await
            {
                Ok(value) => assert_eq!(value["hello"], "Hello, world!"),
                Err(Error::NotFound(_)) => {}
                Err(other) => panic!("unexpected {other:?}"),
            }
        });
    }
    for _ in 0..3 {
        manager.disable(&id("hello")).await.expect("disables");
        manager
            .enable(&id("hello"), common::caps(&["log", "kv"]))
            .await
            .expect("enables");
    }
    while let Some(joined) = tasks.join_next().await {
        joined.expect("call task did not panic");
    }
    assert_hello_still_works(&fixture, &manager).await;
}

#[test]
fn guests_import_only_the_plugin_world_and_wasi() {
    let runtime = Runtime::shared().expect("runtime");
    for guest in ["hello", "hostile", "legacy", "previous"] {
        let imports = runtime.component_imports(&wasm(guest)).expect("imports");
        eprintln!("{guest} imports: {imports:?}");
        assert!(
            imports
                .iter()
                .any(|name| name.starts_with("corlith:plugin/host"))
        );
        for name in &imports {
            assert!(
                name.starts_with("wasi:") || name.starts_with("corlith:plugin/"),
                "{guest} imports unexpected {name}"
            );
        }
    }
}

/// With every capability granted, each host import reaches the host, through the current
/// interface (hostile) and through the previous one (legacy), with host errors mapped to the
/// documented codes.
#[tokio::test]
async fn granted_imports_reach_the_host_through_both_interfaces() {
    const ALL: &[&str] = &[
        "log",
        "kv",
        "entity:read:content",
        "entity:write:content",
        "config:read",
        "http:fetch:api.example.com",
    ];
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    for guest in ["hostile", "legacy"] {
        fixture
            .install_enabled(
                &manager,
                &with_capabilities(&manifest(guest), ALL),
                wasm(guest),
                ALL,
            )
            .await;
    }
    fixture.host.set_dns("api.example.com", &["93.184.215.14"]);
    fixture
        .host
        .insert_entity("content", "1", json!({ "id": "1", "title": "Hi" }));
    fixture
        .host
        .set_config("legacy", "greeting", json!("Hello"));

    let report = manager
        .call_hook(&id("hostile"), "hostile.undeclared", json!(null))
        .await
        .expect("reports");
    for import in [
        "entity_query",
        "entity_delete",
        "config_get",
        "kv_get",
        "kv_delete",
        "kv_list",
        "log",
    ] {
        assert!(report[import].get("ok").is_some(), "{import}: {report}");
    }
    assert_eq!(report["entity_get"], json!({ "ok": null }), "{report}");
    assert_eq!(report["http_fetch"], json!({ "ok": 404 }), "{report}");
    // The host refused the entity (no id): a validation error, seen as `invalid`.
    assert_eq!(
        report["entity_save"],
        json!({ "err": "invalid" }),
        "{report}"
    );

    let report = manager
        .call_hook(&id("legacy"), "legacy.all", json!(null))
        .await
        .expect("reports");
    let expected = json!({
        "log": "ok", "kv_set": "ok", "kv_get": "ok", "kv_list": "ok", "kv_delete": "ok",
        "entity_get": "ok", "entity_query": "ok", "entity_save": "ok", "entity_delete": "ok",
        "config_get": "ok", "http_fetch": "ok", "bad_json": "invalid",
    });
    assert_eq!(report, expected);
    let operations: BTreeSet<String> = fixture
        .host
        .calls_by("legacy")
        .into_iter()
        .map(|call| call.operation)
        .collect();
    assert_eq!(operations.len(), 11, "{operations:?}");
    assert_eq!(fixture.host.outbound_requests().len(), 2);
}
