//! Mail addresses inside texts, and others in their place.

use corlith_db::transfer::Cell;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Replaces every mail address it finds with one that reaches nobody: the same address with the
/// same one throughout a copy, and with another one in every other copy.
#[derive(Debug)]
pub(crate) struct Addresses {
    secret: [u8; 32],
}

/// Whether `c` may stand in an address before the `@`.
fn is_local(c: char) -> bool {
    c.is_alphanumeric() || ".!#$&'*+/=?^_`{|}~-".contains(c)
}

fn is_domain(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '.'
}

/// The length of the domain `text` begins with: labels with a dot between them.
fn domain(text: &str) -> Option<usize> {
    let end = text.find(|c| !is_domain(c)).unwrap_or(text.len());
    // A dot at the end is that of the sentence.
    let domain = text[..end].trim_end_matches(['.', '-']);
    let labels = domain.split('.');
    (domain.contains('.') && labels.clone().all(|label| !label.is_empty())).then_some(domain.len())
}

impl Addresses {
    pub fn new() -> Self {
        Self {
            secret: rand::random(),
        }
    }

    fn other(&self, address: &str) -> String {
        let digest = Sha256::new()
            .chain_update(self.secret)
            .chain_update(address.to_lowercase())
            .finalize();
        format!("person-{}@example.invalid", hex::encode(&digest[..8]))
    }

    /// `text` with other addresses; `None` when it has none.
    pub fn replaced(&self, text: &str) -> Option<String> {
        let mut out = String::new();
        let mut copied = 0;
        let mut from = 0;
        // In a link the sign may be written as %40.
        while let Some((at, sign)) = ["@", "%40"]
            .iter()
            .filter_map(|sign| Some((from + text[from..].find(sign)?, sign.len())))
            .min()
        {
            from = at + sign;
            let start = text[copied..at]
                .char_indices()
                .rev()
                .take_while(|(_, c)| is_local(*c))
                .last()
                .map_or(at, |(index, _)| copied + index);
            // What an address in a query or a path stands behind is not part of it.
            let start = text[start..at]
                .rfind(['=', '/', '?', '&'])
                .map_or(start, |index| start + index + 1);
            let Some(len) = domain(&text[from..]).filter(|_| start < at) else {
                continue;
            };
            let address = format!("{}@{}", &text[start..at], &text[from..from + len]);
            out.push_str(&text[copied..start]);
            if address.ends_with("@example.invalid") {
                out.push_str(&address);
            } else {
                out.push_str(&self.other(&address));
            }
            from += len;
            copied = from;
        }
        if copied == 0 {
            return None;
        }
        out.push_str(&text[copied..]);
        Some(out)
    }

    fn replace_json(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                if let Some(other) = self.replaced(text) {
                    *text = other;
                }
            }
            Value::Array(values) => values.iter_mut().for_each(|value| self.replace_json(value)),
            Value::Object(members) => {
                if members.keys().any(|name| self.replaced(name).is_some()) {
                    *members = std::mem::take(members)
                        .into_iter()
                        .map(|(name, value)| (self.replaced(&name).unwrap_or(name), value))
                        .collect();
                }
                members
                    .values_mut()
                    .for_each(|value| self.replace_json(value));
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    pub fn replace(&self, cell: &mut Cell) {
        match cell {
            Cell::Text(text) => {
                if let Some(other) = self.replaced(text) {
                    *text = other;
                }
            }
            Cell::Json(value) => self.replace_json(value),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn addresses_are_found_wherever_they_stand() {
        let addresses = Addresses::new();
        for text in [
            "ann@example.org",
            "Write to ann@example.org.",
            "<a href=\"mailto:ann@example.org?subject=x\">Ann</a>",
            "(ann@example.org), bob+list@mail.example.co.uk; jürgen@müller.example",
            "/find?address=ann%40example.org&page=2",
            "https://example.org/people/ann@example.org/",
        ] {
            let other = addresses.replaced(text).expect(text);
            for word in ["ann@", "ann%40", "bob", "jürgen", "müller"] {
                assert!(!other.contains(word), "{other}");
            }
            assert!(other.contains("@example.invalid"), "{other}");
            assert_eq!(addresses.replaced(&other).as_deref(), Some(other.as_str()));
        }
        for text in [
            "",
            "no address",
            "@name",
            "a @ b",
            "a@b",
            "npm i @scope/pack.js",
            "5 %40 x",
        ] {
            assert_eq!(addresses.replaced(text), None, "{text}");
        }
        let one = addresses.replaced("ann@example.org");
        assert_eq!(
            one,
            addresses.replaced("Ann@Example.org"),
            "the same person"
        );
        assert_ne!(one, addresses.replaced("bob@example.org"));
        assert_ne!(one, Addresses::new().replaced("ann@example.org"));
    }

    #[test]
    fn documents_are_searched_to_the_bottom() {
        let mut cell = Cell::Json(json!({"a": [{"ann@example.org": "bob@example.org"}], "n": 1}));
        Addresses::new().replace(&mut cell);
        let Cell::Json(value) = cell else {
            panic!("still JSON")
        };
        let text = value.to_string();
        assert!(!text.contains("example.org"), "{text}");
        assert_eq!(value["n"], 1);
    }
}
