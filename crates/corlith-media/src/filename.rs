//! The display name of an upload. It is shown to people and offered in
//! `Content-Disposition`; it never becomes a storage path.

/// Longest display name, in bytes.
pub const MAX_FILENAME_BYTES: usize = 255;

/// Characters that reorder or hide text (bidirectional overrides, zero-width marks), used
/// to disguise an extension (`photo\u{202E}gpj.exe` displays as `photoexe.jpg`).
fn is_deceptive(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// A safe display name: the last path component only, without control, deceptive or
/// reserved characters, whitespace collapsed, no leading dots, at most
/// [`MAX_FILENAME_BYTES`] bytes (cut at a character boundary, keeping the extension).
/// An empty result becomes `file`.
pub fn sanitize(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut cleaned = String::with_capacity(last.len());
    let mut space = false;
    for c in last.chars() {
        if c.is_control() || is_deceptive(c) || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        {
            continue;
        }
        if c.is_whitespace() {
            space = !cleaned.is_empty();
            continue;
        }
        if space {
            cleaned.push(' ');
            space = false;
        }
        cleaned.push(c);
    }
    let cleaned = cleaned
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    let truncated = truncate(cleaned);
    if truncated.is_empty() {
        "file".to_owned()
    } else {
        truncated
    }
}

fn truncate(name: &str) -> String {
    if name.len() <= MAX_FILENAME_BYTES {
        return name.to_owned();
    }
    let extension = extension(name).filter(|ext| ext.len() <= 16);
    let suffix = extension.map(|ext| format!(".{ext}")).unwrap_or_default();
    let mut budget = MAX_FILENAME_BYTES - suffix.len();
    while !name.is_char_boundary(budget) {
        budget -= 1;
    }
    format!("{}{suffix}", name[..budget].trim_end())
}

/// The extension files of `mime` are given.
pub fn extension_of(mime: &str) -> &'static str {
    crate::sniff::supported(mime)
        .and_then(|file_type| file_type.extensions.first())
        .copied()
        .unwrap_or("bin")
}

/// A name that says nothing but the type: `file.png` for `image/png`.
pub fn neutral(mime: &str) -> String {
    format!("file.{}", extension_of(mime))
}

/// The lower-case extension of the last path component, if it has one.
pub fn extension(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let (stem, ext) = last.rsplit_once('.')?;
    (!stem.trim_matches('.').is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// `Content-Disposition` for `name`: an ASCII fallback `filename` plus the exact name as
/// RFC 8187 `filename*`.
pub fn content_disposition(kind: &str, name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' && c != '%' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::with_capacity(name.len() * 3);
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("{kind}; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn hostile_names_become_plain_display_names() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("C:\\Windows\\system32\\evil.dll"), "evil.dll");
        assert_eq!(sanitize("photo\u{202E}gpj.exe"), "photogpj.exe");
        assert_eq!(sanitize("a\u{200B}b.png"), "ab.png");
        assert_eq!(sanitize("  spaced \t\n name .jpg"), "spaced name .jpg");
        assert_eq!(sanitize("...hidden"), "hidden");
        assert_eq!(sanitize("trailing..."), "trailing");
        assert_eq!(sanitize("x\u{0}y\r\n.txt"), "xy.txt");
        assert_eq!(sanitize("<script>.html"), "script.html");
        assert_eq!(sanitize(""), "file");
        assert_eq!(sanitize("///"), "file");
        assert_eq!(sanitize(". ."), "file");
        let long = format!("{}.jpeg", "é".repeat(300));
        let cut = sanitize(&long);
        assert!(cut.len() <= MAX_FILENAME_BYTES);
        assert!(cut.ends_with(".jpeg"));
        let no_ext = "x".repeat(400);
        assert_eq!(sanitize(&no_ext).len(), MAX_FILENAME_BYTES);
    }

    #[test]
    fn extensions() {
        assert_eq!(extension("a.JPG").as_deref(), Some("jpg"));
        assert_eq!(extension("archive.tar.gz").as_deref(), Some("gz"));
        assert_eq!(extension("dir.d/noext"), None);
        assert_eq!(extension(".bashrc"), None);
        assert_eq!(extension("x."), None);
    }

    #[test]
    fn neutral_names_keep_the_type_only() {
        assert_eq!(neutral("image/jpeg"), "file.jpg");
        assert_eq!(neutral("application/pdf"), "file.pdf");
        assert_eq!(neutral("application/x-unknown"), "file.bin");
    }

    #[test]
    fn disposition_quotes_and_encodes() {
        assert_eq!(
            content_disposition("attachment", "résumé \"final\".pdf"),
            "attachment; filename=\"r_sum_ _final_.pdf\"; filename*=UTF-8''r%C3%A9sum%C3%A9%20%22final%22.pdf"
        );
        assert_eq!(
            content_disposition("inline", "a;b=c.png"),
            "inline; filename=\"a;b=c.png\"; filename*=UTF-8''a%3Bb%3Dc.png"
        );
    }

    proptest! {
        #[test]
        fn sanitized_names_are_always_safe(name in "\\PC{0,300}|[./\\\\ \u{202E}a-z]{0,40}") {
            let clean = sanitize(&name);
            prop_assert!(!clean.is_empty());
            prop_assert!(clean.len() <= MAX_FILENAME_BYTES);
            prop_assert!(!clean.contains(['/', '\\', '"', '\0']));
            prop_assert!(!clean.starts_with('.'));
            prop_assert!(!clean.chars().any(|c| c.is_control() || is_deceptive(c)));
            let header = content_disposition("attachment", &clean);
            prop_assert!(header.is_ascii());
            prop_assert!(!header.contains(['\r', '\n']));
        }
    }
}
