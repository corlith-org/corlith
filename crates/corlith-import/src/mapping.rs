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
//!   event: skip
//! term_sets: { category: topics, post_tag: tags }
//! menus: { primary: main, social: skip }
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The word that says a type, set or menu is not brought.
const SKIP: &str = "skip";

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
        // An alias could make a small file large; no mapping needs one.
        if text.lines().any(|line| {
            let line = line.split(" #").next().unwrap_or_default();
            line.split([' ', '\t', '[', '{', ','])
                .any(|word| word.len() > 1 && word.starts_with(['&', '*']))
        }) {
            return Err(MappingError::Unread(
                "an anchor or an alias (`&name`, `*name`) is not used in it".to_owned(),
            ));
        }
        let mapping: Self = serde_yaml_ng::from_str(text)
            .map_err(|error| MappingError::Unread(crate::plain_line(&error.to_string(), 300)))?;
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
        Ok(mapping)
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
             term_sets: { category: topics, post_tag: skip }\n",
        )
        .expect("reads");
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
        ] {
            assert!(Mapping::parse(wrong).is_err(), "{wrong}");
        }
        assert!(matches!(
            Mapping::parse(&"#".repeat(MAX_BYTES + 1)),
            Err(MappingError::TooLong)
        ));
    }
}
