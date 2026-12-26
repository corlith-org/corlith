//! Framework primitives shared by every other crate.
//!
//! This crate has no knowledge of HTTP, SQL or WebAssembly. It defines the vocabulary the
//! rest of the system speaks: [`Error`], [`Settings`], [`Identifier`], the [`HookBus`]
//! extension mechanism, the [`PermissionRegistry`] and [`ValidationErrors`].

pub mod boxed;
pub mod brand;
pub mod deadline;
mod error;
pub mod hooks;
mod identifier;
mod key_name;
mod mailbox;
pub mod official;
mod opaque;
pub mod permission;
pub mod settings;
mod validation;

pub use error::{Error, Result};
pub use hooks::{HookBus, HookHandler, handler_fn};
pub use identifier::Identifier;
pub use key_name::{KEY_PREFIX, KeyName};
pub use mailbox::mailbox_key;
pub use opaque::{Opaque, WeakOpaque};
pub use permission::{Permission, PermissionRegistry};
pub use settings::{Environment, Settings};
pub use validation::ValidationErrors;

/// User-facing text: messages of the interface catalogue and plain text (see `corlith-i18n`).
pub use corlith_i18n::{Arg, Message, Text, msg};

/// The entity type of account cards (the kernel's `cards` module).
pub const ACCOUNT_CARD: &str = "card";

/// **Entity types closed to every generic path**: only the module that owns one reads and
/// writes it, by its own rules. No grant reaches one (the administrator flag included), no
/// plugin capability names one, no typed plugin hook fires for one, no plugin host call
/// touches one and no reference field targets one. The generic entity service refuses to
/// create, change or delete one unless it is the owning module's (`corlith_entity`'s
/// `EntityService::owning_closed_types`), so a generic write path that forgets to ask fails
/// closed. Entity access, the plugin host and capabilities, typed hooks, reference fields
/// and values, listings, the search interface and rendered references ask
/// [`is_closed_entity_type`]; the paths that serve only named types of their own (path
/// aliases, stages and menus: content only) never reach one.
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
