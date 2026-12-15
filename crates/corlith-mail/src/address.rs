use std::fmt;
use std::str::FromStr;

use corlith_core::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Longest address (RFC 5321 path limit minus the brackets).
pub const MAX_ADDRESS_LEN: usize = 254;
/// Longest display name, in characters.
pub const MAX_NAME_CHARS: usize = 128;

/// A sender or recipient: an address with an optional display name.
///
/// Parsing is strict. Anything with a control character (CR and LF included) or a Unicode
/// line or paragraph separator is refused before it is parsed, so no input can start a new
/// header line; the address itself must satisfy the SMTP grammar (checked by `lettre`).
/// Deserialization applies the same checks, so a stored payload cannot smuggle in what the
/// constructor refuses.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Mailbox {
    name: Option<String>,
    address: String,
}

/// Characters that may never appear in a header value or address: every control character
/// (CR, LF, NUL, tab, DEL, the C1 range including NEL) and the Unicode line and paragraph
/// separators.
pub(crate) fn is_forbidden(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}'
}

/// Invisible formatting characters that change what a reader sees without being seen
/// themselves: bidirectional embeddings, overrides and isolates (which can reverse
/// `moc.knab` into `bank.com`), zero-width characters and the byte-order mark. Refused in
/// display names and subjects.
pub(crate) fn is_deceptive(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{061c}'
            | '\u{feff}'
    )
}

/// Text that a mail client would decode as an RFC 2047 encoded word (`=?charset?B?...?=`),
/// showing something other than what was validated (an address, a line break). The
/// message builder encodes non-ASCII text itself, so literal encoded words are refused.
pub(crate) fn has_encoded_word(text: &str) -> bool {
    text.find("=?")
        .is_some_and(|start| text[start + 2..].contains("?="))
}

impl Mailbox {
    /// `address`, with an optional display `name`.
    pub fn new(name: Option<&str>, address: &str) -> Result<Self> {
        if let Some(name) = name {
            check_name(name)?;
        }
        let address = check_address(address)?;
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        Ok(Self {
            name: name.map(str::to_owned),
            address,
        })
    }

    /// `user@example.com` or `Display Name <user@example.com>`.
    pub fn parse(text: &str) -> Result<Self> {
        if text.chars().any(is_forbidden) {
            return Err(invalid("contains a control or line-break character"));
        }
        let parsed = lettre::message::Mailbox::from_str(text.trim())
            .map_err(|_| invalid("is not a valid email address"))?;
        Self::new(parsed.name.as_deref(), parsed.email.as_ref())
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The part after the `@`.
    pub fn domain(&self) -> &str {
        self.address
            .rsplit_once('@')
            .map_or("", |(_, domain)| domain)
    }

    /// The address lower-cased.
    pub fn folded(&self) -> String {
        self.address.to_lowercase()
    }

    /// The mailbox this address delivers to, as one key for suppression and rate limits:
    /// lower-cased, without a `+tag` sub-address (RFC 5233), and with the domain in its
    /// ASCII (IDNA) form. So `Victim+promo@Example.com` and `victim@example.com` share one
    /// suppression entry and one rate-limit bucket.
    pub fn canonical(&self) -> String {
        let folded = self.folded();
        let (local, domain) = folded.rsplit_once('@').unwrap_or((folded.as_str(), ""));
        let local = local.split_once('+').map_or(local, |(base, _)| base);
        let domain = idna::domain_to_ascii(domain).unwrap_or_else(|_| domain.to_owned());
        format!("{local}@{domain}")
    }

    pub(crate) fn to_lettre(&self) -> Result<lettre::message::Mailbox> {
        let address = lettre::Address::from_str(&self.address)
            .map_err(|_| invalid("is not a valid email address"))?;
        Ok(lettre::message::Mailbox::new(self.name.clone(), address))
    }
}

fn invalid(why: &str) -> Error {
    Error::invalid("email", format!("the address {why}"))
}

fn check_name(name: &str) -> Result<()> {
    if name.chars().any(is_forbidden) {
        return Err(invalid("name contains a control or line-break character"));
    }
    if name.chars().any(is_deceptive) || has_encoded_word(name) {
        return Err(invalid(
            "name contains an invisible formatting character or an encoded word",
        ));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid("name is too long"));
    }
    Ok(())
}

fn check_address(address: &str) -> Result<String> {
    if address.chars().any(is_forbidden) {
        return Err(invalid("contains a control or line-break character"));
    }
    let address = address.trim();
    if address.is_empty() || address.len() > MAX_ADDRESS_LEN {
        return Err(invalid("is empty or too long"));
    }
    // A display-name form or angle brackets are not an address.
    if address.contains(['<', '>', ',', ';', ' ', '"', '(', ')']) {
        return Err(invalid("is not a valid email address"));
    }
    lettre::Address::from_str(address).map_err(|_| invalid("is not a valid email address"))?;
    Ok(address.to_owned())
}

/// The RFC 5322 form, with the name quoted as needed.
impl fmt::Display for Mailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to_lettre() {
            Ok(mailbox) => write!(f, "{mailbox}"),
            Err(_) => f.write_str(&self.address),
        }
    }
}

impl fmt::Debug for Mailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Mailbox({self})")
    }
}

impl FromStr for Mailbox {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        Self::parse(text)
    }
}

impl Serialize for Mailbox {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Mailbox {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn parses_addresses_and_display_names() {
        let plain = Mailbox::parse("alice@example.com").expect("valid");
        assert_eq!((plain.name(), plain.address()), (None, "alice@example.com"));
        assert_eq!(plain.domain(), "example.com");
        let named = Mailbox::parse("Alice Example <Alice@Example.com>").expect("valid");
        assert_eq!(named.name(), Some("Alice Example"));
        assert_eq!(named.folded(), "alice@example.com");
        assert_eq!(named.to_string(), "Alice Example <Alice@Example.com>");
        let quoted = Mailbox::new(Some("Smith, Jane"), "jane@example.com").expect("valid");
        let round = Mailbox::parse(&quoted.to_string()).expect("round trips");
        assert_eq!(round, quoted);
        assert_eq!(
            format!("{quoted:?}"),
            "Mailbox(\"Smith, Jane\" <jane@example.com>)"
        );
        assert_eq!(
            Mailbox::new(Some("  "), "a@example.com")
                .expect("valid")
                .name(),
            None
        );
        assert!("bob@example.org".parse::<Mailbox>().is_ok());
        let json = serde_json::to_string(&named).expect("serializes");
        assert_eq!(
            serde_json::from_str::<Mailbox>(&json).expect("parses"),
            named
        );
    }

    #[test]
    fn refuses_hostile_and_malformed_input() {
        let hostile = [
            "victim@example.com\r\nBcc: attacker@evil.test",
            "victim@example.com\nBcc: attacker@evil.test",
            "Name\r\nBcc: x@evil.test <victim@example.com>",
            "victim@example.com\0",
            "victim@example.com\u{85}Bcc: x@evil.test",
            "victim@example.com\u{2028}Bcc: x@evil.test",
            "a@b@example.com",
            "no-at-sign",
            "",
            "two@example.com, three@example.com",
        ];
        for text in hostile {
            assert!(Mailbox::parse(text).is_err(), "{text:?}");
        }
        assert!(Mailbox::new(Some("Eve\r\nBcc: x@evil.test"), "eve@example.com").is_err());
        assert!(Mailbox::new(Some(&"n".repeat(129)), "eve@example.com").is_err());
        assert!(Mailbox::new(None, "Eve <eve@example.com>").is_err());
        assert!(Mailbox::new(None, &format!("{}@example.com", "a".repeat(250))).is_err());
        assert!(Mailbox::new(None, "x\n@example.com").is_err());
        assert!(
            serde_json::from_str::<Mailbox>("\"a@example.com\\r\\nBcc: x@evil.test\"").is_err()
        );
    }

    proptest! {
        #[test]
        fn no_mailbox_contains_a_line_break(
            local in "[a-z0-9.]{1,10}",
            prefix in "\\PC{0,8}",
            hostile in prop::sample::select(vec!['\r', '\n', '\0', '\u{85}', '\u{2028}', '\u{2029}', '\u{7f}', '\t']),
            suffix in "\\PC{0,8}",
        ) {
            let text = format!("{prefix}{hostile}{suffix}{local}@example.com");
            prop_assert!(Mailbox::parse(&text).is_err());
            let name = format!("{prefix}{hostile}{suffix}");
            prop_assert!(Mailbox::new(Some(&name), "ok@example.com").is_err());
            if let Ok(mailbox) = Mailbox::parse(&format!("{prefix}{suffix} <{local}@example.com>")) {
                prop_assert!(!mailbox.to_string().chars().any(is_forbidden));
            }
        }
    }
}
