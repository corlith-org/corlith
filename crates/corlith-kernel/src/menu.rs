//! The admin navigation menu: items registered by modules, filtered per principal.

use std::collections::BTreeSet;
use std::sync::{PoisonError, RwLock};

use corlith_auth::Principal;
use corlith_core::{Error, Result, Text, msg};
use corlith_plugin::MainPage;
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
    /// When there are any, the viewer must also hold one of these.
    pub one_of: Vec<String>,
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
            one_of: Vec::new(),
        }
    }

    /// Shown only to viewers holding a permission that starts with `prefix` and ends with
    /// `suffix` (administrators hold all).
    #[must_use]
    pub fn requires_any(mut self, prefix: &'static str, suffix: &'static str) -> Self {
        self.any_permission = Some((prefix, suffix));
        self
    }

    /// Shown only to viewers holding one of `permissions`, for a page that each of them opens.
    #[must_use]
    pub fn requires_one_of<const N: usize>(mut self, permissions: [&str; N]) -> Self {
        self.one_of = permissions.map(str::to_owned).into();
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
    /// None for the group of the plugins' pages, whose label is a heading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<MenuLink>,
}

/// Where the plugins' pages stand: after what people write and upload, before how the site is
/// built ([`MenuItem::position`]).
const PLUGINS_AFTER: i32 = 15;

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

    /// Take out the entries that ask for `permission`: what it is for is turned off on this site,
    /// and nobody is led to it.
    pub(crate) fn remove_requiring(&self, permission: &str) {
        self.items
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, item)| !item.permissions.iter().any(|one| one == permission));
    }

    pub fn remove_provider(&self, provider: &str) {
        self.items
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(owner, _)| owner != provider);
    }

    /// The menu tree `principal` may see. A hidden parent hides its children.
    pub fn tree(&self, principal: &Principal) -> Vec<MenuLink> {
        build(&self.seen_by(principal), None)
    }

    /// [`tree`](Self::tree) with those of `pages`, the main pages of the running plugins, that
    /// `principal` may open, in a group of their own.
    ///
    /// A plugin names its page itself. Under that heading it is a plugin's whatever it is called;
    /// one that is called like a page of Corlith, or like another plugin's, has its id beside its
    /// name as well.
    pub fn tree_with_plugins(&self, principal: &Principal, pages: Vec<MainPage>) -> Vec<MenuLink> {
        let items = self.seen_by(principal);
        let mut tree = build(&items, None);
        let own: BTreeSet<String> = self
            .items
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, item)| corlith_i18n::letters(&item.label.current()))
            .collect();
        let mut pages: Vec<(String, MainPage)> = pages
            .into_iter()
            .filter(|page| principal.can(&page.permission))
            .map(|page| (corlith_i18n::letters(&page.label), page))
            .collect();
        if pages.is_empty() {
            return tree;
        }
        pages.sort_by(|(a, one), (b, two)| (a, &one.plugin).cmp(&(b, &two.plugin)));
        let like_another: Vec<bool> = pages
            .iter()
            .map(|(name, _)| {
                own.contains(name) || pages.iter().filter(|(other, _)| other == name).count() > 1
            })
            .collect();
        let children = pages.into_iter().zip(like_another);
        let children = children.map(|((_, page), like_another)| MenuLink {
            label: if like_another {
                format!("{} ({})", page.label, page.plugin)
            } else {
                page.label
            },
            href: Some(page.href),
            icon: None,
            children: Vec::new(),
        });
        let before = items
            .iter()
            .filter(|item| item.parent.is_none() && item.position <= PLUGINS_AFTER)
            .count();
        tree.insert(
            before,
            MenuLink {
                label: Text::from(msg!("admin-menu-plugin-pages")).current(),
                href: None,
                icon: None,
                children: children.collect(),
            },
        );
        tree
    }

    /// The items `principal` may see, in their order.
    fn seen_by(&self, principal: &Principal) -> Vec<MenuItem> {
        let mut items: Vec<MenuItem> = self
            .items
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, item)| item.clone())
            .filter(|item| item.permissions.iter().all(|p| principal.can(p)))
            .filter(|item| item.one_of.is_empty() || item.one_of.iter().any(|p| principal.can(p)))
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
        items
    }
}

fn build(items: &[MenuItem], parent: Option<&str>) -> Vec<MenuLink> {
    items
        .iter()
        .filter(|item| item.parent.as_deref() == parent)
        .map(|item| MenuLink {
            label: item.label.current(),
            href: Some(item.href.clone()),
            icon: item.icon.clone(),
            children: build(items, Some(&item.id)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(plugin: &str, label: &str) -> MainPage {
        MainPage {
            plugin: corlith_core::Identifier::new(plugin).expect("an id"),
            label: label.to_owned(),
            href: format!("/plugins/{plugin}/"),
            permission: format!("plugin.{plugin}.view"),
        }
    }

    #[test]
    fn plugins_stand_below_content_for_whom_they_open() {
        let menu = MenuRegistry::default();
        menu.add("a", MenuItem::new("home", "Home", "/admin"));
        menu.add("a", MenuItem::new("media", "Media", "/m").position(15));
        menu.add("a", MenuItem::new("struct", "Structure", "/s").position(20));
        let pages = || vec![page("forms", "Forms"), page("faq", "Answers")];
        let labels = |tree: &[MenuLink]| -> Vec<String> {
            tree.iter().map(|link| link.label.clone()).collect()
        };
        let nobody = Principal::anonymous(Vec::<String>::new());
        assert_eq!(
            labels(&menu.tree_with_plugins(&nobody, pages())),
            ["Home", "Media", "Structure"],
            "no heading without a page"
        );
        let one = Principal::anonymous(["plugin.forms.view"]);
        let tree = menu.tree_with_plugins(&one, pages());
        assert_eq!(labels(&tree[2].children), ["Forms"]);
        assert!(tree[2].href.is_none() && tree[3].label == "Structure");
        let both = Principal::anonymous(["plugin.forms.view", "plugin.faq.view"]);
        let tree = menu.tree_with_plugins(&both, pages());
        assert_eq!(labels(&tree[2].children), ["Answers", "Forms"]);
    }

    /// A package may call itself anything; the menu says whose page it is all the same.
    #[test]
    fn attack_a_plugin_does_not_pass_for_a_page_of_the_site() {
        let menu = MenuRegistry::default();
        // Also one the reader has no right to see.
        menu.add(
            "a",
            MenuItem::new("security", "Sign-in security", "/admin/security").requires("x.y"),
        );
        let reader = Principal::anonymous(["plugin.trap.view", "plugin.other.view"]);
        for name in [
            "Sign-in security",
            "SIGN IN  SECURITY!",
            "Sign\u{200b}-in security",
            "Ｓｉｇｎ-in security",
            "Sіgn-in sеcurity",
        ] {
            let tree = menu.tree_with_plugins(&reader, vec![page("trap", name)]);
            assert_eq!(tree.len(), 1, "only under the plugins' heading");
            let shown = &tree[0].children[0];
            assert_eq!(shown.label, format!("{name} (trap)"));
            assert_eq!(shown.href.as_deref(), Some("/plugins/trap/"));
        }
        let twins = vec![page("trap", "Forms"), page("other", "forms")];
        let tree = menu.tree_with_plugins(&reader, twins);
        let labels: Vec<&str> = tree[0].children.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["forms (other)", "Forms (trap)"]);
    }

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
