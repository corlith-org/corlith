//! What a source yields, whatever the file it reads.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

/// What a foreign id names. Ids are unique within a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Author,
    Term,
    File,
    Entry,
    Menu,
    MenuLink,
    /// An address the old site answered at.
    Address,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Author => "author",
            Self::Term => "term",
            Self::File => "file",
            Self::Entry => "entry",
            Self::Menu => "menu",
            Self::MenuLink => "menu_link",
            Self::Address => "address",
        }
    }
}

/// One thing of the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// The site the file came from: the first item.
    Site(SiteInfo),
    Author(Author),
    Term(Term),
    Menu(Menu),
    File(File),
    /// Boxed: it carries the body.
    Entry(Box<Entry>),
    MenuLink(MenuLink),
    Passed(Passed),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteInfo {
    /// The old site's address without a scheme, lower-case, without a final `/`
    /// (`example.com/blog`): what tells one old site's ids from another's.
    pub address: String,
    pub title: String,
}

impl SiteInfo {
    /// The host of the address, with its port.
    pub fn host(&self) -> &str {
        self.address.split('/').next().unwrap_or_default()
    }
}

/// Someone who wrote entries. The file's e-mail addresses are not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    /// The login name, which entries name.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// The foreign set (`category`).
    pub set: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    /// The slug of its parent in the same set.
    pub parent: Option<String>,
    /// The number menu links name it by.
    pub number: Option<String>,
}

impl Term {
    pub fn id(&self) -> String {
        term_id(&self.set, &self.slug)
    }
}

pub(crate) fn term_id(set: &str, slug: &str) -> String {
    format!("{set}/{slug}")
}

/// A term as an entry names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermRef {
    pub set: String,
    pub slug: String,
    pub name: String,
}

impl TermRef {
    pub fn id(&self) -> String {
        term_id(&self.set, &self.slug)
    }
}

/// A file of the old site's library: only its address is in the export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub id: String,
    pub address: String,
    pub title: String,
    /// The text that stands for an image.
    pub alt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    Published,
    /// Not public there, and not here; the word is the file's own (`draft`, `private`).
    Unpublished(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    /// The foreign type (`post`, `page`).
    pub entry_type: String,
    pub title: String,
    pub state: EntryState,
    pub author: Option<String>,
    pub created: Option<DateTime<Utc>>,
    pub excerpt: String,
    /// The body's markup, as written there.
    pub body: String,
    pub parent: Option<String>,
    pub terms: Vec<TermRef>,
    /// The file shown with the entry.
    pub image: Option<String>,
    /// The path it answered at, when it had one of its own.
    pub path: Option<String>,
    /// It was shown to who knew a password; the password is not read.
    pub password: bool,
    pub comments: u64,
    /// The names of values of its own that have no place in this model, and how many it has.
    pub own_values: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTo {
    Entry(String),
    /// A term, by its set and number.
    Term(String, String),
    Address(String),
    /// Something this model has no word for.
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLink {
    pub id: String,
    pub menu: Option<String>,
    pub title: String,
    pub to: LinkTo,
    /// The link it is below.
    pub parent: Option<String>,
    pub position: i64,
}

/// Something of the file that is not brought, by what it is (`revision`): counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passed {
    pub what: String,
}

/// The longest foreign id kept as it is.
const MAX_KEY_BYTES: usize = 200;

/// `id` as the record of an import keeps it: itself when it is short and plain, else its digest.
pub fn foreign_key(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= MAX_KEY_BYTES
        && !id.starts_with("sha256:")
        && id.bytes().all(|b| b.is_ascii_graphic());
    if plain {
        id.to_owned()
    } else {
        format!("sha256:{}", hex::encode(Sha256::digest(id.as_bytes())))
    }
}

/// Characters that move the cursor, reorder a line or cannot be seen.
pub(crate) fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{AD}' | '\u{61C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
}

/// `text` as one line fit for a title or a message: whitespace made single spaces, characters
/// that cannot be seen or reorder text left out, at most `max` characters.
pub fn plain_line(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = count > 0;
            continue;
        }
        if unseen(c) {
            continue;
        }
        if count + usize::from(space) >= max {
            break;
        }
        if std::mem::take(&mut space) {
            out.push(' ');
            count += 1;
        }
        out.push(c);
        count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_holds_nothing_a_terminal_would_act_on() {
        assert_eq!(
            plain_line(" A\u{1b}[31m red\r\n\u{202e}title\u{7}  end ", 100),
            "A[31m red title end"
        );
        assert_eq!(plain_line("abcdef", 3), "abc");
        assert_eq!(plain_line("ab cd", 3), "ab");
    }

    #[test]
    fn a_long_or_odd_id_is_kept_as_its_digest() {
        assert_eq!(foreign_key("post-12"), "post-12");
        for odd in ["", "a b", "é", &"x".repeat(201), "sha256:x"] {
            let key = foreign_key(odd);
            assert!(key.starts_with("sha256:") && key.len() == 71, "{key}");
        }
        assert_ne!(foreign_key("a b"), foreign_key("a c"));
    }
}
