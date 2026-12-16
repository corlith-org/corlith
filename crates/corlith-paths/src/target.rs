//! Where a redirect or a menu link may point, checked so that none can send a visitor
//! somewhere the site did not mean to (open redirects) or inject a header.
//!
//! [`parse_target`] accepts exactly two shapes:
//!
//! * **an internal path** — starting with one `/` (never `//`, never a `\` anywhere, raw or
//!   percent-encoded, which browsers read as another host), whose path part is a valid
//!   request path ([`crate::canonical::canonicalise`]: no `.`/`..` segments, no encoded `/`,
//!   no control, whitespace or invisible characters), followed by an optional `?query` and
//!   `#fragment` of printable ASCII. It is stored in its canonical spelling;
//! * **an external URL** — `http://` or `https://` only (any case), a host of ASCII labels
//!   (internationalised names in their `xn--` form) or a bracketed IPv6 address, an optional
//!   port, **no user information** (`user@host` is how `https://site@evil` tricks work), and
//!   a rest of printable ASCII. Scheme and host are lower-cased.
//!
//! Anything else — another scheme (`javascript:`, `data:`, `mailto:`), a scheme-relative
//! `//host`, `/\host`, `\\host`, `https:/host`, `https:host`, control characters (CR/LF:
//! header injection), spaces, non-ASCII outside the path — is refused. Menu links also
//! accept `mailto:` and `tel:` ([`parse_link`]).

use std::fmt;

use corlith_core::{Message, msg};

use crate::canonical::{self, is_forbidden};

/// Longest target, in bytes.
pub const MAX_TARGET_BYTES: usize = 2048;

/// A checked target.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Target {
    /// A path on this site (canonical spelling, with its query and fragment).
    Internal(String),
    /// An `http`/`https` URL.
    External(String),
}

impl Target {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Internal(path) | Self::External(path) => path,
        }
    }

    pub fn is_external(&self) -> bool {
        matches!(self, Self::External(_))
    }

    /// The canonical path part of an internal target (without query or fragment).
    pub fn internal_path(&self) -> Option<&str> {
        match self {
            Self::Internal(path) => Some(path.split(['?', '#']).next().unwrap_or(path)),
            Self::External(_) => None,
        }
    }
}

/// Why a target was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetError {
    Empty,
    TooLong,
    /// Control, whitespace, invisible characters or a backslash.
    Characters,
    /// A path that is not a valid request path.
    Path,
    /// A scheme other than http/https (or a scheme-relative `//`).
    Scheme,
    /// A malformed or forbidden host (user information, bad labels, bad port).
    Host,
}

impl TargetError {
    /// What is wrong, as a message (`is too long`).
    pub fn message(&self) -> Message {
        match self {
            Self::Empty => msg!("paths-target-empty"),
            Self::TooLong => msg!("paths-target-too-long"),
            Self::Characters => msg!("paths-target-characters"),
            Self::Path => msg!("paths-target-path"),
            Self::Scheme => msg!("paths-target-scheme"),
            Self::Host => msg!("paths-target-host"),
        }
    }

    /// What is wrong with the path (`url`: URL) of a menu link, as a sentence.
    pub(crate) fn of_link(&self, url: bool) -> Message {
        match (self, url) {
            (Self::Empty, false) => msg!("paths-link-path-empty"),
            (Self::TooLong, false) => msg!("paths-link-path-too-long"),
            (Self::Characters, false) => msg!("paths-link-path-characters"),
            (Self::Path, false) => msg!("paths-link-path-path"),
            (Self::Scheme, false) => msg!("paths-link-path-scheme"),
            (Self::Host, false) => msg!("paths-link-path-host"),
            (Self::Empty, true) => msg!("paths-link-url-empty"),
            (Self::TooLong, true) => msg!("paths-link-url-too-long"),
            (Self::Characters, true) => msg!("paths-link-url-characters"),
            (Self::Path, true) => msg!("paths-link-url-path"),
            (Self::Scheme, true) => msg!("paths-link-url-scheme"),
            (Self::Host, true) => msg!("paths-link-url-host"),
        }
    }
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", corlith_core::Text::from(self.message()))
    }
}

impl std::error::Error for TargetError {}

/// Printable ASCII allowed in a query, fragment or the rest of a URL.
fn url_char(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '\\' | '"' | '<' | '>' | '`' | '{' | '}' | '|' | '^')
}

/// `rest` (what follows a path: `?…`, `#…` or nothing) is printable ASCII.
fn check_rest(rest: &str) -> Result<(), TargetError> {
    if rest.chars().all(url_char) {
        Ok(())
    } else {
        Err(TargetError::Characters)
    }
}

fn internal(input: &str) -> Result<Target, TargetError> {
    if input.starts_with("//") {
        return Err(TargetError::Scheme);
    }
    let split = input.find(['?', '#']).unwrap_or(input.len());
    let (path, rest) = input.split_at(split);
    check_rest(rest)?;
    let canonical = canonical::canonicalise(path).ok_or(TargetError::Path)?;
    // The canonical path, spelled, must itself be a safe same-site path (it always is: no
    // `\`, no leading `//` — checked again as defence in depth).
    let spelled = canonical::encode(&canonical);
    if spelled.starts_with("//") || spelled.contains('\\') {
        return Err(TargetError::Path);
    }
    Ok(Target::Internal(format!("{spelled}{rest}")))
}

/// A host: ASCII labels (letters, digits, `-`; 1–63 each, not starting or ending with `-`;
/// 253 at most), or a bracketed IPv6 address. Lower-cased.
fn host(host: &str) -> Result<String, TargetError> {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        let valid = !inner.is_empty()
            && inner.len() <= 45
            && inner.contains(':')
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
        return if valid {
            Ok(host.to_ascii_lowercase())
        } else {
            Err(TargetError::Host)
        };
    }
    let lower = host.to_ascii_lowercase();
    let lower = lower.strip_suffix('.').unwrap_or(&lower);
    if lower.is_empty() || lower.len() > 253 {
        return Err(TargetError::Host);
    }
    for label in lower.split('.') {
        let valid = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !valid {
            return Err(TargetError::Host);
        }
    }
    Ok(lower.to_owned())
}

fn external(input: &str) -> Result<Target, TargetError> {
    let lower = input.get(..8).unwrap_or(input).to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https", &input[8..])
    } else if lower.starts_with("http://") {
        ("http", &input[7..])
    } else {
        return Err(TargetError::Scheme);
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') || authority.is_empty() {
        return Err(TargetError::Host);
    }
    // A port: digits after the last `:` outside an IPv6 literal.
    let (host_part, port) = match authority.rfind(':') {
        Some(index) if !authority[index..].contains(']') => {
            let port = &authority[index + 1..];
            if port.is_empty()
                || port.len() > 5
                || !port.chars().all(|c| c.is_ascii_digit())
                || !port.parse::<u32>().is_ok_and(|p| (1..=65_535).contains(&p))
            {
                return Err(TargetError::Host);
            }
            (&authority[..index], Some(port))
        }
        _ => (authority, None),
    };
    let host = host(host_part)?;
    check_rest(tail)?;
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    Ok(Target::External(format!("{scheme}://{host}{port}{tail}")))
}

/// Check a redirect target (see the module documentation).
pub fn parse_target(input: &str) -> Result<Target, TargetError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(TargetError::Empty);
    }
    if input.len() > MAX_TARGET_BYTES {
        return Err(TargetError::TooLong);
    }
    if input.chars().any(|c| is_forbidden(c) || c == '\\') {
        return Err(TargetError::Characters);
    }
    if input.starts_with('/') {
        internal(input)
    } else {
        external(input)
    }
}

/// A menu link's URL: a [`parse_target`] target, or a `mailto:` address or `tel:` number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkUrl {
    Target(Target),
    Mail(String),
    Phone(String),
}

impl LinkUrl {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Target(target) => target.as_str(),
            Self::Mail(url) | Self::Phone(url) => url,
        }
    }
}

/// Check a menu link URL (see [`LinkUrl`]).
pub fn parse_link(input: &str) -> Result<LinkUrl, TargetError> {
    let trimmed = input.trim();
    let lower = trimmed.get(..7).unwrap_or(trimmed).to_ascii_lowercase();
    if lower.starts_with("mailto:") {
        let address = &trimmed[7..];
        let valid = address.len() <= 254
            && address.contains('@')
            && !address.starts_with('@')
            && !address.ends_with('@')
            && address.chars().all(url_char);
        return if valid {
            Ok(LinkUrl::Mail(format!("mailto:{address}")))
        } else {
            Err(TargetError::Characters)
        };
    }
    if lower.starts_with("tel:") {
        let number = &trimmed[4..];
        let valid = !number.is_empty()
            && number.len() <= 32
            && number
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | '(' | ')'));
        return if valid {
            Ok(LinkUrl::Phone(format!("tel:{number}")))
        } else {
            Err(TargetError::Characters)
        };
    }
    parse_target(trimmed).map(LinkUrl::Target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_targets() {
        assert_eq!(
            parse_target("/About/Team?x=1#top"),
            Ok(Target::Internal("/about/team?x=1#top".into()))
        );
        assert_eq!(parse_target("/"), Ok(Target::Internal("/".into())));
        assert_eq!(
            parse_target("/caf%C3%A9").map(|t| t.internal_path().map(str::to_owned)),
            Ok(Some("/caf%C3%A9".into()))
        );
    }

    #[test]
    fn external_targets() {
        assert_eq!(
            parse_target("HTTPS://Example.ORG:8443/a?b#c"),
            Ok(Target::External("https://example.org:8443/a?b#c".into()))
        );
        assert_eq!(
            parse_target("http://[::1]/x"),
            Ok(Target::External("http://[::1]/x".into()))
        );
        assert_eq!(
            parse_target("https://xn--bcher-kva.example"),
            Ok(Target::External("https://xn--bcher-kva.example".into()))
        );
    }

    #[test]
    fn open_redirect_shapes_are_refused() {
        for refused in [
            "//evil.example",
            "///evil.example",
            "/\\evil.example",
            "\\\\evil.example",
            "/%5Cevil.example",
            "/%2F%2Fevil.example",
            "/%2fevil.example",
            "/..//evil.example",
            "/a/../../evil",
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " javascript:alert(1)",
            "data:text/html,x",
            "vbscript:x",
            "mailto:a@b.example",
            "https:/evil.example",
            "https:evil.example",
            "https://",
            "https://user@evil.example",
            "https://good.example@evil.example",
            "https://good.example%40evil.example",
            "https://evil.example:0",
            "https://evil.example:99999",
            "https://evil.example:80x",
            "https://-evil.example",
            "https://evil..example",
            "https://bücher.example",
            "https://evil.example/a b",
            "https://evil.example/\u{202e}",
            "/a\r\nSet-Cookie: x=1",
            "https://evil.example/\r\nLocation: x",
            "/a%0d%0aSet-Cookie:x",
            "/a\tb",
            "ftp://evil.example",
            "evil.example",
            "",
            "   ",
        ] {
            assert!(parse_target(refused).is_err(), "{refused:?}");
        }
        assert_eq!(
            parse_target(&format!("/{}", "a".repeat(3000))),
            Err(TargetError::TooLong)
        );
    }

    #[test]
    fn menu_links() {
        assert_eq!(
            parse_link("mailto:hello@example.org"),
            Ok(LinkUrl::Mail("mailto:hello@example.org".into()))
        );
        assert_eq!(
            parse_link("tel:+1 (555)").map(|l| l.as_str().to_owned()),
            Err(TargetError::Characters)
        );
        assert_eq!(
            parse_link("tel:+1-555-0100"),
            Ok(LinkUrl::Phone("tel:+1-555-0100".into()))
        );
        for refused in [
            "javascript:x",
            "mailto:",
            "mailto:a b@c",
            "tel:abc",
            "data:x",
        ] {
            assert!(parse_link(refused).is_err(), "{refused}");
        }
    }
}
