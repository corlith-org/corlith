//! The mapping file: where the things of an export go on this site, written by the operator.
//!
//! ```yaml
//! authors:
//!   ann: ann.smith          # a login name of the old site: an account of this one
//! default_author: editor    # whoever has no line above
//! types:
//!   post:
//!     type: article
//!     fields: { body: body, blocks: content, excerpt: summary, image: picture }
//!     terms: { category: topics, post_tag: tags }
//!     custom:                 # values entries have of their own: the field for each, or skip
//!       price: price
//!       colour: { field: colour, values: { R: red, B: blue } }
//!       _internal: skip
//!   event: skip
//! term_sets: { category: topics, post_tag: tags }
//! menus: { primary: main, social: skip }
//! languages: { pt-br: pt, de: skip }
//! addresses:                 # of pages that are no entry
//!   terms: { category: topics, genre: skip }   # the first part of a set's addresses there
//!   authors: /writers        # a listing whose address takes an author, or skip
//!   dates: /archive          # a page for years, months and days
//!   files: skip
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The word that says a type, set or menu is not brought.
pub const SKIP: &str = "skip";

/// The longest mapping file, in bytes.
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum MappingError {
    #[error("the mapping file is longer than {MAX_BYTES} bytes")]
    TooLong,
    #[error("the mapping file does not read: {0}")]
    Unread(String),
}

/// Where things go. Whatever it does not say is decided by the names the site uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Mapping {
    /// Login names of the old site → user names of accounts here.
    pub authors: BTreeMap<String, String>,
    /// The account that owns what no line of `authors` gives an owner.
    pub default_author: Option<String>,
    pub types: BTreeMap<String, TypeLine>,
    /// Sets of terms there → term sets here, or `skip`.
    pub term_sets: BTreeMap<String, String>,
    /// Menus there → menus here, or `skip`.
    pub menus: BTreeMap<String, String>,
    /// Languages there → languages of this site, or `skip`.
    pub languages: BTreeMap<String, String>,
    pub addresses: Addresses,
}

/// Where the addresses of pages lead that are no entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Addresses {
    /// Sets of terms → how the addresses of their terms begin there (`category`), or `skip`.
    pub terms: BTreeMap<String, String>,
    /// The path of a listing here whose address takes an author, or `skip`.
    pub authors: Option<String>,
    /// The path here that addresses of years, months and days lead to.
    pub dates: Option<String>,
    /// `skip`: the addresses of files are not kept.
    pub files: Option<String>,
}

/// A line of `custom`: a field or `skip`, or a field and how its values are read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CustomLine {
    Word(String),
    To(CustomMapping),
}

impl CustomLine {
    /// The field it names and how; `None` when it says `skip`.
    pub fn mapping(&self) -> Option<CustomMapping> {
        match self {
            Self::Word(word) if word == SKIP => None,
            Self::Word(field) => Some(CustomMapping {
                field: field.clone(),
                ..CustomMapping::default()
            }),
            Self::To(to) => Some(to.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomMapping {
    pub field: String,
    /// The text format, of a field with formatted text.
    #[serde(default)]
    pub format: Option<String>,
    /// Values there → values here.
    #[serde(default, deserialize_with = "words")]
    pub values: BTreeMap<String, String>,
}

/// A word, however it is written: `1` and `true` are words of a list like any other.
#[derive(PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(untagged)]
enum Word {
    Text(String),
    Number(i64),
    Yes(bool),
}

fn words<'de, D: serde::Deserializer<'de>>(given: D) -> Result<BTreeMap<String, String>, D::Error> {
    let word = |word| match word {
        Word::Text(text) => text,
        Word::Number(number) => number.to_string(),
        Word::Yes(yes) => yes.to_string(),
    };
    let read = BTreeMap::<Word, Word>::deserialize(given)?;
    Ok(read.into_iter().map(|(k, v)| (word(k), word(v))).collect())
}

/// A line of `types`: `skip`, or where the type goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TypeLine {
    Word(String),
    To(TypeMapping),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TypeMapping {
    /// The content type.
    #[serde(rename = "type")]
    pub content_type: Option<String>,
    /// What it holds (`body`, `blocks`, `excerpt`, `image`, `parent`) → the field for it.
    pub fields: BTreeMap<String, String>,
    /// Sets of terms there → the field that holds the entry's terms.
    pub terms: BTreeMap<String, String>,
    /// The text format of the body.
    pub format: Option<String>,
    /// The names of values entries have of their own → the field for each, or `skip`.
    pub custom: BTreeMap<String, CustomLine>,
}

fn unread(error: &serde_yaml_ng::Error) -> MappingError {
    MappingError::Unread(crate::plain_line(&error.to_string(), 300))
}

/// Refuse a text with an anchor or an alias: an alias could make a small file large, and no
/// mapping needs one. The YAML reader finds them, not a look at the text, so names that hold the
/// signs (`Q &A`, `x *y`) are names. It reads the text once with every `&` made a `*`: the reader
/// takes an anchor's name and an alias's by one rule, and anywhere else the two signs are letters
/// like any other. So the first anchor or alias of the text, if it has one, is then an alias of
/// nothing, at which the reader ends with an error before it follows anything.
fn refuse_aliases(text: &str) -> Result<(), MappingError> {
    let read: Result<serde::de::IgnoredAny, _> = serde_yaml_ng::from_str(&text.replace('&', "*"));
    match read {
        Ok(_) => Ok(()),
        Err(error) if error.to_string().contains("unknown anchor") => Err(MappingError::Unread(
            "an anchor or an alias (`&name`, `*name`) is not used in it; a name that begins with \
             one of these signs stands in quotes"
                .to_owned(),
        )),
        Err(error) => Err(unread(&error)),
    }
}

/// What a type holds that can be given a field.
const PLACES: &[&str] = &["body", "blocks", "excerpt", "image", "parent"];

impl Mapping {
    pub fn parse(text: &str) -> Result<Self, MappingError> {
        if text.len() > MAX_BYTES {
            return Err(MappingError::TooLong);
        }
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        refuse_aliases(text)?;
        let mapping: Self = serde_yaml_ng::from_str(text).map_err(|error| unread(&error))?;
        for (name, line) in &mapping.types {
            match line {
                TypeLine::Word(word) if word != SKIP => {
                    return Err(MappingError::Unread(format!(
                        "types.{}: `skip`, or `type:` and what goes where",
                        crate::plain_line(name, 60)
                    )));
                }
                TypeLine::To(to) => {
                    if let Some(place) = to.fields.keys().find(|f| !PLACES.contains(&f.as_str())) {
                        return Err(MappingError::Unread(format!(
                            "types.{}.fields: `{}` is none of {}",
                            crate::plain_line(name, 60),
                            crate::plain_line(place, 60),
                            PLACES.join(", ")
                        )));
                    }
                }
                TypeLine::Word(_) => {}
            }
        }
        if mapping
            .addresses
            .files
            .as_deref()
            .is_some_and(|word| word != SKIP)
        {
            return Err(MappingError::Unread(
                "addresses.files: `skip`, or no line".to_owned(),
            ));
        }
        Ok(mapping)
    }

    /// The language the file gives for `language`: `Some(None)` when it says `skip`.
    pub fn language(&self, language: &str) -> Option<Option<&str>> {
        said(&self.languages, language)
    }

    /// How the addresses of a set's terms begin by the file: `Some(None)` when it says `skip`.
    pub fn term_addresses(&self, set: &str) -> Option<Option<&str>> {
        said(&self.addresses.terms, set)
    }

    /// Where entries of `entry_type` go by the file: `None` when it says `skip`.
    pub fn entry_type(&self, entry_type: &str) -> Option<TypeMapping> {
        match self.types.get(entry_type) {
            Some(TypeLine::Word(_)) => None,
            Some(TypeLine::To(to)) => Some(to.clone()),
            None => Some(TypeMapping::default()),
        }
    }

    /// The term set the file gives for `set`: `Some(None)` when it says `skip`.
    pub fn term_set(&self, set: &str) -> Option<Option<&str>> {
        said(&self.term_sets, set)
    }

    /// The menu the file gives for `menu`: `Some(None)` when it says `skip`.
    pub fn menu(&self, menu: &str) -> Option<Option<&str>> {
        said(&self.menus, menu)
    }
}

fn said<'a>(lines: &'a BTreeMap<String, String>, name: &str) -> Option<Option<&'a str>> {
    lines
        .get(name)
        .map(|to| (to != SKIP).then_some(to.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mapping_says_where_things_go_and_nothing_it_does_not_know() {
        let mapping = Mapping::parse(
            "authors: { ann: ann.smith }\ndefault_author: editor # everyone else\n\
             types:\n  post:\n    type: article\n    fields: { blocks: content }\n  event: skip\n\
             term_sets: { category: topics, post_tag: skip }\n\
             languages: { de: skip }\naddresses: { terms: { category: topics }, authors: /writers }\n",
        )
        .expect("reads");
        assert_eq!(mapping.language("de"), Some(None));
        assert_eq!(mapping.term_addresses("category"), Some(Some("topics")));
        assert_eq!(mapping.addresses.authors.as_deref(), Some("/writers"));
        assert_eq!(mapping.authors["ann"], "ann.smith");
        assert_eq!(mapping.entry_type("event"), None);
        let post = mapping.entry_type("post").expect("brought");
        assert_eq!(post.content_type.as_deref(), Some("article"));
        assert_eq!(mapping.entry_type("page"), Some(TypeMapping::default()));
        assert_eq!(mapping.term_set("category"), Some(Some("topics")));
        assert_eq!(mapping.term_set("post_tag"), Some(None));
        assert_eq!(mapping.term_set("genre"), None);
        assert_eq!(Mapping::parse("").expect("reads"), Mapping::default());

        for wrong in [
            "author: { a: b }",
            "types: { post: leave }",
            "types: { post: { fields: { colour: x } } }",
            "authors: &a { a: b }\nmenus: *a",
            "- a",
            "addresses: { files: all }",
            "addresses: { years: /x }",
            "types: { post: { custom: { a: { to: b } } } }",
        ] {
            assert!(Mapping::parse(wrong).is_err(), "{wrong}");
        }
        let own = Mapping::parse(
            "types: { post: { custom: { price: cost, _x: skip, colour: { field: shade, values: { R: red, 1: 2 } } } } }",
        )
        .expect("reads")
        .entry_type("post")
        .expect("brought")
        .custom;
        assert_eq!(own["_x"].mapping(), None);
        assert_eq!(own["price"].mapping().expect("a field").field, "cost");
        let values = own["colour"].mapping().expect("a field").values;
        assert_eq!((values["R"].as_str(), values["1"].as_str()), ("red", "2"));
        assert!(matches!(
            Mapping::parse(&"#".repeat(MAX_BYTES + 1)),
            Err(MappingError::TooLong)
        ));
    }

    /// Seventy-sixth review BQ4: a sign in a name is no anchor and no alias.
    #[test]
    fn names_may_hold_the_signs_of_anchors_and_aliases() {
        let mapping = Mapping::parse(
            "# &ann *bob\nauthors:\n  \"R &D\": ann # *all of &them\n  x *y: bob\n  Q &A: eve\n\
             term_sets: { \"&co\": topics, '*': skip, \"a, &b *c\": skip, R&D: skip, R*D: skip }\n\
             menus:\n  \"two & *three\": skip\n",
        )
        .expect("reads");
        assert_eq!(mapping.authors["R &D"], "ann");
        assert_eq!(mapping.authors["x *y"], "bob");
        assert_eq!(mapping.authors["Q &A"], "eve");
        assert_eq!(mapping.term_set("&co"), Some(Some("topics")));
        assert_eq!(mapping.term_set("*"), Some(None));
        assert_eq!(mapping.term_set("a, &b *c"), Some(None));
        assert_eq!(mapping.term_sets.len(), 5);
        assert_eq!(mapping.menu("two & *three"), Some(None));
    }

    /// BQ4: an anchor or an alias is refused wherever the reader would take one, before anything
    /// is made of it; so a small file cannot become a large one.
    #[test]
    fn no_anchor_and_no_alias_is_followed() {
        for text in [
            "authors: &a { a: b }",
            "authors: { a: *a }",
            r#"menus: {"a":&x b,"c":*x}"#,
            r##"menus: { "a #": &x b, "c #": *x }"##,
            r#"menus: {"a":&x,"c":*x,"d":skip}"#,
            "menus:\n  &x a: b\n  c: *x\n",
            "%TAG ! tag:x,\n---\nmenus: {\"a\":&x,\"c\":*x,\"d\":skip}\n",
            "menus: { a: &x !!str b, c: *x }",
        ] {
            let refused = Mapping::parse(text).expect_err(text).to_string();
            assert!(
                refused.contains("an anchor or an alias"),
                "{text}: {refused}"
            );
        }
        // After a tag the reader takes no alias at all: refused too, in its own words.
        Mapping::parse("menus: { a: !!str &x b, c: *x }").expect_err("refused");
        // One long word named fifty thousand times: gigabytes, if it were followed.
        let word = "w".repeat(90_000);
        let many = r#","#.to_owned()
            + &(0..12_000)
                .map(|n| format!("\"{n}\":*x"))
                .collect::<Vec<_>>()
                .join(",");
        let bomb = format!("menus: {{\"a\":&x {word}{many}}}");
        assert!(bomb.len() < MAX_BYTES, "{}", bomb.len());
        let refused = Mapping::parse(&bomb).expect_err("refused").to_string();
        assert!(refused.contains("an anchor or an alias"), "{refused}");
    }
}
