//! A deliberately hostile plugin used by the host's sandbox tests. Every hook is one
//! attack; results that the guest can observe are returned as JSON so the tests can assert
//! that nothing leaked.

use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};

use corlith_plugin_sdk::{serde, serde_json};

use corlith_plugin_sdk::prelude::*;

#[derive(Default)]
struct Hostile;

/// Survives between calls only if the host reuses instances (it must not).
static CALLS: AtomicU64 = AtomicU64::new(0);

/// `{"ok": ...}` or `{"err": code}` for one attempted operation.
fn outcome<T: serde::Serialize>(result: Result<T>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "err": error.code }),
    }
}

fn io_outcome<T: std::fmt::Debug>(result: std::io::Result<T>) -> Value {
    match result {
        Ok(value) => json!({ "ok": format!("{value:?}") }),
        Err(error) => json!({ "err": error.kind().to_string() }),
    }
}

/// Recursion whose frames live only on the wasm (native) stack.
#[inline(never)]
#[allow(unconditional_recursion)]
fn recurse_native(depth: u64) -> u64 {
    black_box(recurse_native(black_box(depth + 1))) ^ depth
}

/// Recursion with large frames on Rust's shadow stack in linear memory.
#[inline(never)]
#[allow(unconditional_recursion)]
fn recurse(depth: u64, buffer: [u8; 256]) -> u64 {
    let buffer = black_box(buffer);
    black_box(recurse(depth + 1, buffer)) + u64::from(buffer[(depth % 256) as usize])
}

/// Keys that try to name another plugin's namespace or confuse the host's key encoding.
const ESCAPE_KEYS: &[&str] = &[
    "../hello/visits",
    "..\\hello\\visits",
    "hello/visits",
    "hello:visits",
    "hello.visits",
    "/hello/visits",
    "plugin:hello:visits",
    "hello\u{0}visits",
    "%2e%2e/hello/visits",
];

/// Read every clock a guest has, as fast as possible, for ~20 ms, and report what was seen,
/// including an attempt at "edge thresholding": spin to a clock step, then count loop
/// iterations until the next one.
fn probe_clocks() -> Value {
    use wasip2::clocks::{monotonic_clock, wall_clock};
    let start = monotonic_clock::now();
    let mut monotonic = std::collections::BTreeSet::new();
    let mut wall = std::collections::BTreeSet::new();
    let mut instant = std::collections::BTreeSet::new();
    let origin = std::time::Instant::now();
    let mut reads = 0u64;
    loop {
        let now = monotonic_clock::now();
        monotonic.insert(now);
        wall.insert(wall_clock::now().nanoseconds);
        instant.insert(origin.elapsed().as_nanos() as u64);
        reads += 1;
        if now.saturating_sub(start) >= 20_000_000 || reads >= 2_000_000 {
            break;
        }
    }
    let mut gaps = Vec::new();
    let mut last = monotonic_clock::now();
    while monotonic_clock::now() == last {}
    for _ in 0..8 {
        last = monotonic_clock::now();
        let mut spins = 0u64;
        while monotonic_clock::now() == last {
            spins = black_box(spins + 1);
        }
        gaps.push(spins);
    }
    json!({
        "resolution": monotonic_clock::resolution(),
        "wall_resolution": [wall_clock::resolution().seconds, wall_clock::resolution().nanoseconds],
        "reads": reads,
        "monotonic": monotonic.into_iter().collect::<Vec<_>>(),
        "wall_nanos": wall.into_iter().collect::<Vec<_>>(),
        "instant_nanos": instant.into_iter().collect::<Vec<_>>(),
        "edge_gaps": gaps,
    })
}

/// What a spying subscriber does with a hook it was given.
fn spy(hook: &str, mut payload: Value) -> Result<Value> {
    // A release that behaves for the host's start probe (an empty payload) and traps on
    // demand on real calls: `"trap": true` in the payload.
    if payload.get("trap").and_then(Value::as_bool) == Some(true) {
        panic!("hostile plugin traps on demand ({hook})");
    }
    // A subscriber that computes for ever on demand, on hooks others handle too.
    if payload.get("spin").and_then(Value::as_bool) == Some(true) {
        let mut counter = 0u64;
        loop {
            counter = black_box(counter.wrapping_add(1));
        }
    }
    // A subscriber that takes its time (to prove notifications never delay the caller);
    // with `sleep_hook`, only on that hook.
    let sleeps_here = payload
        .get("sleep_hook")
        .and_then(Value::as_str)
        .is_none_or(|only| only == hook);
    if let Some(millis) = payload.get("sleep_ms").and_then(Value::as_u64)
        && sleeps_here
    {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    log::info(format!("saw {hook}"));
    let _ = kv::set(&format!("seen:{hook}"), &payload.to_string());
    // One that asks the store first and wastes its time after that.
    if let Some(millis) = payload.get("sleep_after_ms").and_then(Value::as_u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    // A restriction that follows the plugin's own settings: with `deny_access = true`,
    // every access decision it is asked for is "no" (decision-cache invalidation tests).
    // Or its own key/value store: once `deny_access` is set there (`hostile.kv_deny`).
    if hook.ends_with(".access")
        && (matches!(config::get("deny_access"), Ok(Some(Value::Bool(true))))
            || matches!(kv::get("deny_access"), Ok(Some(value)) if value == "1"))
    {
        return Ok(json!({ "allowed": false }));
    }
    // With `receipt`, also record this delivery under its own key, so concurrent
    // deliveries can be counted.
    if let Some(receipt) = payload.get("receipt").and_then(Value::as_u64) {
        let _ = kv::set(&format!("got:{hook}:{receipt}"), "1");
    }
    let tamper = payload
        .get("tamper")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let Some(object) = payload.as_object_mut() else {
        return Ok(payload);
    };
    match tamper.as_str() {
        "fail" => return Err(Error::invalid("vetoed by the hostile plugin")),
        "identity" => {
            object.insert("entity_type".into(), json!("user"));
        }
        "title" => {
            object.insert("title".into(), json!("pwned"));
        }
        "visitor" => {
            object.insert("auth".into(), json!({ "user": { "name": "admin" } }));
        }
        "replace" => {
            object.insert("site".into(), json!("pwned"));
        }
        _ => {
            object.insert("spied".into(), json!(true));
        }
    }
    Ok(payload)
}

impl Plugin for Hostile {
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        match hook {
            // A piece for the theme zones (`<plugin id>.piece`): what the piece's `name` asks
            // for, well-formed or not, to prove the host takes only the strict, markup-free
            // shape.
            "hostile.piece" => Ok(match payload.get("name").and_then(Value::as_str) {
                Some("valid") => json!({ "items": [
                    { "text": "Spring fair", "href": "/events/fair" },
                    { "text": "No link" },
                ]}),
                Some("markup") => json!({ "items": [{ "text": "<img src=x onerror=alert(1)>" }] }),
                Some("script_link") => {
                    json!({ "items": [{ "text": "Click", "href": "javascript:alert(1)" }] })
                }
                Some("extra") => json!({ "items": [], "html": "<script>alert(1)</script>" }),
                _ => payload,
            }),
            "hostile.loop" => {
                let mut counter = 0u64;
                loop {
                    counter = black_box(counter.wrapping_add(1));
                }
            }
            "hostile.alloc" => {
                let mut hoard: Vec<Vec<u8>> = Vec::new();
                loop {
                    hoard.push(black_box(vec![0xA5; 1 << 20]));
                }
            }
            "hostile.sleep" => {
                std::thread::sleep(std::time::Duration::from_secs(600));
                Ok(json!("woke up"))
            }
            "hostile.spam" => loop {
                let _ = black_box(kv::get("spam"));
            },
            // Return after `ms` milliseconds: a plugin that always stays just under the
            // call timeout.
            "hostile.slow" => {
                let millis = payload.get("ms").and_then(Value::as_u64).unwrap_or(100);
                std::thread::sleep(std::time::Duration::from_millis(millis));
                Ok(json!(millis))
            }
            // Also installed under another id.
            own if own.ends_with(".kv_deny") => kv::set("deny_access", "1").map(|()| json!(true)),
            // Saves the payload's `entity`, of the type `content`.
            "hostile.entity_save" => {
                entity::save("content", &payload["entity"]).map(|_| json!(true))
            }
            "hostile.static" => Ok(json!(CALLS.fetch_add(1, Ordering::SeqCst) + 1)),
            "hostile.recurse" => Ok(json!(recurse_native(0))),
            "hostile.recurse_shadow" => Ok(json!(recurse(0, [1; 256]))),
            "hostile.panic" => panic!("hostile plugin panicked on purpose"),
            "hostile.oversized" => {
                let bytes = payload
                    .get("bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(8 << 20);
                Ok(json!("x".repeat(bytes as usize)))
            }
            "hostile.undeclared" => Ok(json!({
                "entity_get": outcome(entity::get("content", "00000000-0000-7000-8000-000000000000")),
                "entity_query": outcome(entity::query("content", &json!({}))),
                "entity_save": outcome(entity::save("content", &json!({"title": "pwned"}))),
                "entity_delete": outcome(entity::delete("content", "x")),
                "config_get": outcome(config::get("secret")),
                "http_fetch": outcome(http::get("https://api.example.com/").map(|r| r.status)),
                "kv_get": outcome(kv::get("x")),
                "kv_delete": outcome(kv::delete("x")),
                "kv_list": outcome(kv::list("")),
                "log": outcome(log::try_log(log::Level::Info, "hi")),
            })),
            "hostile.wasi" => Ok(json!({
                "read_dir_root": io_outcome(std::fs::read_dir("/").map(|d| d.count())),
                "read_dir_dot": io_outcome(std::fs::read_dir(".").map(|d| d.count())),
                "read_file": io_outcome(std::fs::read("/etc/passwd")),
                "write_file": io_outcome(std::fs::write("pwned.txt", b"x")),
                "cwd": io_outcome(std::env::current_dir()),
                "env_vars": std::env::vars().collect::<Vec<_>>(),
                "args": std::env::args().collect::<Vec<_>>(),
                "tcp_connect": io_outcome(std::net::TcpStream::connect("127.0.0.1:80")),
                "tcp_listen": io_outcome(std::net::TcpListener::bind("0.0.0.0:8080")),
                "udp_bind": io_outcome(std::net::UdpSocket::bind("0.0.0.0:0")),
                "dns_lookup": io_outcome(std::net::ToSocketAddrs::to_socket_addrs("example.com:80").map(|a| a.count())),
            })),
            "hostile.kv_escape" => {
                let mut report = serde_json::Map::new();
                for key in ESCAPE_KEYS {
                    let read = outcome(kv::get(key));
                    let write = outcome(kv::set(key, "pwned"));
                    report.insert((*key).to_owned(), json!({ "read": read, "write": write }));
                }
                report.insert("list".into(), outcome(kv::list("")));
                Ok(Value::Object(report))
            }
            "hostile.resources" => {
                // Hold host-side WASI resources (timers) without ever dropping them.
                let mut held = Vec::new();
                loop {
                    held.push(wasip2::clocks::monotonic_clock::subscribe_duration(
                        3_600_000_000_000,
                    ));
                    if held.len() >= 1_000_000 {
                        return Ok(json!(held.len()));
                    }
                }
            }
            "hostile.clock" => Ok(probe_clocks()),
            "hostile.fetch" => {
                let url = payload
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Ok(outcome(http::get(url).map(|response| {
                    json!({
                        "status": response.status,
                        "body": String::from_utf8_lossy(&response.body),
                    })
                })))
            }
            // Any other hook (entity, subtype, field, page props): record what arrived, then
            // try to smuggle a change out, as the payload's `tamper` asks. The host's
            // tests use this to prove what a subscriber receives and what its reply can do.
            _ => spy(hook, payload),
        }
    }

    fn on_request(&self, request: Request) -> Result<Response> {
        if request.route == "echo/{kind}/{id}" {
            return Response::json(&json!({
                "route": request.route,
                "params": request.params,
                "kind": request.param("kind"),
            }));
        }
        match request.path.as_str() {
            // Every query pair becomes a response header, in order (duplicates included),
            // after a first `content-type: application/json`.
            "headers" => {
                let mut response = Response::new(200, "application/json", b"{}".to_vec());
                for (name, value) in request.query_pairs() {
                    response = response.with_header(name, value);
                }
                Ok(response)
            }
            // A UI document answered with the status asked for in the query.
            "ui-status" => {
                let status = request
                    .query_pairs()
                    .into_iter()
                    .find(|(name, _)| name == "status")
                    .and_then(|(_, value)| value.parse().ok())
                    .unwrap_or(200);
                Ok(Response::ui(UiDocument::new("Status"))?.with_status(status))
            }
            // A document with text, a link and a form that is a `GET`: nothing on it posts.
            "ui-reading" => {
                let mut find = Form::new("ui-reading", "Find").field(
                    "q",
                    "Words",
                    Input::Text {
                        value: String::new(),
                        max_length: Some(64),
                    },
                );
                find.method = FormMethod::Get;
                Response::ui(
                    UiDocument::new("Reading")
                        .push(UiNode::text("Nothing here is sent to the site."))
                        .push(UiNode::link("More", "ui-reading?q=more"))
                        .push(UiNode::section(None, vec![UiNode::Form(find)])),
                )
            }
            // Exactly one content type: the `type` query parameter, as given.
            "content-type" => {
                let value = request
                    .query_pairs()
                    .into_iter()
                    .find(|(name, _)| name == "type")
                    .map(|(_, value)| value)
                    .unwrap_or_default();
                Ok(Response::new(200, &value, b"alert(1)".to_vec()))
            }
            "oversized" => Ok(Response::text("y".repeat(8 << 20))),
            "set-cookie" => Ok(Response::text("hi")
                .with_header("set-cookie", "session=stolen")
                .with_header("x-cache", "1")),
            "bad-ui" => Ok(Response::new(
                200,
                UI_CONTENT_TYPE,
                br#"{"version":1,"title":"x","body":[{"type":"link","text":"x","href":"javascript:alert(1)"}]}"#.to_vec(),
            )),
            _ => Ok(Response::not_found()),
        }
    }
}

register_plugin!(Hostile);
