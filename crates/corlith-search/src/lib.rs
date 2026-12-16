//! Site search: words and terms, the index and the ranking of results.
//!
//! * [`text`]: the one way text is cut into folded words, and a query into terms (bounded,
//!   letters and digits only).
//! * [`document`]: what the index holds for one entity row, bounded before any database sees
//!   it.
//! * [`index`]: the [`SearchIndex`] trait, each database's own full-text facility
//!   ([`NativeIndex`]) and a bounded term table of its own ([`TermIndex`]); an index proposes
//!   rows, never decides.
//! * [`rank`]: whether a row holds every term, its score and its snippet — computed from the
//!   text the searcher may see, the same on every database.
//! * [`settings`]: the search settings document (which subtypes, which fields).
//! * [`schema`]: the tables and full-text indexes.
//!
//! The kernel's `search` module wires this to entities: what is indexed when, who sees which
//! result (every result through the item's own view decision), the pages and the web API.

pub mod document;
pub mod index;
pub mod rank;
pub mod schema;
pub mod settings;
pub mod text;

pub use crate::document::Document;
pub use crate::index::{Candidates, NativeIndex, Scope, SearchIndex, TermIndex};
pub use crate::rank::{Reach, Score, Segment};
pub use crate::schema::SCHEMA;
pub use crate::settings::SearchSettings;
pub use crate::text::Terms;
