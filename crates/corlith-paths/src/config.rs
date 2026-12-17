//! What is configuration (exported and imported with the site's configuration) and what is
//! content (kept per site, never exported):
//!
//! | Configuration document | Holds |
//! |---|---|
//! | `paths.settings` ([`PathSettings`]) | transliteration, the case policy, the sitemap switch, `robots.txt` |
//! | `paths.pattern.<type>.<subtype>` ([`SubtypePatterns`]) | the alias pattern and the default page title and description of one content type |
//! | `menu.<name>` ([`crate::menu::Menu`]) | one menu |
//!
//! Per-item aliases, redirects and per-item page metadata are content: they live in the
//! tables of [`crate::schema`].

use corlith_core::{Identifier, ValidationErrors};
use serde::{Deserialize, Serialize};

use crate::menu::clean_text;
use crate::pattern::Pattern;

/// The document of [`PathSettings`].
pub const SETTINGS_DOCUMENT: &str = "paths.settings";
/// Prefix of the pattern documents.
pub const PATTERN_PREFIX: &str = "paths.pattern.";
/// Longest page title (an override or a pattern's output), in characters.
pub const MAX_TITLE_CHARS: usize = 255;
/// Longest page description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 500;

/// The pattern document of a content type.
pub fn pattern_document(entity_type: &str, subtype: &str) -> String {
    format!("{PATTERN_PREFIX}{entity_type}.{subtype}")
}

/// What a request whose path differs from an alias only in letter case gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CasePolicy {
    /// A permanent redirect to the alias as stored (lower case).
    #[default]
    Redirect,
    /// Not found, as any unknown path.
    NotFound,
}

fn yes() -> bool {
    true
}

fn default_robots() -> String {
    crate::robots::DEFAULT.to_owned()
}

/// Site-wide path settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathSettings {
    /// Remove Latin diacritics and romanise Greek and Cyrillic in new aliases.
    #[serde(default = "yes")]
    pub transliterate: bool,
    #[serde(default)]
    pub case: CasePolicy,
    /// Serve `/sitemap.xml`.
    #[serde(default = "yes")]
    pub sitemap: bool,
    /// What `/robots.txt` serves (a `Sitemap:` line is added while the sitemap is on).
    #[serde(default = "default_robots")]
    pub robots: String,
    /// How many automatic redirects (left when an item's alias changed) each item keeps, the
    /// newest; older ones are dropped as new ones are made (twentieth review L4).
    #[serde(default = "default_redirects_per_item")]
    pub redirects_per_item: u32,
}

/// The default of [`PathSettings::redirects_per_item`].
pub const DEFAULT_REDIRECTS_PER_ITEM: u32 = 10;
/// The most [`PathSettings::redirects_per_item`] may be.
pub const MAX_REDIRECTS_PER_ITEM: u32 = 1_000;

fn default_redirects_per_item() -> u32 {
    DEFAULT_REDIRECTS_PER_ITEM
}

impl Default for PathSettings {
    fn default() -> Self {
        Self {
            transliterate: true,
            case: CasePolicy::Redirect,
            sitemap: true,
            robots: default_robots(),
            redirects_per_item: DEFAULT_REDIRECTS_PER_ITEM,
        }
    }
}

impl PathSettings {
    /// Checked: errors keyed `robots` and `redirects_per_item`.
    pub fn checked(mut self) -> Result<Self, ValidationErrors> {
        let mut errors = ValidationErrors::new();
        if !(1..=MAX_REDIRECTS_PER_ITEM).contains(&self.redirects_per_item) {
            errors.add(
                "redirects_per_item",
                corlith_core::msg!("paths-redirects-per-item", max = MAX_REDIRECTS_PER_ITEM),
            );
        }
        match crate::robots::check(&self.robots) {
            Ok(text) => self.robots = text,
            Err(error) => {
                errors.add("robots", error.message());
            }
        }
        if errors.is_empty() {
            Ok(self)
        } else {
            Err(errors)
        }
    }
}

/// The patterns of one content type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtypePatterns {
    pub entity_type: Identifier,
    pub subtype: Identifier,
    /// New items get this alias (each token's value cleaned as one segment); empty: none.
    #[serde(default)]
    pub alias: Pattern,
    /// The page title when an item sets none; empty: the item's title.
    #[serde(default)]
    pub title: Pattern,
    /// The page description when an item sets none; empty: none.
    #[serde(default)]
    pub description: Pattern,
}

/// The page metadata an item sets for itself (content).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemMeta {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Ask search engines not to index the page (and leave it out of the sitemap).
    #[serde(default)]
    pub noindex: bool,
}

impl ItemMeta {
    /// Cleaned: titles and descriptions as plain text within their lengths.
    pub fn cleaned(self) -> Self {
        Self {
            title: clean_text(&self.title, MAX_TITLE_CHARS),
            description: clean_text(&self.description, MAX_DESCRIPTION_CHARS),
            noindex: self.noindex,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.description.is_empty() && !self.noindex
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_parse_strictly() {
        let settings: PathSettings =
            serde_json::from_value(serde_json::json!({})).expect("defaults");
        assert_eq!(settings, PathSettings::default());
        assert!(serde_json::from_value::<PathSettings>(serde_json::json!({ "x": 1 })).is_err());
        assert!(
            serde_json::from_value::<SubtypePatterns>(serde_json::json!({
                "entity_type": "content", "subtype": "page", "alias": "{nope}"
            }))
            .is_err()
        );
        let robots = PathSettings {
            robots: "a\u{0}".into(),
            ..PathSettings::default()
        };
        assert!(
            !robots
                .checked()
                .expect_err("refused")
                .get("robots")
                .is_empty()
        );
        let meta = ItemMeta {
            title: " A\n title ".into(),
            description: "d".repeat(600),
            noindex: false,
        }
        .cleaned();
        assert_eq!(meta.title, "A title");
        assert_eq!(meta.description.chars().count(), MAX_DESCRIPTION_CHARS);
        assert_eq!(
            pattern_document("content", "page"),
            "paths.pattern.content.page"
        );
    }
}
