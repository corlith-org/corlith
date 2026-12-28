//! Listings (see `docs/ARCHITECTURE.md`, "Listings").
//!
//! A **listing** is a saved query over the items of one entity type and how its results are
//! shown, defined by site builders as configuration (`listing.<name>`) without code:
//!
//! * **criteria** — conditions on an item's own properties (title, published state, author,
//!   creation and change times, language) and on its fields, combined in groups that must all
//!   or any hold ([`Criteria`], [`Criterion`]); a condition, a sort key, a filter and a column may
//!   be of an item one of its reference fields names (`through`), one step away;
//! * **sort order** — up to [`MAX_SORTS`] keys ([`SortSpec`]);
//! * **page size** and **paging** — bounded ([`MAX_PAGE_SIZE`], [`MAX_PAGES`]);
//! * **visitor filters** and **visitor sorts** — the only things a visitor may change, each
//!   declared in the definition (an allow-list: never an arbitrary field) and read from the
//!   page address's query ([`VisitorFilter`], [`VisitorSort`], [`input`]);
//! * the **address parameter** — one value taken from the page address (`/<path>/<value>`): a
//!   term or an author ([`AddressParameter`]);
//! * how results are **shown** — through a presentation (render trees), or as a table or list
//!   of chosen fields ([`Show`]);
//! * **groups** — instead of the items one by one, how many share a value or a referenced item,
//!   with sums, averages, minima and maxima ([`Groups`]);
//! * its outputs — a public page at a path with an optional feed ([`PageSpec`]), a piece for
//!   zones, and a read endpoint of the web API.
//!
//! Pure: the shapes, their checks, the compilation of criteria and visitor input into
//! `corlith_entity` restrictions and sorts, and the feed documents. The kernel's `listings`
//! module stores the definitions, runs them for a viewer (restricted in the database, then
//! every row through the full view decision) and caches them.

pub mod compile;
pub mod definition;
pub mod feed;
pub mod groups;
pub mod input;

pub use crate::compile::{Context, FieldMap};
pub use crate::definition::{
    AddressParameter, Choice, Criteria, Criterion, Feed, Layout, Listing, Match, On, Op, PageSpec,
    Paging, ReferencedField, Show, ShownField, SortBy, SortSpec, Used, VisitorFilter, VisitorSort,
};
pub use crate::groups::{Figure, GroupLink, Groups, Total};
pub use crate::input::VisitorInput;

/// Configuration documents of listings: `listing.<name>`.
pub const DOCUMENT_PREFIX: &str = "listing.";
/// Most listings a site has.
pub const MAX_LISTINGS: usize = 200;
/// Most subtypes one listing covers.
pub const MAX_SUBTYPES: usize = 10;
/// Most criteria (conditions and groups) of one listing.
pub const MAX_CRITERIA: usize = 30;
/// Deepest nesting of criteria groups.
pub const MAX_DEPTH: usize = 3;
/// Most reference fields a listing looks through ([`Listing::followed`]): while access hooks
/// decide on single items, those each of them may lead to are looked at one by one.
pub const MAX_FOLLOWED: usize = 3;
/// Most conditions and visitor filters on referenced items.
pub const MAX_THROUGH: usize = 10;
/// Most values of one `in` condition.
pub const MAX_IN_VALUES: usize = 50;
/// Longest text value of a condition, in characters.
pub const MAX_TEXT_CHARS: usize = 256;
/// Most sort keys.
pub const MAX_SORTS: usize = 3;
/// Largest page.
pub const MAX_PAGE_SIZE: u32 = 50;
/// Deepest page a visitor may ask for (the offset is at most this many pages).
pub const MAX_PAGES: u64 = 50;
/// Most visitor filters, and most visitor sorts.
pub const MAX_VISITOR_FILTERS: usize = 8;
pub const MAX_VISITOR_SORTS: usize = 6;
/// Most choices of one visitor filter.
pub const MAX_CHOICES: usize = 50;
/// Longest value a visitor may give one filter, in characters.
pub const MAX_VISITOR_VALUE_CHARS: usize = 100;
/// Most values a visitor may give an `in` filter.
pub const MAX_VISITOR_VALUES: usize = 20;
/// Most fields a table or list shows.
pub const MAX_SHOWN_FIELDS: usize = 12;
/// Longest label or title.
pub const MAX_LABEL_CHARS: usize = 128;
/// Longest description or empty text.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// Longest page path.
pub const MAX_PATH_CHARS: usize = 200;
/// Largest `within_days`.
pub const MAX_WITHIN_DAYS: i64 = 3650;
/// Query parameters a listing page or its web API read reads besides its visitor filters
/// (which may not take these names): the page, the sort, the continuation of a page
/// ([`AFTER_KEY`]), and the web API's cursor, address parameter and limit (fifteenth review
/// F24: a filter keyed `cursor` broke the listing's API read), and the web API's `language`.
pub const RESERVED_KEYS: [&str; 7] = [
    "page", "sort", AFTER_KEY, "cursor", "param", "limit", "language",
];
/// The query parameter of a page's continuation (a later page while access hooks decide).
pub const AFTER_KEY: &str = "after";
/// The criteria value that stands for the page's language.
pub const PAGE_LANGUAGE: &str = "page";
/// The author value that stands for the viewer.
pub const VIEWER: &str = "viewer";
