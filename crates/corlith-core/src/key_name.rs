use std::fmt;

use crate::Identifier;

/// How a reference names an item by its stable key: `key:<type>/<key>`.
pub const KEY_PREFIX: &str = "key:";

/// An item named by its content type (a term by its term set) and its stable key, the way
/// configuration names what gets another id on every site. Whether an item has the key now is not
/// known here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyName {
    pub subtype: Identifier,
    pub key: Identifier,
}

impl KeyName {
    pub fn new(subtype: Identifier, key: Identifier) -> Self {
        Self { subtype, key }
    }

    /// `text` read as `key:<type>/<key>`; `None` when it is none.
    pub fn parse(text: &str) -> Option<Self> {
        let (subtype, key) = text.strip_prefix(KEY_PREFIX)?.split_once('/')?;
        Some(Self {
            subtype: Identifier::new(subtype).ok()?,
            key: Identifier::new(key).ok()?,
        })
    }

    /// This name after its type was renamed, if it is of the type `from`.
    pub fn renamed(&self, from: &Identifier, to: &Identifier) -> Option<Self> {
        (self.subtype == *from).then(|| Self::new(to.clone(), self.key.clone()))
    }
}

impl fmt::Display for KeyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{KEY_PREFIX}{}/{}", self.subtype, self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_type_and_a_key_and_nothing_else() {
        let about = KeyName::parse("key:page/about").expect("a name");
        assert_eq!(about.to_string(), "key:page/about");
        for bad in [
            "page/about",
            "key:about",
            "key:page/",
            "key:/about",
            "key:page/a/b",
            "key:Page/about",
            "key:page/../x",
            " key:page/about",
            "",
        ] {
            assert_eq!(KeyName::parse(bad), None, "{bad}");
        }
        let id = |text: &str| Identifier::new(text).expect("an identifier");
        assert_eq!(
            about
                .renamed(&id("page"), &id("sheet"))
                .map(|name| name.to_string()),
            Some("key:sheet/about".to_owned())
        );
        assert_eq!(about.renamed(&id("article"), &id("sheet")), None);
    }
}
