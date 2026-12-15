use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Error;

/// A validated identifier: lowercase ASCII letter first, then letters, digits or `_`,
/// at most 64 characters.
///
/// Used for everything that ends up in a URL, a config key, a SQL JSON path or a plugin
/// namespace — entity types, bundles, field names, plugin ids. Validating once at the
/// boundary means downstream code can interpolate these safely.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MachineName(String);

impl MachineName {
    pub const MAX_LEN: usize = 64;

    pub fn new(value: impl Into<String>) -> Result<Self, Error> {
        let value = value.into();
        let mut chars = value.chars();
        let starts_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if starts_ok && rest_ok && value.len() <= Self::MAX_LEN {
            Ok(Self(value))
        } else {
            Err(Error::invalid(
                "machine_name",
                format!(
                    "`{value}` is not a valid machine name (lowercase letter first, then \
                     lowercase letters, digits or underscores; at most {} characters)",
                    Self::MAX_LEN
                ),
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MachineName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for MachineName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for MachineName {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl TryFrom<String> for MachineName {
    type Error = Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<MachineName> for String {
    fn from(name: MachineName) -> Self {
        name.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_names() {
        for name in ["a", "article", "field_body_2", &"a".repeat(64)] {
            assert_eq!(MachineName::new(name).expect("valid").as_str(), name);
        }
    }

    #[test]
    fn rejects_invalid_names() {
        let too_long = "a".repeat(65);
        for name in [
            "", "1abc", "_abc", "Abc", "a-b", "a b", "a.b", "a'; drop", "é", &too_long,
        ] {
            assert!(
                MachineName::new(name).is_err(),
                "{name:?} should be rejected"
            );
        }
    }

    #[test]
    fn round_trips_through_serde_and_validates_on_input() {
        let name: MachineName = serde_json::from_str("\"article\"").expect("valid");
        assert_eq!(name.to_string(), "article");
        assert_eq!(
            serde_json::to_string(&name).expect("serializes"),
            "\"article\""
        );
        assert!(serde_json::from_str::<MachineName>("\"Bad Name\"").is_err());
        assert_eq!(
            "page".parse::<MachineName>().expect("valid").as_ref(),
            "page"
        );
        assert_eq!(String::from(name), "article");
    }
}
