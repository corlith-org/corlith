//! What reads a file.

use std::io::BufRead;
use std::ops::ControlFlow;

use crate::Item;

/// The most a source reads. Sizes are bytes of text as decoded.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The deepest elements may nest.
    pub depth: usize,
    /// One piece of markup or text between two pieces of markup.
    pub event: usize,
    /// Every text of one item together.
    pub item: usize,
    /// One name, address or title.
    pub short: usize,
    /// Items (entries, files, links and what is passed over).
    pub items: usize,
    /// Terms, authors and menus together.
    pub terms: usize,
    /// Terms of one entry, and values of its own it lists.
    pub per_item: usize,
    /// What a [`Survey`](crate::Survey) holds.
    pub survey: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        depth: 16,
        event: 16 * 1024 * 1024,
        item: 16 * 1024 * 1024,
        short: 8 * 1024,
        items: 500_000,
        terms: 50_000,
        per_item: 1_000,
        survey: 128 * 1024 * 1024,
    };
}

/// Why a file could not be read. What the file says is not repeated.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("the file could not be read: {0}")]
    Io(#[from] std::io::Error),
    #[error("the file is not well-formed at byte {at}: {why}")]
    Malformed { at: u64, why: &'static str },
    #[error("the file goes past a limit at byte {at}: {what}")]
    Limit { at: u64, what: &'static str },
    #[error("this is not the kind of file the importer reads: {0}")]
    Unknown(&'static str),
}

/// Reads one kind of file. It keeps nothing between two reads.
pub trait Source: Send + Sync {
    /// Its name in commands and in the record of an import. It never changes.
    fn name(&self) -> &'static str;

    /// What it reads, in a few words.
    fn describe(&self) -> &'static str;

    /// Read `input` from its start, giving each item to `each` until the file or `each` ends.
    /// The first item is the [`Site`](Item::Site); one item is held at a time.
    fn read(
        &self,
        input: &mut dyn BufRead,
        limits: &Limits,
        each: &mut dyn FnMut(Item) -> ControlFlow<()>,
    ) -> Result<(), ReadError>;
}

/// Every source there is.
pub const SOURCES: &[&dyn Source] = &[&crate::WordPressExport];

/// The source called `name`.
pub fn source_named(name: &str) -> Option<&'static dyn Source> {
    SOURCES.iter().copied().find(|source| source.name() == name)
}
