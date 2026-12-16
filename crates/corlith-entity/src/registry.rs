//! The one provider-tagged registry behind [`FieldTypeRegistry`](crate::FieldTypeRegistry)
//! and [`EntityTypeRegistry`](crate::EntityTypeRegistry).

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use corlith_core::{Error, MachineName, Message, Result};

struct Entry<T: ?Sized> {
    provider: String,
    item: Arc<T>,
}

/// Items keyed by machine name, each remembering which module or plugin registered it so a
/// provider's contributions can be removed together.
pub(crate) struct ProviderRegistry<T: ?Sized> {
    kind: &'static str,
    /// The message for a name nobody registered.
    unknown: fn(&str) -> Message,
    items: RwLock<BTreeMap<String, Entry<T>>>,
}

impl<T: ?Sized> ProviderRegistry<T> {
    pub(crate) fn new(kind: &'static str, unknown: fn(&str) -> Message) -> Self {
        Self {
            kind,
            unknown,
            items: RwLock::new(BTreeMap::new()),
        }
    }

    /// Add `item` under `name`. Names are global: registering a taken name is a conflict.
    pub(crate) fn register(&self, provider: &str, name: &str, item: Arc<T>) -> Result<()> {
        let name = MachineName::new(name)?;
        let mut items = self.items.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = items.get(name.as_str()) {
            return Err(Error::conflict(format!(
                "{} `{name}` is already registered by `{}`",
                self.kind, existing.provider
            )));
        }
        items.insert(
            name.into(),
            Entry {
                provider: provider.to_owned(),
                item,
            },
        );
        Ok(())
    }

    pub(crate) fn get(&self, name: &str) -> Option<Arc<T>> {
        let items = self.items.read().unwrap_or_else(PoisonError::into_inner);
        items.get(name).map(|entry| Arc::clone(&entry.item))
    }

    /// Like [`get`](Self::get) but a missing item is a validation error on `field`.
    pub(crate) fn require(&self, field: &str, name: &str) -> Result<Arc<T>> {
        self.get(name)
            .ok_or_else(|| Error::invalid(field, (self.unknown)(name)))
    }

    pub(crate) fn provider_of(&self, name: &str) -> Option<String> {
        let items = self.items.read().unwrap_or_else(PoisonError::into_inner);
        items.get(name).map(|entry| entry.provider.clone())
    }

    /// Every item, ordered by name.
    pub(crate) fn all(&self) -> Vec<Arc<T>> {
        let items = self.items.read().unwrap_or_else(PoisonError::into_inner);
        items
            .values()
            .map(|entry| Arc::clone(&entry.item))
            .collect()
    }

    /// Drop everything `provider` registered; returns how many items went.
    pub(crate) fn remove_provider(&self, provider: &str) -> usize {
        let mut items = self.items.write().unwrap_or_else(PoisonError::into_inner);
        let before = items.len();
        items.retain(|_, entry| entry.provider != provider);
        before - items.len()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let items = self.items.read().unwrap_or_else(PoisonError::into_inner);
        items.keys().cloned().collect()
    }
}

impl<T: ?Sized> std::fmt::Debug for ProviderRegistry<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let items = self.items.read().unwrap_or_else(PoisonError::into_inner);
        let mut map = f.debug_map();
        for (name, entry) in items.iter() {
            map.entry(name, &entry.provider);
        }
        map.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_looks_up_and_removes_by_provider() {
        let registry: ProviderRegistry<str> = ProviderRegistry::new("thing", |name| {
            corlith_core::msg!("entity-unknown-field-type", name = name)
        });
        registry
            .register("core", "alpha", Arc::from("a"))
            .expect("ok");
        registry
            .register("plugin", "beta", Arc::from("b"))
            .expect("ok");
        assert_eq!(registry.names(), ["alpha", "beta"]);
        assert_eq!(registry.get("beta").as_deref(), Some("b"));
        assert_eq!(registry.provider_of("beta").as_deref(), Some("plugin"));
        assert!(registry.get("gamma").is_none());
        assert!(registry.provider_of("gamma").is_none());
        assert_eq!(registry.all().len(), 2);
        assert!(format!("{registry:?}").contains("plugin"));

        let duplicate = registry.register("other", "alpha", Arc::from("x"));
        assert!(matches!(duplicate, Err(Error::Conflict(message)) if message.contains("`core`")));
        assert!(matches!(
            registry.register("core", "Not Valid", Arc::from("x")),
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            registry.require("field_type", "nope"),
            Err(Error::Validation(errors)) if errors.get("field_type")[0].contains("unknown field type")
        ));
        assert!(registry.require("field_type", "alpha").is_ok());

        assert_eq!(registry.remove_provider("plugin"), 1);
        assert_eq!(registry.remove_provider("plugin"), 0);
        assert_eq!(registry.names(), ["alpha"]);
    }
}
