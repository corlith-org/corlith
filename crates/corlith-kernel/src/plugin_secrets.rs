//! Settings of type `secret` at rest: sealed with a key of the site ([`corlith_auth::SealingKey`])
//! and bound to their document, so a copied database row, an export or another plugin's
//! setting never yields one. The plain value exists only while a call of the plugin that owns
//! it runs ([`crate::KernelHost`]); pages and exports show
//! [`REDACTED`](corlith_entity::REDACTED).
//!
//! A value stored under a secret setting that this site did not seal for exactly that setting
//! is no value: it is never handed to the plugin.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use corlith_auth::SealingKey;
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{ConfigStore, KvStore};
use corlith_plugin::Manifest;
use corlith_plugin::manifest::ConfigType;
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::host::config_prefix;

/// Key/value namespace and key of the site key. (A plugin's namespace starts `plugin_`.)
pub(crate) const KEY_NAMESPACE: &str = "plugins";
pub(crate) const KEY_NAME: &str = "secret_settings_key";
const LABEL: &[u8] = b"corlith-plugin-secret-v1";
/// The one member of a sealed value's object.
const SEALED: &str = "sealed";

/// Whether `value` has the form of a sealed one (which does not say it opens).
pub(crate) fn is_sealed(value: &Value) -> bool {
    sealed_text(value).is_some()
}

fn sealed_text(value: &Value) -> Option<&str> {
    let object = value.as_object().filter(|object| object.len() == 1)?;
    object.get(SEALED)?.as_str()
}

/// Whether setting `key` is one `manifest` declares as a secret.
pub(crate) fn is_secret(manifest: &Manifest, key: &str) -> bool {
    Identifier::new(key)
        .ok()
        .and_then(|key| manifest.config.get(&key))
        .is_some_and(|field| field.kind == ConfigType::Secret)
}

/// Have `config` redact the secret settings of `manifests` wherever documents leave the site.
pub(crate) fn mark<'a>(config: &ConfigStore, manifests: impl IntoIterator<Item = &'a Manifest>) {
    for manifest in manifests {
        for (key, field) in &manifest.config {
            if field.kind == ConfigType::Secret {
                config.mark_secret_document(format!("{}.{key}", config_prefix(&manifest.id)));
            }
        }
    }
}

/// The site key, made on first use. Not under the gate's lock (making it takes the lock).
pub(crate) async fn key(ctx: &AppContext) -> Result<SealingKey> {
    crate::governance::site_key(
        ctx,
        KEY_NAMESPACE,
        KEY_NAME,
        SealingKey::from_hex,
        SealingKey::generate,
        SealingKey::to_hex,
    )
    .await
}

/// `value` as it is stored in document `name`.
pub(crate) fn seal(key: &SealingKey, name: &str, value: &Value) -> Result<Value> {
    let plain = serde_json::to_vec(value).map_err(Error::internal)?;
    let sealed = key.seal(LABEL, name.as_bytes(), &plain)?;
    Ok(json!({ SEALED: URL_SAFE_NO_PAD.encode(sealed) }))
}

/// What document `name` holds, `stored` being its value; `None` unless this site sealed it for
/// that document.
pub(crate) async fn open(kv: &KvStore, name: &str, stored: &Value) -> Result<Option<Value>> {
    let Some(sealed) = sealed_text(stored).and_then(|text| URL_SAFE_NO_PAD.decode(text).ok())
    else {
        return Ok(None);
    };
    let namespace = kv.namespace(Identifier::new(KEY_NAMESPACE)?);
    let Some(Value::String(hex)) = namespace.get(KEY_NAME).await? else {
        return Ok(None);
    };
    let Some(key) = SealingKey::from_hex(&hex) else {
        return Err(Error::config(crate::governance::unreadable_key(
            KEY_NAMESPACE,
            KEY_NAME,
        )));
    };
    Ok(key
        .open(LABEL, name.as_bytes(), &sealed)
        .and_then(|plain| serde_json::from_slice(&plain).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_value_shows_nothing_and_has_one_form() {
        let key = SealingKey::generate();
        let sealed = seal(&key, "plugin.shop.api_key", &json!("sk-1234")).expect("sealed");
        assert!(is_sealed(&sealed));
        assert!(!sealed.to_string().contains("sk-1234"));
        assert_ne!(
            sealed,
            seal(&key, "plugin.shop.api_key", &json!("sk-1234")).expect("sealed"),
            "equal secrets do not look equal"
        );
        for other in [
            json!("sk-1234"),
            json!({ "sealed": 1 }),
            json!({ "sealed": "x", "more": 1 }),
            json!(null),
        ] {
            assert!(!is_sealed(&other), "{other}");
        }
    }
}
