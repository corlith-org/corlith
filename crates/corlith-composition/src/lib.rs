//! Compositions (see `docs/ARCHITECTURE.md`, "Compositions").
//!
//! A **composition** is the value of a `composition` field: an ordered, bounded tree of
//! **parts** stored as structured data — never markup. Each part has a **part kind** from a
//! fixed registry ([`PartKinds`]): `paragraph`, `heading`, `list`, `quote`, `code`,
//! `separator`, `image`, `file`, `embed` (another item, by reference), `table`, and the
//! containers `columns` and `group`. Inline text is a list of **runs** (text with the marks
//! `strong`, `emphasis`, `code` and an optional checked link: [`corlith_display::tree::Run`]),
//! so a composition holds no markup at all: the frontend renders every part with its own
//! component and every run as escaped text. There is therefore no second sanitising path:
//! formatted text keeps the text formats' sanitiser as its only one, and a composition never
//! reaches it.
//!
//! * [`model`]: the stored shape ([`Composition`], [`Part`]), parsed strictly (unknown kinds
//!   and attributes refused).
//! * [`kinds`]: the part kind registry, with typed, validated settings per kind.
//! * [`settings`]: a composition field's settings (allowed kinds and their settings, the
//!   text format whose marks and links apply, limits).
//! * [`check`]: every limit and rule a value must meet on every save (count, depth, bytes,
//!   lengths, unique part ids, links, marks).
//! * [`field`]: the `composition` field type ([`CompositionField`]): no load handler may
//!   rewrite its values, no save hook may introduce one, and the items and files inside it are
//!   held to the system-wide reference and file rules
//!   ([`corlith_entity::FieldType::embedded`]).
//! * [`present`]: the `composition` presenter (render tree parts) and the `composer` input.
//!
//! A field may allow a **design** (docs/design/page-designer.md, section 3):
//!
//! * [`design`] and [`link`]: the design beside the parts, and typed links.
//! * [`versions`]: reading designs of older and newer versions.
//! * [`check_kinds`] and [`check_design`]: the contents of the kinds designs add, and looks held
//!   to the table of properties.
//! * [`convert`]: designed and ordinary, both ways; [`plain`]: the plain form of every kind.
//! * [`content_only`]: whether a change touches nothing but content.
//!
//! Pure: no I/O. The kernel's `composition` module registers the field type, presenter and
//! input, and checks on save what needs the site: the author's text format, and that every
//! newly embedded item is one the author may view.

pub mod check;
pub mod check_design;
pub mod check_kinds;
pub mod content_only;
pub mod convert;
pub mod design;
pub mod field;
pub mod kinds;
pub mod link;
pub mod model;
pub mod plain;
pub mod present;
pub mod settings;
pub mod versions;

pub use crate::check::{
    DesignedRules, InlineProblem, InlineRules, Limits, check, check_links, inline_problems,
};
pub use crate::design::{Design, OwnDesign, PartConditions, PartDesign};
pub use crate::field::CompositionField;
pub use crate::kinds::{KindOptions, PartKind, PartKinds};
pub use crate::link::{LinkChoice, LinkTarget};
pub use crate::model::{Column, Composition, Mark, Part, Run};
pub use crate::present::{ComposerInput, CompositionPresenter};
pub use crate::settings::CompositionSettings;

/// The field type's identifier.
pub const COMPOSITION: &str = "composition";
/// The presenter's identifier.
pub const PRESENTER: &str = "composition";
/// The input's identifier.
pub const INPUT: &str = "composer";

/// Most parts one composition may hold (all levels counted); a field may set fewer.
pub const MAX_PARTS: u32 = 1000;
/// Deepest nesting of containers (a part directly in the composition is at depth 1).
pub const MAX_DEPTH: u8 = 4;
/// Deepest nesting in a field that allows a design.
pub const MAX_DESIGNED_DEPTH: u8 = 8;
/// Largest stored value, in bytes of JSON; a field may set less.
pub const MAX_BYTES: u32 = 512 * 1024;
/// Largest stored value of a field that allows a design, the design included.
pub const MAX_DESIGNED_BYTES: u32 = 768 * 1024;
/// Deepest JSON nesting a value may have before it is even parsed.
pub const MAX_JSON_DEPTH: usize = 48;
