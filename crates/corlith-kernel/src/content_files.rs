//! **Content files** (ARCHITECTURE "Tools", "Content files"): the form a site's items, terms and
//! menu links take in a directory, for `corlith content export`, `import` and `prune`.
//!
//! This module is the format alone — where each file goes, how it reads and how it is written —
//! with no database and no file system: the command line reads and writes the directory
//! (`corlith_cli::files`), the tools (`crate::tools`) decide what to save. Everything a file says
//! is data: a file is parsed strictly (unknown fields refused), bounded, and named only by what its
//! place in the layout allows.
//!
//! ```text
//! corlith-content.yml          the manifest: the format, and the types and menus the files cover
//! content/<type>/<key>.md      one content item
//! term/<term set>/<key>.md     one term
//! menu/<menu>.yml              one menu's links
//! ```
//!
//! * **Addressed by key, never by id.** An item's file is named by its type and its stable key
//!   (`crate::keys`); an item without a key is not written. A reference to another item is
//!   `key:<type>/<key>`; a menu link names its item the same way. No id, no owner, no account,
//!   no secret is written.
//! * **What an item has besides its values** is written when it has it: its translations, an address
//!   somebody typed, and the review stage of the version written. A file without them reads as one of
//!   before they were written: an import leaves each as it is, and names it.
//! * **Safe names.** A path is exactly one of the four shapes above: every segment an identifier
//!   (lower-case letters, digits, `_`), so no `..`, no separator, no absolute path; a stem a
//!   platform reserves (`con`, `nul`, `com1`, …) is written with a trailing `-`, which no key has.
//! * **Deterministic.** Front matter in a fixed order, values sorted by name (and every object
//!   within them), the body after it: the same item always gives the same bytes.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{FieldDefinition, Subtype};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The manifest's path.
pub const MANIFEST: &str = "corlith-content.yml";
/// The format this version writes and reads.
pub const FORMAT: u32 = 1;
/// Who may write and load content files (declared by the system module; restricted). The file
/// tools are the command line's operator's only besides.
pub const CONTENT_FILES: &str = "content.files";

/// The permission to say when an item an import makes was created.
pub const SET_DATES: &str = "content.set_dates";

/// `text` of a file's `created` read: RFC 3339, not before the year 1000 and not after `now`.
pub(crate) fn created_date(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(text).ok()?.with_timezone(&Utc);
    (at.year() >= 1000 && at <= now).then_some(at)
}
/// The most files a directory may hold.
pub const MAX_FILES: usize = 10_000;
/// The most bytes one file may hold.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most bytes every file together may hold.
pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
/// The layout's directories. A path below any other, or at the top but the manifest, is not a
/// content file: it is passed over, never read as content (a README, a licence, documentation
/// kept beside the content: forty-fifth review AL13); below these, a path not of the layout is
/// refused.
pub const LAYOUT_DIRS: [&str; 3] = ["content", "term", "menu"];
/// The deepest a file may be below the directory (`content/<type>/<key>.md`).
pub const MAX_DEPTH: usize = 3;
/// The longest a path may be, in bytes.
pub const MAX_PATH_BYTES: usize = 200;
/// The deepest a menu file's links may nest.
const MAX_LINK_DEPTH: usize = 16;

/// The field whose value is an item file's text after its front matter, when the type has one of
/// a kind text can hold.
pub const BODY: &str = "body";
/// The field types a file carries: plain values, formatted text, and references (written as
/// `key:<type>/<key>`). A file, an image or a composition names stored things no key names, and
/// is not carried (export reports it; import refuses it).
const CARRIED: [&str; 13] = [
    "text",
    "long_text",
    "integer",
    "decimal",
    "boolean",
    "datetime",
    "email",
    "url",
    "list",
    "json",
    "color",
    corlith_entity::FORMATTED_TEXT,
    REFERENCE,
];
/// The field type of a reference to another item.
const REFERENCE: &str = "entity_reference";

/// The extension of an item's file.
const ITEM_EXTENSION: &str = ".md";
/// The extension of a menu's file.
const MENU_EXTENSION: &str = ".yml";
/// What opens and closes an item's front matter.
const FENCE: &str = "---";

/// Stems a platform reserves for a device: written with a trailing `-` (`com0` and `lpt0` too,
/// which current platform documentation lists: forty-fifth review AL13).
const RESERVED: [&str; 24] = [
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
    "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// The most elements (each value, list and mapping, at any depth) a file's YAML may hold: a bound
/// on what parsing a file may build, whatever it says.
pub const MAX_ELEMENTS: usize = 100_000;
/// The deepest a file's YAML may nest (a menu's links take two levels each).
const MAX_NESTING: usize = 2 * MAX_LINK_DEPTH + 8;

/// Whether a file holds content items or terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Content,
    Term,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Content, Self::Term];

    /// Its directory, and the name the manifest lists its types under.
    pub fn dir(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Term => "term",
        }
    }

    /// The entity type its items are.
    pub fn entity_type(self) -> &'static str {
        match self {
            Self::Content => crate::CONTENT,
            Self::Term => crate::terms::TERM,
        }
    }

    /// The kind of `entity_type`, if files hold it.
    pub fn of(entity_type: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.entity_type() == entity_type)
    }
}

/// Where a path is in the layout.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Manifest,
    Item {
        kind: Kind,
        type_name: Identifier,
        key: Identifier,
    },
    Menu {
        name: Identifier,
    },
}

/// A refusal of `path` with `message` (keyed by the path, so every problem of a directory is
/// reported against its file).
pub fn refused(path: &str, message: impl Into<String>) -> Error {
    Error::invalid(
        format!("files.{path}"),
        corlith_core::Text::plain(message.into()),
    )
}

/// `stem` written as a file's stem: itself, or with a trailing `-` when a platform reserves it.
fn stem_of(name: &str) -> String {
    if RESERVED.contains(&name) {
        format!("{name}-")
    } else {
        name.to_owned()
    }
}

/// The identifier a file's stem names, if it is one written by [`stem_of`].
fn name_of_stem(stem: &str) -> Option<Identifier> {
    let name = match stem.strip_suffix('-') {
        Some(reserved) if RESERVED.contains(&reserved) => reserved,
        Some(_) => return None,
        None if RESERVED.contains(&stem) => return None,
        None => stem,
    };
    Identifier::new(name).ok()
}

impl Place {
    /// The path of this place, relative to the directory, with `/` between segments.
    pub fn path(&self) -> String {
        match self {
            Self::Manifest => MANIFEST.to_owned(),
            Self::Item {
                kind,
                type_name,
                key,
            } => format!(
                "{}/{}/{}{ITEM_EXTENSION}",
                kind.dir(),
                stem_of(type_name.as_str()),
                stem_of(key.as_str())
            ),
            Self::Menu { name } => format!("menu/{}{MENU_EXTENSION}", stem_of(name.as_str())),
        }
    }

    /// Where `path` is: one of the layout's shapes, or refused. Nothing is read from a path but
    /// what this allows — no `..`, no separator but `/`, no absolute path, no reserved stem.
    pub fn of(path: &str) -> Result<Self> {
        let refuse = || {
            refused(
                path,
                format!(
                    "not a content file: a file is `{MANIFEST}`, `content/<type>/<key>.md`, `term/<term set>/<key>.md` or `menu/<menu>.yml`"
                ),
            )
        };
        if path.len() > MAX_PATH_BYTES {
            return Err(refuse());
        }
        if path == MANIFEST {
            return Ok(Self::Manifest);
        }
        let segments: Vec<&str> = path.split('/').collect();
        match segments.as_slice() {
            ["menu", file] => {
                let name = file
                    .strip_suffix(MENU_EXTENSION)
                    .and_then(name_of_stem)
                    .ok_or_else(refuse)?;
                Ok(Self::Menu { name })
            }
            [dir, type_name, file] => {
                let kind = Kind::ALL
                    .into_iter()
                    .find(|kind| kind.dir() == *dir)
                    .ok_or_else(refuse)?;
                let type_name = name_of_stem(type_name).ok_or_else(refuse)?;
                let key = file
                    .strip_suffix(ITEM_EXTENSION)
                    .and_then(name_of_stem)
                    .ok_or_else(refuse)?;
                Ok(Self::Item {
                    kind,
                    type_name,
                    key,
                })
            }
            _ => Err(refuse()),
        }
    }
}

/// What the files cover: the types and menus an export wrote (whether or not any file of them is
/// there). A prune removes only what they cover.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The format of the files ([`FORMAT`]).
    pub format: u32,
    /// The content types.
    #[serde(default)]
    pub content: BTreeSet<String>,
    /// The term sets.
    #[serde(default)]
    pub term: BTreeSet<String>,
    /// The menus.
    #[serde(default)]
    pub menu: BTreeSet<String>,
}

impl Manifest {
    /// A manifest of this version's format, covering nothing yet.
    pub fn new() -> Self {
        Self {
            format: FORMAT,
            ..Self::default()
        }
    }

    /// The types of `kind` it covers, to add to.
    pub fn types_mut(&mut self, kind: Kind) -> &mut BTreeSet<String> {
        match kind {
            Kind::Content => &mut self.content,
            Kind::Term => &mut self.term,
        }
    }

    /// The types of `kind` it covers.
    pub fn types(&self, kind: Kind) -> &BTreeSet<String> {
        match kind {
            Kind::Content => &self.content,
            Kind::Term => &self.term,
        }
    }

    pub fn render(&self) -> Result<String> {
        serde_yaml_ng::to_string(self).map_err(Error::internal)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let manifest: Self = strict(MANIFEST, "not a manifest", &normalised(text))?;
        if manifest.format != FORMAT {
            return Err(refused(
                MANIFEST,
                format!(
                    "format {} is not one this version reads (it reads {FORMAT})",
                    manifest.format
                ),
            ));
        }
        for name in manifest
            .content
            .iter()
            .chain(&manifest.term)
            .chain(&manifest.menu)
        {
            if Identifier::new(name.as_str()).is_err() {
                return Err(refused(MANIFEST, format!("`{name}` is not a type's name")));
            }
        }
        Ok(manifest)
    }
}

/// One item's file: its front matter, and its body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemFile {
    /// Its content type (a term's: its term set).
    #[serde(rename = "type")]
    pub type_name: String,
    /// Its stable key.
    pub key: String,
    pub title: String,
    pub published: bool,
    /// When it was made (RFC 3339). Export writes it; import uses it for an item it creates
    /// (with `content.set_dates`) and never changes the date of one the site has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// The address somebody typed for it (never one made from a pattern). Import gives it with the
    /// right to administer addresses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The review stage of the version written, for a type with stages. Import reaches it by the
    /// moves the importer may make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The text format of the body, when the body field holds formatted text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_format: Option<String>,
    /// The values of its other fields, by name (a reference: `key:<type>/<key>`; an explicit
    /// empty value — `null`, `""` or `[]` — empties the field, the body field included).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// The fields this file does not carry: a value export cannot write (a reference to an item
    /// without a key, a file, an image, a composition). Import leaves each as it is; a field
    /// neither here nor in `values` is left as it is too.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub kept: BTreeSet<String>,
    /// Its translations, by language.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, TranslationFile>,
    /// The body field's value: the text after the front matter (`None`: the file gives none, and
    /// import leaves the body as it is).
    #[serde(skip)]
    pub body: Option<String>,
}

/// One translation in its item's file: what [`ItemFile`] says of the item, for the fields each
/// language has its own value of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationFile {
    pub title: String,
    pub published: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_format: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub kept: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

impl TranslationFile {
    /// The translation as a file of its own would say it, of the item `item` writes: read and
    /// decided by what reads and decides an item's.
    pub fn as_item(&self, item: &ItemFile) -> ItemFile {
        ItemFile {
            type_name: item.type_name.clone(),
            key: item.key.clone(),
            title: self.title.clone(),
            published: self.published,
            created: None,
            address: self.address.clone(),
            stage: self.stage.clone(),
            body_format: self.body_format.clone(),
            values: self.values.clone(),
            kept: self.kept.clone(),
            translations: BTreeMap::new(),
            body: self.body.as_deref().map(normalised),
        }
    }
}

impl From<ItemFile> for TranslationFile {
    fn from(file: ItemFile) -> Self {
        Self {
            title: file.title,
            published: file.published,
            address: file.address,
            stage: file.stage,
            body_format: file.body_format,
            values: sorted_values(file.values),
            kept: file.kept,
            body: file.body,
        }
    }
}

/// `values` with each value [`sorted`].
fn sorted_values(values: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    values
        .into_iter()
        .map(|(name, value)| (name, sorted(value)))
        .collect()
}

/// Why export refuses a file an import would read as something else.
const NOT_READ_BACK: &str = "it would not read back as it is written: a value holds something a content file cannot carry; change it, or remove the item's key to leave it out";

/// Refuse `text`, the file for `path`, when it is larger than an import reads.
fn within_a_file(path: &str, text: &str) -> Result<()> {
    if text.len() <= MAX_FILE_BYTES {
        return Ok(());
    }
    Err(refused(
        path,
        format!(
            "{} bytes as a content file, more than the {MAX_FILE_BYTES} an import reads: shorten it, or remove its key to leave it out",
            text.len()
        ),
    ))
}

/// `text` with every `\r\n` as `\n` (a file checked out with Windows line ends reads the same).
fn normalised(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `value` with every object's members in name order, at any depth.
pub fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> =
                map.into_iter().map(|(k, v)| (k, sorted(v))).collect();
            Value::Object(ordered.into_iter().collect())
        }
        Value::Array(values) => Value::Array(values.into_iter().map(sorted).collect()),
        other => other,
    }
}

impl ItemFile {
    /// The file's text: `---`, the front matter as YAML, `---`, then the body and a line end.
    pub fn render(&self) -> Result<String> {
        let mut front = self.clone();
        front.values = sorted_values(std::mem::take(&mut front.values));
        let yaml = serde_yaml_ng::to_string(&front).map_err(Error::internal)?;
        let mut text = format!("{FENCE}\n{yaml}{FENCE}\n");
        if let Some(body) = self.body.as_deref().filter(|body| !body.is_empty()) {
            text.push_str(body);
            text.push('\n');
        }
        Ok(text)
    }

    /// The file's text for `path`, refused unless an import reads it back as this very file: too
    /// large, past a bound of the reading, or a value YAML does not carry as it is (forty-fifth
    /// review AL13: nothing is exported that cannot come back).
    pub fn written(&self, path: &str) -> Result<String> {
        let text = self.render()?;
        within_a_file(path, &text)?;
        let mut same = self.clone();
        same.body = same.body.filter(|body| !body.is_empty());
        if Self::parse(path, &text)? != same {
            return Err(refused(path, NOT_READ_BACK));
        }
        Ok(text)
    }

    /// The file at `path` read from `text`: front matter between two `---` lines (unknown fields
    /// refused), then the body — everything after the closing line, less the one line end
    /// [`render`](Self::render) adds.
    pub fn parse(path: &str, text: &str) -> Result<Self> {
        let text = normalised(text);
        let rest = text
            .strip_prefix(&format!("{FENCE}\n"))
            .ok_or_else(|| refused(path, "a content file starts with a `---` line"))?;
        let (front, body) = if let Some(body) = rest.strip_prefix(&format!("{FENCE}\n")) {
            ("", body)
        } else {
            let close = format!("\n{FENCE}\n");
            match rest.find(&close) {
                Some(at) => (&rest[..=at], &rest[at + close.len()..]),
                None => match rest.strip_suffix(&format!("\n{FENCE}")) {
                    Some(front) => (front, ""),
                    None => {
                        return Err(refused(path, "its front matter does not end with `---`"));
                    }
                },
            }
        };
        let mut file: Self = strict(path, "its front matter", front)?;
        file.body = match body {
            "" => None,
            body => Some(body.strip_suffix('\n').unwrap_or(body).to_owned()),
        };
        Ok(file)
    }
}

/// One menu's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuFile {
    pub menu: String,
    #[serde(default)]
    pub links: Vec<LinkFile>,
}

/// One menu link in a file: its key, its text, where it points (exactly one of `item`, `term`,
/// `path`, `url`) and the links below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkFile {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// A content item: `<type>/<key>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// A term: `<term set>/<key>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub position: i32,
    #[serde(default = "shown", skip_serializing_if = "is_shown")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<LinkFile>,
}

fn shown() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference
fn is_shown(enabled: &bool) -> bool {
    *enabled
}

fn depth(links: &[LinkFile]) -> usize {
    links
        .iter()
        .map(|link| 1 + depth(&link.children))
        .max()
        .unwrap_or(0)
}

impl MenuFile {
    pub fn render(&self) -> Result<String> {
        serde_yaml_ng::to_string(self).map_err(Error::internal)
    }

    /// The file's text for `path`, refused unless an import reads it back as this very file.
    pub fn written(&self, path: &str) -> Result<String> {
        let text = self.render()?;
        within_a_file(path, &text)?;
        if Self::parse(path, &text)? != *self {
            return Err(refused(path, NOT_READ_BACK));
        }
        Ok(text)
    }

    pub fn parse(path: &str, text: &str) -> Result<Self> {
        let file: Self = strict(path, "not a menu file", &normalised(text))?;
        if depth(&file.links) > MAX_LINK_DEPTH {
            return Err(refused(path, "its links nest too deep"));
        }
        Ok(file)
    }
}

// ---------------------------------------------------------------------------------------
// What "parsed strictly" means (forty-fifth review AL7)
// ---------------------------------------------------------------------------------------

/// The YAML of the file at `path` read as a `T`: the one way a content file's YAML is read. Within
/// [`MAX_ELEMENTS`], [`MAX_NESTING`] and the text its own bytes could hold, every mapping's names
/// given once, every number finite, no anchor and no alias. `what` begins the refusal of YAML
/// that does not read.
fn strict<T: serde::de::DeserializeOwned>(path: &str, what: &str, yaml: &str) -> Result<T> {
    let not_read = |error| refused(path, format!("{what}: {error}"));
    let value = bounded(yaml).map_err(not_read)?;
    if names_an_anchor(yaml, value) {
        return Err(refused(
            path,
            "an anchor or alias (`&name`, `*name`): content files use neither (quote a value that starts with `&` or `*`)",
        ));
    }
    // What the document builds is known to be within the bounds now.
    serde_yaml_ng::from_str(yaml).map_err(not_read)
}

/// `yaml` read within the bounds of [`strict`]. An alias is counted for all it repeats, so what is
/// built stays in proportion to the file whatever its aliases expand to.
fn bounded(yaml: &str) -> std::result::Result<Value, serde_yaml_ng::Error> {
    let elements = Cell::new(MAX_ELEMENTS);
    // An escape writes at most three bytes with two (`\P`), so twice the text always suffices.
    let bytes = Cell::new(yaml.len().saturating_mul(2));
    serde::de::DeserializeSeed::deserialize(
        Bounded {
            elements: &elements,
            bytes: &bytes,
            depth: 0,
        },
        serde_yaml_ng::Deserializer::from_str(yaml),
    )
}

/// Whether `yaml`, which reads as `value`, uses an anchor or an alias. The YAML library does not
/// report them, and a scan of the text for them would be a second parser that can disagree with
/// it; so the library is asked twice. With every `&` and `*` written as an ordinary character
/// the text does not use, a document in which neither had a meaning reads as the same value, that
/// character for the other; one with an anchor or alias does not (`&a 1` becomes a text, `*a`
/// too).
fn names_an_anchor(yaml: &str, value: Value) -> bool {
    if !yaml.contains(['&', '*']) {
        return false;
    }
    let mut unused = ('\u{e000}'..='\u{f8ff}').filter(|c| !yaml.contains(*c));
    let (Some(and), Some(star)) = (unused.next(), unused.next()) else {
        return true;
    };
    let plain = |text: &str| {
        text.chars()
            .map(|c| match c {
                '&' => and,
                '*' => star,
                other => other,
            })
            .collect::<String>()
    };
    match bounded(&plain(yaml)) {
        // An escape in a quoted text may still have written either character: both sides are
        // compared with them replaced.
        Ok(read) => with_texts(read, &plain) != with_texts(value, &plain),
        Err(_) => true,
    }
}

/// `value` with every text and every name in it, at any depth, as `change` makes it.
fn with_texts(value: Value, change: &impl Fn(&str) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(change(&text)),
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(|value| with_texts(value, change))
                .collect(),
        ),
        Value::Object(members) => Value::Object(
            members
                .into_iter()
                .map(|(name, value)| (change(&name), with_texts(value, change)))
                .collect(),
        ),
        other => other,
    }
}

/// One value read against shared budgets.
#[derive(Clone, Copy)]
struct Bounded<'a> {
    /// How many more elements may be read.
    elements: &'a Cell<usize>,
    /// How many more bytes of text may be read.
    bytes: &'a Cell<usize>,
    depth: usize,
}

impl Bounded<'_> {
    /// One more element, refused past the budget or the depth.
    fn take<E: serde::de::Error>(self) -> std::result::Result<Self, E> {
        let Some(left) = self.elements.get().checked_sub(1) else {
            return Err(E::custom(format!(
                "more than {MAX_ELEMENTS} values in a content file"
            )));
        };
        if self.depth >= MAX_NESTING {
            return Err(E::custom("values nest too deep"));
        }
        self.elements.set(left);
        Ok(Self {
            depth: self.depth + 1,
            ..self
        })
    }

    /// `text` read, refused past what the file's own text could hold.
    fn text<E: serde::de::Error>(self, text: &str) -> std::result::Result<(), E> {
        let left = self
            .bytes
            .get()
            .checked_sub(text.len())
            .ok_or_else(|| E::custom("its values hold more text than the file does"))?;
        self.bytes.set(left);
        Ok(())
    }
}

impl<'de> serde::de::DeserializeSeed<'de> for Bounded<'_> {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for Bounded<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a plain value, list or mapping")
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        Ok(Value::from(v))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        Ok(Value::from(v))
    }

    fn visit_f64<E: serde::de::Error>(self, v: f64) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        serde_json::Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("a number that is not finite (`.inf`, `.nan`)"))
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        self.text::<E>(v)?;
        Ok(Value::String(v.to_owned()))
    }

    fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Value, E> {
        self.take::<E>()?;
        Ok(Value::Null)
    }

    fn visit_none<E: serde::de::Error>(self) -> std::result::Result<Value, E> {
        self.visit_unit()
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<Value, D::Error> {
        serde::de::DeserializeSeed::deserialize(self, deserializer)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<Value, A::Error> {
        let inner = self.take::<A::Error>()?;
        let mut out = Vec::new();
        while let Some(value) = seq.next_element_seed(inner)? {
            out.push(value);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Value, A::Error> {
        let inner = self.take::<A::Error>()?;
        let mut out = serde_json::Map::new();
        while let Some(name) = map.next_key::<String>()? {
            self.text::<A::Error>(&name)?;
            let value = map.next_value_seed(inner)?;
            if out.insert(name.clone(), value).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "`{name}` is named twice in one mapping"
                )));
            }
        }
        Ok(Value::Object(out))
    }
}

/// A type and a key named as `<type>/<key>` (a reference's or a menu link's target).
pub fn split_named(text: &str) -> Option<(Identifier, Identifier)> {
    let (type_name, key) = text.trim().split_once('/')?;
    Some((Identifier::new(type_name).ok()?, Identifier::new(key).ok()?))
}

/// Whether content files carry the values of `field`.
pub fn carried(field: &FieldDefinition) -> bool {
    CARRIED.contains(&field.field_type.as_str())
}

/// The entity type `field` refers to, when it is a reference.
pub fn reference_target(field: &FieldDefinition) -> Option<String> {
    (field.field_type.as_str() == REFERENCE)
        .then(|| field.settings["target_type"].as_str().map(str::to_owned))
        .flatten()
}

/// The types a reference field takes (`target_subtypes`; empty: any of its entity type).
pub fn reference_subtypes(field: &FieldDefinition) -> Vec<String> {
    field.settings["target_subtypes"]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `subtype` has a body a file's text can hold, and whether it is formatted text.
pub fn body_field(subtype: &Subtype) -> Option<bool> {
    let field = subtype.field(BODY)?;
    match field.field_type.as_str() {
        "text" | "long_text" => Some(false),
        corlith_entity::FORMATTED_TEXT => Some(true),
        _ => None,
    }
}

/// Whether `value` holds nothing (no value, an empty text or list): what a file does not write.
pub fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(values) => values.is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(text: &str) -> Identifier {
        Identifier::new(text).expect("an identifier")
    }

    /// Every place reads back from its path, and a reserved stem is written so no platform
    /// takes it for a device.
    #[test]
    fn a_place_reads_back_from_its_path() {
        for place in [
            Place::Manifest,
            Place::Item {
                kind: Kind::Content,
                type_name: id("article"),
                key: id("about"),
            },
            Place::Item {
                kind: Kind::Term,
                type_name: id("tags"),
                key: id("con"),
            },
            Place::Item {
                kind: Kind::Content,
                type_name: id("nul"),
                key: id("lpt9"),
            },
            Place::Item {
                kind: Kind::Content,
                type_name: id("com0"),
                key: id("lpt0"),
            },
            Place::Menu { name: id("main") },
            Place::Menu { name: id("aux") },
        ] {
            let path = place.path();
            assert_eq!(Place::of(&path).expect(&path), place, "{path}");
            for segment in path.split('/') {
                let stem = segment.split('.').next().expect("a stem");
                assert!(!RESERVED.contains(&stem), "{path}");
            }
        }
        assert_eq!(
            Place::Item {
                kind: Kind::Term,
                type_name: id("tags"),
                key: id("con"),
            }
            .path(),
            "term/tags/con-.md"
        );
    }

    /// Exploit: a path that would leave the directory, name a device, or is not of the layout is
    /// refused, whatever it holds.
    #[test]
    fn a_path_outside_the_layout_is_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../content/article/x.md",
            "content/../../x.md",
            "content/article/../x.md",
            "content/article/x/y.md",
            "content\\article\\x.md",
            "C:/content/article/x.md",
            "content/article/X.md",
            "content/article/x.txt",
            "content/article/.md",
            "content/article/con.md",
            "content/article/x-.md",
            "content/article/x .md",
            "content//x.md",
            "files/article/x.md",
            "menu/main.md",
            "menu/../main.yml",
            "menu/main.yml/x",
            "corlith-content.yml/x",
            "./corlith-content.yml",
            &format!("content/article/{}.md", "a".repeat(300)),
        ] {
            let error = Place::of(bad).expect_err(bad);
            assert!(matches!(error, Error::Validation(_)), "{bad}: {error}");
        }
    }

    /// An item's file reads back exactly — awkward text included — and renders the same bytes
    /// every time, members sorted.
    #[test]
    fn an_item_file_reads_back_exactly() {
        for body in [
            None,
            Some("Words."),
            Some("Two\nlines\n"),
            Some("---\nnot front matter\n---"),
            Some("  leading spaces and a tab\t, trailing  "),
            Some("\n\nstarts with blank lines"),
            Some("Ünïcödé — \u{202e} bidi and \u{7} a bell"),
        ] {
            let file = ItemFile {
                type_name: "article".to_owned(),
                key: "about".to_owned(),
                title: "true".to_owned(),
                published: true,
                created: None,
                address: None,
                stage: None,
                body_format: Some("markdown".to_owned()),
                values: BTreeMap::from([
                    ("count".to_owned(), json!(3)),
                    ("ratio".to_owned(), json!(0.1)),
                    ("note".to_owned(), json!("---\nyes\n: no #")),
                    (
                        "data".to_owned(),
                        json!({ "z": 1, "a": [2, { "y": null, "b": "1" }] }),
                    ),
                    ("tags".to_owned(), json!(["key:tags/news", "key:tags/con"])),
                ]),
                translations: BTreeMap::new(),
                kept: BTreeSet::new(),
                body: body.map(str::to_owned),
            };
            let text = file.render().expect("rendered");
            assert_eq!(text, file.render().expect("again"), "deterministic");
            let read = ItemFile::parse("content/article/about.md", &text).expect("parsed");
            assert_eq!(read, file, "{text}");
            let crlf = text.replace('\n', "\r\n");
            let read = ItemFile::parse("content/article/about.md", &crlf).expect("parsed");
            assert_eq!(read.values, file.values);
        }
        let file = ItemFile {
            type_name: "article".to_owned(),
            key: "about".to_owned(),
            title: "About".to_owned(),
            published: false,
            created: None,
            address: None,
            stage: None,
            body_format: None,
            values: BTreeMap::from([("data".to_owned(), json!({ "b": 1, "a": 2 }))]),
            translations: BTreeMap::new(),
            kept: BTreeSet::new(),
            body: Some("Hello".to_owned()),
        };
        assert_eq!(
            file.render().expect("rendered"),
            "---\ntype: article\nkey: about\ntitle: About\npublished: false\nvalues:\n  data:\n    a: 2\n    b: 1\n---\nHello\n"
        );
    }

    /// Exploit: a file is data. Unknown fields, a missing fence and front matter that is not a
    /// mapping are refused (and named by their file), never acted on.
    #[test]
    fn a_malformed_item_file_is_refused() {
        for bad in [
            "",
            "no front matter",
            "---\ntype: article\n",
            "---\ntype: article\nkey: a\ntitle: t\npublished: true\nowner: root\n---\n",
            "---\ntype: article\nkey: a\ntitle: t\npublished: true\nid: 0190\n---\n",
            "---\n- a list\n---\n",
            "---\ntype: article\nkey: a\ntitle: t\npublished: maybe\n---\n",
            "---\n!!binary aGVsbG8=\n---\n",
        ] {
            let error = ItemFile::parse("content/article/a.md", bad).expect_err(bad);
            let Error::Validation(errors) = error else {
                panic!("{bad}: {error}");
            };
            assert!(
                errors
                    .iter()
                    .all(|(field, _)| field == "files.content/article/a.md"),
                "{bad}"
            );
        }
    }

    /// Forty-fifth review AL7 (exploit): anchors and aliases are refused wherever an element can
    /// start — in the front matter, a menu file and the manifest — and a value that merely holds
    /// `&` or `*` (quoted, in a block scalar, inside a plain text, in a comment) is not.
    #[test]
    fn anchors_and_aliases_are_refused_and_only_they() {
        let front = |values: &str| {
            format!(
                "---\ntype: article\nkey: a\ntitle: t\npublished: false\nvalues:\n{values}---\n"
            )
        };
        for bad in [
            "  a: &x [1, 2]\n  b: *x\n",
            "  a: [&x 1, *x]\n",
            "  a:\n  - &x 1\n  - *x\n",
            "  a: {b: &x 1, c: *x}\n",
            "  a: !!str &x one\n",
            "  a: |\n    text\n  b: *x\n",
            "  a: \"quoted\"\n  b: *x\n",
            "  ? *x\n  : 1\n",
            "  a: [1,\n    *x]\n",
            // What a scan of the text would miss: a value right after a quoted name, a quote
            // inside a plain value continued on the next line, an anchor on the document.
            "  &x a: 1\n",
            "  a: &x\n",
            "  a: &x \"\\uE000x\"\n  b: *x\n",
            "  a: &x 1\n  b: {\"c\":*x}\n",
            "  a: {\"b\":&x 1}\n",
            "  a: text\n    \"still plain\n  b: &x 1\n  c: *x\n",
        ] {
            let error = ItemFile::parse("content/article/a.md", &front(bad)).expect_err(bad);
            assert!(
                error.to_string().contains("anchor") || format!("{error:?}").contains("anchor"),
                "{bad}: {error:?}"
            );
        }
        assert!(MenuFile::parse("menu/main.yml", "menu: main\nlinks: &l []\n").is_err());
        assert!(MenuFile::parse("menu/main.yml", "--- &d\nmenu: main\n").is_err());
        assert!(Manifest::parse("format: 1\ncontent: &c [page]\nterm: *c\n").is_err());
        for good in [
            "  a: Rust *is* great & fast\n",
            "  a: '*not an alias'\n",
            "  a: \"&not an anchor\"\n",
            "  a: |\n    *bold* line\n    &amp;\n",
            "  a: >\n    *folded*\n",
            "  a: [\"*x\", '&y']\n",
            "  a: 1 # *a comment\n",
            "  # *a comment line\n  b: 2\n",
            "  a: \"two\n    *lines\"\n",
            "  a: two\n    *lines\n",
            "  a: \"\\x2a\\x26 *\"\n",
        ] {
            ItemFile::parse("content/article/a.md", &front(good)).expect(good);
        }
        // Whatever export writes reads back: values holding the characters, rendered by the
        // YAML library itself.
        let file = ItemFile {
            type_name: "article".to_owned(),
            key: "a".to_owned(),
            title: "*Starred* & co".to_owned(),
            published: false,
            created: None,
            address: None,
            stage: None,
            body_format: None,
            values: BTreeMap::from([
                ("a".to_owned(), json!("*x")),
                ("b".to_owned(), json!("&y")),
                ("c".to_owned(), json!(["*", "&", "a\n*b"])),
                ("d".to_owned(), json!({ "*k": "&v" })),
            ]),
            translations: BTreeMap::new(),
            kept: BTreeSet::from(["image".to_owned()]),
            body: Some("*body*".to_owned()),
        };
        let text = file.render().expect("rendered");
        assert_eq!(
            ItemFile::parse("content/article/a.md", &text).expect(&text),
            file
        );
    }

    /// Forty-fifth review AL7 (exploit): a name twice in any mapping of `values`, at any depth,
    /// and a number that is not finite are refused (they were taken as the last one, and as
    /// `null`); past the budgets a file is refused before it is built, whatever its aliases
    /// expand to.
    #[test]
    fn values_are_read_strictly_and_within_a_budget() {
        let front = |values: &str| {
            format!(
                "---\ntype: article\nkey: a\ntitle: t\npublished: false\nvalues:\n{values}---\n"
            )
        };
        for bad in [
            "  a: 1\n  a: 2\n",
            "  a:\n    b: 1\n    b: 2\n",
            "  a: [{b: 1, b: 2}]\n",
            "  a: .inf\n",
            "  a: [-.inf]\n",
            "  a: .nan\n",
        ] {
            assert!(
                ItemFile::parse("content/article/a.md", &front(bad)).is_err(),
                "{bad}"
            );
        }
        assert!(MenuFile::parse("menu/main.yml", "menu: main\nlinks: [{id: a, id: b}]\n").is_err());
        // An expansion of many elements, and one of few elements but a long text (some 200 MB were
        // the bound missing: enough to see, not to harm the machine): each is held to
        // its budget by the reading itself, whether or not anchors are refused after it.
        let mut many = String::from("l0: &l0 [");
        many.push_str(&vec!["1"; 100].join(", "));
        many.push_str("]\n");
        for level in 1..6 {
            let below = vec![format!("*l{}", level - 1); 100].join(", ");
            many.push_str(&format!("l{level}: &l{level} [{below}]\n"));
        }
        let long = format!(
            "a: &x \"{}\"\nb: [{}]\n",
            "x".repeat(100_000),
            vec!["*x"; 2_000].join(", ")
        );
        for (yaml, why) in [
            (many, "values in a content file"),
            (long, "more text than the file"),
        ] {
            let started = std::time::Instant::now();
            let error = bounded(&yaml).expect_err("past the budget");
            assert!(error.to_string().contains(why), "{error}");
            assert!(started.elapsed() < std::time::Duration::from_secs(5));
        }
        let mut deep = String::from("  a: ");
        deep.push_str(&"[".repeat(MAX_NESTING + 1));
        deep.push_str(&"]".repeat(MAX_NESTING + 1));
        deep.push('\n');
        assert!(ItemFile::parse("content/article/a.md", &front(&deep)).is_err());
    }

    /// Forty-fifth review AL13: what export writes, an import reads back as the same file; a file
    /// too large, or of more elements than an import reads, is refused at export.
    #[test]
    fn export_writes_only_what_an_import_reads_back() {
        let file = |values: BTreeMap<String, Value>, body: &str| ItemFile {
            type_name: "article".to_owned(),
            key: "a".to_owned(),
            title: "t".to_owned(),
            published: false,
            created: None,
            address: None,
            stage: None,
            body_format: None,
            values,
            translations: BTreeMap::new(),
            kept: BTreeSet::new(),
            body: Some(body.to_owned()),
        };
        let path = "content/article/a.md";
        let odd = json!({ "b": [1.5, -3, null, "", "2026", "a\r\nb", "*x", "\u{85}"], "a": {} });
        for body in ["", "text", "---\ntext\n---\n", "\n\n"] {
            file(BTreeMap::from([("data".to_owned(), odd.clone())]), body)
                .written(path)
                .expect("reads back");
        }
        assert!(
            file(BTreeMap::new(), &"x".repeat(MAX_FILE_BYTES))
                .written(path)
                .is_err()
        );
        let many = BTreeMap::from([("data".to_owned(), json!(vec![1; MAX_ELEMENTS + 1]))]);
        assert!(file(many, "").written(path).is_err());
    }

    /// A manifest and a menu file read back; a format this version does not know, and links
    /// nested past the bound, are refused.
    #[test]
    fn a_manifest_and_a_menu_file_read_back() {
        let manifest = Manifest {
            format: FORMAT,
            content: BTreeSet::from(["article".to_owned(), "page".to_owned()]),
            term: BTreeSet::from(["tags".to_owned()]),
            menu: BTreeSet::from(["main".to_owned()]),
        };
        assert_eq!(
            Manifest::parse(&manifest.render().expect("rendered")).expect("parsed"),
            manifest
        );
        assert!(Manifest::parse("format: 2\n").is_err());
        assert!(Manifest::parse("format: 1\ncontent: ['../x']\n").is_err());
        assert!(Manifest::parse("format: 1\nsecret: x\n").is_err());
        let menu = MenuFile {
            menu: "main".to_owned(),
            links: vec![LinkFile {
                id: "about".to_owned(),
                title: "About".to_owned(),
                item: Some("page/about".to_owned()),
                term: None,
                path: None,
                url: None,
                position: 2,
                enabled: false,
                children: vec![LinkFile {
                    id: "home".to_owned(),
                    title: String::new(),
                    item: None,
                    term: None,
                    path: Some("/".to_owned()),
                    url: None,
                    position: 0,
                    enabled: true,
                    children: Vec::new(),
                }],
            }],
        };
        let text = menu.render().expect("rendered");
        assert_eq!(
            MenuFile::parse("menu/main.yml", &text).expect("parsed"),
            menu
        );
        let mut deep = String::from("menu: main\nlinks:\n");
        for level in 0..=MAX_LINK_DEPTH {
            let pad = "  ".repeat(level * 2);
            deep.push_str(&format!("{pad}- id: l{level}\n{pad}  children:\n"));
        }
        deep.push_str(&format!("{}  []\n", "  ".repeat((MAX_LINK_DEPTH + 1) * 2)));
        assert!(MenuFile::parse("menu/main.yml", &deep).is_err());
        assert_eq!(split_named("page/about"), Some((id("page"), id("about"))));
        assert_eq!(split_named("page/../x"), None);
        assert_eq!(split_named("about"), None);
    }
}
