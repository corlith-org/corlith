//! Permission definitions.
//!
//! Modules and plugins *declare* permissions here; the auth layer decides which roles hold
//! them. A permission id is a free-form lowercase string such as `content.article.create`.

use std::collections::BTreeMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::{Error, Result, msg};

/// A declared permission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    /// Unique id, e.g. `content.article.create`.
    pub id: String,
    /// Label shown on the permissions screen: in the viewer's language when it is a message
    /// (`msg!`), as written otherwise (a plugin's manifest).
    pub title: crate::Text,
    #[serde(default)]
    pub description: crate::Text,
    /// Restricted permissions carry security implications and are flagged in the admin UI.
    #[serde(default)]
    pub restricted: bool,
    /// The module or plugin that declared it.
    pub provider: String,
}

impl Permission {
    pub fn new(
        provider: impl Into<String>,
        id: impl Into<String>,
        title: impl Into<crate::Text>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: crate::Text::default(),
            restricted: false,
            provider: provider.into(),
        }
    }

    pub fn description(mut self, description: impl Into<crate::Text>) -> Self {
        self.description = description.into();
        self
    }

    pub fn restricted(mut self) -> Self {
        self.restricted = true;
        self
    }
}

/// Whether `id` is an acceptable permission id: dot-separated lowercase segments.
pub fn is_valid_permission_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
}

/// Thread-safe registry of every declared permission.
#[derive(Debug, Default)]
pub struct PermissionRegistry {
    permissions: RwLock<BTreeMap<String, Permission>>,
}

impl PermissionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declare a permission. Re-declaring by the same provider replaces it; a different
    /// provider may not take over an existing id.
    pub fn register(&self, permission: Permission) -> Result<()> {
        if !is_valid_permission_id(&permission.id) {
            return Err(Error::invalid(
                "permission",
                msg!("core-permission-id-invalid", id = permission.id.as_str()),
            ));
        }
        let mut permissions = self.write();
        if let Some(existing) = permissions.get(&permission.id)
            && existing.provider != permission.provider
        {
            return Err(Error::conflict(format!(
                "permission `{}` is already declared by `{}`",
                permission.id, existing.provider
            )));
        }
        permissions.insert(permission.id.clone(), permission);
        Ok(())
    }

    /// Replace everything `provider` declares by `permissions`, in one step: no reader ever
    /// sees the provider's permissions missing in between. Refused (nothing changes) when an
    /// id is invalid or declared by another provider.
    pub fn replace_provider(&self, provider: &str, permissions: Vec<Permission>) -> Result<()> {
        let mut declared = self.write();
        for permission in &permissions {
            if !is_valid_permission_id(&permission.id) {
                return Err(Error::invalid(
                    "permission",
                    msg!("core-permission-id-invalid", id = permission.id.as_str()),
                ));
            }
            if permission.provider != provider {
                return Err(Error::internal(format!(
                    "permission `{}` is not declared by `{provider}`",
                    permission.id
                )));
            }
            if let Some(existing) = declared.get(&permission.id)
                && existing.provider != provider
            {
                return Err(Error::conflict(format!(
                    "permission `{}` is already declared by `{}`",
                    permission.id, existing.provider
                )));
            }
        }
        declared.retain(|_, permission| permission.provider != provider);
        for permission in permissions {
            declared.insert(permission.id.clone(), permission);
        }
        Ok(())
    }

    /// Drop everything declared by `provider` (used when a plugin is disabled).
    pub fn remove_provider(&self, provider: &str) {
        self.write()
            .retain(|_, permission| permission.provider != provider);
    }

    pub fn get(&self, id: &str) -> Option<Permission> {
        self.read().get(id).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.read().contains_key(id)
    }

    /// All permissions, ordered by id.
    pub fn all(&self) -> Vec<Permission> {
        self.read().values().cloned().collect()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<String, Permission>> {
        self.permissions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, BTreeMap<String, Permission>> {
        self.permissions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids() {
        for id in ["admin", "content.article.create", "a_b.c1"] {
            assert!(is_valid_permission_id(id), "{id}");
        }
        let too_long = "a".repeat(129);
        for id in ["", ".a", "a.", "a..b", "A.b", "a b", "a-b", &too_long] {
            assert!(!is_valid_permission_id(id), "{id}");
        }
    }

    #[test]
    fn registers_lists_and_removes() {
        let registry = PermissionRegistry::new();
        registry
            .register(Permission::new("user", "user.administer", "Administer users").restricted())
            .expect("registers");
        registry
            .register(
                Permission::new("content", "content.view", "View content").description("Read"),
            )
            .expect("registers");
        assert!(registry.contains("user.administer"));
        assert!(registry.get("user.administer").expect("present").restricted);
        assert_eq!(
            registry.get("content.view").expect("present").description,
            "Read"
        );
        let ids: Vec<_> = registry.all().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["content.view", "user.administer"]);

        registry.remove_provider("user");
        assert!(!registry.contains("user.administer"));
        assert!(registry.get("user.administer").is_none());
    }

    #[test]
    fn same_provider_may_redeclare_but_others_may_not_hijack() {
        let registry = PermissionRegistry::new();
        registry
            .register(Permission::new("a", "x.y", "One"))
            .expect("registers");
        registry
            .register(Permission::new("a", "x.y", "Two"))
            .expect("same provider");
        assert_eq!(registry.get("x.y").expect("present").title, "Two");
        let hijack = registry.register(Permission::new("b", "x.y", "Evil"));
        assert!(matches!(hijack, Err(Error::Conflict(_))));
        assert!(matches!(
            registry.register(Permission::new("a", "Bad Id", "Bad")),
            Err(Error::Validation(_))
        ));
    }
}
