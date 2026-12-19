//! What a stored value names: the one reading of "which files does this value use", applied
//! to entity values, revisions, configuration documents, key/value entries, working copies
//! and redirects alike.
//!
//! **The invariant** (thirty-second review Y5): for keeping a file, over-matching is safe and
//! under-matching loses data. So a value names every file whose id appears **anywhere** in any
//! string inside it, in any spelling a request can reach the file by: hyphenated or as 32 hex
//! digits, in any case, inside braces or a `urn:uuid:`, after percent-decoding, and with tabs
//! and line breaks removed (a browser drops them from a URL). That covers absolute and relative
//! addresses, a site served under a base path, any host name, `srcset` candidates, CSS `url()`,
//! Markdown reference links and anything else that carries the id — whatever the URL around it
//! looks like. Markup is also read by the caller's [`Markup`] reader (the text pipeline's
//! parser), so an address spelled with character references (`&#48;`) is found as the browser
//! would decode it, in formatted text as its format renders it too.
//!
//! What is named is a candidate only: recording keeps only ids of files that exist.

use std::collections::BTreeSet;

use serde_json::Value;
use uuid::Uuid;

/// Markup inside a value, for the caller's reader to list the URLs of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Markup<'a> {
    /// Formatted text: `value` in format `format`.
    Formatted { value: &'a str, format: &'a str },
    /// A string that may hold markup.
    Raw(&'a str),
}

/// Lists the URLs markup loads or links to.
pub type MarkupUrls<'a> = &'a dyn Fn(Markup<'_>) -> Vec<String>;

/// The file `url` addresses under `files_path` (`/files`): `<files_path>/<id>` or
/// `<files_path>/renditions/<rendition>/<id>`, relative or absolute (any scheme and host),
/// with any query or fragment. For telling which file an address shows; what a value keeps is
/// read more widely ([`named_files`]).
pub fn file_in_url(url: &str, files_path: &str) -> Option<Uuid> {
    let url = url.trim();
    let path = match url.find("://") {
        Some(at)
            if url[..at]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) =>
        {
            let rest = &url[at + 3..];
            &rest[rest.find('/')?..]
        }
        _ if url.starts_with("//") => {
            let rest = &url[2..];
            &rest[rest.find('/')?..]
        }
        _ => url,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let rest = path
        .strip_prefix(files_path.trim_end_matches('/'))?
        .strip_prefix('/')?;
    let segments: Vec<&str> = rest.split('/').collect();
    let id = match segments.as_slice() {
        [id] => *id,
        ["renditions", _, id] => *id,
        _ => return None,
    };
    Uuid::parse_str(id).ok()
}

/// Every UUID `text` holds in any spelling (see the module documentation), added to `found`.
pub fn ids_in(text: &str, found: &mut BTreeSet<Uuid>) {
    let decoded = percent_decoded(text);
    for spelling in [text, decoded.as_str()] {
        let cleaned: String = spelling
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        scan(cleaned.as_bytes(), found);
    }
}

/// `text` with every `%XX` escape decoded (invalid UTF-8 replaced; a malformed escape kept).
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escape = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The UUIDs in `bytes`: every hyphenated one (`8-4-4-4-12` hex digits, anywhere), and every
/// run of exactly 32 hex digits (a longer run is no id a request can reach).
fn scan(bytes: &[u8], found: &mut BTreeSet<Uuid>) {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    for start in 0..bytes.len().saturating_sub(35) {
        let window = &bytes[start..start + 36];
        let mut at = 0;
        let hyphenated = GROUPS.iter().enumerate().all(|(index, length)| {
            let group = &window[at..at + length];
            at += length;
            let separated = index == GROUPS.len() - 1 || window[at] == b'-';
            at += 1;
            separated && group.iter().all(u8::is_ascii_hexdigit)
        });
        if hyphenated
            && let Some(id) = std::str::from_utf8(window)
                .ok()
                .and_then(|text| Uuid::try_parse(text).ok())
        {
            found.insert(id);
        }
    }
    for run in bytes.split(|byte| !byte.is_ascii_hexdigit()) {
        if run.len() == 32
            && let Some(id) = std::str::from_utf8(run)
                .ok()
                .and_then(|text| Uuid::try_parse(text).ok())
        {
            found.insert(id);
        }
    }
}

/// Every file `value` names (see the module documentation), as candidates.
pub fn named_files(value: &Value, markup: MarkupUrls<'_>) -> BTreeSet<Uuid> {
    let mut found = BTreeSet::new();
    let mut stack = vec![value];
    let note = |found: &mut BTreeSet<Uuid>, urls: Vec<String>| {
        for url in urls {
            ids_in(&url, found);
        }
    };
    while let Some(value) = stack.pop() {
        match value {
            Value::String(text) => {
                ids_in(text, &mut found);
                if text.contains('<') {
                    note(&mut found, markup(Markup::Raw(text)));
                }
            }
            Value::Array(items) => stack.extend(items),
            Value::Object(members) => {
                if let (Some(Value::String(text)), Some(Value::String(format))) =
                    (members.get("value"), members.get("format"))
                {
                    note(
                        &mut found,
                        markup(Markup::Formatted {
                            value: text,
                            format,
                        }),
                    );
                }
                stack.extend(members.values());
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "0190f1c2-7e1a-7b5e-9c3d-1a2b3c4d5e6f";

    fn id() -> Uuid {
        Uuid::parse_str(ID).expect("uuid")
    }

    #[test]
    fn urls_addressing_a_file_name_it() {
        for url in [
            format!("/files/{ID}"),
            format!("/files/{ID}?download=1"),
            format!("/files/{ID}#x"),
            format!("/files/renditions/thumb/{ID}?exp=1&sig=a"),
            format!("https://example.org/files/{ID}"),
            format!("//example.org/files/{ID}"),
            format!(" /files/{ID} "),
        ] {
            assert_eq!(file_in_url(&url, "/files"), Some(id()), "{url}");
        }
        for url in [
            format!("/file/{ID}"),
            format!("/files/x/{ID}"),
            format!("/files{ID}"),
            format!("/files/renditions/{ID}"),
            "/files/not-an-id".to_owned(),
            format!("/other/files/{ID}"),
            String::new(),
        ] {
            assert_eq!(file_in_url(&url, "/files"), None, "{url}");
        }
    }

    #[test]
    fn ids_urls_markup_and_formatted_text_are_read_everywhere_in_a_value() {
        let other = Uuid::now_v7();
        let third = Uuid::now_v7();
        let value = json!({
            "logo": ID,
            "menu": [{"link": format!("/files/{other}")}],
            "body": {"value": "![x](y)", "format": "markdown"},
            "html": "<p>see</p>",
            "n": 3, "b": true, "z": null,
        });
        let reader = |markup: Markup<'_>| match markup {
            Markup::Formatted { value, format } => {
                assert_eq!((value, format), ("![x](y)", "markdown"));
                vec![format!("/files/renditions/r/{third}")]
            }
            Markup::Raw(text) => {
                assert_eq!(text, "<p>see</p>");
                vec!["/elsewhere".to_owned()]
            }
        };
        assert_eq!(
            named_files(&value, &reader),
            BTreeSet::from([id(), other, third])
        );
        assert!(named_files(&json!("plain"), &|_| Vec::new()).is_empty());
    }

    /// Thirty-second review Y5: every shape that reaches a file keeps it, read from the stored
    /// string alone (no markup reader here), and nothing that is no id is read as one.
    #[test]
    fn a_file_is_named_in_any_shape_that_reaches_it() {
        let simple = id().simple().to_string();
        let upper = ID.to_uppercase();
        let encoded = format!("%{:02X}{}", ID.as_bytes()[0], &ID[1..]);
        let fully_encoded: String = ID.bytes().map(|byte| format!("%{byte:02x}")).collect();
        let split = format!("{}\n{}\t{}", &ID[..9], &ID[9..20], &ID[20..]);
        for (shape, text) in [
            ("relative", format!("<a href=\"../files/{ID}\">x</a>")),
            ("relative twice", format!("../../files/{ID}")),
            ("percent-encoded", format!("/files/{encoded}")),
            ("fully percent-encoded", format!("/files/{fully_encoded}")),
            ("whitespace inside", format!("<img src=\"/files/{split}\">")),
            (
                "another host",
                format!("https://cdn.example.net/files/{ID}"),
            ),
            (
                "a base path",
                format!("https://example.org/site/files/{ID}"),
            ),
            ("another path", format!("/media/{ID}/download")),
            (
                "srcset",
                format!("<img srcset=\"a.png 1x, /files/{ID} 2x\">"),
            ),
            (
                "CSS url()",
                format!("<div style=\"background: url('/files/{ID}')\"></div>"),
            ),
            (
                "Markdown reference",
                format!("See [the leaflet][1].\n\n[1]: /files/{ID}"),
            ),
            ("32 hex digits", format!("/files/{simple}")),
            ("upper case", format!("/files/{upper}")),
            ("braced", format!("{{{ID}}}")),
            ("urn", format!("urn:uuid:{ID}")),
            ("a bare id", ID.to_owned()),
        ] {
            assert_eq!(
                named_files(&json!({ "text": text }), &|_| Vec::new()),
                BTreeSet::from([id()]),
                "{shape}: {text}"
            );
        }
        for (shape, text) in [
            ("33 hex digits", format!("{simple}a")),
            ("31 hex digits", simple[..31].to_owned()),
            ("a broken group", ID.replacen('-', "", 1)),
            ("a digest", "ab".repeat(32)),
            ("plain words", "files and more files".to_owned()),
            ("a malformed escape", "%zz%4".to_owned()),
        ] {
            assert!(
                named_files(&json!(text), &|_| Vec::new()).is_empty(),
                "{shape}: {text}"
            );
        }
    }

    /// What the markup reader finds (an address spelled with character references, which only
    /// a parser decodes) is read the same way.
    #[test]
    fn urls_the_markup_reader_finds_are_read_in_any_spelling_too() {
        let reader = |markup: Markup<'_>| match markup {
            Markup::Raw(_) => vec![format!("/files/%{:02x}{}", ID.as_bytes()[0], &ID[1..])],
            Markup::Formatted { .. } => Vec::new(),
        };
        assert_eq!(
            named_files(&json!("<img src=\"/files/&#48;...\">"), &reader),
            BTreeSet::from([id()])
        );
    }
}
