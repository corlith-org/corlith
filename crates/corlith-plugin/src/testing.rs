//! An in-memory [`Host`] for tests (feature `testing`).
//!
//! It records every call that reaches it, so tests can prove that denied imports never do,
//! never touches the network (name resolution and HTTP answers are canned), and keys
//! every store by the plugin id the broker supplies.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, MachineName, Result};
use serde_json::Value;

use crate::capability::HostName;
use crate::host::{Host, LogLevel, OutboundRequest, OutboundResponse};

/// `examples/plugins` of this repository (the example and hostile guests).
pub fn examples_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins")
}

/// Build every example guest for `wasm32-wasip2` once per process and return the
/// directory holding `<name>.wasm`. Every test crate shares this command and target
/// directory, so the guests are compiled once per checkout.
pub fn example_guests() -> Result<&'static std::path::Path> {
    static BUILT: std::sync::OnceLock<std::result::Result<std::path::PathBuf, String>> =
        std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let dir = examples_dir();
            let target = dir.join("target");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
            let output = std::process::Command::new(cargo)
                .args(["build", "--release", "--target", "wasm32-wasip2"])
                .current_dir(&dir)
                // Never inherit the host build's target dir or flags.
                .env("CARGO_TARGET_DIR", &target)
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("CARGO_BUILD_TARGET")
                .output()
                .map_err(|error| format!("could not run cargo: {error}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let hint = if stderr.contains("target may not be installed") {
                    "the wasm32-wasip2 target is not installed; run `rustup target add wasm32-wasip2`\n"
                } else {
                    ""
                };
                return Err(format!("{hint}building the example guests failed:\n{stderr}"));
            }
            Ok(target.join("wasm32-wasip2").join("release"))
        })
        .as_deref()
        .map_err(Error::internal)
}

/// The compiled component of example guest `name` (built on first use).
pub fn example_guest(name: &str) -> Result<Vec<u8>> {
    let path = example_guests()?.join(format!("{name}.wasm"));
    std::fs::read(&path).map_err(|error| Error::internal(format!("{}: {error}", path.display())))
}

/// One call that reached the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCall {
    pub plugin: String,
    /// e.g. `kv_set`, `entity_save`, `http_fetch`.
    pub operation: String,
    /// Main argument (key, entity type, URL…).
    pub detail: String,
}

#[derive(Debug, Default)]
struct Inner {
    kv: BTreeMap<(String, String), String>,
    entities: BTreeMap<(String, String), Value>,
    config: BTreeMap<(String, String), Value>,
    dns: BTreeMap<String, Vec<IpAddr>>,
    http: BTreeMap<String, OutboundResponse>,
    calls: Vec<HostCall>,
    logs: Vec<(String, LogLevel, String)>,
    requests: Vec<OutboundRequest>,
    kv_delay: Option<Duration>,
}

/// In-memory implementation of every host service.
#[derive(Debug, Default)]
pub struct MemoryHost {
    inner: Mutex<Inner>,
}

impl MemoryHost {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, plugin: &MachineName, operation: &str, detail: &str) {
        self.lock().calls.push(HostCall {
            plugin: plugin.to_string(),
            operation: operation.to_owned(),
            detail: detail.to_owned(),
        });
    }

    /// Every call that reached the host, in order.
    pub fn calls(&self) -> Vec<HostCall> {
        self.lock().calls.clone()
    }

    /// Calls made on behalf of `plugin`.
    pub fn calls_by(&self, plugin: &str) -> Vec<HostCall> {
        self.calls()
            .into_iter()
            .filter(|call| call.plugin == plugin)
            .collect()
    }

    pub fn logs(&self) -> Vec<(String, LogLevel, String)> {
        self.lock().logs.clone()
    }

    /// Outbound requests that reached the host.
    pub fn outbound_requests(&self) -> Vec<OutboundRequest> {
        self.lock().requests.clone()
    }

    /// Raw view of a key in `plugin`'s namespace.
    pub fn kv_value(&self, plugin: &str, key: &str) -> Option<String> {
        self.lock()
            .kv
            .get(&(plugin.to_owned(), key.to_owned()))
            .cloned()
    }

    /// Every `(namespace, key)` stored.
    pub fn kv_keys(&self) -> Vec<(String, String)> {
        self.lock().kv.keys().cloned().collect()
    }

    pub fn set_config(&self, plugin: &str, key: &str, value: Value) {
        self.lock()
            .config
            .insert((plugin.to_owned(), key.to_owned()), value);
    }

    pub fn insert_entity(&self, entity_type: &str, id: &str, entity: Value) {
        self.lock()
            .entities
            .insert((entity_type.to_owned(), id.to_owned()), entity);
    }

    /// Canned name resolution; unknown names fail to resolve.
    pub fn set_dns(&self, host: &str, addresses: &[&str]) {
        let addresses = addresses
            .iter()
            .filter_map(|address| address.parse().ok())
            .collect();
        self.lock().dns.insert(host.to_owned(), addresses);
    }

    /// Make every `kv_get` take this long (to simulate a slow backing service).
    pub fn set_kv_delay(&self, delay: Duration) {
        self.lock().kv_delay = Some(delay);
    }

    /// Canned response for an exact URL; other URLs get 404.
    pub fn set_http_response(&self, url: &str, response: OutboundResponse) {
        self.lock().http.insert(url.to_owned(), response);
    }
}

#[async_trait]
impl Host for MemoryHost {
    async fn log(&self, plugin: &MachineName, level: LogLevel, message: &str) {
        self.record(plugin, "log", message);
        self.lock()
            .logs
            .push((plugin.to_string(), level, message.to_owned()));
    }

    async fn kv_get(&self, plugin: &MachineName, key: &str) -> Result<Option<String>> {
        self.record(plugin, "kv_get", key);
        let delay = self.lock().kv_delay;
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        Ok(self.kv_value(plugin.as_str(), key))
    }

    async fn kv_set(&self, plugin: &MachineName, key: &str, value: &str) -> Result<()> {
        self.record(plugin, "kv_set", key);
        self.lock()
            .kv
            .insert((plugin.to_string(), key.to_owned()), value.to_owned());
        Ok(())
    }

    async fn kv_delete(&self, plugin: &MachineName, key: &str) -> Result<()> {
        self.record(plugin, "kv_delete", key);
        self.lock().kv.remove(&(plugin.to_string(), key.to_owned()));
        Ok(())
    }

    async fn kv_list(
        &self,
        plugin: &MachineName,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.record(plugin, "kv_list", prefix);
        Ok(self
            .lock()
            .kv
            .keys()
            .filter(|(namespace, key)| namespace == plugin.as_str() && key.starts_with(prefix))
            .map(|(_, key)| key.clone())
            .take(limit)
            .collect())
    }

    async fn entity_get(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        id: &str,
    ) -> Result<Option<Value>> {
        self.record(plugin, "entity_get", entity_type.as_str());
        Ok(self
            .lock()
            .entities
            .get(&(entity_type.to_string(), id.to_owned()))
            .cloned())
    }

    async fn entity_query(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        _query: Value,
    ) -> Result<Value> {
        self.record(plugin, "entity_query", entity_type.as_str());
        let items: Vec<Value> = self
            .lock()
            .entities
            .iter()
            .filter(|((kind, _), _)| kind == entity_type.as_str())
            .map(|(_, entity)| entity.clone())
            .collect();
        Ok(Value::Array(items))
    }

    async fn entity_save(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        entity: Value,
    ) -> Result<Value> {
        self.record(plugin, "entity_save", entity_type.as_str());
        let id = entity
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::invalid("id", "required"))?
            .to_owned();
        self.lock()
            .entities
            .insert((entity_type.to_string(), id), entity.clone());
        Ok(entity)
    }

    async fn entity_delete(
        &self,
        plugin: &MachineName,
        entity_type: &MachineName,
        id: &str,
    ) -> Result<()> {
        self.record(plugin, "entity_delete", entity_type.as_str());
        self.lock()
            .entities
            .remove(&(entity_type.to_string(), id.to_owned()));
        Ok(())
    }

    async fn config_get(&self, plugin: &MachineName, key: &str) -> Result<Option<Value>> {
        self.record(plugin, "config_get", key);
        Ok(self
            .lock()
            .config
            .get(&(plugin.to_string(), key.to_owned()))
            .cloned())
    }

    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.lock()
            .dns
            .get(host.as_str())
            .cloned()
            .ok_or_else(|| Error::not_found(format!("host {host}")))
    }

    async fn http_fetch(
        &self,
        plugin: &MachineName,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.record(plugin, "http_fetch", &request.url);
        let mut inner = self.lock();
        let response = inner.http.get(&request.url).cloned();
        inner.requests.push(request);
        Ok(response.unwrap_or(OutboundResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
        }))
    }
}
