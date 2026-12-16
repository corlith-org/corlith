//! Entity types: the top level of the content model (`content`, `term`, ...).

use std::sync::Arc;

use corlith_core::{MachineName, Result, msg};
use serde::{Deserialize, Serialize};

use crate::registry::ProviderRegistry;

/// An entity type. Subtypes subdivide it; storage and queries are always scoped to one.
///
/// A type a module owns may fix its shape: [`single_subtype`](Self::single_subtype) names the
/// one subtype it may have (no other is created, and that one is neither renamed nor deleted),
/// and [`reserved_fields`](Self::reserved_fields) lists field names its subtypes may never
/// use. Both are checked wherever a subtype is stored — the structure pages, the authority
/// gate and configuration imports alike — because they are part of the subtype check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityTypeDef {
    pub name: MachineName,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_subtype: Option<MachineName>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reserved_fields: Vec<String>,
}

impl EntityTypeDef {
    pub fn new(name: MachineName, label: impl Into<String>) -> Self {
        Self {
            name,
            label: label.into(),
            single_subtype: None,
            reserved_fields: Vec::new(),
        }
    }

    /// This type with `subtype` as its only subtype.
    #[must_use]
    pub fn single_subtype(mut self, subtype: MachineName) -> Self {
        self.single_subtype = Some(subtype);
        self
    }

    /// This type with `names` refused as field names of its subtypes.
    #[must_use]
    pub fn reserved_fields(mut self, names: impl IntoIterator<Item = String>) -> Self {
        self.reserved_fields = names.into_iter().collect();
        self.reserved_fields.sort();
        self.reserved_fields.dedup();
        self
    }

    /// Whether subtype `name` may exist for this type.
    pub fn allows_subtype(&self, name: &str) -> bool {
        self.single_subtype
            .as_ref()
            .is_none_or(|only| only.as_str() == name)
    }

    /// Whether subtypes of this type may have a field named `name`.
    pub fn allows_field(&self, name: &str) -> bool {
        !self.reserved_fields.iter().any(|reserved| reserved == name)
    }
}

/// Every entity type known to the system, tagged by provider.
#[derive(Debug)]
pub struct EntityTypeRegistry {
    inner: ProviderRegistry<EntityTypeDef>,
}

impl Default for EntityTypeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl EntityTypeRegistry {
    /// Built-in types, registered by provider [`PROVIDER`](crate::PROVIDER).
    pub const BUILTIN: [(&str, &str); 5] = [
        ("content", "Content"),
        ("term", "Term"),
        ("media", "Media"),
        ("menu_link", "Menu link"),
        ("block", "Block"),
    ];

    /// A registry holding the [`BUILTIN`](Self::BUILTIN) types.
    pub fn new() -> Self {
        let registry = Self::empty();
        for (name, label) in Self::BUILTIN {
            // Built-in names are valid and distinct (covered by a test), so this cannot fail.
            if let Ok(name) = MachineName::new(name) {
                let _ = registry.register(crate::PROVIDER, EntityTypeDef::new(name, label));
            }
        }
        registry
    }

    pub fn empty() -> Self {
        Self {
            inner: ProviderRegistry::new("entity type", |name| {
                msg!("entity-unknown-entity-type", name = name)
            }),
        }
    }

    /// Add a type. Fails with a conflict if the name is taken.
    pub fn register(&self, provider: &str, definition: EntityTypeDef) -> Result<()> {
        let name = definition.name.clone();
        self.inner
            .register(provider, name.as_str(), Arc::new(definition))
    }

    pub fn get(&self, name: &str) -> Option<Arc<EntityTypeDef>> {
        self.inner.get(name)
    }

    /// Like [`get`](Self::get) but a missing type is a validation error keyed `field`.
    pub fn require(&self, field: &str, name: &str) -> Result<Arc<EntityTypeDef>> {
        self.inner.require(field, name)
    }

    pub fn provider_of(&self, name: &str) -> Option<String> {
        self.inner.provider_of(name)
    }

    /// Every type, sorted by name.
    pub fn all(&self) -> Vec<Arc<EntityTypeDef>> {
        self.inner.all()
    }

    pub fn remove_provider(&self, provider: &str) -> usize {
        self.inner.remove_provider(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_present_and_extensible() {
        let registry = EntityTypeRegistry::default();
        let names: Vec<String> = registry
            .all()
            .iter()
            .map(|def| def.name.to_string())
            .collect();
        assert_eq!(names, ["block", "content", "media", "menu_link", "term"]);
        assert_eq!(registry.get("term").expect("present").label, "Term");
        assert_eq!(
            registry.provider_of("content").as_deref(),
            Some(crate::PROVIDER)
        );

        let product = EntityTypeDef::new(MachineName::new("product").expect("valid"), "Product");
        registry
            .register("shop", product.clone())
            .expect("registers");
        assert!(registry.register("other", product).is_err());
        assert!(registry.require("entity_type", "product").is_ok());
        assert_eq!(registry.remove_provider("shop"), 1);
        assert!(registry.require("entity_type", "product").is_err());
        assert!(EntityTypeRegistry::empty().all().is_empty());
    }

    #[test]
    fn a_fixed_type_allows_one_subtype_and_no_reserved_field() {
        let name = |text: &str| MachineName::new(text).expect("valid");
        let card = EntityTypeDef::new(name("card"), "Card")
            .single_subtype(name("card"))
            .reserved_fields(["email".to_owned(), "roles".to_owned(), "email".to_owned()]);
        assert!(card.allows_subtype("card"));
        assert!(!card.allows_subtype("other"));
        assert!(!card.allows_field("email") && !card.allows_field("roles"));
        assert!(card.allows_field("biography"));
        assert_eq!(card.reserved_fields, ["email", "roles"]);
        let open = EntityTypeDef::new(name("content"), "Content");
        assert!(open.allows_subtype("anything") && open.allows_field("email"));
    }
}
