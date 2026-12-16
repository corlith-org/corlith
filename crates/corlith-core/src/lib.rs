//! Framework primitives shared by every other crate.
//!
//! This crate has no knowledge of HTTP, SQL or WebAssembly. It defines the vocabulary the
//! rest of the system speaks: [`Error`], [`Settings`], [`MachineName`], the [`HookBus`]
//! extension mechanism, the [`PermissionRegistry`] and [`ValidationErrors`].

pub mod brand;
mod error;
pub mod hooks;
mod machine_name;
pub mod permission;
pub mod settings;
mod validation;

pub use error::{Error, Result};
pub use hooks::{HookBus, HookHandler, handler_fn};
pub use machine_name::MachineName;
pub use permission::{Permission, PermissionRegistry};
pub use settings::{Environment, Settings};
pub use validation::ValidationErrors;

/// User-facing text: messages of the interface catalogue and plain text (see `corlith-i18n`).
pub use corlith_i18n::{Arg, Message, Text, msg};

/// The entity type of account cards (the kernel's `cards` module).
pub const ACCOUNT_CARD: &str = "card";

/// **Entity types closed to every generic path**: only the module that owns one reads and
/// writes it, by its own rules. No grant reaches one (the administrator flag included), no
/// plugin capability names one, no typed plugin hook fires for one and no plugin host call
/// touches one. Every generic path asks [`is_closed_entity_type`]; nothing else decides it.
pub const CLOSED_ENTITY_TYPES: &[&str] = &[ACCOUNT_CARD];

/// Whether `entity_type` is closed to every generic path ([`CLOSED_ENTITY_TYPES`]).
pub fn is_closed_entity_type(entity_type: &str) -> bool {
    CLOSED_ENTITY_TYPES.contains(&entity_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_cards_are_closed_and_nothing_else_is() {
        assert!(is_closed_entity_type(ACCOUNT_CARD));
        for open in ["content", "term", "media", "cards", "Card", ""] {
            assert!(!is_closed_entity_type(open), "{open}");
        }
    }
}
