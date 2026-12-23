//! What a stored value names: the one reading of "which files does this value use", applied
//! to entity values, revisions, configuration documents, key/value entries, working copies
//! and redirects alike.
//!
//! **The invariant** (thirty-second review Y5): for keeping a file, over-matching is safe and
//! under-matching loses data. So a value names every file whose id appears **anywhere** in any
//! string inside it: hyphenated or as 32 hex digits, in any case, inside braces or a `urn:uuid:`.
//! Each string is searched in every spelling a request can reach the file by ([`ids_in`]):
//!
//! - as written, with its character references (`&#48;`) decoded, and with its Markdown escapes
//!   (`\-`) taken away as well;
//! - each of these with its percent escapes decoded, or not;
//! - and with tabs and line breaks dropped, or not. A browser drops them from an address before it
//!   sends it, also from the middle of a percent escape; between two bare ids they are what keeps
//!   the ids apart (fifty-fourth review AU1, AU2);
//! - and all of that once more without what a parser takes out of the middle of an address: NUL
//!   characters, and the spaces, tabs and `>` a line starts with, which Markdown takes off an
//!   address that goes on in the next line of a quote or list item (fifty-seventh review AX1).
//!
//! That covers absolute and relative addresses, a site served under a base path, any host name,
//! `srcset` candidates, CSS `url()`, Markdown reference links and anything else that carries the
//! id — whatever the URL around it looks like. Formatted text is also read as its format
//! renders it, by the caller's [`Markup`] reader (the text pipeline's parser). That reader
//! refuses markup that takes too much to parse and then lists nothing, so nothing may depend on
//! it that the string itself shows (fifty-third review AT1). What it adds is what only parsing
//! brings together:
//!
//! - where an unquoted attribute ends, whatever the format;
//! - a bare address with a tag in it that the parser ignores (`</b>` with no `b` open, `<html>`, a
//!   `<td>` outside a table, a doctype), once a format turns it into a link;
//! - whatever a filter of a plugin makes of the text.
//!
//! The last two are found only while the format the caller reads with shows the address. The kernel
//! reads items again when a format changes (`corlith_kernel::file_uses`).
//!
//! Text inside text is not read: an escape of JSON or CSS inside an address in a string (`\u0030`,
//! `\30`) hides the id. Nothing in the core stores such strings (fifty-seventh review AX7).
//!
//! What is named is a candidate only: recording keeps only ids of files that exist.

use std::borrow::Cow;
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
/// Takes time in proportion to the text, and memory for four copies of it at most.
pub fn ids_in(text: &str, found: &mut BTreeSet<Uuid>) {
    scan_spellings(text.as_bytes(), found);
    let unreferenced = references_decoded(text);
    if let Cow::Owned(unreferenced) = &unreferenced {
        scan_spellings(unreferenced.as_bytes(), found);
    }
    let unescaped = unescaped(&unreferenced);
    if let Cow::Owned(unescaped) = &unescaped {
        scan_spellings(unescaped.as_bytes(), found);
    }
    if let Cow::Owned(continued) = continued(&unescaped) {
        // Not held beside the copies the scan makes.
        drop(unescaped);
        drop(unreferenced);
        scan_spellings(continued.as_bytes(), found);
    }
}

/// Scans `text` with its percent escapes decoded or not, and its tabs and line breaks dropped or
/// not. A spelling that changes nothing is not scanned again.
fn scan_spellings(text: &[u8], found: &mut BTreeSet<Uuid>) {
    scan(text, found);
    if let Cow::Owned(decoded) = percent_decoded(text) {
        scan(&decoded, found);
        if let Cow::Owned(joined) = without_breaks(&decoded) {
            scan(&joined, found);
        }
    }
    if let Cow::Owned(joined) = without_breaks(text) {
        scan(&joined, found);
        // As a browser and the server read an address: the breaks go first.
        if let Cow::Owned(decoded) = percent_decoded(&joined) {
            scan(&decoded, found);
        }
    }
}

/// `text` without tabs and line breaks.
fn without_breaks(text: &[u8]) -> Cow<'_, [u8]> {
    let is_break = |byte: &u8| matches!(byte, b'\t' | b'\n' | b'\r');
    if !text.iter().any(is_break) {
        return Cow::Borrowed(text);
    }
    let mut out = Vec::with_capacity(text.len());
    out.extend(text.iter().filter(|byte| !is_break(byte)));
    Cow::Owned(out)
}

/// `text` without the backslashes of Markdown escapes (those before ASCII punctuation).
fn unescaped(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(c) = characters.next() {
        match characters.peek() {
            Some(next) if c == '\\' && next.is_ascii_punctuation() => {
                out.push(*next);
                characters.next();
            }
            _ => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// `text` without NUL characters, and without the spaces, tabs and `>` each line starts with.
fn continued(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let goes_on = |pair: &[u8]| matches!(pair, [b'\n' | b'\r', b' ' | b'\t' | b'>']);
    if !bytes.contains(&0) && !bytes.windows(2).any(goes_on) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut starts = false;
    for c in text.chars() {
        match c {
            '\0' => {}
            ' ' | '\t' | '>' if starts => {}
            _ => {
                starts = matches!(c, '\n' | '\r');
                out.push(c);
            }
        }
    }
    Cow::Owned(out)
}

/// `text` with the character references decoded that can spell an id in a URL: every numeric one,
/// and those with a name for a percent sign, a tab or a line break. Reads each byte at most twice.
fn references_decoded(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (decoded, length) = reference(rest).unwrap_or(('&', 1));
        out.push(decoded);
        rest = &rest[length..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The character the reference at the start of `text` stands for, and the bytes it takes.
fn reference(text: &str) -> Option<(char, usize)> {
    for (name, c) in [("&percnt;", '%'), ("&Tab;", '\t'), ("&NewLine;", '\n')] {
        if text.starts_with(name) {
            return Some((c, name.len()));
        }
    }
    let number = text.strip_prefix("&#")?;
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(digits) => (digits, 16),
        None => (number, 10),
    };
    let length = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let c = char::from_u32(u32::from_str_radix(&digits[..length], radix).ok()?)?;
    let end = text.len() - digits.len() + length;
    // The semicolon may be missing.
    Some((c, end + usize::from(text[end..].starts_with(';'))))
}

/// `text` with every `%XX` escape decoded (a malformed escape kept).
fn percent_decoded(text: &[u8]) -> Cow<'_, [u8]> {
    if !text.contains(&b'%') {
        return Cow::Borrowed(text);
    }
    let digit = |at: usize| {
        text.get(at)
            .and_then(|byte| char::from(*byte).to_digit(16))
            .and_then(|digit| u8::try_from(digit).ok())
    };
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high << 4 | low);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    Cow::Owned(out)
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

/// The text and format of a formatted text (`{"value": …, "format": …}`), if `members` are one.
fn formatted(members: &serde_json::Map<String, Value>) -> Option<(&str, &str)> {
    Some((
        members.get("value")?.as_str()?,
        members.get("format")?.as_str()?,
    ))
}

/// Whether `value` holds formatted text anywhere: only then does what it names
/// ([`named_files`]) depend on text formats.
pub fn holds_formatted_text(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::Array(items) => stack.extend(items),
            Value::Object(members) if formatted(members).is_some() => return true,
            Value::Object(members) => stack.extend(members.values()),
            _ => {}
        }
    }
    false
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
                if let Some((value, format)) = formatted(members) {
                    note(&mut found, markup(Markup::Formatted { value, format }));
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
        assert!(holds_formatted_text(&value));
        assert!(holds_formatted_text(&json!([{ "parts": [value] }])));
        for other in [
            json!({ "value": "x", "format": 1 }),
            json!({ "value": 1, "format": "rich" }),
            json!([{ "format": "rich" }, "value", null]),
        ] {
            assert!(!holds_formatted_text(&other), "{other}");
        }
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

    /// Fifty-third review AT1: the markup reader refuses markup that takes too much to parse, and
    /// then lists nothing. An address only a browser's decoding shows is found all the same.
    #[test]
    fn a_file_is_named_through_character_references_without_a_markup_reader() {
        let every = |spell: &dyn Fn(u32) -> String| -> String {
            ID.chars().map(|c| spell(u32::from(c))).collect()
        };
        let percent = every(&|c| format!("&#37;{c:02x}"));
        for (shape, spelled) in [
            ("decimal", every(&|c| format!("&#{c};"))),
            ("hexadecimal", every(&|c| format!("&#x{c:X};"))),
            ("an upper-case marker", every(&|c| format!("&#X{c:x};"))),
            ("leading zeros", every(&|c| format!("&#{c:019};"))),
            ("the first digit only", format!("&#48;{}", &ID[1..])),
            ("no semicolon", format!("{}&#102", &ID[..35])),
            (
                "line breaks inside",
                format!("{}&#10;&Tab;&NewLine;{}", &ID[..9], &ID[9..]),
            ),
            ("percent-encoded", percent.clone()),
            ("percent by name", percent.replace("&#37;", "&percnt;")),
            ("after an ampersand", format!("?a&{ID}&#48;")),
        ] {
            assert_eq!(
                named_files(&json!(format!("<img src=\"/files/{spelled}\">")), &|_| {
                    Vec::new()
                }),
                BTreeSet::from([id()]),
                "{shape}: {spelled}"
            );
        }
        for text in [
            "&",
            "&#",
            "&#x",
            "&#;",
            "&#x;",
            "&&#99999999999999;",
            "&#xD800;&Tab",
            "é&#é",
        ] {
            assert!(
                named_files(&json!(text), &|_| Vec::new()).is_empty(),
                "{text}"
            );
        }
    }

    /// Every id of `texts`' values, read without a markup reader.
    fn ids(text: &str) -> BTreeSet<Uuid> {
        named_files(&json!(text), &|_| Vec::new())
    }

    /// Fifty-fourth review AU1: a line break or tab beside an id separates it from the next, and
    /// inside an id a browser drops it. Neither reading may hide what the other finds.
    #[test]
    fn a_line_break_separates_bare_ids_as_well_as_splitting_one() {
        let other = Uuid::parse_str("a190f1c2-7e1a-7b5e-9c3d-1a2b3c4d5e6a").expect("uuid");
        let (a, b) = (id().simple().to_string(), other.simple().to_string());
        let escaped = |id: &str| format!("%{:02x}{}", id.as_bytes()[0], &id[1..]);
        for (shape, text) in [
            ("two lines", format!("{a}\n{b}")),
            ("CR LF", format!("{a}\r\n{b}")),
            ("a tab", format!("{a}\t{b}")),
            ("an encoded line break", format!("{a}%0A{b}")),
            ("a referenced line break", format!("{a}&#10;{b}")),
            ("a named line break", format!("{a}&NewLine;{b}")),
            (
                "percent-encoded ids on two lines",
                format!("{}\n{}", escaped(&a), escaped(&b)),
            ),
            // Decoded, the first runs on: it is an id only as written.
            ("before an escape", format!("{a}%61\n{b}%61")),
        ] {
            assert_eq!(ids(&text), BTreeSet::from([id(), other]), "{shape}: {text}");
        }
        for (shape, text) in [
            ("after a word", format!("the file\n{a}")),
            ("after a number", format!("version 2\n{a}")),
            ("before a word", format!("{a}\na file")),
            ("split", format!("/files/{}\n{}", &a[..9], &a[9..])),
            (
                "split by an encoded line break",
                format!("/files/{}%0A{}", &a[..9], &a[9..]),
            ),
        ] {
            assert_eq!(ids(&text), BTreeSet::from([id()]), "{shape}: {text}");
        }
    }

    /// Fifty-fourth review AU2: a browser drops tabs and line breaks from an address before it
    /// sends it, and the server decodes the percent escapes of what is left.
    #[test]
    fn a_file_is_named_through_an_escape_broken_by_a_tab_or_line_break() {
        // The `f` of the first group.
        for (shape, escape) in [
            ("a line break", "%6\n6"),
            ("a carriage return", "%6\r6"),
            ("a tab", "%6\t6"),
            ("right after the percent sign", "%\t66"),
            ("a referenced tab", "%6&#9;6"),
            ("a tab by name", "%6&Tab;6"),
            ("a line break by name", "%6&NewLine;6"),
            ("a referenced percent sign", "&#37;6&#10;6"),
        ] {
            for id_text in [ID.to_owned(), id().simple().to_string()] {
                let spelled = id_text.replacen('f', escape, 1);
                assert_eq!(
                    ids(&format!("<img src=\"/files/{spelled}\">")),
                    BTreeSet::from([id()]),
                    "{shape}: {spelled}"
                );
            }
        }
    }

    /// Fifty-fourth review AU9: a Markdown escape breaks up an id in the text, not in the address
    /// the text shows. It is read whether or not a format renders the text now.
    #[test]
    fn a_file_is_named_through_markdown_escapes() {
        let hyphens = ID.replace('-', "\\-");
        for (shape, spelled) in [
            ("every hyphen", hyphens.clone()),
            ("one hyphen", ID.replacen('-', "\\-", 1)),
            ("and references", hyphens.replacen('0', "&#48;", 1)),
            ("and percent escapes", hyphens.replacen('f', "%66", 1)),
            ("an escaped percent sign", ID.replacen('f', "\\%66", 1)),
        ] {
            assert_eq!(
                ids(&format!("![x](/files/{spelled})")),
                BTreeSet::from([id()]),
                "{shape}: {spelled}"
            );
        }
        // Dropped only where Markdown drops it.
        assert!(ids(&ID.replacen('f', "\\f", 1)).is_empty());
    }

    /// Fifty-seventh review AX1: a parser drops NUL characters from text, and Markdown takes the
    /// marks of a quote and the indentation of a list item off the line an address goes on in.
    #[test]
    fn a_file_is_named_through_what_a_parser_takes_out_of_an_address() {
        let hyphens = ID.replace('-', "\\-");
        for (shape, spelled) in [
            ("NUL", format!("{}\0{}", &ID[..9], &ID[9..])),
            ("NUL in an escape", ID.replacen('f', "%6\x006", 1)),
            ("a quote", format!("{}\n> {}", &ID[..9], &ID[9..])),
            (
                "a quote in a quote",
                format!("{}\n> >{}", &ID[..9], &ID[9..]),
            ),
            ("a list item", format!("{}\n  {}", &ID[..9], &ID[9..])),
            ("a tab", format!("{}\r\n\t{}", &ID[..9], &ID[9..])),
            (
                "two lines",
                format!("{}\n  {}\n  {}", &ID[..9], &ID[9..20], &ID[20..]),
            ),
            ("in an escape", ID.replacen('f', "%6\n> 6", 1)),
            (
                "and references",
                format!("{}\n> {}", ID[..9].replacen('0', "&#48;", 1), &ID[9..]),
            ),
            (
                "and Markdown escapes",
                format!("{}\n> {}", &hyphens[..10], &hyphens[10..]),
            ),
        ] {
            for id_text in [spelled.clone(), spelled.to_uppercase()] {
                assert_eq!(
                    ids(&format!("> <img src=\"/files/{id_text}\">")),
                    BTreeSet::from([id()]),
                    "{shape}: {id_text:?}"
                );
            }
        }
        // A quoted list of bare ids stays a list, and a space inside a line stays.
        let other = Uuid::parse_str("a190f1c2-7e1a-7b5e-9c3d-1a2b3c4d5e6a").expect("uuid");
        assert_eq!(
            ids(&format!("> {}\n> {}", id().simple(), other.simple())),
            BTreeSet::from([id(), other])
        );
        assert!(ids(&format!("{} {}", &ID[..9], &ID[9..])).is_empty());
        assert!(ids(&format!("{}\nx {}", &ID[..9], &ID[9..])).is_empty());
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
