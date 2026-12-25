//! Placements: which **piece** goes into which **zone**, in what order, shown when.
//!
//! The site's placements are one configuration document (`theme.placements`), independent of
//! the theme: zones are a fixed vocabulary, so a placement in a zone the active theme does not
//! have is simply not shown (and is shown again under a theme that has it). Every piece is
//! data from a fixed set of kinds that Corlith's own components render; a piece shows content
//! only to a viewer who may see it (the kernel resolves each piece per viewer).
//!
//! Pure: the shapes, their checks and the matching of visibility conditions. The kernel's
//! `themes` module stores, resolves and caches them.

use std::collections::BTreeSet;

use corlith_core::{Identifier, KeyName, ValidationErrors, msg};
use serde::{Deserialize, Serialize};

use crate::vocabulary::{PageKind, Zone};

/// The configuration document.
pub const PLACEMENTS_DOCUMENT: &str = "theme.placements";
/// Most placements a site has.
pub const MAX_PLACEMENTS: usize = 100;
/// Most entries in one list of a placement's conditions.
pub const MAX_CONDITIONS: usize = 20;
/// Longest title.
pub const MAX_TITLE_CHARS: usize = 120;
/// Longest text of a text piece.
pub const MAX_TEXT_CHARS: usize = 2_000;
/// Most terms a term list shows.
pub const MAX_TERMS: u8 = 50;
/// Most results a listing piece shows (never more than the listing's own page size).
pub const MAX_LISTING_ITEMS: u8 = 50;

/// The site's placements, in order (the order within a zone is the order here).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placements {
    #[serde(default)]
    pub placements: Vec<Placement>,
}

/// One piece in one zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// `[a-z0-9_-]{1,32}`, unique among the placements.
    pub id: String,
    pub zone: Zone,
    /// Shown as the piece's heading; empty: none.
    #[serde(default)]
    pub title: String,
    pub piece: PieceSpec,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub conditions: Conditions,
}

fn enabled() -> bool {
    true
}

/// What a placement shows: a fixed set of kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PieceSpec {
    /// The site's name and (optionally) the theme's logo.
    Branding {
        #[serde(default = "enabled")]
        show_logo: bool,
    },
    /// A menu, as the viewer may see it.
    Menu { menu: Identifier },
    /// Plain text (never markup).
    Text { text: String },
    /// A custom content piece: an item of the `block` type in its `full` presentation, shown
    /// only to viewers who may view it. `item` is its id, or `key:<type>/<key>` for the item that
    /// has the key when the page is made.
    Content { item: String },
    /// The terms of a term set the viewer may view, linking to their pages.
    Terms {
        set: Identifier,
        #[serde(default = "default_terms")]
        limit: u8,
    },
    /// The first results of a listing (`listing.<name>`) as the viewer may see them: each item
    /// through the listing's own view decision, shown as the listing shows results.
    Listing {
        listing: Identifier,
        #[serde(default = "default_listing_items")]
        limit: u8,
    },
    /// The site search form (it sends visitors to the search page; it shows no results).
    Search {},
    /// A piece a plugin provides through its `<plugin id>.piece` hook, its reply held to a
    /// strict, markup-free shape.
    Plugin {
        plugin: Identifier,
        name: Identifier,
        /// The settings the piece declares, as filled in here.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        settings: serde_json::Map<String, serde_json::Value>,
    },
}

fn default_terms() -> u8 {
    10
}

fn default_listing_items() -> u8 {
    5
}

impl PieceSpec {
    /// The kind's name (as in the page contract).
    pub fn kind(&self) -> &'static str {
        match self {
            PieceSpec::Branding { .. } => "branding",
            PieceSpec::Menu { .. } => "menu",
            PieceSpec::Text { .. } => "text",
            PieceSpec::Content { .. } => "content",
            PieceSpec::Terms { .. } => "terms",
            PieceSpec::Listing { .. } => "listing",
            PieceSpec::Search {} => "search",
            PieceSpec::Plugin { .. } => "plugin",
        }
    }
}

/// When a placement is shown. Every list that is not empty must match (an empty list matches
/// everything): the page's path, its kind, its item's content type, one of the viewer's roles,
/// the page's language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditions {
    /// Path patterns: `/about` (exactly that page) or `/blog/*` (`/blog` and every page below).
    #[serde(default)]
    pub paths: Vec<String>,
    /// Show on every page *but* those `paths` match.
    #[serde(default)]
    pub exclude_paths: bool,
    #[serde(default)]
    pub page_kinds: Vec<PageKind>,
    /// Content types of item pages (a page that is not an item's matches none).
    #[serde(default)]
    pub subtypes: Vec<Identifier>,
    /// The viewer holds one of these roles (`anonymous`, `authenticated`, …).
    #[serde(default)]
    pub roles: Vec<Identifier>,
    /// The page's language (`en`, `pt-BR`, …).
    #[serde(default)]
    pub languages: Vec<String>,
}

/// What a page is, for [`Conditions::matches`].
#[derive(Debug, Clone, Copy)]
pub struct PageContext<'a> {
    /// The page's path as the visitor asked for it, lower case, without query.
    pub path: &'a str,
    pub kind: PageKind,
    /// The content type of the item an item page shows.
    pub subtype: Option<&'a str>,
    pub language: &'a str,
    /// The item or term whose own page this is, once the visitor was found to see it.
    pub shows: Option<Shows<'a>>,
}

/// An item or a term, by its type, its id and its content type or set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shows<'a> {
    pub entity_type: &'a str,
    pub id: &'a str,
    pub subtype: &'a str,
    /// The headings of its body as this visitor sees them: `level`, `text` and `anchor` of each.
    pub outline: &'a [serde_json::Value],
}

/// Whether `pattern` is a plain path pattern: `/`, or `/`-separated segments of
/// `[a-z0-9._~-]`, optionally ending in `/*`.
pub fn is_path_pattern(pattern: &str) -> bool {
    if pattern == "/*" {
        return true;
    }
    let body = pattern.strip_suffix("/*").unwrap_or(pattern);
    pattern.len() <= 200
        && body.starts_with('/')
        && (body == "/"
            || body[1..].split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.chars().all(|c| {
                        c.is_ascii_lowercase()
                            || c.is_ascii_digit()
                            || matches!(c, '.' | '_' | '~' | '-')
                    })
            }))
}

/// Whether `path` matches `pattern` ([`is_path_pattern`]).
pub fn path_matches(pattern: &str, path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    match pattern.strip_suffix("/*") {
        Some("") => true,
        Some(prefix) => path == prefix || path.starts_with(&format!("{prefix}/")),
        None => path == pattern,
    }
}

fn is_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    parts.next().is_some_and(|first| {
        (2..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_lowercase())
    }) && parts.all(|part| {
        (2..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphanumeric())
    }) && tag.len() <= 35
}

impl Conditions {
    /// Whether a page `page` shown to a viewer holding `roles` meets these conditions.
    pub fn matches(&self, page: &PageContext<'_>, roles: &[String]) -> bool {
        let path_listed = self
            .paths
            .iter()
            .any(|pattern| path_matches(pattern, page.path));
        let path_ok = self.paths.is_empty() || (path_listed != self.exclude_paths);
        path_ok
            && (self.page_kinds.is_empty() || self.page_kinds.contains(&page.kind))
            && (self.subtypes.is_empty()
                || page.subtype.is_some_and(|subtype| {
                    self.subtypes
                        .iter()
                        .any(|wanted| wanted.as_str() == subtype)
                }))
            && (self.roles.is_empty()
                || self
                    .roles
                    .iter()
                    .any(|role| roles.iter().any(|held| held == role.as_str())))
            && (self.languages.is_empty()
                || self
                    .languages
                    .iter()
                    .any(|language| language.eq_ignore_ascii_case(page.language)))
    }

    /// Whether these conditions can differ between viewers of one page (roles): pieces
    /// placed with such conditions are resolved per viewer.
    pub fn per_viewer(&self) -> bool {
        !self.roles.is_empty()
    }
}

fn plain(errors: &mut ValidationErrors, field: &str, value: &str, max: usize, multiline: bool) {
    if value.chars().count() > max {
        errors.add(field, msg!("theme-plain-too-long", max = max));
    }
    if value.chars().any(|c| {
        (c.is_control() && !(multiline && c == '\n'))
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    }) {
        errors.add(field, msg!("theme-bidi-characters"));
    }
}

fn is_placement_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

impl Placements {
    /// Check the shapes and bounds (errors keyed `placements.<id>[.<part>]`, or `placements`).
    /// What a piece names (a menu, an item, a term set, a plugin) is checked by the kernel.
    pub fn check(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if self.placements.len() > MAX_PLACEMENTS {
            errors.add(
                "placements",
                msg!("theme-placements-count", max = MAX_PLACEMENTS),
            );
        }
        let mut ids = BTreeSet::new();
        for placement in &self.placements {
            let at = format!("placements.{}", placement.id);
            if !is_placement_id(&placement.id) {
                errors.add(
                    "placements",
                    msg!("theme-placement-id", id = placement.id.as_str()),
                );
                continue;
            }
            if !ids.insert(placement.id.as_str()) {
                errors.add(&at, msg!("theme-used-twice"));
            }
            plain(
                &mut errors,
                &format!("{at}.title"),
                &placement.title,
                MAX_TITLE_CHARS,
                false,
            );
            match &placement.piece {
                PieceSpec::Text { text } => {
                    if text.trim().is_empty() {
                        errors.add(format!("{at}.text"), msg!("theme-must-not-be-empty"));
                    }
                    plain(
                        &mut errors,
                        &format!("{at}.text"),
                        text,
                        MAX_TEXT_CHARS,
                        true,
                    );
                }
                PieceSpec::Content { item } => {
                    if !is_uuid(item) && KeyName::parse(item).is_none() {
                        errors.add(format!("{at}.item"), msg!("theme-must-name-item"));
                    }
                }
                PieceSpec::Terms { limit, .. } => {
                    if !(1..=MAX_TERMS).contains(limit) {
                        errors.add(
                            format!("{at}.limit"),
                            msg!("theme-limit-range", max = MAX_TERMS),
                        );
                    }
                }
                PieceSpec::Listing { limit, .. } => {
                    if !(1..=MAX_LISTING_ITEMS).contains(limit) {
                        errors.add(
                            format!("{at}.limit"),
                            msg!("theme-limit-range", max = MAX_LISTING_ITEMS),
                        );
                    }
                }
                PieceSpec::Branding { .. }
                | PieceSpec::Menu { .. }
                | PieceSpec::Plugin { .. }
                | PieceSpec::Search {} => {}
            }
            let conditions = &placement.conditions;
            for (name, length) in [
                ("paths", conditions.paths.len()),
                ("page_kinds", conditions.page_kinds.len()),
                ("subtypes", conditions.subtypes.len()),
                ("roles", conditions.roles.len()),
                ("languages", conditions.languages.len()),
            ] {
                if length > MAX_CONDITIONS {
                    errors.add(
                        format!("{at}.conditions.{name}"),
                        msg!("theme-conditions-count", max = MAX_CONDITIONS),
                    );
                }
            }
            for pattern in &conditions.paths {
                if !is_path_pattern(pattern) {
                    errors.add(
                        format!("{at}.conditions.paths"),
                        msg!("theme-path-pattern", pattern = pattern.as_str()),
                    );
                }
            }
            if conditions.exclude_paths && conditions.paths.is_empty() {
                errors.add(
                    format!("{at}.conditions.paths"),
                    msg!("theme-exclude-needs-paths"),
                );
            }
            for language in &conditions.languages {
                if !is_language(language) {
                    errors.add(
                        format!("{at}.conditions.languages"),
                        msg!("theme-language-tag", language = language.as_str()),
                    );
                }
            }
        }
        errors
    }
}

/// Most items a plugin-provided piece shows.
pub const MAX_PLUGIN_ITEMS: usize = 20;
/// Longest text of one item of a plugin-provided piece.
pub const MAX_PLUGIN_TEXT: usize = 200;

/// One item of a plugin-provided piece, as checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginItem {
    pub text: String,
    pub href: Option<String>,
}

fn plugin_href(href: &str) -> bool {
    let local = href.starts_with('/')
        && !href.starts_with("//")
        && !href.contains("/../")
        && href.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '/' | '.' | '_' | '~' | '-' | '%' | '?' | '=' | '&')
        });
    let remote = href.strip_prefix("https://").is_some_and(|rest| {
        !rest.is_empty()
            && !rest.starts_with('/')
            && rest.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '/' | '.' | '_' | '~' | '-' | '%' | '?' | '=' | '&' | ':')
            })
            && !rest.split('/').next().unwrap_or_default().contains('@')
    });
    href.len() <= 500 && (local || remote)
}

/// The reply of a plugin's `<plugin id>.piece` hook, held to a strict, markup-free shape:
/// exactly `{ "items": [{ "text": …, "href"?: … }] }`, at most [`MAX_PLUGIN_ITEMS`] items,
/// each text plain (no `<`, no control or bidirectional-override characters, at most
/// [`MAX_PLUGIN_TEXT`] characters), each address a path of this site or an `https://` URL.
/// Anything else — another key, markup, a script address — refuses the whole reply (the piece
/// is left out).
pub fn check_plugin_reply(reply: &serde_json::Value) -> Option<Vec<PluginItem>> {
    let object = reply.as_object()?;
    if object.len() != 1 {
        return None;
    }
    let items = object.get("items")?.as_array()?;
    if items.len() > MAX_PLUGIN_ITEMS {
        return None;
    }
    items
        .iter()
        .map(|item| {
            let item = item.as_object()?;
            if item.keys().any(|key| key != "text" && key != "href") {
                return None;
            }
            let text = item.get("text")?.as_str()?;
            let clean = !text.trim().is_empty()
                && text.chars().count() <= MAX_PLUGIN_TEXT
                && !text.chars().any(|c| {
                    c == '<'
                        || c.is_control()
                        || ('\u{202a}'..='\u{202e}').contains(&c)
                        || ('\u{2066}'..='\u{2069}').contains(&c)
                });
            if !clean {
                return None;
            }
            let href = match item.get("href") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(href)) if plugin_href(href) => Some(href.clone()),
                Some(_) => return None,
            };
            Some(PluginItem {
                text: text.to_owned(),
                href,
            })
        })
        .collect()
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.chars().enumerate().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page<'a>(path: &'a str, kind: PageKind, subtype: Option<&'a str>) -> PageContext<'a> {
        PageContext {
            path,
            kind,
            subtype,
            language: "en",
            shows: None,
        }
    }

    #[test]
    fn path_patterns() {
        assert!(is_path_pattern("/"));
        assert!(is_path_pattern("/about"));
        assert!(is_path_pattern("/blog/*"));
        assert!(is_path_pattern("/*"));
        for bad in [
            "", "about", "/a//b", "/a/../b", "/a b", "/A", "/a?x", "//x", "/a/*/b", "/a*",
        ] {
            assert!(!is_path_pattern(bad), "{bad}");
        }
        assert!(path_matches("/blog/*", "/blog"));
        assert!(path_matches("/blog/*", "/blog/2026/x"));
        assert!(!path_matches("/blog/*", "/blogger"));
        assert!(path_matches("/about", "/about/"));
        assert!(path_matches("/about", "/about?x=1"));
        assert!(!path_matches("/about", "/about/team"));
        assert!(path_matches("/", "/"));
        assert!(path_matches("/*", "/anything"));
    }

    #[test]
    fn conditions_all_must_match() {
        let conditions: Conditions = serde_json::from_value(json!({
            "paths": ["/blog/*"],
            "page_kinds": ["item"],
            "subtypes": ["article"],
            "roles": ["editor"],
            "languages": ["en"],
        }))
        .expect("shape");
        let roles = ["authenticated".to_owned(), "editor".to_owned()];
        assert!(conditions.matches(&page("/blog/x", PageKind::Item, Some("article")), &roles));
        assert!(!conditions.matches(&page("/blog/x", PageKind::Item, Some("page")), &roles));
        assert!(!conditions.matches(&page("/blog/x", PageKind::Term, None), &roles));
        assert!(!conditions.matches(&page("/news/x", PageKind::Item, Some("article")), &roles));
        assert!(!conditions.matches(
            &page("/blog/x", PageKind::Item, Some("article")),
            &["anonymous".to_owned()]
        ));
        let mut german = page("/blog/x", PageKind::Item, Some("article"));
        german.language = "de";
        assert!(!conditions.matches(&german, &roles));
        assert!(conditions.per_viewer());
        let everywhere = Conditions::default();
        assert!(everywhere.matches(&page("/", PageKind::Home, None), &[]));
        assert!(!everywhere.per_viewer());
        let except = Conditions {
            paths: vec!["/".to_owned()],
            exclude_paths: true,
            ..Conditions::default()
        };
        assert!(!except.matches(&page("/", PageKind::Home, None), &[]));
        assert!(except.matches(&page("/about", PageKind::Item, None), &[]));
    }

    #[test]
    fn placements_are_checked() {
        let placements: Placements = serde_json::from_value(json!({ "placements": [
            { "id": "welcome", "zone": "feature", "title": "Hi", "piece": { "kind": "text", "text": "Hello\nthere" } },
            { "id": "welcome", "zone": "footer", "piece": { "kind": "branding" } },
            { "id": "Bad Id", "zone": "footer", "piece": { "kind": "branding" } },
            { "id": "c", "zone": "sidebar_end", "piece": { "kind": "content", "item": "nope" } },
            { "id": "k", "zone": "sidebar_end", "piece": { "kind": "content", "item": "key:promo/spring" } },
            { "id": "k2", "zone": "sidebar_end", "piece": { "kind": "content", "item": "key:spring" } },
            { "id": "t", "zone": "sidebar_end", "piece": { "kind": "terms", "set": "topics", "limit": 0 } },
            { "id": "x", "zone": "feature", "title": "a\u{202e}b", "piece": { "kind": "text", "text": " " },
              "conditions": { "paths": ["nope"], "languages": ["english"], "exclude_paths": false } },
            { "id": "e", "zone": "feature", "piece": { "kind": "listing", "listing": "news" }, "conditions": { "exclude_paths": true } },
            { "id": "l", "zone": "feature", "piece": { "kind": "listing", "listing": "news", "limit": 0 } },
        ]}))
        .expect("shape");
        let errors = placements.check();
        for field in [
            "placements.welcome",
            "placements",
            "placements.c.item",
            "placements.k2.item",
            "placements.t.limit",
            "placements.x.title",
            "placements.x.text",
            "placements.x.conditions.paths",
            "placements.x.conditions.languages",
            "placements.e.conditions.paths",
            "placements.l.limit",
        ] {
            assert!(!errors.get(field).is_empty(), "{field}: {errors:?}");
        }
        assert!(errors.get("placements.k.item").is_empty(), "a key names it");
        assert!(
            errors.get("placements.welcome.text").is_empty(),
            "newlines are allowed in text"
        );
    }

    #[test]
    fn unknown_kinds_zones_and_keys_are_refused() {
        for bad in [
            json!({ "placements": [{ "id": "a", "zone": "content", "piece": { "kind": "branding" } }] }),
            json!({ "placements": [{ "id": "a", "zone": "header", "piece": { "kind": "html", "html": "<script>" } }] }),
            json!({ "placements": [{ "id": "a", "zone": "header", "piece": { "kind": "text", "text": "x", "html": "<b>" } }] }),
            json!({ "placements": [{ "id": "a", "zone": "header", "piece": { "kind": "branding" }, "style": "x" }] }),
            // The placeholder shape before listings existed names no listing.
            json!({ "placements": [{ "id": "a", "zone": "header", "piece": { "kind": "listing", "label": "Soon" } }] }),
        ] {
            assert!(
                serde_json::from_value::<Placements>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }
    #[test]
    fn plugin_replies_are_markup_free() {
        let ok = check_plugin_reply(&json!({ "items": [
            { "text": "Spring fair", "href": "/events/fair" },
            { "text": "Docs", "href": "https://example.org/docs?x=1" },
            { "text": "Plain" },
        ]}))
        .expect("accepted");
        assert_eq!(ok.len(), 3);
        assert_eq!(ok[2].href, None);
        for bad in [
            json!({ "items": [{ "text": "<b>x</b>" }] }),
            json!({ "items": [{ "text": "x", "html": "<b>x</b>" }] }),
            json!({ "items": [{ "text": "x", "href": "javascript:alert(1)" }] }),
            json!({ "items": [{ "text": "x", "href": "//evil.example/" }] }),
            json!({ "items": [{ "text": "x", "href": "http://example.org/" }] }),
            json!({ "items": [{ "text": "x", "href": "https://user@evil.example/" }] }),
            json!({ "items": [{ "text": "x", "href": "/a\"onmouseover=\"x" }] }),
            json!({ "items": [{ "text": "a\u{202e}b" }] }),
            json!({ "items": [{ "text": "" }] }),
            json!({ "items": [{ "text": 5 }] }),
            json!({ "items": [], "title": "Mine" }),
            json!({ "markup": "<script>alert(1)</script>" }),
            json!([{ "text": "x" }]),
            json!({ "items": (0..21).map(|i| json!({ "text": format!("{i}") })).collect::<Vec<_>>() }),
        ] {
            assert!(check_plugin_reply(&bad).is_none(), "{bad}");
        }
    }
}
