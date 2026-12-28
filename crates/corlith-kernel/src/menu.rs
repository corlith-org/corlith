//! The admin navigation menu: items registered by modules, filtered per principal.

use std::collections::BTreeSet;
use std::sync::{PoisonError, RwLock};

use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result, Text, msg};
use corlith_plugin::MainPage;
use serde::Serialize;

/// Where an entry of the first level stands in the administration's menu, in the menu's order.
/// Each group but [`Alone`](Self::Alone) is shown under a heading of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuGroup {
    /// Before the groups, under no heading: for the few pages everything starts from.
    Alone,
    /// What people write and upload.
    Content,
    /// The plugins' own pages, and every entry that names no group.
    #[default]
    Plugins,
    /// How the content is built and found.
    Structure,
    /// How the site looks.
    Appearance,
    /// Accounts and what they may do.
    People,
    Languages,
    /// How the site runs.
    System,
    /// What is the reader's own; the administration shows it at their name, not in the menu.
    Own,
}

impl MenuGroup {
    /// Every group under a heading, in the menu's order.
    const HEADED: [Self; 8] = [
        Self::Content,
        Self::Plugins,
        Self::Structure,
        Self::Appearance,
        Self::People,
        Self::Languages,
        Self::System,
        Self::Own,
    ];

    /// The heading, in the reader's language.
    fn heading(self) -> Text {
        match self {
            Self::Alone => Text::default(),
            Self::Content => msg!("admin-menu-group-content").into(),
            Self::Plugins => msg!("admin-menu-plugin-pages").into(),
            Self::Structure => msg!("admin-menu-group-structure").into(),
            Self::Appearance => msg!("admin-menu-group-appearance").into(),
            Self::People => msg!("admin-menu-group-people").into(),
            Self::Languages => msg!("admin-menu-group-languages").into(),
            Self::System => msg!("admin-menu-group-system").into(),
            Self::Own => msg!("admin-menu-group-own").into(),
        }
    }
}

/// Whether `name` is the plugin's id: letter case aside, and a space may stand for an underscore. Then
/// the id beside it would say the same twice; every other name is shown with the id. Which names
/// could be taken for another's is not decided here: a list of brackets, and a rule of what plain
/// words are, were each got round (eighty-second review BW6, BW13), and so was leaving out what stands
/// between the letters, for `forms_` is another plugin than `forms` (eighty-third review BX4).
fn is_its_id(name: &str, id: &str) -> bool {
    name.len() == id.len()
        && name
            .bytes()
            .zip(id.bytes())
            .all(|(said, is)| said.eq_ignore_ascii_case(&is) || (said == b' ' && is == b'_'))
}

/// Whether one of `ids` differs from `id` by underscores alone.
fn has_a_twin<'a>(id: &Identifier, ids: impl IntoIterator<Item = &'a Identifier>) -> bool {
    let bare = |id: &Identifier| id.as_str().replace('_', "");
    ids.into_iter()
        .any(|other| other != id && bare(other) == bare(id))
}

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
    /// Lower comes first within its group; ties keep registration order.
    pub position: i32,
    /// The group of an entry of the first level (one with a [`parent`](Self::parent) stands
    /// below that).
    pub group: MenuGroup,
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
            group: MenuGroup::default(),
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

    /// Which group the entry belongs to; without one it stands with the plugins' pages.
    #[must_use]
    pub fn group(mut self, group: MenuGroup) -> Self {
        self.group = group;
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
    /// The group whose heading the label is; it has no address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<MenuGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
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

    /// The menu tree `principal` may see, without its groups. A hidden parent hides its children.
    pub fn tree(&self, principal: &Principal) -> Vec<MenuLink> {
        build(&self.seen_by(principal), None)
    }

    /// The [`tree`](Self::tree) as the administration shows it: the entries that stand alone,
    /// then every group with something in it under its heading. Those of `pages`, the main pages
    /// of the running plugins, that `principal` may open are in the plugins' group.
    ///
    /// A plugin names its page itself. Under that heading it is a plugin's whatever it is called,
    /// and its id stands beside the name, unless the name is that id ([`is_its_id`]), no other plugin
    /// has the same id but for underscores, and the name is not also that of a page or a heading of
    /// Corlith or of another plugin's page. What is not seen of a name is shown.
    pub fn grouped(&self, principal: &Principal, pages: Vec<MainPage>) -> Vec<MenuLink> {
        self.grouped_beside(principal, pages, Some(&BTreeSet::new()))
    }

    /// [`grouped`](Self::grouped), where plugins without a page of `pages` count too: `installed`,
    /// or when that is not known (`None`) any there may be, so that every id is shown.
    pub(crate) fn grouped_beside(
        &self,
        principal: &Principal,
        pages: Vec<MainPage>,
        installed: Option<&BTreeSet<Identifier>>,
    ) -> Vec<MenuLink> {
        let items = self.seen_by(principal);
        let mut plugins = self.plugin_links(principal, pages, installed);
        let mut tree = build_in(&items, MenuGroup::Alone);
        for group in MenuGroup::HEADED {
            let mut children = build_in(&items, group);
            if group == MenuGroup::Plugins {
                children.append(&mut plugins);
            }
            if !children.is_empty() {
                tree.push(MenuLink {
                    label: group.heading().current(),
                    group: Some(group),
                    href: None,
                    icon: None,
                    children,
                });
            }
        }
        tree
    }

    /// The links to those of `pages` that `principal` may open, by name.
    fn plugin_links(
        &self,
        principal: &Principal,
        pages: Vec<MainPage>,
        installed: Option<&BTreeSet<Identifier>>,
    ) -> Vec<MenuLink> {
        // Of all of them, also those this person has no way to.
        let running: Vec<Identifier> = pages.iter().map(|page| page.plugin.clone()).collect();
        let mut pages: Vec<(String, MainPage)> = pages
            .into_iter()
            .filter(|page| principal.can(&page.permission))
            .map(|page| (corlith_i18n::letters(&page.label), page))
            .collect();
        if pages.is_empty() {
            return Vec::new();
        }
        let own: BTreeSet<String> = self
            .items
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, item)| item.label.current())
            .chain(MenuGroup::HEADED.map(|group| group.heading().current()))
            .map(|label| corlith_i18n::letters(&label))
            .collect();
        pages.sort_by(|(a, one), (b, two)| (a, &one.plugin).cmp(&(b, &two.plugin)));
        let like_another: Vec<bool> = pages
            .iter()
            .map(|(name, page)| {
                own.contains(name)
                    || pages.iter().filter(|(other, _)| other == name).count() > 1
                    || installed.is_none_or(|installed| {
                        has_a_twin(&page.plugin, running.iter().chain(installed))
                    })
            })
            .collect();
        pages
            .into_iter()
            .zip(like_another)
            .map(|((_, page), like_another)| MenuLink {
                label: if is_its_id(&page.label, page.plugin.as_str()) && !like_another {
                    page.label
                } else {
                    // A character that turns the text would turn the id with it.
                    let shown = corlith_i18n::reveal_invisible(&page.label);
                    format!("{shown} ({})", page.plugin)
                },
                group: None,
                href: Some(page.href),
                icon: None,
                children: Vec::new(),
            })
            .collect()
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
        .map(|item| link(items, item))
        .collect()
}

/// The entries of the first level in `group`, each with what stands below it.
fn build_in(items: &[MenuItem], group: MenuGroup) -> Vec<MenuLink> {
    items
        .iter()
        .filter(|item| item.parent.is_none() && item.group == group)
        .map(|item| link(items, item))
        .collect()
}

fn link(items: &[MenuItem], item: &MenuItem) -> MenuLink {
    MenuLink {
        label: item.label.current(),
        group: None,
        href: Some(item.href.clone()),
        icon: item.icon.clone(),
        children: build(items, Some(&item.id)),
    }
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
        for (id, label, group) in [
            ("struct", "Types", MenuGroup::Structure),
            ("media", "Media", MenuGroup::Content),
            ("home", "Home", MenuGroup::Alone),
        ] {
            menu.add("a", MenuItem::new(id, label, "/x").group(group));
        }
        let pages = || vec![page("forms", "Forms"), page("faq", "Answers")];
        let labels = |tree: &[MenuLink]| -> Vec<String> {
            tree.iter().map(|link| link.label.clone()).collect()
        };
        let nobody = Principal::anonymous(Vec::<String>::new());
        assert_eq!(
            labels(&menu.grouped(&nobody, pages())),
            ["Home", "Content", "Structure"],
            "no heading without a page"
        );
        let one = Principal::anonymous(["plugin.forms.view"]);
        let tree = menu.grouped(&one, pages());
        assert_eq!(labels(&tree[2].children), ["Forms"]);
        assert!(tree[2].href.is_none() && tree[3].label == "Structure");
        let both = Principal::anonymous(["plugin.forms.view", "plugin.faq.view"]);
        let tree = menu.grouped(&both, pages());
        assert_eq!(labels(&tree[2].children), ["Answers (faq)", "Forms"]);
    }

    #[test]
    fn entries_stand_in_their_groups_and_without_one_with_the_plugins() {
        let menu = MenuRegistry::default();
        let add = |id: &str, group: Option<MenuGroup>, position: i32| {
            let item = MenuItem::new(id, id, format!("/{id}")).position(position);
            menu.add(
                "a",
                match group {
                    Some(group) => item.group(group),
                    None => item,
                },
            );
        };
        // Registered backwards: the order is the groups', then the positions'.
        for (at, group) in MenuGroup::HEADED.iter().rev().enumerate() {
            let at = i32::try_from(at).expect("small");
            add(&format!("late-{at}"), Some(*group), at * 10 + 1);
            add(&format!("early-{at}"), Some(*group), at * 10);
        }
        add("start", Some(MenuGroup::Alone), 99);
        add("extra", None, 99);
        menu.add(
            "a",
            MenuItem::new("below", "below", "/below")
                .parent("early-7")
                .group(MenuGroup::System),
        );
        menu.add(
            "a",
            MenuItem::new("secret", "secret", "/secret")
                .group(MenuGroup::System)
                .requires("x.y"),
        );
        let reader = Principal::anonymous(["plugin.forms.view"]);
        let tree = menu.grouped(&reader, vec![page("forms", "Forms")]);
        assert_eq!(tree[0].label, "start");
        assert!(tree[0].group.is_none() && tree[0].href.is_some());
        let groups: Vec<_> = tree[1..].iter().map(|link| link.group).collect();
        assert_eq!(groups, MenuGroup::HEADED.map(Some));
        assert!(tree[1..].iter().all(|link| link.href.is_none()));
        let within = |at: usize| -> Vec<&str> {
            let children = tree[at].children.iter();
            children.map(|link| link.label.as_str()).collect()
        };
        assert_eq!(within(1), ["early-7", "late-7"]);
        assert_eq!(within(2), ["early-6", "late-6", "extra", "Forms"]);
        assert_eq!(within(7), ["early-1", "late-1"], "nothing one may not see");
        assert_eq!(
            tree[1].children[0].children[0].label, "below",
            "below its parent, whatever group it names"
        );
        assert_eq!(
            serde_json::to_value(&tree[8]).expect("json")["group"],
            json!("own")
        );
        // What handlers of the pages' props are given has no groups.
        assert!(menu.tree(&reader).iter().all(|link| link.group.is_none()));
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
            let tree = menu.grouped(&reader, vec![page("trap", name)]);
            assert_eq!(tree.len(), 1, "only under the plugins' heading");
            let shown = &tree[0].children[0];
            let name = corlith_i18n::reveal_invisible(name);
            assert_eq!(shown.label, format!("{name} (trap)"));
            assert_eq!(shown.href.as_deref(), Some("/plugins/trap/"));
        }
        let twins = vec![page("trap", "Forms"), page("other", "forms")];
        let tree = menu.grouped(&reader, twins);
        let labels: Vec<&str> = tree[0].children.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["forms (other)", "Forms (trap)"]);
    }

    /// Nor for a heading of the menu, nor for another plugin whose id it writes behind its name
    /// (eighty-first review BV9).
    #[test]
    fn attack_a_plugin_does_not_pass_for_a_heading_or_for_another_plugin() {
        let menu = MenuRegistry::default();
        let reader = Principal::anonymous(["plugin.trap.view", "plugin.other.view"]);
        let shown = |name: &str| -> String {
            let tree = menu.grouped(&reader, vec![page("trap", name)]);
            tree[0].children[0].label.clone()
        };
        let headings = MenuGroup::HEADED.map(|group| group.heading().current());
        for name in headings.iter().map(String::as_str).chain([
            "SYSTEM.",
            "Configuration (corlith)",
            "Configuration（corlith）",
            "Configuration (corlith)\u{200b}.",
            "Configuration [corlith",
        ]) {
            let visible = corlith_i18n::reveal_invisible(name);
            assert_eq!(shown(name), format!("{visible} (trap)"));
        }
    }

    /// Whatever the brackets are, and whatever turns the text or is not seen (eighty-second review
    /// BW6): the id is beside the name, and nothing of the name changes how that reads.
    #[test]
    fn attack_a_plugin_does_not_pass_for_another_by_any_brackets() {
        let menu = MenuRegistry::default();
        let reader = Principal::anonymous(["plugin.trap.view"]);
        let shown = |name: &str| -> String {
            let tree = menu.grouped(&reader, vec![page("trap", name)]);
            tree[0].children[0].label.clone()
        };
        for name in [
            "Forms <other>",
            "Forms ‹other›",
            "Forms «other»",
            "Forms 〖other〗",
            "Forms ❲other❳",
            "Forms 「other」",
            "Forms \u{2329}other\u{232A}",
            "Forms ⟦other⟧",
            "Forms ＜other＞",
            "Forms ⁽other⁾",
            "Forms ⒪ther",
            "Forms ❨other❩",
            // Letters, marks and bars that look like them.
            "Forms ᐸotherᐳ",
            "Ｆｏｒｍｓ ᐸｏｔｈｅｒᐳ",
            "Forms ǀotherǀ",
            "Forms ʿotherʾ",
            "Forms ｢other｣",
            "Forms |other|",
            "Forms \"other\"",
            "Forms “other”",
            "Forms 'other'",
            "Forms -other-",
            "Forms /other/",
            "Forms \u{1abb}other",
            "Forms\nother",
        ] {
            assert_eq!(shown(name), format!("{name} (trap)"));
        }
        for hidden in [
            '\u{202E}',
            '\u{2066}',
            '\u{2067}',
            '\u{200F}',
            '\u{061C}',
            '\u{200B}',
            '\u{200D}',
            '\u{00AD}',
            '\u{034F}',
            '\u{2028}',
            '\u{3164}',
            '\u{2800}',
            '\u{FE0F}',
            '\u{E0041}',
        ] {
            let label = shown(&format!("Forms{hidden}rehto"));
            assert!(!label.contains(hidden), "{label:?}");
            assert_eq!(
                label,
                format!("Forms⟨U+{:04X}⟩rehto (trap)", u32::from(hidden))
            );
        }
        // Letters and digits that look like others (BW13), and names that say nothing amiss.
        for name in [
            "Forrns",
            "RoIes",
            "F\u{0966}rms",
            "Forms ١other١",
            "Forms ʗotherƆ",
            "Forms, other",
            "Forms",
            "Ｔrap",
            "trap.",
            "T-rap",
            "tr ap",
            " trap",
            "お問い合わせ",
        ] {
            assert_eq!(shown(name), format!("{name} (trap)"));
        }
        // A name that is the id says whose it is already, unless something of Corlith is called so.
        for name in ["Trap", "trap"] {
            assert_eq!(shown(name), name);
        }
        menu.add("a", MenuItem::new("trap", "Trap", "/admin/trap"));
        let tree = menu.grouped(&reader, vec![page("trap", "Trap")]);
        let last = tree.last().expect("the plugins' heading");
        let labels: Vec<&str> = last.children.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Trap", "Trap (trap)"],
            "the page of Corlith and the plugin's"
        );
    }

    /// Nor for one whose id differs by underscores, whether that one runs, has a page, or is seen by
    /// who looks (eighty-third review BX4).
    #[test]
    fn attack_a_plugin_does_not_pass_for_one_that_differs_by_underscores() {
        let menu = MenuRegistry::default();
        let reader = Principal::anonymous(["plugin.web_forms.view", "plugin.forms.view"]);
        let id = |id: &str| Identifier::new(id).expect("an id");
        let shown = |pages: Vec<MainPage>, installed: Option<&BTreeSet<Identifier>>| -> String {
            let tree = menu.grouped_beside(&reader, pages, installed);
            tree[0].children[0].label.clone()
        };
        let one = || vec![page("web_forms", "Web forms")];
        let others = BTreeSet::from([id("web_forms"), id("forms")]);
        assert_eq!(shown(one(), Some(&others)), "Web forms");
        assert_eq!(
            shown(vec![page("web_forms", "WEB_forms")], Some(&others)),
            "WEB_forms"
        );
        for name in ["Webforms", "Web  forms", "Web-forms", "Web forms "] {
            let label = shown(vec![page("web_forms", name)], Some(&others));
            assert_eq!(label, format!("{name} (web_forms)"));
        }
        let twin = BTreeSet::from([id("web_forms"), id("webforms")]);
        assert_eq!(shown(one(), Some(&twin)), "Web forms (web_forms)");
        assert_eq!(shown(one(), None), "Web forms (web_forms)", "not known");
        // One that runs, and that this person may not open.
        let two = vec![page("web_forms", "Web forms"), page("webforms", "Entries")];
        assert_eq!(shown(two, Some(&others)), "Web forms (web_forms)");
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
