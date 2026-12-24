//! Moving a site here from the file another program exported.
//!
//! * A [`Source`] reads one kind of file and gives a stream of [`Item`]s: who wrote what, terms,
//!   files, entries, menus. Every item has a **foreign id** that is the same each time the file
//!   (or a later export of the same site) is read, and names others by theirs. A source holds
//!   one item at a time and stops at the first [`Limits`] it meets.
//! * A [`Survey`] is what a first pass over the file finds: everything but the bodies.
//! * A [`Mapping`] says where things go here; the operator writes it.
//! * [`Body`] turns an entry's markup into the parts of a composition, or into markup for a
//!   formatted text field, and says what it could not keep.
//!
//! Nothing here writes, asks another server or knows a database: the kernel's `imports` module
//! stores what comes out, through the same functions as every other change, and keeps the record
//! of what each foreign id became.
//!
//! **The file is hostile input.** Whatever is in it is text until it has been checked: a source
//! resolves no entity it was given, reads no other file, and bounds depth, sizes and counts; the
//! markup a [`Body`] writes is still to be sanitised by whoever stores it.

mod body;
mod mapping;
mod model;
mod source;
mod survey;
mod wordpress_export;
mod xml;

pub use body::{Body, BodyError, Converted, FoundFile, ImageRef, Loss, Shape, Site};
pub use mapping::{MAX_BYTES as MAX_MAPPING_BYTES, Mapping, MappingError, TypeMapping};
pub use model::{
    Author, Entry, EntryState, File, Item, Kind, LinkTo, Menu, MenuLink, Passed, SiteInfo, Term,
    TermRef, foreign_key, plain_line,
};
pub use source::{Limits, ReadError, SOURCES, Source, source_named};
pub use survey::{EntryFacts, Survey, read_file};
pub use wordpress_export::WordPressExport;
