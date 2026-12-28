//! Presentations and entry forms (see `docs/ARCHITECTURE.md`, "Display").
//!
//! * A **presentation** is a named way of showing items of one content type (subtype):
//!   which fields are shown, in what order, through which **presenter** with which
//!   settings, where each label goes, grouped into **sections** ([`Presentation`]).
//!   `full` (an item's own page) and `summary` (listings) always exist.
//! * An **entry form** is a named way of editing them: which fields are offered, in what
//!   order, through which **input** with which settings ([`EntryForm`]). It can only make
//!   validation stricter than the field definition (a required field is never hidden and
//!   never optional); `default` always exists.
//! * [`Registry`] holds the presenters and inputs per field type, each with typed,
//!   validated settings. Settings are data: no presenter takes a template or markup.
//! * [`tree`] is the **render tree** a presentation yields: a fixed set of node kinds the
//!   frontend renders with a fixed set of components. Field values never become markup
//!   here; formatted text is a [`tree::Node::Markup`] reference the server fills from the
//!   text formats' sanitised output.
//! * [`replies`] holds the strict checks of what the `present` and `prepare_form` hooks may
//!   change: reorder, hide and annotate within bounds; never add, reveal or loosen.
//!
//! Pure: no I/O. The kernel's `display` module stores, caches and applies all of it.

pub mod build;
pub mod document;
pub mod registry;
pub mod replies;
pub mod settings;
pub mod text;
pub mod tree;

pub use crate::document::{
    Component, ENTRY_FORM_PREFIX, EntryForm, FormComponent, LabelPlacement, PRESENTATION_PREFIX,
    Presentation, Section,
};
pub use crate::registry::{Input, Presenter, Registry, SettingsContext};

/// Provider name of the built-in presenters and inputs.
pub const PROVIDER: &str = "display";

/// The presentation of an item's own page.
pub const FULL: &str = "full";
/// The presentation of items in listings (front page, term pages).
pub const SUMMARY: &str = "summary";
/// The entry form the content form uses unless another is chosen.
pub const DEFAULT_FORM: &str = "default";
