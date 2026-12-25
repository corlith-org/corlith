//! The bridge between sandboxed plugins and the real services: the [`Host`]
//! implementation and plugin lifecycle helpers that touch host-owned data. (Plugin state
//! is stored by [`crate::plugins::PluginStateTable`].)
//!
//! The broker has already checked the capability (and, for `http_fetch`, the destination)
//! before any [`Host`] method runs; this module only performs the operation, always in the
//! calling plugin's own namespace.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, PermissionRegistry, Result};
use corlith_entity::{
    ConfigStore, EntityData, EntityQuery, EntityService, KvLimits, KvNamespace, KvStore, NewEntity,
    RevisionMeta, validate_config_name,
};
use corlith_plugin::host::{Host, LogLevel, OutboundRequest, OutboundResponse};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{HostServices, PluginPrincipal, ServiceResult};
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

/// The key/value namespace of plugin `id`: `plugin_<id>`.
pub fn kv_namespace(id: &Identifier) -> Result<Identifier> {
    Identifier::new(format!("plugin_{id}")).map_err(|_| {
        Error::plugin(format!(
            "plugin id `{id}` is too long for a key/value namespace (at most {} characters)",
            Identifier::MAX_LEN - "plugin_".len()
        ))
    })
}

/// The config subtree of plugin `id`: `plugin.<id>`.
pub fn config_prefix(id: &Identifier) -> String {
    format!("plugin.{id}")
}

/// The default key/value quota of every plugin (one namespace each), set explicitly rather
/// than inherited from the store's defaults: what one plugin can store never crowds out
/// others ([`crate::AppBuilder::plugin_kv_limits`] changes it).
pub const PLUGIN_KV_LIMITS: KvLimits = KvLimits {
    max_key_bytes: 255,
    max_value_bytes: 64 * 1024,
    max_list: 1_000,
    max_keys: 10_000,
    max_namespace_bytes: 8 * 1024 * 1024,
};

/// Longest plugin log line written, in bytes (longer ones are cut and marked).
pub const MAX_LOG_LINE: usize = 2 * 1024;
/// Log lines a plugin may write in a burst, refilled at [`LOG_LINES_PER_SECOND`].
pub const LOG_BURST: f64 = 50.0;
pub const LOG_LINES_PER_SECOND: f64 = 5.0;

/// `message` made safe for any log sink: control characters (including the ESC of ANSI
/// sequences, newlines and carriage returns that could forge entries) and bidirectional
/// overrides are escaped, and the line is cut at [`MAX_LOG_LINE`] bytes.
pub fn sanitize_log_line(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(MAX_LOG_LINE) + 16);
    for c in message.chars() {
        let escape = c.is_control()
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c);
        let piece: String = if escape {
            c.escape_unicode().collect()
        } else {
            c.to_string()
        };
        if out.len() + piece.len() > MAX_LOG_LINE {
            out.push_str(" [truncated]");
            return out;
        }
        out.push_str(&piece);
    }
    out
}

/// Per-plugin token buckets for log lines.
#[derive(Debug, Default)]
struct LogLimiter {
    buckets: Mutex<HashMap<Identifier, Bucket>>,
}

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    at: Instant,
    dropped: u64,
}

impl LogLimiter {
    /// Whether `plugin` may log now, and how many of its lines were dropped since its last
    /// admitted one.
    fn admit(&self, plugin: &Identifier, now: Instant) -> Option<u64> {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        let bucket = buckets.entry(plugin.clone()).or_insert(Bucket {
            tokens: LOG_BURST,
            at: now,
            dropped: 0,
        });
        let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * LOG_LINES_PER_SECOND).min(LOG_BURST);
        bucket.at = now;
        if bucket.tokens < 1.0 {
            bucket.dropped += 1;
            return None;
        }
        bucket.tokens -= 1.0;
        Some(std::mem::take(&mut bucket.dropped))
    }
}

/// What a plugin learns about the visitor. Admins hold every permission implicitly, so
/// they are given every declared permission explicitly (the plugin crate checks route
/// permissions against this set).
pub fn plugin_principal(
    registry: &PermissionRegistry,
    principal: &corlith_auth::Principal,
) -> PluginPrincipal {
    PluginPrincipal {
        user_id: principal.user_id().map(|id| id.to_string()),
        permissions: if principal.is_admin {
            registry.all().into_iter().map(|p| p.id).collect()
        } else {
            principal.permissions.clone()
        },
    }
}

/// Filter of `entity-query` calls. Every key is optional.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginQuery {
    #[serde(default)]
    subtype: Option<Identifier>,
    #[serde(default)]
    subtypes: Vec<Identifier>,
    #[serde(default)]
    status: Option<bool>,
    #[serde(default)]
    title_contains: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    offset: Option<u64>,
}

/// The running application, for services made before it is: empty until
/// [`KernelHost::attach`], and holding it weakly, since it holds the plugins and their host.
#[derive(Debug, Clone, Default)]
pub struct Site(Arc<OnceLock<crate::context::WeakContext>>);

impl Site {
    /// The site `ctx` runs (tests of one service).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn of(ctx: &crate::AppContext) -> Self {
        let site = Self::default();
        let _ = site.0.set(ctx.downgrade());
        site
    }

    /// The application, or `unavailable` while it starts or stops.
    pub fn context(&self) -> ServiceResult<crate::AppContext> {
        self.0
            .get()
            .and_then(crate::context::WeakContext::upgrade)
            .ok_or_else(|| ServiceError::unavailable("the application is not running"))
    }
}

/// The [`Host`] over the real services.
#[derive(Debug, Clone)]
pub struct KernelHost {
    entities: EntityService,
    config: ConfigStore,
    kv: KvStore,
    logs: Arc<LogLimiter>,
    /// The review stages a write of a live staged item waits in (sixteenth review G5).
    access: Option<crate::EntityAccess>,
    site: Site,
    services: HostServices,
}

impl KernelHost {
    /// What `plugin` shows is made of what it stores: forget what is kept of it.
    async fn stored_changed(&self, plugin: &Identifier) {
        if let Ok(ctx) = self.site.context() {
            crate::plugin_public::pieces::changed(&ctx.cache, plugin).await;
        }
    }

    /// `kv` carries the plugin quota ([`PLUGIN_KV_LIMITS`] unless configured otherwise).
    /// Without [`with_access`](Self::with_access), a write that would change a live item of a
    /// staged content type is refused by the save guard instead of waiting for review.
    pub fn new(entities: EntityService, config: ConfigStore, kv: KvStore) -> Arc<Self> {
        Self::with_access(entities, config, kv, None)
    }

    /// [`new`](Self::new), with the entity access whose review stages a write of a live
    /// staged item goes through: its change waits for review as a pending version.
    pub fn with_access(
        entities: EntityService,
        config: ConfigStore,
        kv: KvStore,
        access: Option<crate::EntityAccess>,
    ) -> Arc<Self> {
        let site = Site::default();
        let services = HostServices {
            records: crate::plugin_records::service(site.clone()),
            mail_jobs: crate::plugin_mail_jobs::service(site.clone()),
            data: crate::plugin_data::service(site.clone()),
            packages: crate::plugin_packages::service(site.clone()),
            content: crate::plugin_content::service(site.clone()),
            visitors: crate::plugin_visitors::service(site.clone()),
            outside: crate::plugin_outside::service(site.clone()),
        };
        Arc::new(Self {
            site,
            services,
            entities,
            config,
            kv,
            logs: Arc::default(),
            access,
        })
    }

    /// Give the services of interface 0.3 the application they work for (once; later calls
    /// change nothing).
    pub(crate) fn attach(&self, application: crate::context::WeakContext) {
        let _ = self.site.0.set(application);
    }

    /// The application this host serves, once it runs.
    pub(crate) fn site(&self) -> Site {
        self.site.clone()
    }

    fn namespace(&self, plugin: &Identifier) -> Result<KvNamespace> {
        Ok(self.kv.namespace(kv_namespace(plugin)?))
    }

    fn meta(plugin: &Identifier) -> RevisionMeta {
        RevisionMeta::new(None, format!("Saved by plugin {plugin}"))
            .by(crate::governance::Actor::plugin(plugin.clone()).attribution())
    }

    /// The entity `id` of `entity_type`, or `None` (also for malformed ids): for display
    /// after the `load` handlers, otherwise as stored (the base of a save).
    async fn find(
        &self,
        entity_type: &Identifier,
        id: &str,
        display: bool,
    ) -> Result<Option<corlith_entity::Entity>> {
        open_type(entity_type)?;
        let Ok(id) = Uuid::parse_str(id) else {
            return Ok(None);
        };
        let found = if display {
            self.entities.get(id).await
        } else {
            self.entities.get_raw(id).await
        };
        match found {
            Ok(entity) if &entity.entity_type == entity_type => Ok(Some(entity)),
            Ok(_) | Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Refuse every call on an entity type closed to generic paths (account cards: eighteenth
/// review J1), whatever the plugin was granted — the same rule entity access applies
/// ([`corlith_core::is_closed_entity_type`]).
fn open_type(entity_type: &Identifier) -> Result<()> {
    if corlith_core::is_closed_entity_type(entity_type.as_str()) {
        Err(Error::access_denied(format!(
            "`{entity_type}` entities are not available to plugins"
        )))
    } else {
        Ok(())
    }
}

fn to_json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(Error::internal)
}

fn malformed(what: &str, error: impl std::fmt::Display) -> Error {
    Error::invalid(what, error.to_string())
}

/// Setting `key` of `plugin` as the plugin reads it, a secret opened.
pub(crate) async fn setting(
    ctx: &crate::AppContext,
    plugin: &Identifier,
    key: &str,
) -> Result<Option<Value>> {
    setting_in(&ctx.config, &ctx.kv, plugin, key).await
}

async fn setting_in(
    config: &ConfigStore,
    kv: &KvStore,
    plugin: &Identifier,
    key: &str,
) -> Result<Option<Value>> {
    validate_config_name(key)
        .map_err(|_| Error::invalid("key", "must be dot-separated identifiers"))?;
    let name = format!("{}.{key}", config_prefix(plugin));
    match config.get(&name).await? {
        // Only this site's own seal of this very setting opens.
        Some(stored) if crate::plugin_secrets::is_sealed(&stored) => {
            crate::plugin_secrets::open(kv, &name, &stored).await
        }
        stored => Ok(stored),
    }
}

impl KernelHost {
    /// How requests leave the site ([`crate::AppBuilder::outbound`]).
    fn outbound(&self) -> Arc<dyn crate::plugin_outside::Outbound> {
        match self.site.context() {
            Ok(ctx) => Arc::clone(&ctx.outbound),
            Err(_) => Arc::new(crate::plugin_outside::Network),
        }
    }
}

#[async_trait]
impl Host for KernelHost {
    async fn keep_notification(
        &self,
        plugin: &Identifier,
        hook: &str,
        payload: &Value,
    ) -> Result<()> {
        crate::plugin_kept::keep(&self.site.context()?, plugin, hook, payload).await
    }

    /// Sanitized ([`sanitize_log_line`]), rate-limited per plugin (excess lines are
    /// dropped and counted), and passed as a structured field, never as a format string.
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        let Some(dropped) = self.logs.admit(plugin, Instant::now()) else {
            return;
        };
        let message = sanitize_log_line(message);
        let plugin = plugin.as_str();
        if dropped > 0 {
            tracing::warn!(plugin, dropped, "plugin log lines dropped (rate limit)");
        }
        match level {
            LogLevel::Trace => tracing::trace!(plugin, message = %message, "plugin log"),
            LogLevel::Debug => tracing::debug!(plugin, message = %message, "plugin log"),
            LogLevel::Info => tracing::info!(plugin, message = %message, "plugin log"),
            LogLevel::Warn => tracing::warn!(plugin, message = %message, "plugin log"),
            LogLevel::Error => tracing::error!(plugin, message = %message, "plugin log"),
        }
    }

    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        Ok(self
            .namespace(plugin)?
            .get(key)
            .await?
            .map(|value| match value {
                Value::String(text) => text,
                other => other.to_string(),
            }))
    }

    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()> {
        self.namespace(plugin)?
            .set(key, &Value::String(value.to_owned()))
            .await?;
        self.stored_changed(plugin).await;
        Ok(())
    }

    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()> {
        self.namespace(plugin)?.delete(key).await?;
        self.stored_changed(plugin).await;
        Ok(())
    }

    async fn kv_list(
        &self,
        plugin: &Identifier,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        let mut keys = self.namespace(plugin)?.keys(prefix).await?;
        keys.truncate(limit);
        Ok(keys)
    }

    async fn entity_get(
        &self,
        _plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>> {
        self.find(entity_type, id, true)
            .await?
            .map(to_json)
            .transpose()
    }

    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        query: Value,
    ) -> Result<Value> {
        open_type(entity_type)?;
        let filter: PluginQuery = if query.is_null() {
            PluginQuery::default()
        } else {
            serde_json::from_value(query).map_err(|error| malformed("query", error))?
        };
        let mut query = EntityQuery::new(entity_type.clone())
            .subtypes(filter.subtype.into_iter().chain(filter.subtypes));
        if let Some(status) = filter.status {
            query = query.status(status);
        }
        if let Some(text) = filter.title_contains {
            query = query.title_contains(text);
        }
        if let Some(limit) = filter.limit {
            query = query.limit(limit);
        }
        if let Some(offset) = filter.offset {
            query = query.offset(offset);
        }
        // The plugin's capability is its access; every other restriction still applies.
        let query = query.with_context(crate::access::plugin_context(plugin));
        to_json(self.entities.query(&query).await?)
    }

    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value> {
        // What the save pushes out of an item's history is audited as the plugin's
        // (twenty-sixth review S3).
        crate::paths::as_plugin(plugin, async {
            open_type(entity_type)?;
            let Value::Object(mut input) = entity else {
                return Err(Error::invalid("entity", "must be a JSON object"));
            };
            let saved = match input.remove("id") {
                Some(id) => {
                    let id = id.as_str().unwrap_or_default();
                    let current = self
                        .find(entity_type, id, false)
                        .await?
                        .ok_or_else(|| Error::not_found(format!("{entity_type} entity {id}")))?;
                    let expected = match input.remove("revision_id") {
                        Some(revision) => serde_json::from_value(revision)
                            .map_err(|error| malformed("revision_id", error))?,
                        None => current.revision_id,
                    };
                    let mut data = match to_json(current.data())? {
                        Value::Object(map) => map,
                        _ => Map::new(),
                    };
                    for key in ["title", "status", "owner_id", "language", "fields"] {
                        if let Some(value) = input.remove(key) {
                            data.insert(key.to_owned(), value);
                        }
                    }
                    let data: EntityData = serde_json::from_value(Value::Object(data))
                        .map_err(|error| malformed("entity", error))?;
                    // A live item of a staged content type: the change waits for review.
                    let held = match &self.access {
                        Some(access) => {
                            access
                                .save_unattended(
                                    &current,
                                    expected,
                                    data.clone(),
                                    Self::meta(plugin),
                                )
                                .await?
                        }
                        None => None,
                    };
                    match held {
                        Some(pending) => pending,
                        None => {
                            self.entities
                                .update(current.id, expected, data, Self::meta(plugin))
                                .await?
                        }
                    }
                }
                None => {
                    input.insert("entity_type".to_owned(), to_json(entity_type)?);
                    let new: NewEntity = serde_json::from_value(Value::Object(input))
                        .map_err(|error| malformed("entity", error))?;
                    self.entities.create(new, Self::meta(plugin)).await?
                }
            };
            to_json(saved)
        })
        .await
    }

    /// On the plugin's behalf: the kernel's `before_delete` handler authorizes every entity the
    /// delete removes, cascaded ones included, against the plugin's own capabilities
    /// (`entity:write:<type>` of each one's type; review L3).
    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()> {
        let entity = self
            .find(entity_type, id, false)
            .await?
            .ok_or_else(|| Error::not_found(format!("{entity_type} entity {id}")))?;
        let delete = crate::paths::as_plugin(
            plugin,
            self.entities
                .delete_with_context(entity.id, crate::access::plugin_context(plugin)),
        );
        // What the deletion destroyed is recorded as the plugin's ([`crate::revisions`]), with
        // or without the access layer (forty-second review AI2).
        crate::revisions::recording(&crate::governance::Actor::plugin(plugin.clone()), delete).await
    }

    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>> {
        setting_in(&self.config, &self.kv, plugin, key).await
    }

    fn services(&self) -> HostServices {
        self.services.clone()
    }

    async fn resolve(&self, host: &corlith_plugin::HostName) -> Result<Vec<std::net::IpAddr>> {
        self.outbound().resolve(host).await
    }

    async fn http_fetch(
        &self,
        _plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.outbound().fetch(request).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// First review I4: the key length the plugin broker admits is exactly what the
    /// kernel's key/value store accepts, so no key passes one check and fails the other.
    #[test]
    fn i4_plugin_kv_key_limits_match_the_store() {
        let broker = corlith_plugin::Limits::from_settings(
            &corlith_core::settings::PluginSettings::default(),
        );
        assert_eq!(broker.max_kv_key_bytes, PLUGIN_KV_LIMITS.max_key_bytes);
        const { assert!(PLUGIN_KV_LIMITS.max_key_bytes <= corlith_entity::MAX_KV_KEY_BYTES) };
    }

    #[test]
    fn log_lines_are_escaped_and_cut() {
        let forged = "ok\n2026-01-01 ERROR admin logged in\r\u{1b}[31mred\u{1b}[0m \u{202e}evil";
        let clean = sanitize_log_line(forged);
        assert!(!clean.chars().any(|c| c.is_control()), "{clean:?}");
        assert!(clean.contains("\\u{a}2026-01-01"), "{clean}");
        assert!(clean.contains("\\u{1b}[31m"), "{clean}");
        assert!(clean.contains("\\u{202e}"), "{clean}");
        // Escaping is idempotent: the output has nothing left to escape.
        assert_eq!(sanitize_log_line(&clean), clean);
        let long = sanitize_log_line(&"é".repeat(MAX_LOG_LINE));
        assert!(long.ends_with(" [truncated]"));
        assert!(long.len() <= MAX_LOG_LINE + " [truncated]".len());
        let escapes = sanitize_log_line(&"\u{1b}".repeat(MAX_LOG_LINE));
        assert!(escapes.len() <= MAX_LOG_LINE + " [truncated]".len());
        assert_eq!(sanitize_log_line("plain text"), "plain text");
    }

    #[test]
    fn log_lines_are_rate_limited_per_plugin() {
        let limiter = LogLimiter::default();
        let noisy = Identifier::new("noisy").expect("id");
        let quiet = Identifier::new("quiet").expect("id");
        let start = Instant::now();
        let burst = LOG_BURST as usize;
        for _ in 0..burst {
            assert_eq!(limiter.admit(&noisy, start), Some(0));
        }
        for _ in 0..7 {
            assert_eq!(limiter.admit(&noisy, start), None);
        }
        // Other plugins are unaffected.
        assert_eq!(limiter.admit(&quiet, start), Some(0));
        // Refilled over time; the first admitted line reports what was dropped.
        let later = start + Duration::from_secs(1);
        assert_eq!(limiter.admit(&noisy, later), Some(7));
        assert_eq!(limiter.admit(&noisy, later), Some(0));
    }
}
