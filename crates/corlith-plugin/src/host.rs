//! The [`Host`] trait: the only way sandboxed plugins reach the rest of the system.
//!
//! The kernel implements it against the real entity, config and key/value services. By the
//! time a method here is called the broker has already checked the capability, validated
//! sizes and (for `http_fetch`) the destination, so implementations only perform the
//! operation. Every method receives the calling plugin's id: implementations must use it
//! as the namespace and never take a namespace from the guest.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use serde_json::Value;

use crate::capability::HostName;
use crate::host_services::HostServices;

/// Severity of a plugin log message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// An outbound request that passed every broker check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRequest {
    /// `GET`, `HEAD`, `POST`, `PUT`, `PATCH` or `DELETE`.
    pub method: String,
    /// Normalized absolute URL.
    pub url: String,
    /// The allow-listed host the URL names.
    pub host: HostName,
    /// Public addresses `host` resolved to; connect only to these (DNS pinning).
    pub addresses: Vec<SocketAddr>,
    /// Filtered request headers (no hop-by-hop, `host` or proxy headers).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Abort and fail once the response body exceeds this.
    pub max_response_bytes: usize,
    /// Give up after this long.
    pub timeout: Duration,
    /// Whether plain `http` was permitted for this request (development only).
    pub allow_http: bool,
}

/// The response to an [`OutboundRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutboundResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Services available to plugins. Object-safe; held as `Arc<dyn Host>`.
#[async_trait]
pub trait Host: Send + Sync + 'static {
    /// Record a message from `plugin`. The default writes to `tracing`.
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        let plugin = plugin.as_str();
        match level {
            LogLevel::Trace => tracing::trace!(plugin, "{message}"),
            LogLevel::Debug => tracing::debug!(plugin, "{message}"),
            LogLevel::Info => tracing::info!(plugin, "{message}"),
            LogLevel::Warn => tracing::warn!(plugin, "{message}"),
            LogLevel::Error => tracing::error!(plugin, "{message}"),
        }
    }

    /// Keep a notification `plugin` had no place for (`payload` as it was to be delivered), to be
    /// given to [`PluginManager::deliver_kept`](crate::PluginManager::deliver_kept) later. The
    /// default keeps nothing. A host that wraps another must pass this on.
    async fn keep_notification(
        &self,
        plugin: &Identifier,
        hook: &str,
        payload: &Value,
    ) -> Result<()> {
        let _ = (plugin, hook, payload);
        Err(Error::plugin("this host keeps no notifications"))
    }

    /// Value of `key` in `plugin`'s private namespace.
    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>>;
    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()>;
    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()>;
    /// Keys in `plugin`'s namespace starting with `prefix`, sorted, at most `limit`.
    async fn kv_list(&self, plugin: &Identifier, prefix: &str, limit: usize)
    -> Result<Vec<String>>;

    async fn entity_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>>;
    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        query: Value,
    ) -> Result<Value>;
    /// Create or update; returns the stored entity.
    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value>;
    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()>;

    /// `key` within `plugin`'s own configuration subtree.
    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>>;

    /// Records, mail, jobs, media, metadata and accounts (interface 0.3). The default has
    /// none: every call is `unavailable`. A host that wraps another must pass this on.
    fn services(&self) -> HostServices {
        HostServices::default()
    }

    /// Resolve `host` for an outbound request. The default uses the system resolver.
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        let addresses = tokio::net::lookup_host((host.as_str(), 443))
            .await
            .map_err(|error| Error::plugin(format!("could not resolve {host}: {error}")))?;
        Ok(addresses.map(|address| address.ip()).collect())
    }

    /// Perform an outbound request, connecting only to `request.addresses`, following no
    /// redirects, and failing once the body exceeds `request.max_response_bytes`.
    /// [`crate::fetch::fetch_pinned`] does exactly this and is the intended implementation.
    async fn http_fetch(
        &self,
        plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse>;
}
