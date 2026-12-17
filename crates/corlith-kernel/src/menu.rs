//! The admin navigation menu: items registered by modules, filtered per principal.

use std::sync::{PoisonError, RwLock};

use corlith_auth::Principal;
use corlith_core::{Error, Result};
use serde::Serialize;

/// A registered menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// Unique id, referenced by children through [`MenuItem::parent`].
    pub id: String,
    /// Shown in the viewer's language when it is a message.
    pub label: corlith_core::Text,
    pub href: String,
    pub icon: Option<String>,
    /// Every one of these is required to see the item.
    pub permissions: Vec<String>,
    /// Lower comes first; ties keep registration order.
    pub position: i32,
    pub parent: Option<String>,
    /// When set, `(prefix, suffix)`: the viewer must also hold one permission starting with the
    /// prefix and ending with the suffix (for permissions declared per language or per set,
    /// such as `language.<key>.translate_configuration`).
    pub any_permission: Option<(&'static str, &'static str)>,
}

impl MenuItem {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<corlith_core::Text>,
        href: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            href: href.into(),
            icon: None,
            permissions: Vec::new(),
            position: 0,
            parent: None,
            any_permission: None,
        }
    }

    /// Shown only to viewers holding a permission that starts with `prefix` and ends with
    /// `suffix` (administrators hold all).
    #[must_use]
    pub fn requires_any(mut self, prefix: &'static str, suffix: &'static str) -> Self {
        self.any_permission = Some((prefix, suffix));
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    #[must_use]
    pub fn requires(mut self, permission: impl Into<String>) -> Self {
        self.permissions.push(permission.into());
        self
    }

    #[must_use]
    pub fn position(mut self, position: i32) -> Self {
        self.position = position;
        self
    }

    #[must_use]
    pub fn parent(mut self, parent: impl Into<String>) -> Self {
        self.parent = Some(parent.into());
        self
    }
}

/// The `MenuItem` shape of the `menu` shared prop (docs/PAGES.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MenuLink {
    pub label: String,
    pub href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<MenuLink>,
}

/// Every registered menu item, tagged with the provider that registered it.
#[derive(Debug, Default)]
pub struct MenuRegistry {
    items: RwLock<Vec<(String, MenuItem)>>,
}

impl MenuRegistry {
    pub fn add(&self, provider: &str, item: MenuItem) {
        self.items
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push((provider.to_owned(), item));
    }

    /// Add `item` unless another item already has its id; the error names both providers.
    pub fn try_add(&self, provider: &str, item: MenuItem) -> Result<()> {
        let mut items = self.items.write().unwrap_or_else(PoisonError::into_inner);
        if let Some((owner, _)) = items.iter().find(|(_, existing)| existing.id == item.id) {
            return Err(Error::config(if owner == provider {
                format!("module `{provider}` declares menu item `{}` twice", item.id)
            } else {
                format!(
                    "menu item `{}` is declared by both module `{owner}` and module `{provider}`",
                    item.id
                )
            }));
        }
        items.push((provider.to_owned(), item));
        Ok(())
    }

    pub fn remove_provider(&self, provider: &str) {
        self.items
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(owner, _)| owner != provider);
    }

    /// The menu tree `principal` may see. A hidden parent hides its children.
    pub fn tree(&self, principal: &Principal) -> Vec<MenuLink> {
        let mut items: Vec<MenuItem> = self
            .items
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, item)| item.clone())
            .filter(|item| item.permissions.iter().all(|p| principal.can(p)))
            .filter(|item| {
                item.any_permission.is_none_or(|(prefix, suffix)| {
                    principal.is_admin
                        || principal
                            .permissions
                            .iter()
                            .any(|p| p.starts_with(prefix) && p.ends_with(suffix))
                })
            })
            .collect();
        items.sort_by_key(|item| item.position);
        build(&items, None)
    }
}

fn build(items: &[MenuItem], parent: Option<&str>) -> Vec<MenuLink> {
    items
        .iter()
        .filter(|item| item.parent.as_deref() == parent)
        .map(|item| MenuLink {
            label: item.label.current(),
            href: item.href.clone(),
            icon: item.icon.clone(),
            children: build(items, Some(&item.id)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn filters_by_permission_and_nests() {
        let menu = MenuRegistry::default();
        menu.add(
            "a",
            MenuItem::new("people", "People", "/people")
                .requires("user.view")
                .position(5),
        );
        menu.add("a", MenuItem::new("home", "Home", "/").icon("house"));
        menu.add(
            "a",
            MenuItem::new("roles", "Roles", "/roles").parent("people"),
        );
        menu.add(
            "b",
            MenuItem::new("orphan", "Orphan", "/x").parent("missing"),
        );

        let anonymous = Principal::anonymous(Vec::<String>::new());
        assert_eq!(
            serde_json::to_value(menu.tree(&anonymous)).expect("json"),
            json!([{ "label": "Home", "href": "/", "icon": "house" }])
        );
        let viewer = Principal::anonymous(["user.view"]);
        assert_eq!(
            serde_json::to_value(menu.tree(&viewer)).expect("json"),
            json!([
                { "label": "Home", "href": "/", "icon": "house" },
                { "label": "People", "href": "/people",
                  "children": [{ "label": "Roles", "href": "/roles" }] }
            ])
        );
        let twice = menu
            .try_add("a", MenuItem::new("home", "Home", "/"))
            .expect_err("duplicate");
        assert!(
            twice
                .to_string()
                .contains("module `a` declares menu item `home` twice")
        );
        let taken = menu
            .try_add("c", MenuItem::new("people", "People", "/p"))
            .expect_err("duplicate");
        assert!(
            taken
                .to_string()
                .contains("menu item `people` is declared by both module `a` and module `c`"),
            "{taken}"
        );
        menu.try_add("c", MenuItem::new("extra", "Extra", "/e"))
            .expect("unique");
        menu.remove_provider("a");
        menu.remove_provider("c");
        assert!(menu.tree(&viewer).is_empty());
    }
}
