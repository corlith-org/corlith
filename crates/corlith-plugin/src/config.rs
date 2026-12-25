//! The manifest's configuration schema applied: effective values, validation of stored
//! values, and `config-get` answering from the schema.
//!
//! When a manifest declares `[config.<key>]` entries, they *are* the plugin's configuration:
//!
//! * `config-get("<key>")` returns the stored value if it has the declared type, otherwise
//!   the declared `default`, otherwise nothing. A stored value of the wrong type is never
//!   handed to the plugin (it is logged and treated as absent).
//! * A key the schema does not declare returns nothing and never reaches the host.
//! * A `required` key without a `default` must hold a valid stored value before the plugin
//!   can be enabled.
//!
//! A manifest without any `[config]` entries keeps the schemaless behaviour: `config-get`
//! returns whatever is stored under the key.
//!
//! Hosts (and admin screens) validate a value before storing it with
//! [`Manifest::check_config_value`].

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use serde_json::Value;

use crate::capability::HostName;
use crate::host::{Host, LogLevel, OutboundRequest, OutboundResponse};
use crate::host_services::HostServices;
use crate::manifest::{ConfigField, Manifest};

impl ConfigField {
    /// The value a plugin sees given what is stored: the stored value if it has this
    /// field's type, otherwise the default.
    pub fn effective(&self, stored: Option<Value>) -> Option<Value> {
        match stored {
            Some(value) if self.accepts(&value) => Some(value),
            _ => self.default.clone(),
        }
    }
}

impl Manifest {
    /// Whether `value` may be stored as configuration `key` of this plugin.
    pub fn check_config_value(&self, key: &str, value: &Value) -> Result<()> {
        if self.config.is_empty() {
            return Ok(());
        }
        let field = Identifier::new(key)
            .ok()
            .and_then(|key| self.config.get(&key))
            .ok_or_else(|| {
                Error::invalid(
                    "config",
                    msg!(
                        "plugin-config-unknown",
                        key = key,
                        plugin = self.id.as_str()
                    ),
                )
            })?;
        if field.accepts(value) {
            Ok(())
        } else {
            Err(Error::invalid(
                "config",
                msg!(
                    "plugin-config-type",
                    key = key.to_lowercase(),
                    kind = format!("{:?}", field.kind).to_lowercase()
                ),
            ))
        }
    }

    /// Required settings that have neither a default nor a valid value in `stored`.
    pub fn missing_required_config(&self, stored: &BTreeMap<Identifier, Value>) -> Vec<String> {
        self.config
            .iter()
            .filter(|(key, field)| {
                field.required && field.effective(stored.get(*key).cloned()).is_none()
            })
            .map(|(key, _)| key.to_string())
            .collect()
    }
}

/// Every declared setting's effective value for `plugin`, read through `host`.
pub(crate) async fn effective_config(
    host: &dyn Host,
    manifest: &Manifest,
) -> Result<BTreeMap<Identifier, Option<Value>>> {
    let mut values = BTreeMap::new();
    for (key, field) in &manifest.config {
        let stored = host.config_get(&manifest.id, key.as_str()).await?;
        values.insert(key.clone(), field.effective(stored));
    }
    Ok(values)
}

/// Refuse to enable a plugin whose required settings have no value.
pub(crate) async fn check_required(host: &dyn Host, manifest: &Manifest) -> Result<()> {
    let mut stored = BTreeMap::new();
    for (key, field) in &manifest.config {
        if field.required
            && field.default.is_none()
            && let Some(value) = host.config_get(&manifest.id, key.as_str()).await?
        {
            stored.insert(key.clone(), value);
        }
    }
    let missing = manifest.missing_required_config(&stored);
    if missing.is_empty() {
        return Ok(());
    }
    let mut errors = ValidationErrors::new();
    for key in missing {
        errors.add("config", msg!("plugin-config-required", key = key.as_str()));
    }
    errors.into_result()
}

/// The host a plugin's calls go through: the real one, with `config_get` answered from the
/// manifest's schema.
pub(crate) struct SchemaHost {
    inner: Arc<dyn Host>,
    schema: BTreeMap<Identifier, ConfigField>,
}

impl SchemaHost {
    /// Wrap `inner` for a plugin with `manifest` (no wrapper is needed without a schema).
    pub(crate) fn wrap(inner: Arc<dyn Host>, manifest: &Manifest) -> Arc<dyn Host> {
        if manifest.config.is_empty() {
            inner
        } else {
            Arc::new(Self {
                inner,
                schema: manifest.config.clone(),
            })
        }
    }
}

#[async_trait]
impl Host for SchemaHost {
    async fn keep_notification(
        &self,
        plugin: &Identifier,
        hook: &str,
        payload: &Value,
    ) -> Result<()> {
        self.inner.keep_notification(plugin, hook, payload).await
    }

    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.inner.log(plugin, level, message).await;
    }

    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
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
        let Some(field) = Identifier::new(key)
            .ok()
            .and_then(|key| self.schema.get(&key))
        else {
            return Ok(None);
        };
        let stored = self.inner.config_get(plugin, key).await?;
        if let Some(value) = &stored
            && !field.accepts(value)
        {
            tracing::warn!(
                plugin = %plugin,
                key,
                "stored plugin setting does not match its declared type; using the default"
            );
        }
        Ok(field.effective(stored))
    }

    fn services(&self) -> HostServices {
        self.inner.services()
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::MemoryHost;

    fn manifest() -> Manifest {
        Manifest::parse(
            br#"
id = "conf"
name = "Conf"
version = "1.0.0"
api_version = "0.2"

[config.greeting]
type = "string"
title = "Greeting"
default = "Hello"

[config.size]
type = "integer"
title = "Size"
required = true

[config.ratio]
type = "number"
title = "Ratio"
"#,
        )
        .expect("valid")
    }

    #[tokio::test]
    async fn config_get_answers_from_the_schema() {
        let manifest = manifest();
        let memory = Arc::new(MemoryHost::new());
        let host = SchemaHost::wrap(memory.clone(), &manifest);
        let id = manifest.id.clone();
        // Defaults apply until a value is stored.
        assert_eq!(
            host.config_get(&id, "greeting").await.expect("ok"),
            Some(json!("Hello"))
        );
        assert_eq!(host.config_get(&id, "size").await.expect("ok"), None);
        memory.set_config("conf", "greeting", json!("Hi"));
        memory.set_config("conf", "size", json!(3));
        assert_eq!(
            host.config_get(&id, "greeting").await.expect("ok"),
            Some(json!("Hi"))
        );
        assert_eq!(
            host.config_get(&id, "size").await.expect("ok"),
            Some(json!(3))
        );
        // A stored value of the wrong type is never handed over.
        memory.set_config("conf", "greeting", json!(42));
        memory.set_config("conf", "ratio", json!("lots"));
        assert_eq!(
            host.config_get(&id, "greeting").await.expect("ok"),
            Some(json!("Hello"))
        );
        assert_eq!(host.config_get(&id, "ratio").await.expect("ok"), None);
        // Undeclared keys never reach the host.
        memory.set_config("conf", "secret", json!("s3cret"));
        let before = memory.calls().len();
        assert_eq!(host.config_get(&id, "secret").await.expect("ok"), None);
        assert_eq!(host.config_get(&id, "Not A Key").await.expect("ok"), None);
        assert_eq!(memory.calls().len(), before);
        // Everything else is passed through.
        host.kv_set(&id, "k", "v").await.expect("kv");
        assert_eq!(host.kv_get(&id, "k").await.expect("kv"), Some("v".into()));
        assert_eq!(host.kv_list(&id, "", 10).await.expect("kv"), ["k"]);
        host.kv_delete(&id, "k").await.expect("kv");
        host.log(&id, LogLevel::Info, "hi").await;
        let content = Identifier::new("content").expect("name");
        memory.insert_entity("content", "1", json!({"id": "1"}));
        assert!(
            host.entity_get(&id, &content, "1")
                .await
                .expect("get")
                .is_some()
        );
        assert!(host.entity_query(&id, &content, json!({})).await.is_ok());
        assert!(
            host.entity_save(&id, &content, json!({"id": "2"}))
                .await
                .is_ok()
        );
        host.entity_delete(&id, &content, "2")
            .await
            .expect("delete");
        let api = HostName::new("api.example.com").expect("host");
        assert!(host.resolve(&api).await.is_err());
        // Without a schema the real host is used as is.
        let bare = Manifest::parse(
            b"id = \"bare\"\nname = \"B\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n",
        )
        .expect("valid");
        memory.set_config("bare", "anything", json!(1));
        let plain = SchemaHost::wrap(memory.clone(), &bare);
        assert_eq!(
            plain.config_get(&bare.id, "anything").await.expect("ok"),
            Some(json!(1))
        );
    }

    #[tokio::test]
    async fn required_settings_and_stored_values_are_checked() {
        let manifest = manifest();
        let memory = MemoryHost::new();
        let error = check_required(&memory, &manifest)
            .await
            .expect_err("missing");
        assert!(error.to_string().contains("size"), "{error}");
        memory.set_config("conf", "size", json!("big"));
        assert!(
            check_required(&memory, &manifest).await.is_err(),
            "wrong type"
        );
        memory.set_config("conf", "size", json!(7));
        check_required(&memory, &manifest).await.expect("satisfied");
        let effective = effective_config(&memory, &manifest).await.expect("reads");
        assert_eq!(
            effective[&Identifier::new("greeting").expect("k")],
            Some(json!("Hello"))
        );
        assert_eq!(
            effective[&Identifier::new("size").expect("k")],
            Some(json!(7))
        );

        assert!(manifest.check_config_value("size", &json!(3)).is_ok());
        assert!(manifest.check_config_value("size", &json!(3.5)).is_err());
        assert!(manifest.check_config_value("ratio", &json!(3.5)).is_ok());
        let unknown = manifest
            .check_config_value("secret", &json!(1))
            .expect_err("unknown");
        assert!(unknown.to_string().contains("not a setting"));
        assert!(manifest.check_config_value("Bad Key", &json!(1)).is_err());
    }
}
