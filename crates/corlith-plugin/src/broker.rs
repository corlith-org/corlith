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

use corlith_core::{Error, Identifier, Result};
use serde_json::Value;

use crate::admission::{Seat, SharedSeat};
use crate::bindings::corlith::plugin::{host, types};
use crate::capability::{Capability, HostName};
use crate::declared::{Declared, GRANTABLE_ROLES};
use crate::host::{Host, LogLevel, OutboundRequest};
use crate::host_services::{HostServices, MediaReach};
use crate::limits::Limits;
use crate::manifest::Method;
use crate::net;
use crate::records::{
    Aggregate, Change, Collection, Increment, Query, check_batch, check_record_id,
};
use crate::runtime::{CallContext, CallState, SandboxTrap};
use crate::scope::{Origin, RequestScope};
use crate::services::{
    AccountLink, JobOptions, Mail, MediaPatch, MediaQuery, MetaPatch, NewMedia, ServiceError,
    check_grant, check_job,
};

/// Error codes the guest can observe (also listed in `wit/plugin.wit`).
pub mod codes {
    pub const CAPABILITY_DENIED: &str = "capability_denied";
    pub const INVALID: &str = "invalid";
    pub const TOO_LARGE: &str = "too_large";
    pub const NOT_FOUND: &str = "not_found";
    pub const UNAVAILABLE: &str = "unavailable";
    /// Something changed meanwhile, or is taken (imports since 0.3).
    pub const CONFLICT: &str = "conflict";
    /// A quota is used up (imports since 0.3).
    pub const LIMIT: &str = "limit";

    /// What every import that reaches a host service can return.
    const SERVICE: &[&str] = &[
        CAPABILITY_DENIED,
        INVALID,
        TOO_LARGE,
        NOT_FOUND,
        UNAVAILABLE,
    ];

    /// What the imports interface 0.3 added can return.
    const SERVICE_0_3: &[&str] = &[
        CAPABILITY_DENIED,
        INVALID,
        TOO_LARGE,
        NOT_FOUND,
        UNAVAILABLE,
        CONFLICT,
        LIMIT,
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
        ("records-put", SERVICE_0_3),
        ("records-get", SERVICE_0_3),
        ("records-delete", SERVICE_0_3),
        ("records-query", SERVICE_0_3),
        ("records-aggregate", SERVICE_0_3),
        ("records-increment", SERVICE_0_3),
        ("records-batch", SERVICE_0_3),
        ("package-call", SERVICE_0_3),
        ("filter-handlers", SERVICE_0_3),
        ("filter-call", SERVICE_0_3),
        ("site-info", SERVICE_0_3),
        ("content-get", SERVICE_0_3),
        ("content-at", SERVICE_0_3),
        ("content-query", SERVICE_0_3),
        ("content-save", SERVICE_0_3),
        ("content-delete", SERVICE_0_3),
        ("translation-save", SERVICE_0_3),
        ("order-set", SERVICE_0_3),
        ("preview-link", SERVICE_0_3),
        ("preview-withdraw", SERVICE_0_3),
        ("can-view", SERVICE_0_3),
        ("account-sees", SERVICE_0_3),
        ("visitor-media-save", SERVICE_0_3),
        ("page-snapshot", SERVICE_0_3),
        ("upload-info", SERVICE_0_3),
        ("upload-read", SERVICE_0_3),
        ("upload-keep", SERVICE_0_3),
        ("upload-delete", SERVICE_0_3),
        ("upload-promote", SERVICE_0_3),
        ("client-signals", SERVICE_0_3),
        ("client-listed", SERVICE_0_3),
        ("client-address", SERVICE_0_3),
        ("visitor-contact", SERVICE_0_3),
        ("account-name", SERVICE_0_3),
        ("guest-id", SERVICE_0_3),
        ("remember", SERVICE_0_3),
        ("remembered", SERVICE_0_3),
        ("file-grant", SERVICE_0_3),
        ("file-revoke", SERVICE_0_3),
        ("consent-get", SERVICE_0_3),
        ("consent-set", SERVICE_0_3),
        ("gate-set", SERVICE_0_3),
        ("redirect-rules-set", SERVICE_0_3),
        ("short-link-set", SERVICE_0_3),
        ("short-link-remove", SERVICE_0_3),
        ("site-file-set", SERVICE_0_3),
        ("sitemap-set", SERVICE_0_3),
        ("cards-visible", SERVICE_0_3),
        ("mail-deliver", SERVICE_0_3),
        ("mail-senders", SERVICE_0_3),
        ("connection-state", SERVICE_0_3),
        ("connection-fetch", SERVICE_0_3),
        ("configured-fetch", SERVICE_0_3),
        ("media-import", SERVICE_0_3),
        ("media-read", SERVICE_0_3),
        ("links-query", SERVICE_0_3),
        ("links-recheck", SERVICE_0_3),
        ("mail-send", SERVICE_0_3),
        ("job-enqueue", SERVICE_0_3),
        ("job-cancel", SERVICE_0_3),
        ("media-get", SERVICE_0_3),
        ("media-query", SERVICE_0_3),
        ("media-save", SERVICE_0_3),
        ("media-update", SERVICE_0_3),
        ("meta-get", SERVICE_0_3),
        ("meta-set", SERVICE_0_3),
        ("account-link", SERVICE_0_3),
        ("account-grant", SERVICE_0_3),
        ("account-revoke", SERVICE_0_3),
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

/// A service's failure as the guest may see it: the message of an `unavailable` one may name
/// the host's insides, so it stays in the log.
fn from_service_error(plugin: &Identifier, error: ServiceError) -> types::PluginError {
    if error.code == codes::UNAVAILABLE {
        tracing::warn!(plugin = %plugin, error = %error.message, "plugin host service failed");
        return guest_error(codes::UNAVAILABLE, "the host service is unavailable");
    }
    guest_error(error.code, error.message)
}

/// Per-call broker state, owned by the store of one plugin call.
pub(crate) struct Broker {
    plugin: Identifier,
    granted: Arc<BTreeSet<Capability>>,
    host: Arc<dyn Host>,
    limits: Limits,
    declared: Arc<Declared>,
    /// Whose request the call answers, and through which packages it came.
    origin: Origin,
    /// What the call is charged to, unless it is a start probe.
    seat: Option<SharedSeat>,
    /// Whether the plugin is answering a visitor's request (not a hook or a job).
    is_request: bool,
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
    pub(crate) fn new(context: CallContext, deadline: Instant, is_request: bool) -> Self {
        Self {
            plugin: context.plugin,
            granted: context.granted,
            host: context.host,
            limits: context.limits,
            declared: context.declared,
            origin: context.origin,
            seat: context.seat,
            is_request,
            deadline,
            host_calls: 0,
            log_bytes: 0,
        }
    }

    pub(crate) fn plugin(&self) -> &Identifier {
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

    /// The single capability gate (`None`: what the import gives is every plugin's; the budget
    /// still counts). Returns `Err` (a trap) only when the call budget is
    /// exhausted; otherwise the guest gets `Ok(Err(..))` for denials and failures.
    async fn call<T, F, Fut>(
        &mut self,
        import: &'static str,
        required: impl Into<Option<Capability>>,
        operation: F,
    ) -> wasmtime::Result<GuestResult<T>>
    where
        F: FnOnce(Arc<dyn Host>, Identifier, Limits, Instant) -> Fut,
        Fut: Future<Output = GuestResult<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.host_calls = self.host_calls.saturating_add(1);
        if self.host_calls > self.limits.max_host_calls {
            return Err(wasmtime::Error::new(SandboxTrap::HostCallLimit(
                self.limits.max_host_calls,
            )));
        }
        if let Some(required) = required.into()
            && !self.granted.contains(&required)
        {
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
        // Whatever it does at the database ends with the call, also what takes no turn: its
        // connection is the site's (forty-ninth review AP8, AP11). Boxed: some of these are large,
        // and each wrapper would hold its own copy on the stack.
        let operation = corlith_core::deadline::within(
            self.deadline,
            Box::pin(operation(
                self.host.clone(),
                self.plugin.clone(),
                self.limits,
                self.deadline,
            )),
        );
        let answer = match (&self.seat, waits_for(import)) {
            (Some(seat), Waits::Database) => Seat::at_the_database(seat, operation)
                .await
                .map_err(wasmtime::Error::new)?,
            (Some(seat), Waits::Site) => Seat::at_the_site(seat, operation).await,
            (Some(seat), Waits::Network) => Seat::away(seat, operation).await,
            _ => operation.await,
        };
        Ok(answer.map_err(|error| documented(import, error)))
    }
}

/// What a host call waits for, as far as admission control is concerned.
enum Waits {
    /// The host's database, and nothing that runs other plugins' code.
    Database,
    /// The site's content or library: its database and its files, and hooks of other plugins.
    Site,
    /// Another server.
    Network,
    /// Anything else: charged like the guest's own time.
    Charged,
}

/// What the import `import` waits for ([`crate::admission`], "Waiting"). For the database only what
/// the host does itself: hooks of other plugins, which `Waits::Site` may run, would wait for a turn
/// at the database their caller holds. A handler of another package is that package's code and
/// nothing else: charged to who asked for it, too. So is `media-import`, which asks another server
/// first: how long that takes is the package's choice.
fn waits_for(import: &str) -> Waits {
    match import {
        "kv-get" | "kv-set" | "kv-delete" | "kv-list" | "config-get" | "records-put"
        | "records-get" | "records-delete" | "records-query" | "records-batch"
        | "records-aggregate" | "records-increment" | "mail-send" | "job-enqueue"
        | "job-cancel" => Waits::Database,
        "entity-get" | "entity-query" | "entity-save" | "entity-delete" | "content-get"
        | "content-at" | "content-query" | "content-save" | "content-delete"
        | "translation-save" | "order-set" | "meta-get" | "meta-set" | "media-get"
        | "media-query" | "media-read" | "media-save" | "media-update" | "visitor-media-save"
        | "upload-info" | "upload-read" | "upload-keep" | "upload-delete" | "upload-promote" => {
            Waits::Site
        }
        "http-fetch" | "configured-fetch" => Waits::Network,
        _ => Waits::Charged,
    }
}

/// What a service import works with, once the gate is passed.
struct Service {
    services: HostServices,
    host: Arc<dyn Host>,
    plugin: Identifier,
    declared: Arc<Declared>,
    granted: Arc<BTreeSet<Capability>>,
    is_request: bool,
    origin: Origin,
    deadline: Instant,
    limits: Limits,
    max: usize,
}

impl Service {
    /// JSON the guest wrote, as a type of the interface.
    fn read<T: serde::de::DeserializeOwned>(&self, what: &str, json: &str) -> ServiceCheck<T> {
        if json.len() > self.max {
            return Err(ServiceError::too_large(format!(
                "{what} exceeds {} bytes",
                self.max
            )));
        }
        serde_json::from_str(json)
            .map_err(|error| ServiceError::invalid(format!("{what} is malformed: {error}")))
    }

    fn write<T: serde::Serialize>(&self, value: &T) -> ServiceCheck<String> {
        let json = serde_json::to_string(value)
            .map_err(|error| ServiceError::unavailable(error.to_string()))?;
        if json.len() > self.max {
            return Err(ServiceError::too_large(format!(
                "the result exceeds {} bytes: ask for less",
                self.max
            )));
        }
        Ok(json)
    }

    /// The declaration of `name`: a collection the manifest does not declare does not exist.
    fn collection(&self, name: &str) -> ServiceCheck<&Collection> {
        self.declared.collections.get(name).ok_or_else(|| {
            ServiceError::invalid("the manifest declares no such `[records.<collection>]`")
        })
    }

    /// Mail to many names how to stop it: a public `POST` route of the plugin.
    fn check_unsubscribe(&self, mail: &Mail) -> ServiceCheck<()> {
        match &mail.unsubscribe {
            Some(route) if !self.declared.has_public_route(Method::Post, route) => {
                Err(ServiceError::invalid(
                    "`unsubscribe` must be a public POST route the manifest declares",
                ))
            }
            _ => Ok(()),
        }
    }

    /// Signing in starts and ends with a visitor's request, through a provider the plugin
    /// may send them to, with a secret and a callback of its own.
    fn check_link(&self, step: &AccountLink) -> ServiceCheck<()> {
        if !self.is_request {
            return Err(ServiceError::denied(
                "signing in happens only while answering a visitor's request",
            ));
        }
        step.check()?;
        let AccountLink::Begin {
            issuer,
            secret_setting,
            callback,
            ..
        } = step
        else {
            return Ok(());
        };
        let provider = HostName::new(issuer)
            .map_err(|why| ServiceError::invalid(format!("the issuer: {why}")))?;
        if !self.granted.contains(&Capability::Redirect(provider)) {
            return Err(ServiceError::denied(format!(
                "requires the `redirect:{issuer}` capability"
            )));
        }
        if !self.declared.secrets.contains(secret_setting) {
            return Err(ServiceError::invalid(
                "`secret_setting` must be a setting of type `secret`",
            ));
        }
        if callback.contains('?') || !self.declared.has_public_route(Method::Get, callback) {
            return Err(ServiceError::invalid(
                "`callback` must be a public GET route the manifest declares",
            ));
        }
        Ok(())
    }

    /// The visitor whose request this is, or whose page a piece is drawn on.
    fn visitor(&self) -> ServiceCheck<&Arc<RequestScope>> {
        self.origin.scope.as_ref().ok_or_else(|| {
            ServiceError::denied("only while answering a visitor: a hook or a job has none")
        })
    }

    /// [`visitor`](Self::visitor), for a request that may change something: anything written in
    /// a visitor's name, or kept in their browser, must not follow from a link they opened.
    fn changing_visitor(&self) -> ServiceCheck<&Arc<RequestScope>> {
        let scope = self.visitor()?;
        if scope.changes {
            Ok(scope)
        } else {
            Err(ServiceError::denied(
                "only while answering a request that changes something, never a GET",
            ))
        }
    }

    /// For what changes the site for every visitor: an administrator's request, or the
    /// plugin's own background work. No visitor's request ever causes it directly.
    fn administering(&self) -> ServiceCheck<()> {
        let scope = self.origin.scope.as_ref();
        if self.origin.job || scope.is_some_and(|scope| scope.admin && scope.changes) {
            Ok(())
        } else {
            Err(ServiceError::denied(
                "only from an administration route that changes something, or a job",
            ))
        }
    }

    /// For what an administrator has to ask for each time.
    fn administrator(&self) -> ServiceCheck<()> {
        match &self.origin.scope {
            Some(scope) if scope.admin && scope.changes => Ok(()),
            _ => Err(ServiceError::denied(
                "only from an administration route that changes something",
            )),
        }
    }

    /// How much of the media library the plugin sees.
    fn reach(&self) -> MediaReach {
        if self.granted.contains(&Capability::MediaRead) {
            MediaReach::Seen
        } else {
            MediaReach::Public
        }
    }

    /// Whether an administrator listed `role` in the plugin's settings. Asked for each
    /// call, so taking it off the list works at once.
    async fn check_role(&self, role: &str) -> ServiceCheck<()> {
        let listed = self.host.config_get(&self.plugin, GRANTABLE_ROLES).await?;
        let listed = listed
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|roles| roles.iter().any(|listed| listed.as_str() == Some(role)));
        if listed {
            Ok(())
        } else {
            Err(ServiceError::denied(format!(
                "no administrator listed the role in `{GRANTABLE_ROLES}`"
            )))
        }
    }
}

type ServiceCheck<T> = std::result::Result<T, ServiceError>;

fn service_type(name: &str) -> ServiceCheck<Identifier> {
    let name =
        Identifier::new(name).map_err(|_| ServiceError::invalid("entity type must be a key"))?;
    if corlith_core::is_closed_entity_type(name.as_str()) {
        return Err(ServiceError::denied(format!(
            "`{name}` is not available to plugins"
        )));
    }
    Ok(name)
}

fn check_item_id(id: &str) -> ServiceCheck<()> {
    crate::services::check_key("the id", id)
}

impl Broker {
    /// What reading the media library requires here: `media:public` where that alone is granted,
    /// and then no more of the library is seen ([`Service::reach`]).
    fn library(&self) -> Capability {
        if self.granted.contains(&Capability::MediaRead)
            || !self.granted.contains(&Capability::MediaPublic)
        {
            Capability::MediaRead
        } else {
            Capability::MediaPublic
        }
    }

    /// [`call`](Self::call) for the services of interface 0.3.
    async fn service<T, F, Fut>(
        &mut self,
        import: &'static str,
        required: impl Into<Option<Capability>>,
        operation: F,
    ) -> wasmtime::Result<GuestResult<T>>
    where
        F: FnOnce(Service) -> Fut + Send + 'static,
        Fut: Future<Output = ServiceCheck<T>> + Send + 'static,
        T: Send + 'static,
    {
        let (declared, granted) = (self.declared.clone(), self.granted.clone());
        let (origin, is_request) = (self.origin.clone(), self.is_request);
        self.call(
            import,
            required,
            move |host, plugin, limits, deadline| async move {
                let service = Service {
                    services: host.services(),
                    host,
                    plugin: plugin.clone(),
                    declared,
                    granted,
                    is_request,
                    origin,
                    deadline,
                    limits,
                    max: limits.max_payload_bytes,
                };
                operation(service)
                    .await
                    .map_err(|error| from_service_error(&plugin, error))
            },
        )
        .await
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

fn entity_type(name: &str) -> GuestResult<Identifier> {
    Identifier::new(name).map_err(|_| guest_error(codes::INVALID, "entity type must be a key"))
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
            .call(
                "log",
                Capability::Log,
                move |host, plugin, _, _| async move {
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
                },
            )
            .await
    }

    async fn kv_get(&mut self, key: String) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .call(
                "kv-get",
                Capability::Kv,
                move |host, plugin, limits, _| async move {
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
                move |host, plugin, limits, _| async move {
                    check_key("key", &key, limits.max_kv_key_bytes)?;
                    check_stored_len("value", &value, limits.max_kv_value_bytes)?;
                    // PostgreSQL keeps none; refused alike on every database.
                    if value.contains('\0') {
                        return Err(guest_error(
                            codes::INVALID,
                            "the value must not contain a zero byte",
                        ));
                    }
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
                move |host, plugin, limits, _| async move {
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
                move |host, plugin, limits, _| async move {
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
                    move |host, plugin, limits, _| async move {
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
                    move |host, plugin, limits, _| async move {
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
                    move |host, plugin, limits, _| async move {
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
                    move |host, plugin, limits, _| async move {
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
                move |host, plugin, limits, _| async move {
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
                move |host, plugin, limits, deadline| async move {
                    fetch(
                        host,
                        plugin,
                        limits,
                        deadline,
                        &granted_hosts,
                        request,
                        None,
                    )
                    .await
                },
            )
            .await
    }

    async fn records_put(
        &mut self,
        collection_name: String,
        id: String,
        value: String,
        expected: Option<u64>,
    ) -> wasmtime::Result<GuestResult<u64>> {
        self.broker
            .service(
                "records-put",
                Capability::Records,
                move |service| async move {
                    let collection = service.collection(&collection_name)?;
                    check_record_id(&id)?;
                    let value: Value = service.read("the record", &value)?;
                    collection.check_record(&value)?;
                    service
                        .services
                        .records
                        .put(
                            &service.plugin,
                            &collection_name,
                            collection,
                            &id,
                            value,
                            expected,
                        )
                        .await
                },
            )
            .await
    }

    async fn records_get(
        &mut self,
        collection_name: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .service(
                "records-get",
                Capability::Records,
                move |service| async move {
                    service.collection(&collection_name)?;
                    check_record_id(&id)?;
                    let stored = service
                        .services
                        .records
                        .get(&service.plugin, &collection_name, &id)
                        .await?;
                    stored.map(|stored| service.write(&stored)).transpose()
                },
            )
            .await
    }

    async fn records_delete(
        &mut self,
        collection_name: String,
        id: String,
        expected: Option<u64>,
    ) -> wasmtime::Result<GuestResult<bool>> {
        self.broker
            .service(
                "records-delete",
                Capability::Records,
                move |service| async move {
                    service.collection(&collection_name)?;
                    check_record_id(&id)?;
                    service
                        .services
                        .records
                        .delete(&service.plugin, &collection_name, &id, expected)
                        .await
                },
            )
            .await
    }

    async fn records_query(
        &mut self,
        collection_name: String,
        query: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "records-query",
                Capability::Records,
                move |service| async move {
                    let collection = service.collection(&collection_name)?;
                    let query: Query = service.read("the query", &query)?;
                    query.check(collection)?;
                    let records = &service.services.records;
                    let page = if query.matches.is_some() {
                        records
                            .search(&service.plugin, &collection_name, collection, query)
                            .await?
                    } else {
                        records
                            .query(&service.plugin, &collection_name, collection, query)
                            .await?
                    };
                    service.write(&page)
                },
            )
            .await
    }

    async fn records_batch(&mut self, changes: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "records-batch",
                Capability::Records,
                move |service| async move {
                    let changes: Vec<Change> = service.read("the batch", &changes)?;
                    let declared = &service.declared.collections;
                    check_batch(&changes, declared)?;
                    let records = &service.services.records;
                    let done = records.batch(&service.plugin, declared, changes).await?;
                    service.write(&done)
                },
            )
            .await
    }

    async fn records_aggregate(
        &mut self,
        collection_name: String,
        aggregate: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "records-aggregate",
                Capability::Records,
                move |service| async move {
                    let collection = service.collection(&collection_name)?;
                    let aggregate: Aggregate = service.read("the aggregate", &aggregate)?;
                    aggregate.check(collection)?;
                    let groups = service
                        .services
                        .records
                        .aggregate(&service.plugin, &collection_name, collection, aggregate)
                        .await?;
                    service.write(&groups)
                },
            )
            .await
    }

    async fn records_increment(
        &mut self,
        collection_name: String,
        id: String,
        change: String,
    ) -> wasmtime::Result<GuestResult<i64>> {
        self.broker
            .service(
                "records-increment",
                Capability::Records,
                move |service| async move {
                    let collection = service.collection(&collection_name)?;
                    check_record_id(&id)?;
                    let change: Increment = service.read("the change", &change)?;
                    change.check(collection)?;
                    service
                        .services
                        .records
                        .increment(&service.plugin, &collection_name, collection, &id, change)
                        .await
                },
            )
            .await
    }

    async fn mail_send(&mut self, mail: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "mail-send",
                Capability::MailSend,
                move |service| async move {
                    let mail: Mail = service.read("the message", &mail)?;
                    mail.check()?;
                    service.check_unsubscribe(&mail)?;
                    service.services.mail_jobs.send(&service.plugin, mail).await
                },
            )
            .await
    }

    async fn job_enqueue(
        &mut self,
        name: String,
        payload: String,
        options: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("job-enqueue", Capability::Jobs, move |service| async move {
                let payload: Value = service.read("the payload", &payload)?;
                let options: JobOptions = service.read("the options", &options)?;
                check_job(&name, &payload, &options)?;
                service
                    .services
                    .mail_jobs
                    .enqueue(&service.plugin, &name, payload, options)
                    .await
            })
            .await
    }

    async fn job_cancel(&mut self, key: String) -> wasmtime::Result<GuestResult<bool>> {
        self.broker
            .service("job-cancel", Capability::Jobs, move |service| async move {
                crate::services::check_key("the job key", &key)?;
                service
                    .services
                    .mail_jobs
                    .cancel(&service.plugin, &key)
                    .await
            })
            .await
    }

    async fn media_get(&mut self, id: String) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .service(
                "media-get",
                self.broker.library(),
                move |service| async move {
                    check_item_id(&id)?;
                    let item = service
                        .services
                        .data
                        .media_get(&service.plugin, &id, service.reach())
                        .await?;
                    item.map(|item| service.write(&item)).transpose()
                },
            )
            .await
    }

    async fn media_query(&mut self, query: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "media-query",
                self.broker.library(),
                move |service| async move {
                    let query: MediaQuery = service.read("the query", &query)?;
                    query.check()?;
                    service.write(
                        &service
                            .services
                            .data
                            .media_query(&service.plugin, query, service.reach())
                            .await?,
                    )
                },
            )
            .await
    }

    async fn media_save(
        &mut self,
        file: String,
        bytes: Vec<u8>,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "media-save",
                Capability::MediaWrite,
                move |service| async move {
                    let file: NewMedia = service.read("the file", &file)?;
                    file.check(&bytes)?;
                    service.write(
                        &service
                            .services
                            .data
                            .media_save(&service.plugin, file, bytes)
                            .await?,
                    )
                },
            )
            .await
    }

    async fn media_update(
        &mut self,
        id: String,
        patch: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "media-update",
                Capability::MediaWrite,
                move |service| async move {
                    check_item_id(&id)?;
                    let patch: MediaPatch = service.read("the change", &patch)?;
                    patch.check()?;
                    service.write(
                        &service
                            .services
                            .data
                            .media_update(&service.plugin, &id, patch, service.reach())
                            .await?,
                    )
                },
            )
            .await
    }

    async fn meta_get(
        &mut self,
        entity_type: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        self.broker
            .service(
                "meta-get",
                Capability::ContentMeta,
                move |service| async move {
                    let entity_type = service_type(&entity_type)?;
                    check_item_id(&id)?;
                    let meta = service
                        .services
                        .data
                        .meta_get(&service.plugin, &entity_type, &id)
                        .await?;
                    meta.map(|meta| service.write(&meta)).transpose()
                },
            )
            .await
    }

    async fn meta_set(
        &mut self,
        entity_type: String,
        id: String,
        patch: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "meta-set",
                Capability::ContentMeta,
                move |service| async move {
                    let entity_type = service_type(&entity_type)?;
                    check_item_id(&id)?;
                    let patch: MetaPatch = service.read("the change", &patch)?;
                    patch.check()?;
                    service.write(
                        &service
                            .services
                            .data
                            .meta_set(&service.plugin, &entity_type, &id, patch)
                            .await?,
                    )
                },
            )
            .await
    }

    async fn account_link(&mut self, step: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "account-link",
                Capability::AccountsSignIn,
                move |service| async move {
                    let step: AccountLink = service.read("the step", &step)?;
                    service.check_link(&step)?;
                    service.write(
                        &service
                            .services
                            .data
                            .account_link(&service.plugin, step)
                            .await?,
                    )
                },
            )
            .await
    }

    async fn account_grant(
        &mut self,
        account: String,
        role: String,
        until: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        self.broker
            .service(
                "account-grant",
                Capability::AccountsRoles,
                move |service| async move {
                    check_grant(&account, &role, Some(&until))?;
                    service.check_role(&role).await?;
                    service
                        .services
                        .data
                        .account_grant(&service.plugin, &account, &role, &until)
                        .await
                },
            )
            .await
    }

    async fn account_revoke(
        &mut self,
        account: String,
        role: String,
    ) -> wasmtime::Result<GuestResult<bool>> {
        self.broker
            .service(
                "account-revoke",
                Capability::AccountsRoles,
                move |service| async move {
                    check_grant(&account, &role, None)?;
                    service
                        .services
                        .data
                        .account_revoke(&service.plugin, &account, &role)
                        .await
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
    plugin: Identifier,
    limits: Limits,
    deadline: Instant,
    granted_hosts: &BTreeSet<HostName>,
    request: types::HttpRequest,
    // Added by the host after the guest's own headers are checked.
    token: Option<&str>,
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
    if let Some(token) = token {
        headers.push(("authorization".to_owned(), format!("Bearer {token}")));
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

#[path = "broker_content.rs"]
mod content;
#[path = "broker_outside.rs"]
mod outside;
#[path = "broker_packages.rs"]
mod packages;
#[path = "broker_visitors.rs"]
mod visitors;

#[cfg(test)]
#[path = "broker_services_tests.rs"]
mod services_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A package chooses the server `media-import` asks, and how slow it is.
    #[test]
    fn waiting_for_another_server_within_an_import_is_charged() {
        assert!(matches!(waits_for("media-import"), Waits::Charged));
        assert!(matches!(waits_for("media-save"), Waits::Site));
    }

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
            codes::CONFLICT,
            codes::LIMIT,
        ] {
            assert!(
                documented.contains(&format!("`{code}`")),
                "{code} undocumented"
            );
        }
    }

    #[test]
    fn every_import_documents_its_codes_in_every_interface_version() {
        let current = include_str!("../../../wit/plugin.wit");
        let previous = include_str!("../../../wit/frozen/plugin@0.2.0.wit");
        let frozen = include_str!("../../../wit/frozen/plugin@0.1.0.wit");
        let every_code = [
            codes::CAPABILITY_DENIED,
            codes::INVALID,
            codes::TOO_LARGE,
            codes::NOT_FOUND,
            codes::UNAVAILABLE,
        ];
        // Every code any import can return is in the type-level list of every version
        // (0.1 documents codes only there; it is frozen).
        for (wit, new) in [
            (current, &[codes::CONFLICT, codes::LIMIT][..]),
            (previous, &[]),
            (frozen, &[]),
        ] {
            let listed = wit
                .lines()
                .skip_while(|line| !line.contains("stable machine-readable identifier"))
                .take(2)
                .collect::<String>();
            for code in every_code.iter().chain(new) {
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
            // An import the older versions have is in both, and returns there only the codes
            // they list; the new codes belong to new imports.
            let old = frozen.contains(&declaration);
            assert_eq!(previous.contains(&declaration), old, "{import}");
            assert_eq!(!returned.contains(codes::CONFLICT), old, "{import}");
        }
        // No import of the current version is missing from the table.
        let imports = current
            .lines()
            .filter(|line| line.starts_with("    ") && line.contains(": func("))
            .filter(|line| !line.contains("export"))
            .count();
        assert_eq!(imports, codes::IMPORT_ERRORS.len());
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
            CallContext {
                seat: None,
                plugin: Identifier::new("p").expect("id"),
                granted: Arc::default(),
                host: Arc::new(crate::testing::MemoryHost::new()),
                limits: Limits {
                    max_log_bytes_per_call: 10,
                    ..Limits::default()
                },
                declared: Arc::default(),
                origin: Origin::default(),
            },
            Instant::now(),
            false,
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
