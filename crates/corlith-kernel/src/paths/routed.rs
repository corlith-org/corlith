//! **Routed types**: the entity types whose items have public pages, and so aliases,
//! redirects, patterns, sitemap entries and menu links.
//!
//! A module that owns an entity type with public pages declares it
//! ([`crate::Module::routed_types`]): the `system` module declares `content` (pages at
//! `/content/<id>`), the `terms` module `term` (pages at `/term/<id>`). Everything in
//! [`crate::paths`] asks this registry instead of naming a type: which aliases resolve (an alias
//! of a type not routed answers like an unknown path), which internal path an alias re-dispatches
//! to, which items get generated aliases, which types the sitemap lists and which a menu may
//! link to.
//!
//! **One view decision.** Every routed type is shown to a visitor exactly when the entity
//! access `view` operation allows it (`EntityAccess::load`/`allows`), the same decision the
//! type's own page makes: resolution, redirects, the sitemap, menus and the web API all ask it,
//! so they agree with the page.
//!
//! **Closed types are never routed** (`corlith_core::is_closed_entity_type`): building the
//! registry refuses one, as it refuses a type or a prefix declared twice.

use std::sync::Arc;

use corlith_core::{Error, Result};
use corlith_theme::PageKind;
use uuid::Uuid;

use crate::module::Module;

/// One entity type with public pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutedType {
    /// The entity type (`content`, `term`).
    pub entity_type: &'static str,
    /// The first segment of an item's internal page path: `/<prefix>/<id>`.
    pub prefix: &'static str,
    /// What kind of page an item's page is (theme arrangements and piece conditions).
    pub page_kind: PageKind,
}

impl RoutedType {
    /// The internal page path of item `id`: `/<prefix>/<id>`.
    pub fn internal_path(&self, id: Uuid) -> String {
        format!("/{}/{}", self.prefix, id.hyphenated())
    }
}

/// The routed types of a site, in the order their modules declared them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutedTypes {
    types: Vec<RoutedType>,
}

impl RoutedTypes {
    /// `types`, refusing a closed entity type, an empty or malformed name, and a type or
    /// prefix given twice.
    pub fn new(types: impl IntoIterator<Item = RoutedType>) -> Result<Self> {
        let mut checked: Vec<RoutedType> = Vec::new();
        for routed in types {
            if corlith_core::is_closed_entity_type(routed.entity_type) {
                return Err(Error::internal(format!(
                    "the entity type `{}` is closed to every generic path and cannot have public pages",
                    routed.entity_type
                )));
            }
            let named = |text: &str| {
                !text.is_empty()
                    && text
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            };
            if !named(routed.entity_type) || !named(routed.prefix) {
                return Err(Error::internal(format!(
                    "a routed type needs a lower-case name and prefix (`{}`, `{}`)",
                    routed.entity_type, routed.prefix
                )));
            }
            if checked.iter().any(|known| {
                known.entity_type == routed.entity_type || known.prefix == routed.prefix
            }) {
                return Err(Error::internal(format!(
                    "the routed type `{}` (prefix `{}`) is declared twice",
                    routed.entity_type, routed.prefix
                )));
            }
            checked.push(routed);
        }
        Ok(Self { types: checked })
    }

    /// Every type the modules declare ([`Module::routed_types`]).
    pub fn from_modules(modules: &[Arc<dyn Module>]) -> Result<Self> {
        Self::new(modules.iter().flat_map(|module| module.routed_types()))
    }

    /// The routed type `entity_type`, if it is one.
    pub fn get(&self, entity_type: &str) -> Option<&RoutedType> {
        self.types
            .iter()
            .find(|routed| routed.entity_type == entity_type)
    }

    /// Whether `entity_type` has public pages.
    pub fn contains(&self, entity_type: &str) -> bool {
        self.get(entity_type).is_some()
    }

    /// Every routed type, in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = &RoutedType> {
        self.types.iter()
    }

    /// The internal page path of item `id` of `entity_type`, if the type is routed.
    pub fn internal_path(&self, entity_type: &str, id: Uuid) -> Option<String> {
        self.get(entity_type).map(|routed| routed.internal_path(id))
    }
}

/// The `content` type's entry (declared by the `system` module).
pub const CONTENT_ROUTE: RoutedType = RoutedType {
    entity_type: crate::CONTENT,
    prefix: "content",
    page_kind: PageKind::Item,
};

/// The `term` type's entry (declared by the `terms` module).
pub const TERM_ROUTE: RoutedType = RoutedType {
    entity_type: crate::terms::TERM,
    prefix: "term",
    page_kind: PageKind::Term,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_types_are_never_routed() {
        let card = RoutedType {
            entity_type: corlith_core::ACCOUNT_CARD,
            prefix: "cards",
            page_kind: PageKind::Item,
        };
        assert!(RoutedTypes::new([CONTENT_ROUTE, card]).is_err());
        for closed in corlith_core::CLOSED_ENTITY_TYPES {
            let routed = RoutedType {
                entity_type: closed,
                prefix: "x",
                page_kind: PageKind::Item,
            };
            assert!(RoutedTypes::new([routed]).is_err(), "{closed}");
        }
    }

    #[test]
    fn types_and_prefixes_are_declared_once() {
        let routed = RoutedTypes::new([CONTENT_ROUTE, TERM_ROUTE]).expect("valid");
        let id = Uuid::nil();
        assert_eq!(
            routed.internal_path("term", id).as_deref(),
            Some("/term/00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(routed.internal_path("card", id), None);
        assert!(routed.contains("content") && !routed.contains("media"));
        assert!(RoutedTypes::new([CONTENT_ROUTE, CONTENT_ROUTE]).is_err());
        let same_prefix = RoutedType {
            entity_type: "media",
            ..CONTENT_ROUTE
        };
        assert!(RoutedTypes::new([CONTENT_ROUTE, same_prefix]).is_err());
        let bad = RoutedType {
            prefix: "Te/rm",
            ..TERM_ROUTE
        };
        assert!(RoutedTypes::new([bad]).is_err());
    }
}
