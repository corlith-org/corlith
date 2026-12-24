//! What a source yields, whatever the file it reads.

use chrono::{DateTime, NaiveDate, Utc};
use sha2::{Digest, Sha256};

use crate::OwnValue;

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

    /// The path the site was at on its host: empty, or `/blog`.
    pub fn path(&self) -> &str {
        self.address
            .find('/')
            .and_then(|at| self.address.get(at..))
            .unwrap_or_default()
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

/// `set/slug`, which records of earlier imports hold. Where a part has a `/` of its own the two
/// could be cut elsewhere, so the set's length leads (and the id has more than one `/`, as no
/// plain one has).
pub(crate) fn term_id(set: &str, slug: &str) -> String {
    if set.contains('/') || slug.contains('/') {
        format!("{}/{set}/{slug}", set.len())
    } else {
        format!("{set}/{slug}")
    }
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
    /// The path of the page the old site had for it.
    pub path: Option<String>,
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
    /// The day it is listed under there, by the old site's own time.
    pub day: Option<NaiveDate>,
    pub excerpt: String,
    /// The body's markup, as written there.
    pub body: String,
    pub parent: Option<String>,
    pub terms: Vec<TermRef>,
    /// The file shown with the entry.
    pub image: Option<String>,
    /// The path it answered at, when it had one of its own.
    pub path: Option<String>,
    /// The address that names it by a number, when the file gives one (`/blog?p=12`).
    pub by_number: Option<String>,
    /// The language it is written in (`fr`), when the file says so.
    pub language: Option<String>,
    /// What it shares with its translations.
    pub group: Option<String>,
    /// It was shown to who knew a password; the password is not read.
    pub password: bool,
    pub comments: u64,
    /// Values of its own that have no place in this model, in the file's order: one name may come
    /// more than once.
    pub own: Vec<OwnValue>,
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

/// Characters that move the cursor, reorder a line or cannot be seen: controls, line and paragraph
/// separators, interlinear annotation, and what Unicode calls ignorable by default (its property
/// `Default_Ignorable_Code_Point`, the tag characters among it) but for the variation selectors.
pub(crate) fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E00FF}' | '\u{E01F0}'..='\u{E0FFF}')
}

/// Characters that choose how the one before them looks (an emoji in colour, the form of a
/// character in a Japanese name): unseen themselves, kept in texts, left out of a line that is
/// shown to an operator or stands for a name.
fn selects_a_form(c: char) -> bool {
    matches!(c, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// U+200C and U+200D, the joiners: unseen themselves, but Persian and Indic words and joined
/// emoji are spelled with them.
fn joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Whether a text (a body) leaves `c` out: what cannot be seen, but for the joiners.
pub(crate) fn left_out_of_text(c: char) -> bool {
    unseen(c) && !joiner(c)
}

/// `text` as one line fit for a title or a message: whitespace made single spaces, characters
/// that cannot be seen or reorder text left out, at most `max` characters. A joiner is kept
/// only between two characters outside ASCII, where a script may need it: in `ad\u{200D}min`
/// it would only hide a difference.
pub fn plain_line(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    let mut join = None;
    for c in text.chars() {
        if c.is_whitespace() {
            space = count > 0;
            join = None;
            continue;
        }
        if joiner(c) {
            join = out
                .chars()
                .last()
                .filter(|last| !space && !last.is_ascii())
                .and(Some(c));
            continue;
        }
        if unseen(c) || selects_a_form(c) {
            continue;
        }
        let join = join.take().filter(|_| !c.is_ascii());
        if count + usize::from(space) + usize::from(join.is_some()) >= max {
            break;
        }
        if let Some(join) = join {
            out.push(join);
            count += 1;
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
        // Nothing hides in a name (seventy-sixth review BQ9): tag characters, fillers, joiners.
        assert_eq!(
            plain_line(
                "a\u{e0001}\u{e0041}\u{e007f}\u{3164}\u{115f}\u{ffa0}\u{34f}\u{17b4}\u{fe0f}\u{e0100}\u{1d173}b",
                100
            ),
            "ab"
        );
        assert_eq!(plain_line("ab cd", 3), "ab");
    }

    #[test]
    fn a_line_keeps_the_joiners_a_script_is_spelled_with() {
        let persian = "\u{645}\u{6CC}\u{200C}\u{631}\u{648}\u{645}";
        assert_eq!(plain_line(persian, 100), persian);
        let family = "\u{1F468}\u{200D}\u{1F469}";
        assert_eq!(plain_line(family, 100), family);
        // Where no script needs one, it is left out: in a Latin name, at either end.
        assert_eq!(plain_line("ad\u{200D}mi\u{200C}n", 100), "admin");
        assert_eq!(
            plain_line("\u{200D}\u{645}\u{200C} \u{200C}\u{645}\u{200D}", 100),
            "\u{645} \u{645}"
        );
        // A line cut at its length ends on no joiner.
        assert_eq!(plain_line(family, 2), "\u{1F468}");
    }

    #[test]
    fn two_terms_never_share_an_id() {
        assert_eq!(term_id("tags", "news"), "tags/news");
        assert_ne!(term_id("a/b", "c"), term_id("a", "b/c"));
        assert_ne!(term_id("a/b", "c"), term_id("3", "a/b/c"));
        assert_ne!(term_id("1", "a/b"), term_id("1/a", "b"));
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
