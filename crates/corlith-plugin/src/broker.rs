//! The capability broker: the single gate in front of every host import.
//!
//! Each import implementation in this file does exactly one thing: call [`Broker::call`]
//! with the capability it requires and a closure performing the operation on the
//! [`Host`]. `call` checks the per-call import budget and the capability *before* the
//! closure runs, so a denied call never reaches the host; it is logged with the plugin id
//! and capability and the guest receives `plugin-error { code: "capability_denied" }`.
//! Argument validation that does not depend on the host (key sizes, JSON well-formedness,
//! the `http-fetch` destination) happens inside the closure but before any host method.

use std::collections::BTreeSet;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use corlith_core::{Error, MachineName, Result};
use serde_json::Value;

use crate::bindings::corlith::plugin::{host, types};
use crate::capability::{Capability, HostName};
use crate::host::{Host, LogLevel, OutboundRequest};
use crate::limits::Limits;
use crate::net;
use crate::runtime::{CallState, SandboxTrap};

/// Error codes the guest can observe (also listed in `wit/plugin.wit`).
pub mod codes {
    pub const CAPABILITY_DENIED: &str = "capability_denied";
    pub const INVALID: &str = "invalid";
    pub const TOO_LARGE: &str = "too_large";
    pub const NOT_FOUND: &str = "not_found";
    pub const UNAVAILABLE: &str = "unavailable";

    /// What every import that reaches a host service can return.
    const SERVICE: &[&str] = &[
        CAPABILITY_DENIED,
        INVALID,
        TOO_LARGE,
        NOT_FOUND,
        UNAVAILABLE,
    ];

    /// The codes each host import may return, as documented on that function in
    /// `wit/plugin.wit` (`Errors:` line). The broker enforces it: any other code an
    /// import would produce is reported to the guest as `unavailable` (and logged).
    pub const IMPORT_ERRORS: &[(&str, &[&str])] = &[
        ("log", &[CAPABILITY_DENIED, UNAVAILABLE]),
        ("kv-get", SERVICE),
        ("kv-set", SERVICE),
        ("kv-delete", SERVICE),
        ("kv-list", SERVICE),
        ("entity-get", SERVICE),
        ("entity-query", SERVICE),
        ("entity-save", SERVICE),
        ("entity-delete", SERVICE),
        ("config-get", SERVICE),
        ("http-fetch", SERVICE),
    ];

    /// The codes `import` may return (empty for an unknown import).
    pub fn for_import(import: &str) -> &'static [&'static str] {
        IMPORT_ERRORS
            .iter()
            .find(|(name, _)| *name == import)
            .map_or(&[], |(_, codes)| codes)
    }
}

/// Keep a failure within the codes documented for `import`.
fn documented(import: &'static str, error: types::PluginError) -> types::PluginError {
    if codes::for_import(import).contains(&error.code.as_str()) {
        error
    } else {
        tracing::error!(import, code = %error.code, "undocumented error code mapped to unavailable");
        guest_error(codes::UNAVAILABLE, "the host service is unavailable")
    }
}

type GuestResult<T> = std::result::Result<T, types::PluginError>;

fn guest_error(code: &str, message: impl Into<String>) -> types::PluginError {
    types::PluginError {
        code: code.to_owned(),
        message: message.into(),
    }
}

/// Map a host-side failure to what the guest may see: one of the codes `wit/plugin.wit`
/// lists plus, for client errors only, the message (server faults stay in the host log).
fn from_host_error(error: &Error) -> types::PluginError {
    let code = match error {
        Error::NotFound(_) => codes::NOT_FOUND,
        Error::Validation(_) | Error::Conflict(_) => codes::INVALID,
        Error::AccessDenied(_) | Error::Unauthenticated => codes::CAPABILITY_DENIED,
        _ => codes::UNAVAILABLE,
    };
    guest_error(code, error.public_message())
}

/// Per-call broker state, owned by the store of one plugin call.
pub(crate) struct Broker {
    plugin: MachineName,
    granted: Arc<BTreeSet<Capability>>,
    host: Arc<dyn Host>,
    limits: Limits,
    deadline: Instant,
    host_calls: u32,
    /// Log bytes written in this call (see [`Limits::max_log_bytes_per_call`]).
    log_bytes: usize,
}

impl std::fmt::Debug for Broker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker")
            .field("plugin", &self.plugin)
            .field("granted", &self.granted)
            .field("host_calls", &self.host_calls)
            .finish_non_exhaustive()
    }
}

impl Broker {
    pub(crate) fn new(
        plugin: MachineName,
        granted: Arc<BTreeSet<Capability>>,
        host: Arc<dyn Host>,
        limits: Limits,
        deadline: Instant,
    ) -> Self {
        Self {
            plugin,
            granted,
            host,
            limits,
            deadline,
            host_calls: 0,
            log_bytes: 0,
        }
    }

    pub(crate) fn plugin(&self) -> &MachineName {
        &self.plugin
    }

    /// Charge `len` bytes of log output to this call; `false` once the budget is spent.
    fn admit_log(&mut self, len: usize) -> bool {
        if self.log_bytes >= self.limits.max_log_bytes_per_call {
            return false;
        }
        self.log_bytes = self.log_bytes.saturating_add(len);
        true
    }

    /// The single capability gate. Returns `Err` (a trap) only when the call budget is
    /// exhausted; otherwise the guest gets `Ok(Err(..))` for denials and failures.
    async fn call<T, F, Fut>(
        &mut self,
        import: &'static str,
        required: Capability,
        operation: F,
    ) -> wasmtime::Result<GuestResult<T>>
    where
        F: FnOnce(Arc<dyn Host>, MachineName, Limits, Instant) -> Fut,
        Fut: Future<Output = GuestResult<T>>,
    {
        self.host_calls = self.host_calls.saturating_add(1);
        if self.host_calls > self.limits.max_host_calls {
            return Err(wasmtime::Error::new(SandboxTrap::HostCallLimit(
                self.limits.max_host_calls,
            )));
        }
        if !self.granted.contains(&required) {
            tracing::warn!(
                plugin = %self.plugin,
                capability = %required,
                import,
                "plugin capability denied"
            );
            return Ok(Err(documented(
                import,
                guest_error(
                    codes::CAPABILITY_DENIED,
                    format!("`{import}` requires the `{required}` capability"),
                ),
            )));
        }
        Ok(operation(
            self.host.clone(),
            self.plugin.clone(),
            self.limits,
            self.deadline,
        )
        .await
        .map_err(|error| documented(import, error)))
    }
}

fn check_len(what: &str, value: &str, max: usize) -> GuestResult<()> {
    if value.len() > max {
        Err(guest_error(
            codes::TOO_LARGE,
            format!("{what} exceeds {max} bytes"),
        ))
    } else {
        Ok(())
    }
}

/// A plugin's log message as it may be written: at most `max` bytes (cut on a character
/// boundary, marked), with every control character (newlines, escape sequences) shown
/// escaped, so a plugin can neither forge log lines nor drive a terminal.
fn sanitize_log(message: &str, max: usize) -> String {
    let mut out = String::with_capacity(message.len().min(max) + 16);
    for c in message.chars() {
        if c.is_control()
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
        if out.len() > max {
            let mut cut = max;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
            out.push_str(" [truncated]");
            break;
        }
    }
    out
}

/// `value` as the store keeps it — a JSON string, quotes and escapes included — must fit
/// in `max` bytes, so a value the broker accepts is never refused by the store.
fn check_stored_len(what: &str, value: &str, max: usize) -> GuestResult<()> {
    // Cheap bound first: escaping never shrinks a string.
    check_len(what, value, max)?;
    let stored = Value::String(value.to_owned()).to_string();
    check_len(what, &stored, max)
}

/// Keys are opaque within the plugin's namespace (the namespace itself comes from the
/// host), so only size and control characters are restricted.
fn check_key(what: &str, key: &str, max: usize) -> GuestResult<()> {
    check_len(what, key, max)?;
    if key.is_empty() || key.chars().any(char::is_control) {
        return Err(guest_error(
            codes::INVALID,
            format!("{what} must be non-empty and free of control characters"),
        ));
    }
    Ok(())
}

fn parse_json(what: &str, json: &str, max: usize) -> GuestResult<Value> {
    check_len(what, json, max)?;
    serde_json::from_str(json)
        .map_err(|error| guest_error(codes::INVALID, format!("{what} is not valid JSON: {error}")))
}

fn to_json(value: &Value, max: usize) -> GuestResult<String> {
    let json = value.to_string();
    check_len("result", &json, max)?;
    Ok(json)
}

fn entity_type(name: &str) -> GuestResult<MachineName> {
    MachineName::new(name)
        .map_err(|_| guest_error(codes::INVALID, "entity type must be a machine name"))
}

fn entity_capability(read: bool, name: &str) -> GuestResult<Capability> {
    let entity_type = entity_type(name)?;
    Ok(if read {
        Capability::EntityRead(entity_type)
    } else {
        Capability::EntityWrite(entity_type)
    })
}

/// Run `operation` unless the capability cannot even be named (malformed argument).
macro_rules! gated {
    ($capability:expr, |$ok:ident| $body:expr) => {
        match $capability {
            Ok($ok) => $body,
            Err(error) => Ok(Err(error)),
        }
    };
}

impl types::Host for CallState {}

impl host::Host for CallState {
    async fn log(
        &mut self,
        level: types::LogLevel,
        message: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        let message = sanitize_log(&message, self.broker.limits.max_log_bytes);
        // Beyond the per-call budget messages are dropped (not an error: logging is
        // best-effort), so one call cannot flood the log.
        let admitted = self.broker.admit_log(message.len());
        self.broker
            .call("log", Capability::Log, |host, plugin, _, _| async move {
                if !admitted {
                    return Ok(());
                }
                let level = match level {
                    types::LogLevel::Trace => LogLevel::Trace,
                    types::LogLevel::Debug => LogLevel::Debug,
                    types::LogLevel::Info => LogLevel::Info,
                    types::LogLevel::Warn => LogLevel::Warn,
                    types::LogLevel::Error => LogLevel::Error,
                };
                host.log(&plugin, level, &message).await;
                Ok(())
            })
            .await
    }

    async fn kv_get(&mut self, key: String) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .call(
                "kv-get",
                Capability::Kv,
                |host, plugin, limits, _| async move {
                    check_key("key", &key, limits.max_kv_key_bytes)?;
                    host.kv_get(&plugin, &key)
                        .await
                        .map_err(|error| from_host_error(&error))
                },
            )
            .await
    }

    async fn kv_set(&mut self, key: String, value: String) -> wasmtime::Result<GuestResult<()>> {
        self.broker
            .call(
                "kv-set",
                Capability::Kv,
                |host, plugin, limits, _| async move {
                    check_key("key", &key, limits.max_kv_key_bytes)?;
                    check_stored_len("value", &value, limits.max_kv_value_bytes)?;
                    host.kv_set(&plugin, &key, &value)
                        .await
                        .map_err(|error| from_host_error(&error))
                },
            )
            .await
    }

    async fn kv_delete(&mut self, key: String) -> wasmtime::Result<GuestResult<()>> {
        self.broker
            .call(
                "kv-delete",
                Capability::Kv,
                |host, plugin, limits, _| async move {
                    check_key("key", &key, limits.max_kv_key_bytes)?;
                    host.kv_delete(&plugin, &key)
                        .await
                        .map_err(|error| from_host_error(&error))
                },
            )
            .await
    }

    async fn kv_list(&mut self, prefix: String) -> wasmtime::Result<GuestResult<Vec<String>>> {
        self.broker
            .call(
                "kv-list",
                Capability::Kv,
                |host, plugin, limits, _| async move {
                    check_len("prefix", &prefix, limits.max_kv_key_bytes)?;
                    host.kv_list(&plugin, &prefix, limits.max_kv_list)
                        .await
                        .map_err(|error| from_host_error(&error))
                },
            )
            .await
    }

    async fn entity_get(
        &mut self,
        entity_type: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        gated!(entity_capability(true, &entity_type), |capability| {
            self.broker
                .call(
                    "entity-get",
                    capability,
                    |host, plugin, limits, _| async move {
                        let entity_type = self::entity_type(&entity_type)?;
                        check_key("id", &id, limits.max_kv_key_bytes)?;
                        let entity = host
                            .entity_get(&plugin, &entity_type, &id)
                            .await
                            .map_err(|error| from_host_error(&error))?;
                        entity
                            .map(|entity| to_json(&entity, limits.max_payload_bytes))
                            .transpose()
                    },
                )
                .await
        })
    }

    async fn entity_query(
        &mut self,
        entity_type: String,
        query: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        gated!(entity_capability(true, &entity_type), |capability| {
            self.broker
                .call(
                    "entity-query",
                    capability,
                    |host, plugin, limits, _| async move {
                        let entity_type = self::entity_type(&entity_type)?;
                        let query = parse_json("query", &query, limits.max_payload_bytes)?;
                        let result = host
                            .entity_query(&plugin, &entity_type, query)
                            .await
                            .map_err(|error| from_host_error(&error))?;
                        to_json(&result, limits.max_payload_bytes)
                    },
                )
                .await
        })
    }

    async fn entity_save(
        &mut self,
        entity_type: String,
        entity: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        gated!(entity_capability(false, &entity_type), |capability| {
            self.broker
                .call(
                    "entity-save",
                    capability,
                    |host, plugin, limits, _| async move {
                        let entity_type = self::entity_type(&entity_type)?;
                        let entity = parse_json("entity", &entity, limits.max_payload_bytes)?;
                        let saved = host
                            .entity_save(&plugin, &entity_type, entity)
                            .await
                            .map_err(|error| from_host_error(&error))?;
                        to_json(&saved, limits.max_payload_bytes)
                    },
                )
                .await
        })
    }

    async fn entity_delete(
        &mut self,
        entity_type: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        gated!(entity_capability(false, &entity_type), |capability| {
            self.broker
                .call(
                    "entity-delete",
                    capability,
                    |host, plugin, limits, _| async move {
                        let entity_type = self::entity_type(&entity_type)?;
                        check_key("id", &id, limits.max_kv_key_bytes)?;
                        host.entity_delete(&plugin, &entity_type, &id)
                            .await
                            .map_err(|error| from_host_error(&error))
                    },
                )
                .await
        })
    }

    async fn config_get(&mut self, key: String) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .call(
                "config-get",
                Capability::ConfigRead,
                |host, plugin, limits, _| async move {
                    check_key("key", &key, limits.max_kv_key_bytes)?;
                    let value = host
                        .config_get(&plugin, &key)
                        .await
                        .map_err(|error| from_host_error(&error))?;
                    value
                        .map(|value| to_json(&value, limits.max_payload_bytes))
                        .transpose()
                },
            )
            .await
    }

    async fn http_fetch(
        &mut self,
        request: types::HttpRequest,
    ) -> wasmtime::Result<GuestResult<types::HttpResponse>> {
        // The capability names the host, so the URL is parsed first; a URL whose host is
        // not granted is denied by the gate like any other missing capability.
        let host_name = match fetch_host(&request.url) {
            Ok(host_name) => host_name,
            Err(error) => return Ok(Err(error)),
        };
        let granted_hosts: BTreeSet<HostName> = self
            .broker
            .granted
            .iter()
            .filter_map(|capability| match capability {
                Capability::HttpFetch(host) => Some(host.clone()),
                _ => None,
            })
            .collect();
        self.broker
            .call(
                "http-fetch",
                Capability::HttpFetch(host_name),
                |host, plugin, limits, deadline| async move {
                    fetch(host, plugin, limits, deadline, &granted_hosts, request).await
                },
            )
            .await
    }
}

/// The host name a fetch targets, for the capability check. Every other property of the
/// URL is checked by [`net::check_url`] once the capability is known to be granted.
fn fetch_host(url: &str) -> GuestResult<HostName> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| guest_error(codes::CAPABILITY_DENIED, "malformed URL"))?;
    let Some(domain) = parsed.domain() else {
        return Err(guest_error(
            codes::CAPABILITY_DENIED,
            "IP address literals and host-less URLs are not allowed",
        ));
    };
    HostName::new(domain).map_err(|why| guest_error(codes::CAPABILITY_DENIED, why))
}

const ALLOWED_METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];
/// Request headers a plugin may not set on outbound requests.
const FORBIDDEN_REQUEST_HEADERS: &[&str] = &[
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
    "keep-alive",
    "expect",
    "forwarded",
    "proxy-authorization",
    "proxy-connection",
];

async fn fetch(
    host: Arc<dyn Host>,
    plugin: MachineName,
    limits: Limits,
    deadline: Instant,
    granted_hosts: &BTreeSet<HostName>,
    request: types::HttpRequest,
) -> GuestResult<types::HttpResponse> {
    let denied = |why: net::Denied| {
        tracing::warn!(plugin = %plugin, reason = %why, "plugin http-fetch refused");
        guest_error(codes::CAPABILITY_DENIED, why.0)
    };
    let destination =
        net::check_url(&request.url, granted_hosts, limits.allow_insecure_http).map_err(denied)?;
    let method = request.method.to_ascii_uppercase();
    if !ALLOWED_METHODS.contains(&method.as_str()) {
        return Err(guest_error(codes::INVALID, "unsupported HTTP method"));
    }
    if request.body.len() > limits.max_payload_bytes {
        return Err(guest_error(codes::TOO_LARGE, "request body is too large"));
    }
    let mut headers = Vec::with_capacity(request.headers.len());
    for (name, value) in request.headers {
        let name = name.to_ascii_lowercase();
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            && !value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0);
        if !valid {
            return Err(guest_error(codes::INVALID, "malformed request header"));
        }
        if FORBIDDEN_REQUEST_HEADERS.contains(&name.as_str()) || name.starts_with("proxy-") {
            continue;
        }
        headers.push((name, value));
    }
    let ips = host
        .resolve(&destination.host)
        .await
        .map_err(|error| from_host_error(&error))?;
    net::check_resolved(&ips).map_err(denied)?;
    let timeout = deadline.saturating_duration_since(Instant::now());
    let outbound = OutboundRequest {
        method,
        url: destination.url.to_string(),
        host: destination.host,
        addresses: ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, destination.port))
            .collect(),
        headers,
        body: request.body,
        max_response_bytes: limits.max_http_response_bytes,
        timeout,
        allow_http: limits.allow_insecure_http,
    };
    let response = host
        .http_fetch(&plugin, outbound)
        .await
        .map_err(|error| from_host_error(&error))?;
    if response.body.len() > limits.max_http_response_bytes {
        return Err(guest_error(codes::TOO_LARGE, "response body is too large"));
    }
    Ok(types::HttpResponse {
        status: response.status,
        headers: response.headers,
        body: response.body,
    })
}

/// Validate the JSON a guest hook returned, enforcing the payload ceiling.
pub(crate) fn hook_result(json: &str, limits: &Limits) -> Result<Value> {
    if json.len() > limits.max_payload_bytes {
        return Err(Error::plugin(format!(
            "payload too large: hook result exceeds {} bytes",
            limits.max_payload_bytes
        )));
    }
    serde_json::from_str(json)
        .map_err(|error| Error::plugin(format!("hook result is not valid JSON: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_errors_hide_server_detail_from_guests() {
        let error = from_host_error(&Error::storage("password=hunter2"));
        assert_eq!(error.code, codes::UNAVAILABLE);
        assert!(!error.message.contains("hunter2"));
        let error = from_host_error(&Error::not_found("entity"));
        assert_eq!(error.code, "not_found");
        // Only the codes the interface documents ever reach a guest.
        for (error, code) in [
            (Error::invalid("title", "required"), codes::INVALID),
            (Error::conflict("revision changed"), codes::INVALID),
            (Error::access_denied("no"), codes::CAPABILITY_DENIED),
            (Error::Unauthenticated, codes::CAPABILITY_DENIED),
            (Error::internal("boom"), codes::UNAVAILABLE),
            (Error::plugin("x"), codes::UNAVAILABLE),
            (Error::config("x"), codes::UNAVAILABLE),
        ] {
            assert_eq!(from_host_error(&error).code, code, "{error:?}");
        }
        let documented = include_str!("../../../wit/plugin.wit");
        for code in [
            codes::CAPABILITY_DENIED,
            codes::INVALID,
            codes::TOO_LARGE,
            codes::NOT_FOUND,
            codes::UNAVAILABLE,
        ] {
            assert!(
                documented.contains(&format!("`{code}`")),
                "{code} undocumented"
            );
        }
    }

    #[test]
    fn every_import_documents_its_codes_in_both_interface_versions() {
        let current = include_str!("../../../wit/plugin.wit");
        let frozen = include_str!("../../../wit/frozen/plugin@0.1.0.wit");
        let every_code = [
            codes::CAPABILITY_DENIED,
            codes::INVALID,
            codes::TOO_LARGE,
            codes::NOT_FOUND,
            codes::UNAVAILABLE,
        ];
        // Every code any import can return is in the type-level list of both versions
        // (0.1 documents codes only there; it is frozen).
        for wit in [current, frozen] {
            let listed = wit
                .lines()
                .skip_while(|line| !line.contains("stable machine-readable identifier"))
                .take(2)
                .collect::<String>();
            for code in every_code {
                assert!(listed.contains(&format!("`{code}`")), "{code} not listed");
            }
        }
        // Each import of the current version documents exactly the codes it returns.
        for (import, codes) in codes::IMPORT_ERRORS {
            let declaration = format!("    {import}: func(");
            let mut lines = current.lines().collect::<Vec<_>>();
            let at = lines
                .iter()
                .position(|line| line.starts_with(&declaration))
                .unwrap_or_else(|| panic!("{import} is not in wit/plugin.wit"));
            lines.truncate(at);
            let docs: Vec<&str> = lines
                .iter()
                .rev()
                .take_while(|line| line.trim_start().starts_with("///"))
                .copied()
                .collect();
            let errors_line = docs
                .iter()
                .find(|line| line.contains("Errors:"))
                .unwrap_or_else(|| panic!("{import} documents no `Errors:`"));
            let documented: BTreeSet<&str> = errors_line.split('`').skip(1).step_by(2).collect();
            let returned: BTreeSet<&str> = codes.iter().copied().collect();
            assert_eq!(documented, returned, "{import}");
            // And the import exists, with the same name, in the previous version.
            assert!(frozen.contains(&declaration), "{import} missing from 0.1");
        }
        assert!(codes::for_import("nope").is_empty());
        // An undocumented code never reaches the guest.
        let mapped = documented("log", guest_error(codes::NOT_FOUND, "x"));
        assert_eq!(mapped.code, codes::UNAVAILABLE);
        let kept = documented("kv-get", guest_error(codes::NOT_FOUND, "x"));
        assert_eq!(kept.code, codes::NOT_FOUND);
    }

    #[test]
    fn log_messages_cannot_forge_lines_or_flood() {
        assert_eq!(sanitize_log("ok", 100), "ok");
        assert_eq!(
            sanitize_log("a\nFAKE level=error\u{1b}[31m", 100),
            "a\\nFAKE level=error\\u{1b}[31m"
        );
        assert!(!sanitize_log("x\u{202e}y", 100).contains('\u{202e}'));
        let long = sanitize_log(&"é".repeat(100), 11);
        assert!(
            long.ends_with(" [truncated]") && long.len() <= 11 + 12,
            "{long}"
        );
        let mut broker = Broker::new(
            MachineName::new("p").expect("id"),
            Arc::new(BTreeSet::new()),
            Arc::new(crate::testing::MemoryHost::new()),
            Limits {
                max_log_bytes_per_call: 10,
                ..Limits::default()
            },
            Instant::now(),
        );
        assert!(broker.admit_log(6));
        assert!(
            broker.admit_log(6),
            "the message that crosses the budget is still written"
        );
        assert!(!broker.admit_log(1));
    }

    #[test]
    fn kv_values_are_measured_as_stored() {
        assert!(check_stored_len("value", &"a".repeat(8), 10).is_ok());
        // Quotes count: 9 bytes of text are 11 stored.
        assert_eq!(
            check_stored_len("value", &"a".repeat(9), 10)
                .expect_err("too large")
                .code,
            codes::TOO_LARGE
        );
        // Escapes count too: one control character is stored as six bytes.
        assert!(check_stored_len("value", "\u{1}", 10).is_ok());
        assert!(check_stored_len("value", "\u{1}\u{1}", 10).is_err());
    }

    #[test]
    fn keys_are_bounded_and_control_free() {
        assert!(check_key("key", "a/b:c../d", 256).is_ok());
        assert!(check_key("key", "", 256).is_err());
        assert!(check_key("key", "a\0b", 256).is_err());
        assert!(check_key("key", "a\nb", 256).is_err());
        assert_eq!(
            check_key("key", &"k".repeat(257), 256)
                .expect_err("too long")
                .code,
            codes::TOO_LARGE
        );
    }

    #[test]
    fn fetch_host_requires_a_dns_name() {
        assert_eq!(
            fetch_host("https://api.example.com/x")
                .expect("ok")
                .as_str(),
            "api.example.com"
        );
        for url in ["https://127.0.0.1/", "https://[::1]/", "nope", "file:///x"] {
            assert_eq!(
                fetch_host(url).expect_err("denied").code,
                codes::CAPABILITY_DENIED,
                "{url}"
            );
        }
    }

    #[test]
    fn hook_results_are_bounded_json() {
        let limits = Limits {
            max_payload_bytes: 8,
            ..Limits::default()
        };
        assert_eq!(
            hook_result("[1,2]", &limits).expect("ok"),
            serde_json::json!([1, 2])
        );
        assert!(hook_result("\"123456789\"", &limits).is_err());
        assert!(hook_result("{", &limits).is_err());
    }
}
