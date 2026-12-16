//! Cache tags: names for the data a cached item was computed from. Invalidating a tag makes
//! every entry carrying it invalid, on every instance (see the crate docs for the bound).

use std::fmt;

use corlith_core::{Error, MachineName, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Longest tag in bytes (the `cache_tags.tag` column holds 255 characters).
pub const MAX_TAG_BYTES: usize = 255;

/// A validated cache tag: 1 to [`MAX_TAG_BYTES`] printable ASCII characters without
/// spaces, so every backend stores and compares it identically.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Tag(String);

impl Tag {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.len() > MAX_TAG_BYTES {
            return Err(Error::invalid(
                "tag",
                format!("a cache tag must be 1 to {MAX_TAG_BYTES} bytes"),
            ));
        }
        if !value.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::invalid(
                "tag",
                "a cache tag may only contain printable ASCII characters without spaces",
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `entity:<type>:<id>`: one entity.
    pub fn entity(entity_type: &MachineName, id: Uuid) -> Self {
        Self::trusted(format!("entity:{entity_type}:{id}"))
    }

    /// `entity_list:<type>`: any listing of entities of a type (any save or delete of
    /// that type invalidates it).
    pub fn entity_list(entity_type: &MachineName) -> Self {
        Self::trusted(format!("entity_list:{entity_type}"))
    }

    /// `entity_list:<type>:<subtype>`: listings restricted to one subtype.
    pub fn subtype_list(entity_type: &MachineName, subtype: &MachineName) -> Self {
        Self::trusted(format!("entity_list:{entity_type}:{subtype}"))
    }

    /// `config:<name>`: one configuration document.
    pub fn config(name: &str) -> Result<Self> {
        Self::new(format!("config:{name}"))
    }

    /// Built only from validated parts (machine names and UUIDs, at most 64 + 64 + 36
    /// characters of `[a-z0-9_-]`), so it is always a valid tag.
    fn trusted(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Tag {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Tag {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        Self::new(value)
    }
}

impl TryFrom<&str> for Tag {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl From<Tag> for String {
    fn from(tag: Tag) -> Self {
        tag.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_validated() {
        for good in [
            "a",
            "entity:content:1",
            "config:site.name",
            &"x".repeat(MAX_TAG_BYTES),
        ] {
            assert!(Tag::new(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "has space",
            "tab\t",
            "ünicode",
            &"x".repeat(MAX_TAG_BYTES + 1),
        ] {
            assert!(Tag::new(bad).is_err(), "{bad}");
        }
        let tag = Tag::try_from("a:b").expect("valid");
        assert_eq!(tag.to_string(), "a:b");
        assert_eq!(tag.as_ref(), "a:b");
        assert_eq!(String::from(tag.clone()), "a:b");
        assert_eq!(Tag::try_from("a:b".to_owned()).ok(), Some(tag.clone()));
        assert_eq!(serde_json::to_string(&tag).expect("json"), "\"a:b\"");
        assert!(serde_json::from_str::<Tag>("\"a b\"").is_err());
    }

    #[test]
    fn conventional_tags() {
        let content = MachineName::new("content").expect("valid");
        let article = MachineName::new("article").expect("valid");
        let id = Uuid::nil();
        assert_eq!(
            Tag::entity(&content, id).as_str(),
            "entity:content:00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(Tag::entity_list(&content).as_str(), "entity_list:content");
        assert_eq!(
            Tag::subtype_list(&content, &article).as_str(),
            "entity_list:content:article"
        );
        assert_eq!(
            Tag::config("subtype.content.article")
                .expect("valid")
                .as_str(),
            "config:subtype.content.article"
        );
        // The longest machine names still make valid tags.
        let long = MachineName::new("a".repeat(MachineName::MAX_LEN)).expect("valid");
        assert!(Tag::new(Tag::subtype_list(&long, &long).as_str()).is_ok());
        assert!(Tag::new(Tag::entity(&long, id).as_str()).is_ok());
    }
}
