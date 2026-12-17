//! Menus: named, hierarchical link trees stored as configuration (`menu.<name>`).
//!
//! A link points at a content item or a term (by id: shown with its current alias, and only to
//! visitors who may view it), a path on this site, or an external `http`/`https`,
//! `mailto:` or `tel:` URL. Trees are bounded ([`MAX_DEPTH`], [`MAX_LINKS`]); links are
//! ordered by position, then title. [`trail`] finds the active trail of the page being shown.

use std::collections::BTreeSet;

use corlith_core::{Identifier, ValidationErrors, msg};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::canonical::is_forbidden;
use crate::target::{LinkUrl, Target, parse_link, parse_target};

/// Deepest nesting: a top-level link is depth 1.
pub const MAX_DEPTH: usize = 5;
/// Most links in one menu, at every depth.
pub const MAX_LINKS: usize = 200;
/// Most menus on a site.
pub const MAX_MENUS: usize = 20;
/// Longest link title and menu label, in characters.
pub const MAX_TITLE_CHARS: usize = 128;
/// Longest link id.
pub const MAX_ID_CHARS: usize = 32;
/// Positions are within `-MAX_POSITION..=MAX_POSITION`.
pub const MAX_POSITION: i32 = 1000;
/// The menus every site has (they cannot be deleted).
pub const BUILT_IN: [(&str, &str); 2] = [("main", "Main navigation"), ("footer", "Footer")];

/// Where a link points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkTarget {
    /// A content item, shown with its current alias.
    Item { id: Uuid },
    /// A term, shown with its current alias.
    Term { id: Uuid },
    /// A path on this site.
    Path { path: String },
    /// An external URL (`http`, `https`, `mailto`, `tel`).
    Url { url: String },
}

/// One link and the links below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuLink {
    /// Stable within the menu: lower-case letters, digits, `-` and `_`.
    pub id: String,
    /// The text shown. May be empty for an item or term link (its title is shown).
    #[serde(default)]
    pub title: String,
    pub target: LinkTarget,
    #[serde(default)]
    pub position: i32,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub children: Vec<MenuLink>,
}

fn enabled() -> bool {
    true
}

/// A menu: the document `menu.<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    pub name: Identifier,
    pub label: String,
    #[serde(default)]
    pub links: Vec<MenuLink>,
}

/// Prefix of the menu documents.
pub const MENU_PREFIX: &str = "menu.";

/// The document of menu `name`.
pub fn document(name: &str) -> String {
    format!("{MENU_PREFIX}{name}")
}

/// Text a visitor sees (titles, labels): no control or invisible characters, whitespace
/// collapsed, at most `max` characters. Titles are text, never markup: the frontend renders
/// them as text.
pub fn clean_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    for word in text
        .split(|c: char| c.is_whitespace() || is_forbidden(c))
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.chars().take(max).collect::<String>().trim().to_owned()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID_CHARS
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Menu {
    /// An empty menu.
    pub fn new(name: Identifier, label: impl Into<String>) -> Self {
        Self {
            name,
            label: label.into(),
            links: Vec::new(),
        }
    }

    /// Every link, depth first, with its depth (1 for top-level links) and parent id.
    pub fn flatten(&self) -> Vec<(usize, Option<&str>, &MenuLink)> {
        fn walk<'a>(
            links: &'a [MenuLink],
            depth: usize,
            parent: Option<&'a str>,
            out: &mut Vec<(usize, Option<&'a str>, &'a MenuLink)>,
        ) {
            for link in links {
                out.push((depth, parent, link));
                walk(&link.children, depth + 1, Some(&link.id), out);
            }
        }
        let mut out = Vec::new();
        walk(&self.links, 1, None, &mut out);
        out
    }

    /// The content items the menu links to.
    pub fn items(&self) -> Vec<Uuid> {
        self.linked(|target| match target {
            LinkTarget::Item { id } => Some(*id),
            _ => None,
        })
    }

    /// The terms the menu links to.
    pub fn terms(&self) -> Vec<Uuid> {
        self.linked(|target| match target {
            LinkTarget::Term { id } => Some(*id),
            _ => None,
        })
    }

    fn linked(&self, pick: impl Fn(&LinkTarget) -> Option<Uuid>) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = self
            .flatten()
            .into_iter()
            .filter_map(|(_, _, link)| pick(&link.target))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The menu cleaned and checked: titles and labels cleaned ([`clean_text`]), paths and
    /// URLs in their checked spelling, children sorted by position then title. Errors are
    /// keyed `label`, `links` (the tree as a whole) and `links.<id>` (one link).
    pub fn normalised(mut self) -> Result<Self, ValidationErrors> {
        let mut errors = ValidationErrors::new();
        self.label = clean_text(&self.label, MAX_TITLE_CHARS);
        if self.label.is_empty() {
            errors.add("label", msg!("paths-required"));
        }
        let mut ids = BTreeSet::new();
        let mut count = 0;
        fn visit(
            links: &mut [MenuLink],
            depth: usize,
            ids: &mut BTreeSet<String>,
            count: &mut usize,
            errors: &mut ValidationErrors,
        ) {
            for link in links.iter_mut() {
                *count += 1;
                let key = format!("links.{}", link.id);
                if !valid_id(&link.id) {
                    errors.add(
                        "links",
                        msg!("paths-link-id-invalid", id = link.id.as_str()),
                    );
                } else if !ids.insert(link.id.clone()) {
                    errors.add("links", msg!("paths-link-id-twice", id = link.id.as_str()));
                }
                if depth > MAX_DEPTH {
                    errors.add(key.clone(), msg!("paths-link-nested", max = MAX_DEPTH));
                }
                link.title = clean_text(&link.title, MAX_TITLE_CHARS);
                if !(-MAX_POSITION..=MAX_POSITION).contains(&link.position) {
                    errors.add(key.clone(), msg!("paths-link-position", max = MAX_POSITION));
                }
                match &mut link.target {
                    LinkTarget::Item { .. } | LinkTarget::Term { .. } => {}
                    LinkTarget::Path { path } => match parse_target(path) {
                        Ok(Target::Internal(checked)) => *path = checked,
                        Ok(Target::External(_)) => {
                            errors.add(key.clone(), msg!("paths-link-path-start"));
                        }
                        Err(error) => {
                            errors.add(key.clone(), error.of_link(false));
                        }
                    },
                    LinkTarget::Url { url } => match parse_link(url) {
                        Ok(LinkUrl::Target(Target::Internal(_))) => {
                            errors.add(key.clone(), msg!("paths-link-use-path"));
                        }
                        Ok(checked) => *url = checked.as_str().to_owned(),
                        Err(error) => {
                            errors.add(key.clone(), error.of_link(true));
                        }
                    },
                }
                let needs_title = !matches!(
                    link.target,
                    LinkTarget::Item { .. } | LinkTarget::Term { .. }
                );
                if needs_title && link.title.is_empty() {
                    errors.add(key.clone(), msg!("paths-link-needs-title"));
                }
                visit(&mut link.children, depth + 1, ids, count, errors);
            }
            links.sort_by(|a, b| {
                a.position
                    .cmp(&b.position)
                    .then_with(|| a.title.cmp(&b.title))
            });
        }
        visit(&mut self.links, 1, &mut ids, &mut count, &mut errors);
        if count > MAX_LINKS {
            errors.add("links", msg!("paths-menu-links-count", max = MAX_LINKS));
        }
        if errors.is_empty() {
            Ok(self)
        } else {
            Err(errors)
        }
    }
}

/// A link as resolved for one visitor: where it goes and what it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedLink {
    pub id: String,
    pub title: String,
    pub href: String,
    /// The content item it points at, if any.
    pub item: Option<Uuid>,
    /// The term it points at, if any.
    #[serde(default)]
    pub term: Option<Uuid>,
    /// Outside this site (`http`, `https`, `mailto`, `tel` to another place).
    pub external: bool,
    /// The page being shown.
    pub active: bool,
    /// The page being shown is this link or below it.
    pub in_trail: bool,
    pub children: Vec<ResolvedLink>,
}

/// Mark the active trail in `links` for the page at `path` (its canonical spelling, as
/// links are written) showing `item` (a content item or a term: ids are unique across both),
/// and return the trail from the top: the first link, in menu order, whose href is `path` or
/// whose item or term is `item`, and its ancestors.
pub fn trail(links: &mut [ResolvedLink], path: &str, item: Option<Uuid>) -> Vec<ResolvedLink> {
    fn find(
        links: &mut [ResolvedLink],
        path: &str,
        item: Option<Uuid>,
        stack: &mut Vec<ResolvedLink>,
    ) -> bool {
        for link in links.iter_mut() {
            let here = (!link.external && link.href == path)
                || (item.is_some() && (link.item == item || link.term == item));
            if here {
                link.active = true;
                link.in_trail = true;
                let mut shown = link.clone();
                shown.children.clear();
                stack.push(shown);
                return true;
            }
            let mut shown = link.clone();
            shown.children.clear();
            stack.push(shown);
            if find(&mut link.children, path, item, stack) {
                link.in_trail = true;
                return true;
            }
            stack.pop();
        }
        false
    }
    let mut stack = Vec::new();
    find(links, path, item, &mut stack);
    for crumb in &mut stack {
        crumb.in_trail = true;
    }
    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(id: &str, title: &str, target: LinkTarget, children: Vec<MenuLink>) -> MenuLink {
        MenuLink {
            id: id.into(),
            title: title.into(),
            target,
            position: 0,
            enabled: true,
            children,
        }
    }

    fn path(path: &str) -> LinkTarget {
        LinkTarget::Path { path: path.into() }
    }

    fn menu(links: Vec<MenuLink>) -> Menu {
        Menu {
            name: Identifier::new("main").expect("name"),
            label: "Main".into(),
            links,
        }
    }

    #[test]
    fn menus_are_checked_and_sorted() {
        let mut second = link("b", "B", path("/B/"), vec![]);
        second.position = -1;
        let checked = menu(vec![
            link("a", "  A\u{202e}  title ", path("/a"), vec![]),
            second,
            link(
                "c",
                "",
                LinkTarget::Item { id: Uuid::nil() },
                vec![link(
                    "d",
                    "Mail",
                    LinkTarget::Url {
                        url: "MAILTO:x@y.example".into(),
                    },
                    vec![],
                )],
            ),
        ])
        .normalised()
        .expect("valid");
        let order: Vec<&str> = checked.links.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(order, ["b", "c", "a"]);
        assert_eq!(checked.links[0].target, path("/b"));
        assert_eq!(checked.links[2].title, "A title");
        assert_eq!(
            checked.links[1].children[0].target,
            LinkTarget::Url {
                url: "mailto:x@y.example".into()
            }
        );
        assert_eq!(checked.items(), vec![Uuid::nil()]);
        assert!(checked.terms().is_empty());
        let term = Uuid::now_v7();
        let with_term = menu(vec![link("t", "", LinkTarget::Term { id: term }, vec![])])
            .normalised()
            .expect("a term link needs no title");
        assert_eq!(with_term.terms(), vec![term]);
        assert!(with_term.items().is_empty());
        assert_eq!(checked.flatten().len(), 4);
    }

    #[test]
    fn bad_menus_are_refused() {
        let errors = |menu: Menu| menu.normalised().expect_err("refused");
        let e = errors(menu(vec![link("a", "", path("/a"), vec![])]));
        assert!(!e.get("links.a").is_empty());
        let e = errors(menu(vec![link("a", "x", path("//evil.example"), vec![])]));
        assert!(!e.get("links.a").is_empty());
        let e = errors(menu(vec![link(
            "a",
            "x",
            LinkTarget::Url {
                url: "javascript:alert(1)".into(),
            },
            vec![],
        )]));
        assert!(!e.get("links.a").is_empty());
        let e = errors(menu(vec![
            link("a", "x", path("/a"), vec![]),
            link("a", "y", path("/b"), vec![]),
        ]));
        assert!(!e.get("links").is_empty());
        let e = errors(menu(vec![link("A B", "x", path("/a"), vec![])]));
        assert!(!e.get("links").is_empty());
        let mut deep = link("l6", "x", path("/6"), vec![]);
        for depth in (1..=5).rev() {
            deep = link(&format!("l{depth}"), "x", path("/x"), vec![deep]);
        }
        let e = errors(menu(vec![deep]));
        assert!(!e.get("links.l6").is_empty());
        let many: Vec<MenuLink> = (0..=MAX_LINKS)
            .map(|n| link(&format!("n{n}"), "x", path("/x"), vec![]))
            .collect();
        let e = errors(menu(many));
        assert!(!e.get("links").is_empty());
        let mut no_label = menu(vec![]);
        no_label.label = " ".into();
        assert!(!errors(no_label).get("label").is_empty());
    }

    #[test]
    fn the_active_trail() {
        let resolved = |id: &str, href: &str, children: Vec<ResolvedLink>| ResolvedLink {
            id: id.into(),
            title: id.into(),
            href: href.into(),
            item: None,
            term: None,
            external: false,
            active: false,
            in_trail: false,
            children,
        };
        let mut links = vec![
            resolved("a", "/a", vec![]),
            resolved(
                "b",
                "/b",
                vec![resolved("c", "/b/c", vec![resolved("d", "/b/c/d", vec![])])],
            ),
        ];
        let crumbs = trail(&mut links, "/b/c/d", None);
        let ids: Vec<&str> = crumbs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["b", "c", "d"]);
        assert!(links[1].in_trail && !links[1].active);
        assert!(links[1].children[0].children[0].active);
        assert!(!links[0].in_trail);
        assert!(trail(&mut links, "/nowhere", None).is_empty());
        // A term link is found by its term on the term's page, whatever its address.
        let term = Uuid::now_v7();
        let mut linked = resolved("t", "/topics/rust", vec![]);
        linked.term = Some(term);
        let mut links = vec![resolved("a", "/a", vec![linked])];
        let crumbs = trail(&mut links, "/term/elsewhere", Some(term));
        let ids: Vec<&str> = crumbs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["a", "t"]);
    }
}
