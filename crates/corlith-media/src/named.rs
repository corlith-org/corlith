//! What a stored value names: the one reading of "which files does this value use", applied
//! to entity values, revisions, configuration documents, key/value entries, working copies
//! and redirects alike.
//!
//! A value names a file when, anywhere inside it:
//!
//! * a string **is** a file's id (a file field's value, a theme's logo, a plugin's setting);
//! * a string **is** a URL addressing a file — `<files>/<id>` or
//!   `<files>/renditions/<rendition>/<id>`, relative or absolute, with any query or fragment
//!   (a link field, a redirect's target, a menu link);
//! * markup inside it loads or links to such a URL: a string holding markup, or formatted
//!   text (`{"value": …, "format": …}`) as its format renders it. Markup is read by the
//!   caller's [`Markup`] reader — the text pipeline's parser, never string matching here.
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
/// with any query or fragment.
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

/// Every file `value` names (see the module documentation), as candidates.
pub fn named_files(value: &Value, files_path: &str, markup: MarkupUrls<'_>) -> BTreeSet<Uuid> {
    let mut found = BTreeSet::new();
    let mut stack = vec![value];
    let note = |found: &mut BTreeSet<Uuid>, urls: Vec<String>| {
        found.extend(urls.iter().filter_map(|url| file_in_url(url, files_path)));
    };
    while let Some(value) = stack.pop() {
        match value {
            Value::String(text) => {
                if let Ok(id) = Uuid::parse_str(text.trim()) {
                    found.insert(id);
                } else if let Some(id) = file_in_url(text, files_path) {
                    found.insert(id);
                } else if text.contains('<') {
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
            named_files(&value, "/files", &reader),
            BTreeSet::from([id(), other, third])
        );
        assert!(named_files(&json!("plain"), "/files", &|_| Vec::new()).is_empty());
    }
}
