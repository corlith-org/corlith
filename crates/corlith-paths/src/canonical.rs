//! The canonical form of a request path, and its one percent-encoded spelling.
//!
//! Every lookup (aliases, redirects) is keyed by the canonical form only, so no spelling of a
//! path — case, percent-encoding, a trailing slash — can make a cache entry of its own or
//! reach a different answer. [`canonicalise`]:
//!
//! * decodes percent-escapes **once** (a `%25` becomes a literal `%`, never decoded again),
//!   and refuses an escape that is not two hex digits, an encoded `/` or `\` (they would
//!   change the segments), a raw `\`, and bytes that are not UTF-8;
//! * refuses control characters, whitespace and invisible formatting characters
//!   (bidirectional overrides, zero-width characters), anywhere;
//! * refuses `.` and `..` segments and empty segments (`//`), except one trailing slash,
//!   which is dropped;
//! * applies Unicode normalisation form C and lower-cases;
//! * refuses anything longer than [`MAX_CANONICAL_CHARS`] (nothing longer can match).
//!
//! [`encode`] spells a canonical path for a `Location` header or a link: unreserved ASCII,
//! sub-delimiters, `:`, `@` and `/` as they are, everything else percent-encoded with upper
//! case hex. `canonicalise(&encode(p)) == Some(p)` for every canonical `p` (property test).

use unicode_normalization::UnicodeNormalization;

/// Longest canonical path that can match anything (aliases and redirect sources are at most
/// this long).
pub const MAX_CANONICAL_CHARS: usize = 255;
/// Longest raw path looked at; anything longer is refused before decoding.
pub const MAX_RAW_BYTES: usize = 4096;

/// Whether `c` is an invisible formatting character (bidirectional controls, zero-width
/// characters, the byte order mark, interlinear annotation, tags).
pub fn is_invisible(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x061C
            | 0x115F..=0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFFB
            | 0xE0000..=0xE0FFF
    )
}

/// Whether `c` may never appear in a path or link text this crate accepts.
pub fn is_forbidden(c: char) -> bool {
    c.is_control() || c.is_whitespace() || is_invisible(c)
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Decode percent-escapes once. `None` for a malformed escape, an encoded `/` or `\`, or
/// bytes that are not UTF-8.
pub fn decode_once(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            let high = hex(*bytes.get(index + 1)?)?;
            let low = hex(*bytes.get(index + 2)?)?;
            let decoded = high * 16 + low;
            if decoded == b'/' || decoded == b'\\' {
                return None;
            }
            out.push(decoded);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The canonical form of the request path `raw` (no query), or `None` when it is refused
/// (see the module documentation). `/` is its own canonical form.
pub fn canonicalise(raw: &str) -> Option<String> {
    if raw.len() > MAX_RAW_BYTES || !raw.starts_with('/') || raw.contains('\\') {
        return None;
    }
    let decoded = decode_once(raw)?;
    if decoded.chars().any(|c| is_forbidden(c) || c == '\\') {
        return None;
    }
    // Composed, lower-cased, and composed again: lower-casing can leave marks out of order.
    let normal: String = decoded
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect();
    if normal == "/" {
        return Some(normal);
    }
    let body = normal.strip_prefix('/')?;
    let body = body.strip_suffix('/').unwrap_or(body);
    let mut segments = Vec::new();
    for segment in body.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        segments.push(segment);
    }
    let path = format!("/{}", segments.join("/"));
    // Lower-casing or composing can produce a character refused above (rare): check again.
    if path.chars().any(|c| is_forbidden(c) || c == '\\')
        || path.chars().count() > MAX_CANONICAL_CHARS
    {
        return None;
    }
    Some(path)
}

/// Whether `byte` is written as it is in an encoded path.
fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'.'
                | b'_'
                | b'~'
                | b'!'
                | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
                | b'/'
        )
}

/// The one encoded spelling of a path (see the module documentation).
pub fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if plain(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[usize::from(byte >> 4)]));
            out.push(char::from(b"0123456789ABCDEF"[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// The number of an entry of another site in `query`: that of its one `p` or `page_id`, digits
/// alone. Anything else in the query is not looked at.
pub fn number_in(query: &str) -> Option<&str> {
    let mut numbers = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(name, _)| matches!(*name, "p" | "page_id"))
        .map(|(_, number)| number);
    let number = numbers.next()?;
    let digits = (1..=20).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    (digits && numbers.next().is_none()).then_some(number)
}

/// The source of the redirect for entry `number` of another site at the canonical path `path`.
pub fn numbered(path: &str, number: &str) -> String {
    format!("{path}?p={number}")
}

/// The lookup key of a request path and whether the request spelled it that way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The canonical form.
    pub canonical: String,
    /// The request's spelling was not [`encode`]`(canonical)` (another case, encoding or a
    /// trailing slash): the answer is a redirect to the canonical spelling.
    pub variant: bool,
    /// The request's letters differ in case from the canonical form (whatever else differs):
    /// the site's case policy decides whether that redirects or is not found.
    pub case_differs: bool,
}

/// [`canonicalise`] `raw`, saying how the request's spelling differs from the canonical one.
pub fn resolve(raw: &str) -> Option<Resolved> {
    let canonical = canonicalise(raw)?;
    if encode(&canonical) == raw {
        return Some(Resolved {
            canonical,
            variant: false,
            case_differs: false,
        });
    }
    // The decoded request, normalised but not lower-cased and without its trailing slash.
    let case_differs = decode_once(raw)
        .map(|decoded| decoded.nfc().collect::<String>())
        .is_some_and(|decoded| {
            let decoded = match decoded.strip_suffix('/') {
                Some(stripped) if !stripped.is_empty() => stripped.to_owned(),
                _ => decoded,
            };
            decoded != canonical
        });
    Some(Resolved {
        canonical,
        variant: true,
        case_differs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lower-casing can leave marks out of canonical order (`İ` becomes `i` and a mark of
    /// class 230, ahead of a virama's class 9): the form is composed again afterwards, so it
    /// is its own canonical form and one path has one spelling.
    #[test]
    fn lower_casing_leaves_a_stable_canonical_form() {
        let canonical = canonicalise("/İ\u{94d}").expect("canonical");
        assert_eq!(canonicalise(&encode(&canonical)), Some(canonical.clone()));
        assert_eq!(canonical, "/i\u{94d}\u{307}");
    }

    #[test]
    fn canonical_forms() {
        assert_eq!(canonicalise("/").as_deref(), Some("/"));
        assert_eq!(canonicalise("/About/Team/").as_deref(), Some("/about/team"));
        assert_eq!(canonicalise("/caf%C3%A9").as_deref(), Some("/café"));
        assert_eq!(canonicalise("/cafe%CC%81").as_deref(), Some("/café"));
        assert_eq!(canonicalise("/a%2520b").as_deref(), Some("/a%20b"));
        for refused in [
            "",
            "about",
            "//evil.example",
            "/\\evil.example",
            "/%5Cevil.example",
            "/%2F%2Fevil.example",
            "/a/../admin",
            "/a/%2e%2e/admin",
            "/./a",
            "/a//b",
            "/a%0d%0aSet-Cookie:x",
            "/a%00",
            "/a%20b",
            "/a\u{202e}b",
            "/a%E2%80%AEb",
            "/%ff",
            "/%",
            "/%4",
            "/%zz",
        ] {
            assert_eq!(canonicalise(refused), None, "{refused:?}");
        }
        assert_eq!(canonicalise(&format!("/{}", "a".repeat(300))), None);
    }

    #[test]
    fn encoding_round_trips() {
        for path in ["/", "/about/team", "/café/ページ", "/a%b", "/a?b#c"] {
            assert_eq!(canonicalise(&encode(path)).as_deref(), Some(path), "{path}");
        }
        assert_eq!(encode("/café"), "/caf%C3%A9");
        assert_eq!(encode("/a?b#c"), "/a%3Fb%23c");
    }

    #[test]
    fn variants_are_reported() {
        let plain = resolve("/about").expect("canonical");
        assert!(!plain.variant);
        let case = resolve("/About").expect("canonical");
        assert!(case.variant && case.case_differs);
        let both = resolve("/About/").expect("canonical");
        assert!(both.variant && both.case_differs);
        let slash = resolve("/about/").expect("canonical");
        assert!(slash.variant && !slash.case_differs);
        let encoded = resolve("/%61bout").expect("canonical");
        assert!(encoded.variant && !encoded.case_differs);
        assert_eq!(encoded.canonical, "/about");
        let unicode = resolve("/caf%c3%a9").expect("canonical");
        assert!(unicode.variant && !unicode.case_differs);
    }
}
